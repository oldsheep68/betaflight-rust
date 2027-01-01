// SPDX-License-Identifier: GPL-3.0-or-later
//! Boarddaten für BETAFPVG473 und BETAFPVG473_V3 (STM32G474, T-694).
//! `v3` wählt BETAFPVG473_V3, ohne Feature gilt BETAFPVG473.

use bf_hal_g4::gpio::Pin;

/// Quarzfrequenz in MHz: BETAFPVG473 ohne Quarz (0), BETAFPVG473_V3 mit 8 MHz.
#[cfg(not(feature = "v3"))]
pub const HSE_MHZ: u32 = 0;
#[cfg(feature = "v3")]
pub const HSE_MHZ: u32 = 8;

/// Status-LED: BETAFPVG473 PC15, BETAFPVG473_V3 PC6.
#[cfg(not(feature = "v3"))]
pub const LED: Pin = Pin { port: 2, num: 15 };
#[cfg(feature = "v3")]
pub const LED: Pin = Pin { port: 2, num: 6 };

/// USB-Produktname
#[allow(dead_code)]
#[cfg(not(feature = "v3"))]
pub const PRODUCT: &str = "Betaflight (BETAFPVG473)";
#[allow(dead_code)]
#[cfg(feature = "v3")]
pub const PRODUCT: &str = "Betaflight (BETAFPVG473_V3)";

/// Erlaubte Pins der Testprogramme: PA11, PA12 (USB) und die Status-LED.
#[allow(dead_code)]
pub static ALLOWED_PINS: &[Pin] = &[Pin { port: 0, num: 11 }, Pin { port: 0, num: 12 }, LED];
