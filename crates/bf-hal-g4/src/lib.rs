// SPDX-License-Identifier: GPL-3.0-or-later
//! Hardwarezugriff für STM32G473/G474.
//!
//! Alle Registerzugriffe laufen über [`mmio::Mmio`]. Am PC steht dahinter das Modell aus
//! `tests/common/mod.rs`, darum ist fast der ganze Code ohne Board prüfbar.
//! Adressen stehen in [`regs`], die der GPIO-Ports nur in `gpio`.
#![cfg_attr(not(test), no_std)]

pub mod adc;
pub mod boot;
pub mod clock;
pub mod dshot_port;
pub mod exti;
pub mod flash;
pub mod gpio;
pub mod persistent;
pub mod regs;
pub mod spi;
pub mod spi_dma;
pub mod uart;
pub mod usb;

pub use bf_hal_stm32::mmio;

/// SysTick und Zykluszähler gehören zum Cortex-M4 und sind bei allen Chips gleich.
#[cfg(target_os = "none")]
pub use bf_hal_stm32::time;
