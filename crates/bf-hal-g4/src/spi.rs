// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/bus_spi_stdperiph.c
//! SPI1 bis SPI3 des STM32G474.
//!
//! Die Register `CR1`/`CR2`/`SR`/`DR` liegen an denselben Stellen wie
//! beim STM32F4. Teiler und Übertragung laufen über das STM32-Crate;
//! nur die Registeranbindung ist hier.
//!
//! `write_cr2` setzt immer `FRXTH` und `DS` = 8 Bit: Ohne `FRXTH`
//! meldet der G4 `RXNE` erst nach zwei Byte Daten, und die gemeinsame
//! Logik bliebe beim ersten Byte hängen. SPI1 hat beim G4 kein
//! I2S-Register.

use crate::mmio::Mmio;
use crate::regs::{
    RCC_APB1ENR1, RCC_APB1RSTR1, RCC_APB2ENR, RCC_APB2RSTR, RCC_APB2_SPI1, SPI1_CR1,
    SPI_CR2_DS_8BIT, SPI_CR2_FRXTH,
};

use bf_hal_api::clock::Clock;

pub use bf_hal_stm32::spi::{br_bits, divisor, Spi, SpiError};

/// C: `SPI2_BASE` und `SPI3_BASE` in `stm32g474xx.h`
const SPI2_BASE: u32 = 0x4000_3800;
const SPI3_BASE: u32 = 0x4000_3C00;
/// Abstände der Register ab CR1. C: `SPI_TypeDef`
const CR2: u32 = 0x04;
const SR: u32 = 0x08;
const DR: u32 = 0x0C;

/// Registerzugriff auf eine SPI-Einheit des STM32G474.
///
/// C: `SPI_TypeDef` (`CR1`, `CR2`, `SR`, `DR`) in `stm32g474xx.h`.
pub struct G4Spi<M: Mmio, C: Clock> {
    m: M,
    clock: C,
    base: u32,
}

impl<M: Mmio, C: Clock> G4Spi<M, C> {
    /// `bus` 2 oder 3; jede andere Nummer meint SPI1.
    pub fn new(m: M, clock: C, bus: u8) -> Self {
        let base = match bus {
            2 => SPI2_BASE,
            3 => SPI3_BASE,
            _ => SPI1_CR1,
        };
        Self { m, clock, base }
    }
}

impl<M: Mmio, C: Clock> bf_hal_stm32::spi::SpiRegs for G4Spi<M, C> {
    /// C: `instance->CR1` lesen.
    fn read_cr1(&mut self) -> u32 {
        self.m.read(self.base)
    }

    /// C: `instance->CR1` schreiben.
    fn write_cr1(&mut self, v: u32) {
        self.m.write(self.base, v);
    }

    /// C: `instance->CR2` lesen.
    fn read_cr2(&mut self) -> u32 {
        self.m.read(self.base + CR2)
    }

    /// C: `instance->CR2` schreiben; immer mit `FRXTH` und 8 Bit,
    /// sonst meldet der G4 `RXNE` erst nach zwei Byte.
    fn write_cr2(&mut self, v: u32) {
        self.m
            .write(self.base + CR2, v | SPI_CR2_FRXTH | SPI_CR2_DS_8BIT);
    }

    /// C: `instance->SR` lesen.
    fn read_sr(&mut self) -> u32 {
        self.m.read(self.base + SR)
    }

    /// C: `instance->DR` lesen (Byte).
    fn read_dr(&mut self) -> u8 {
        self.m.read8(self.base + DR)
    }

    /// C: `instance->DR` schreiben (Byte).
    fn write_dr(&mut self, v: u8) {
        self.m.write8(self.base + DR, v);
    }

    /// C: `getCycleCounter()` in `src/main/drivers/system.h`.
    fn cycles(&mut self) -> u32 {
        self.clock.cycles()
    }

    /// C: `usTicks` in `clockMicrosToCycles` in `src/main/drivers/system.h`.
    fn cycles_per_us(&self) -> u32 {
        self.clock.cycles_per_us()
    }
}

/// SPI1-Takt ein, Reset setzen und lösen (APB2).
///
/// C: `RCC_ClockCmd(spi->rcc, ENABLE)` und `RCC_ResetCmd(spi->rcc, ...)`
/// in `spiInitDevice` (`src/platform/STM32/bus_spi_stdperiph.c`).
/// Kein I2S-Register: SPI1 hat beim G4 keines.
pub fn enable_spi1(m: &impl Mmio) {
    m.modify(RCC_APB2ENR, 0, RCC_APB2_SPI1);
    // Zuruecklesen: Der Takt braucht zwei Zyklen, bevor SPI1 annimmt.
    let _ = m.read(RCC_APB2ENR);
    m.modify(RCC_APB2RSTR, 0, RCC_APB2_SPI1);
    let _ = m.read(RCC_APB2RSTR);
    m.modify(RCC_APB2RSTR, RCC_APB2_SPI1, 0);
}

/// Takt und Reset von SPI2 oder SPI3 (APB1); eine andere Nummer tut nichts.
///
/// C: `RCC_APB11(SPI2)` und `RCC_APB11(SPI3)` in `src/platform/common/stm32/bus_spi_pinconfig.c`, sonst wie
/// [`enable_spi1`]
pub fn enable_spi23(m: &impl Mmio, bus: u8) {
    let bit = match bus {
        2 => 1 << 14,
        3 => 1 << 15,
        _ => return,
    };
    m.modify(RCC_APB1ENR1, 0, bit);
    let _ = m.read(RCC_APB1ENR1);
    m.modify(RCC_APB1RSTR1, 0, bit);
    let _ = m.read(RCC_APB1RSTR1);
    m.modify(RCC_APB1RSTR1, bit, 0);
}
