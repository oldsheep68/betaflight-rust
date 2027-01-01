// SPDX-License-Identifier: GPL-3.0-or-later
//! Boarddaten für AT32F435 (T-678): JHEF435, mit Feature `dakefpvf435` DAKEFPVF435.
//! Motorpins stehen bei keinem Board in der Liste.

use bf_hal_at32::gpio::Pin;

/// Status-LED: PC13, leuchtet bei low.
#[cfg(not(feature = "dakefpvf435"))]
pub const LED: Pin = Pin { port: 2, num: 13 };
/// Status-LED: PA15 (`LED0_PIN` in `config.h`).
#[cfg(feature = "dakefpvf435")]
pub const LED: Pin = Pin { port: 0, num: 15 };

/// Produkttext am USB; das Blinkprogramm hat kein USB.
#[allow(dead_code)]
#[cfg(not(feature = "dakefpvf435"))]
pub const PRODUCT: &str = "Betaflight (JHEF435)";
#[allow(dead_code)]
#[cfg(feature = "dakefpvf435")]
pub const PRODUCT: &str = "Betaflight (DAKEFPVF435)";

/// Erlaubte Pins: PA11, PA12 (USB) und die Status-LED.
#[allow(dead_code)]
pub static ALLOWED_PINS: &[Pin] = &[Pin { port: 0, num: 11 }, Pin { port: 0, num: 12 }, LED];

/// C: `ADC_VBAT_PIN` und `ADC_CURR_PIN` (config.h): PA0 und PA1.
pub const ADC_VBAT: Pin = Pin { port: 0, num: 0 };
/// C: `ADC_CURR_PIN`: PA1.
pub const ADC_CURR: Pin = Pin { port: 0, num: 1 };
/// C: `UART3_TX_PIN` für den Eindraht-Selbsttest (T-1794): PB11.
pub const UART3_TX: Pin = Pin { port: 1, num: 11 };

/// Erlaubte Pins nur für `io_test.rs` (T-1794): USB, LED, die beiden
/// Analog-Eingänge und der Eindraht-Pin von UART3. Eine eigene Liste, nicht
/// `ALLOWED_PINS`; Motorpins (PB6, PB7, PA2, PA3) bleiben ausgespart.
#[allow(dead_code)]
pub static IO_TEST_PINS: &[Pin] = &[
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
    LED,
    ADC_VBAT,
    ADC_CURR,
    UART3_TX,
];
