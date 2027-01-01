// SPDX-License-Identifier: GPL-3.0-or-later
//! Gemeinsamer Startablauf fuer STM32 (T-430): Kennung, Konfiguration,
//! Absturzzahler und LED.

#![cfg_attr(not(test), no_std)]

pub mod adc;
pub mod adc_g4;
pub mod baro;
pub mod board;
pub mod config;
pub mod crash;
pub mod fc_wiring;
pub mod flash;
pub mod gyro_wiring;
pub mod hal;
pub mod led;
pub mod motor_link;
pub mod motor_out;
pub mod motor_setup;
pub mod motor_setup_g4;
pub mod motor_test;
pub mod place;
pub mod sensors;
pub mod signal_pins;
pub mod stack;
pub mod uart;

#[cfg(feature = "stm32f4")]
pub mod adc_hw;
#[cfg(feature = "stm32g474")]
#[path = "adc_hw_g4.rs"]
pub mod adc_hw;
#[cfg(feature = "hw")]
pub mod fc_hw;
#[cfg(feature = "hw")]
pub mod gyro_hw;
#[cfg(feature = "stm32f4")]
pub mod i2c_hw;
#[cfg(feature = "stm32f4")]
pub mod motor_hw;
#[cfg(feature = "stm32g474")]
#[path = "motor_hw_g4.rs"]
pub mod motor_hw;
#[cfg(feature = "hw")]
pub mod run;
#[cfg(feature = "hw")]
pub mod spi_hw;
#[cfg(feature = "hw")]
pub mod uart_hw;
#[cfg(feature = "hw")]
pub mod vectors;
