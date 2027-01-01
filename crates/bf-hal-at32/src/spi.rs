// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/bus_spi_at32bsp.c
//! SPI1 des AT32F435/F437.
//!
//! Die Register `CTRL1`/`CTRL2`/`STS`/`DT` entsprechen `CR1`/`CR2`/`SR`/`DR`
//! der STM32F4. Der Teiler und die Übertragung laufen über das
//! STM32-Crate; nur die Registeranbindung ist anders.

use crate::mmio::Mmio;
use crate::regs::{
    CRM_APB2EN, CRM_APB2EN_SPI1, CRM_APB2RST, SPI1_CPOLY, SPI1_CTRL1, SPI1_CTRL2, SPI1_DT,
    SPI1_I2SCTRL, SPI1_STS,
};

use bf_hal_api::clock::Clock;

pub use bf_hal_stm32::spi::{br_bits, Spi, SpiError};

/// Höchste Taktrate an SPI1 (APB2 mit 144 MHz).
pub const MAX_SPI_HZ: u32 = 36_000_000;

/// Registerzugriff auf SPI1 des AT32F435.
///
/// C: `SPI_TypeDef` (`CTRL1`, `CTRL2`, `STS`, `DT`) in `at32f435_437.h`.
pub struct AtSpi1<M: Mmio, C: Clock> {
    pub m: M,
    pub clock: C,
}

impl<M: Mmio, C: Clock> bf_hal_stm32::spi::SpiRegs for AtSpi1<M, C> {
    /// C: `instance->CR1` lesen (hier `CTRL1`).
    fn read_cr1(&mut self) -> u32 {
        self.m.read(SPI1_CTRL1)
    }

    /// C: `instance->CR1` schreiben.
    fn write_cr1(&mut self, v: u32) {
        self.m.write(SPI1_CTRL1, v);
    }

    /// C: `instance->CR2` lesen (hier `CTRL2`).
    fn read_cr2(&mut self) -> u32 {
        self.m.read(SPI1_CTRL2)
    }

    /// C: `instance->CR2` schreiben.
    fn write_cr2(&mut self, v: u32) {
        self.m.write(SPI1_CTRL2, v);
    }

    /// C: `instance->SR` lesen (hier `STS`).
    fn read_sr(&mut self) -> u32 {
        self.m.read(SPI1_STS)
    }

    /// C: `instance->DR` lesen (Byte, hier `DT`).
    fn read_dr(&mut self) -> u8 {
        self.m.read8(SPI1_DT)
    }

    /// C: `instance->DR` schreiben (Byte).
    fn write_dr(&mut self, v: u8) {
        self.m.write8(SPI1_DT, v);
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
/// C: `spiInitDevice` in `src/platform/AT32/bus_spi_at32bsp.c:45-104`:
/// Takt an, Reset über `spi_i2s_reset`, dann `SPI1_I2SCTRL` Bit 11
/// löschen (kein I2S) und `SPI1_CPOLY` = 7.
pub fn enable_spi1(m: &impl Mmio) {
    m.modify(CRM_APB2EN, 0, CRM_APB2EN_SPI1);
    // Zuruecklesen: Der Takt braucht zwei Zyklen, bevor SPI1 annimmt.
    let _ = m.read(CRM_APB2EN);
    m.modify(CRM_APB2RST, 0, CRM_APB2EN_SPI1);
    let _ = m.read(CRM_APB2RST);
    m.modify(CRM_APB2RST, CRM_APB2EN_SPI1, 0);
    // Kein I2S: Bit 11 löschen.
    m.modify(SPI1_I2SCTRL, 1 << 11, 0);
    // CRC-Polynom 7.
    m.write(SPI1_CPOLY, 7);
}

/// Teiler für höchstens `max_hz`, begrenzt auf `MAX_SPI_HZ`.
///
/// C: `spiCalculateDivider` in `src/platform/common/stm32/bus_spi_hw.c`.
pub fn divisor(pclk2_hz: u32, max_hz: u32) -> u16 {
    bf_hal_stm32::spi::divisor(pclk2_hz, max_hz.min(MAX_SPI_HZ))
}
