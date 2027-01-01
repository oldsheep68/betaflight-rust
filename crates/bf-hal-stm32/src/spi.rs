// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/bus_spi_stdperiph.c
//! SPI der STM32F4: Einrichten und blockierende Ubertragung.
//!
//! C: `defaultInit` und `spiInitDevice` in
//! `src/platform/STM32/bus_spi_stdperiph.c:45-110`,
//! `spiDivisorToBRbits`/`spiSetDivisorBRreg` in derselben Datei und
//! `spiCalculateDivider` in `src/platform/common/stm32/bus_spi_hw.c:163-213`.
//! Die Registerzugriffe sind duenn: ein `SpiRegs`-Modell am PC,
//! `HwSpi1` ueber `stm32_metapac::SPI1` auf dem Ziel.
//! Kein GPIO in dieser Datei.

use crate::chip::Chip;
use bf_hal_api::clock::micros_to_cycles;
#[cfg(feature = "stm32f4")]
use bf_hal_api::clock::Clock;

/// `SPI_CR1_CPHA` (Bit 0).
///
/// C: `SPI_CR1_CPHA ((uint32_t)0x0001)` in `stm32f4xx.h` (RM0090).
const CR1_CPHA: u32 = 0x0001;

/// `SPI_CR1_CPOL` (Bit 1).
///
/// C: `SPI_CR1_CPOL ((uint32_t)0x0002)` in `stm32f4xx.h` (RM0090).
const CR1_CPOL: u32 = 0x0002;

/// `SPI_CR1_MSTR` (Bit 2).
///
/// C: `SPI_CR1_MSTR ((uint32_t)0x0004)` in `stm32f4xx.h` (RM0090).
const CR1_MSTR: u32 = 0x0004;

/// `SPI_CR1_BR` (Bits 3..=5).
///
/// C: `SPI_CR1_BR ((uint32_t)0x0038)` in `stm32f4xx.h` (RM0090).
const CR1_BR_MASK: u32 = 0x0038;

/// `SPI_CR1_SPE` (Bit 6).
///
/// C: `SPI_CR1_SPE ((uint32_t)0x0040)` in `stm32f4xx.h` (RM0090).
const CR1_SPE: u32 = 0x0040;

/// `SPI_CR1_SSI` (Bit 8).
///
/// C: `SPI_CR1_SSI ((uint32_t)0x0100)` in `stm32f4xx.h` (RM0090).
const CR1_SSI: u32 = 0x0100;

/// `SPI_CR1_SSM` (Bit 9).
///
/// C: `SPI_CR1_SSM ((uint32_t)0x0200)` in `stm32f4xx.h` (RM0090).
const CR1_SSM: u32 = 0x0200;

/// `SPI_SR_TXE` (Bit 1).
///
/// C: `SPI_FLAG_TXE ((uint32_t)0x0002)` in `stm32f4xx.h` (RM0090).
const SR_TXE: u32 = 0x02;

/// `SPI_SR_RXNE` (Bit 0).
///
/// C: `SPI_FLAG_RXNE ((uint32_t)0x0001)` in `stm32f4xx.h` (RM0090).
const SR_RXNE: u32 = 0x01;

/// Zeitgrenze fuer das Warten auf TXE oder RXNE in Mikrosekunden.
///
/// C wartet ohne Zeitgrenze; die Vorgabe von T-610 begrenzt jedes
/// Warten auf 1000 us ueber den Zykluszaehler.
const TRANSFER_TIMEOUT_US: u32 = 1000;

/// Registerzugriff auf einen SPI-Controller der STM32F4.
///
/// C: `SPI_TypeDef` (`CR1`, `CR2`, `SR`, `DR`) in `stm32f4xx.h`.
pub trait SpiRegs {
    /// C: `instance->CR1` lesen.
    fn read_cr1(&mut self) -> u32;
    /// C: `instance->CR1` schreiben.
    fn write_cr1(&mut self, v: u32);
    /// C: `instance->CR2` lesen.
    fn read_cr2(&mut self) -> u32;
    /// C: `instance->CR2` schreiben.
    fn write_cr2(&mut self, v: u32);
    /// C: `instance->SR` lesen.
    fn read_sr(&mut self) -> u32;
    /// C: `instance->DR` lesen (Byte).
    fn read_dr(&mut self) -> u8;
    /// C: `instance->DR` schreiben (Byte).
    fn write_dr(&mut self, v: u8);
    /// C: `getCycleCounter()` in `src/main/drivers/system.h`.
    fn cycles(&mut self) -> u32;
    /// C: `usTicks` in `clockMicrosToCycles` in `src/main/drivers/system.h`.
    fn cycles_per_us(&self) -> u32;
}

/// Fehler bei einer SPI-Ubertragung.
///
/// C: `spiTransfer` wartet ohne Zeitgrenze und meldet keinen Fehler;
/// die Vorgabe von T-610 gibt `Timeout` zurueck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpiError {
    /// TXE oder RXNE blieb 1000 us aus.
    Timeout,
}

/// Takt des Busses, an dem die SPI haengt: 2 und 3 an APB1, alle
/// anderen an APB2.
///
/// C: `spiCalculateDivider` rechnet in `bus_spi_hw.c:163` mit
/// `SystemCoreClock / 2` und halbiert den Teiler fuer SPI2 und SPI3
/// nachtraeglich (`spiDivisorToBRbits` in `bus_spi_stdperiph.c:55`).
/// Beim F411 ist das falsch (F-015): APB2 laeuft dort ungeteilt,
/// SPI1 bekame 48 statt 24 MHz. Rust rechnet mit dem wirklichen
/// Bustakt `sysclk / ppre1_div` bzw. `sysclk / ppre2_div`.
pub fn bus_clock(chip: &Chip, spi: u8, sysclk_hz: u32) -> u32 {
    let div = if spi == 2 || spi == 3 {
        chip.ppre1_div
    } else {
        chip.ppre2_div
    };
    sysclk_hz.checked_div(u32::from(div)).unwrap_or(0)
}

/// Kleinste Zweierpotenz 2..=256 mit `bus_hz / divisor <= max_hz`,
/// sonst 256.
///
/// C: `spiCalculateDivider` in `src/platform/common/stm32/bus_spi_hw.c:206-213`:
/// `divisor = 2; spiClk >>= 1;` dann
/// `for (; (spiClk > freq) && (divisor < 256); divisor <<= 1, spiClk >>= 1)`.
/// Die hier verwendete Form rechnet mit dem wirklichen Bustakt statt
/// `SystemCoreClock / 2` und ohne das nachtraegliche Halbieren
/// fuer SPI2 und SPI3 (F-015). `max_hz` 0 ergibt 256.
pub fn divisor(bus_hz: u32, max_hz: u32) -> u16 {
    if max_hz == 0 {
        return 256;
    }
    let mut d: u16 = 2;
    while bus_hz / u32::from(d) > max_hz && d < 256 {
        d <<= 1;
    }
    d
}

/// BR-Bits fuer einen Teiler: auf 2 bis 256 begrenzen, auf die
/// naechste Zweierpotenz aufrunden, `(trailing_zeros(divisor) - 1) << 3`.
///
/// C: `spiDivisorToBRbits` in `src/platform/STM32/bus_spi_stdperiph.c:67-74`:
/// `divisor = constrain(divisor, 2, 256);`
/// `return (ffs(divisor) - 2) << 3; // SPI_CR1_BR_Pos`.
pub fn br_bits(divisor: u16) -> u32 {
    let d = divisor.clamp(2, 256);
    let mut p: u16 = 2;
    while p < d {
        p <<= 1;
    }
    (p.trailing_zeros() - 1) << 3
}

/// Blockierende SPI-Ubertragung gegen ein `SpiRegs`-Modell.
///
/// C: `spiInitDevice` und der byteweise Transfer in
/// `src/platform/STM32/bus_spi_stdperiph.c`.
pub struct Spi<R: SpiRegs> {
    regs: R,
}

impl<R: SpiRegs> Spi<R> {
    /// C: keine Entsprechung; der Aufrufer besitzt die Register.
    pub fn new(regs: R) -> Self {
        Self { regs }
    }

    /// Zugriff auf die Register, z. B. um Fehlerzustande im Test zu setzen.
    pub fn regs(&mut self) -> &mut R {
        &mut self.regs
    }

    /// Einrichten: CR2 = 0; CR1 = MSTR | SSM | SSI | CPOL | CPHA
    /// mit Teiler 8 und ohne SPE schreiben, danach SPE setzen.
    /// Betriebsart 3, 8 Bit, hoechstwertiges Bit zuerst.
    ///
    /// C: `defaultInit` (`SPI_BaudRatePrescaler_8`, `SPI_CPOL_High`,
    /// `SPI_CPHA_2Edge`, `SPI_DataSize_8b`, `SPI_FirstBit_MSB`,
    /// `SPI_NSS_Soft`) und `SPI_Init`/`SPI_Cmd` in
    /// `src/platform/STM32/bus_spi_stdperiph.c:45-110`.
    pub fn init(&mut self) {
        self.regs.write_cr2(0);
        let cr1 = CR1_MSTR | CR1_SSM | CR1_SSI | CR1_CPOL | CR1_CPHA | br_bits(8);
        self.regs.write_cr1(cr1);
        self.regs.write_cr1(cr1 | CR1_SPE);
    }

    /// Teiler wechseln: SPE aus, BR aendern, SPE ein; andere Bits
    /// unveraendert.
    ///
    /// C: `spiSetDivisorBRreg` in
    /// `src/platform/STM32/bus_spi_stdperiph.c:78-86`.
    pub fn set_divisor(&mut self, divisor: u16) {
        let off = self.regs.read_cr1() & !CR1_SPE;
        self.regs.write_cr1(off);
        let updated = (off & !CR1_BR_MASK) | br_bits(divisor);
        self.regs.write_cr1(updated);
        self.regs.write_cr1(updated | CR1_SPE);
    }

    /// Warte, bis `flag` in SR gesetzt ist (1000 us).
    fn wait_flag(&mut self, flag: u32) -> Result<(), SpiError> {
        let start = self.regs.cycles();
        let timeout = micros_to_cycles(TRANSFER_TIMEOUT_US, self.regs.cycles_per_us());
        loop {
            if (self.regs.read_sr() & flag) != 0 {
                return Ok(());
            }
            if self.regs.cycles().wrapping_sub(start) >= timeout {
                return Err(SpiError::Timeout);
            }
        }
    }

    /// Sendet und empfängt gleichzeitig: `buf` wird durch die
    /// empfangenen Bytes ersetzt.
    ///
    /// C: der byteweise Transfer in
    /// `src/platform/STM32/bus_spi_stdperiph.c`.
    pub fn transfer(&mut self, buf: &mut [u8]) -> Result<(), SpiError> {
        for byte in buf.iter_mut() {
            self.wait_flag(SR_TXE)?;
            self.regs.write_dr(*byte);
            self.wait_flag(SR_RXNE)?;
            *byte = self.regs.read_dr();
        }
        Ok(())
    }

    /// Sendet `data` und liest jedes empfangene Byte weg.
    ///
    /// C: `spiInternalInitStream` mit Dummy-Byte in
    /// `src/platform/STM32/bus_spi_stdperiph.c:163-184`.
    pub fn write(&mut self, data: &[u8]) -> Result<(), SpiError> {
        for byte in data {
            self.wait_flag(SR_TXE)?;
            self.regs.write_dr(*byte);
            self.wait_flag(SR_RXNE)?;
            let _ = self.regs.read_dr();
        }
        Ok(())
    }
}

/// Registerzugriff auf eine SPI der STM32F4.
///
/// C: `SPI1` (`0x40013000`) und `SPI3` (`0x40003C00`) in `stm32f4xx.h`.
#[cfg(feature = "stm32f4")]
macro_rules! hw_spi {
    ($name:ident, $spi:ident) => {
        pub struct $name;

        impl SpiRegs for $name {
            fn read_cr1(&mut self) -> u32 {
                stm32_metapac::$spi.cr1().read().0
            }

            fn write_cr1(&mut self, v: u32) {
                stm32_metapac::$spi
                    .cr1()
                    .write_value(stm32_metapac::spi::regs::Cr1(v));
            }

            fn read_cr2(&mut self) -> u32 {
                stm32_metapac::$spi.cr2().read().0
            }

            fn write_cr2(&mut self, v: u32) {
                stm32_metapac::$spi
                    .cr2()
                    .write_value(stm32_metapac::spi::regs::Cr2(v));
            }

            fn read_sr(&mut self) -> u32 {
                stm32_metapac::$spi.sr().read().0
            }

            fn read_dr(&mut self) -> u8 {
                // SAFETY: DR als Byte lesen, sonst liest die Hardware 16 Bit.
                let ptr = stm32_metapac::$spi.dr().as_ptr() as *const u8;
                unsafe { ptr.read_volatile() }
            }

            fn write_dr(&mut self, v: u8) {
                // SAFETY: DR als Byte schreiben, sonst sendet die Hardware
                // 16 Bit. Zeiger auf DR nach `*mut u8` wandeln.
                let ptr = stm32_metapac::$spi.dr().as_ptr() as *mut u8;
                unsafe { ptr.write_volatile(v) };
            }

            fn cycles(&mut self) -> u32 {
                crate::time::Stm32Clock.cycles()
            }

            fn cycles_per_us(&self) -> u32 {
                crate::time::Stm32Clock.cycles_per_us()
            }
        }
    };
}

#[cfg(feature = "stm32f4")]
hw_spi!(HwSpi1, SPI1);
#[cfg(feature = "stm32f4")]
hw_spi!(HwSpi2, SPI2);
#[cfg(feature = "stm32f4")]
hw_spi!(HwSpi3, SPI3);

/// SPI1-Takt ein, Reset setzen und loesen (APB2).
///
/// C: `RCC_ClockCmd(spi->rcc, ENABLE)` und `RCC_ResetCmd(spi->rcc, ENABLE)`
/// in `spiInitDevice` (`src/platform/STM32/bus_spi_stdperiph.c:86-87`).
#[cfg(feature = "stm32f4")]
pub fn enable_spi1() {
    stm32_metapac::RCC.apb2enr().modify(|r| r.set_spi1en(true));
    // Zuruecklesen: Der Takt braucht zwei Zyklen, bevor SPI1 annimmt.
    let _ = stm32_metapac::RCC.apb2enr().read();
    stm32_metapac::RCC
        .apb2rstr()
        .modify(|r| r.set_spi1rst(true));
    let _ = stm32_metapac::RCC.apb2rstr().read();
    stm32_metapac::RCC
        .apb2rstr()
        .modify(|r| r.set_spi1rst(false));
}

/// SPI2-Takt ein, Reset setzen und loesen (APB1).
///
/// C: wie bei SPI1, `RCC_APB1(SPI2)`
#[cfg(feature = "stm32f4")]
pub fn enable_spi2() {
    let rcc = stm32_metapac::RCC;
    rcc.apb1enr().modify(|r| r.set_spi2en(true));
    // Zuruecklesen: Der Takt braucht zwei Zyklen, bevor SPI2 annimmt.
    let _ = rcc.apb1enr().read();
    rcc.apb1rstr().modify(|r| r.set_spi2rst(true));
    let _ = rcc.apb1rstr().read();
    rcc.apb1rstr().modify(|r| r.set_spi2rst(false));
}

/// SPI3-Takt ein, Reset setzen und loesen (APB1).
///
/// C: wie bei SPI1, `RCC_APB1(SPI3)`
#[cfg(feature = "stm32f4")]
pub fn enable_spi3() {
    let rcc = stm32_metapac::RCC;
    rcc.apb1enr().modify(|r| r.set_spi3en(true));
    // Zuruecklesen: Der Takt braucht zwei Zyklen, bevor SPI3 annimmt.
    let _ = rcc.apb1enr().read();
    rcc.apb1rstr().modify(|r| r.set_spi3rst(true));
    let _ = rcc.apb1rstr().read();
    rcc.apb1rstr().modify(|r| r.set_spi3rst(false));
}
