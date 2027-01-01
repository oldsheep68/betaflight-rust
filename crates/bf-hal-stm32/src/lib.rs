// SPDX-License-Identifier: GPL-3.0-or-later
//! Hardwarezugriff für STM32. Registerzugriffe stehen unter `#[cfg(feature = "stm32f4")]`.
#![cfg_attr(not(test), no_std)]

#[cfg(all(feature = "stm32f405", feature = "stm32f411"))]
compile_error!("stm32f405 und stm32f411 zugleich: nur ein Chip-Feature waehlen");

pub mod adc;
pub mod boot;
pub mod chip;
pub mod clock;
pub mod dshot_port;
pub mod dshot_timer;
pub mod exti;
pub mod flash;
pub mod gpio;
pub mod i2c;
pub mod led_strip;
pub mod mmio;
pub mod motor;
pub mod persistent;
pub mod pwm_output;
pub mod spi;
pub mod spi_dma;
pub mod time;
pub mod timer;
pub mod uart;
pub mod uart_ring;
pub mod usb;
pub mod usb_ring;
pub mod usb_serial;
