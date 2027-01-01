// SPDX-License-Identifier: GPL-3.0-or-later
//! Boards dieser Firmware. Die Motorpins stehen nicht in der Liste: Sie gehören allein der Motorausgabe.

#[cfg(not(feature = "v3"))]
use bf_config::boards::betafpvg473::BETAFPVG473 as DEFAULTS;
#[cfg(feature = "v3")]
use bf_config::boards::betafpvg473_v3::BETAFPVG473_V3 as DEFAULTS;
use bf_fw_stm32::board::{BoardDef, GyroDrivers};
use bf_hal_g4::gpio::Pin;

use crate::board::{HSE_MHZ, LED, PRODUCT};

#[cfg(not(feature = "v3"))]
static ALLOWED_PINS: &[Pin] = &[
    LED,
    // USB
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
    // Gyro an SPI1: SCK, SDI, SDO
    Pin { port: 0, num: 5 },
    Pin { port: 0, num: 6 },
    Pin { port: 0, num: 7 },
    // OSD an SPI2: SCK, SDI, SDO, CS
    Pin { port: 1, num: 13 },
    Pin { port: 1, num: 14 },
    Pin { port: 1, num: 15 },
    Pin { port: 1, num: 12 },
    // Flash an SPI3: SCK, SDI, SDO
    Pin { port: 1, num: 3 },
    Pin { port: 1, num: 4 },
    Pin { port: 1, num: 5 },
    // UART1 bis UART4, je TX und RX
    Pin { port: 0, num: 9 },
    Pin { port: 0, num: 10 },
    Pin { port: 0, num: 2 },
    Pin { port: 0, num: 3 },
    Pin { port: 1, num: 10 },
    Pin { port: 1, num: 11 },
    Pin { port: 2, num: 10 },
    Pin { port: 2, num: 11 },
    // Summer
    Pin { port: 0, num: 8 },
    // Gyro CS und EXTI, Flash CS
    Pin { port: 0, num: 4 },
    Pin { port: 2, num: 4 },
    Pin { port: 1, num: 9 },
    // Akku und Strom
    Pin { port: 0, num: 0 },
    Pin { port: 0, num: 1 },
];
/// PINIO1 (VTX-Strom) liegt auf PA13 und bleibt gesperrt, siehe `Gpio::check`.
#[cfg(feature = "v3")]
static ALLOWED_PINS: &[Pin] = &[
    LED,
    // USB
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
    // Gyro an SPI1: SCK, SDI, SDO
    Pin { port: 0, num: 5 },
    Pin { port: 0, num: 6 },
    Pin { port: 0, num: 7 },
    // OSD an SPI2: SCK, SDI, SDO, CS
    Pin { port: 1, num: 13 },
    Pin { port: 1, num: 14 },
    Pin { port: 1, num: 15 },
    Pin { port: 1, num: 12 },
    // Flash an SPI3: SCK, SDI, SDO
    Pin { port: 1, num: 3 },
    Pin { port: 1, num: 4 },
    Pin { port: 1, num: 5 },
    // UART1 bis UART4, je TX und RX
    Pin { port: 0, num: 9 },
    Pin { port: 0, num: 10 },
    Pin { port: 0, num: 2 },
    Pin { port: 0, num: 3 },
    Pin { port: 1, num: 10 },
    Pin { port: 1, num: 11 },
    Pin { port: 2, num: 10 },
    Pin { port: 2, num: 11 },
    // Summer
    Pin { port: 0, num: 8 },
    // Gyro CS und EXTI, Flash CS
    Pin { port: 2, num: 14 },
    Pin { port: 2, num: 15 },
    Pin { port: 2, num: 13 },
    // Akku und Strom
    Pin { port: 0, num: 4 },
    Pin { port: 0, num: 0 },
];

/// C: `configs/BEFH/BETAFPVG473/config.h` und `configs/BEFH/BETAFPVG473_V3/config.h`. Der LSM6DSK320X der V3 fehlt.
pub static BOARD: BoardDef = BoardDef {
    hse_mhz: HSE_MHZ as u8,
    target_name: "STM32G474",
    board_identifier: *b"G474",
    mcu_type_name: "STM32G474",
    board_name: DEFAULTS.name,
    manufacturer_id: "BEFH",
    usb_product: PRODUCT,
    led: Some(LED),
    allowed_pins: ALLOWED_PINS,
    defaults: &DEFAULTS,
    gyros: GyroDrivers::BMI270.with(GyroDrivers::ICM426XX),
};
