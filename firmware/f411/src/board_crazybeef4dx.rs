// SPDX-License-Identifier: GPL-3.0-or-later
//! Boarddaten für das CRAZYBEEF4DX (STM32F411).

use bf_config::boards::crazybeef4dx::CRAZYBEEF4DX;
use bf_fw_stm32::board::{BoardDef, GyroDrivers};
use bf_hal_stm32::gpio::Pin;

/// Quarzfrequenz in MHz: 8 MHz.
pub const HSE_MHZ: u32 = 8;

/// Status-LED: PC13.
pub const LED: Pin = Pin { port: 2, num: 13 };

/// Alle übrigen Pins bleiben Eingänge, auch die Motoren PB10, PB6, PB7 und PB8.
pub static ALLOWED_PINS: &[Pin] = &[
    // USB
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
    // Status-LED
    LED,
    // Gyro an SPI1: SCK, SDI, SDO, CS, EXTI
    Pin { port: 0, num: 5 },
    Pin { port: 0, num: 6 },
    Pin { port: 0, num: 7 },
    Pin { port: 0, num: 4 },
    Pin { port: 0, num: 1 },
    // Flash und OSD an SPI2: SCK, SDI, SDO, OSD-CS, Flash-CS
    Pin { port: 1, num: 13 },
    Pin { port: 1, num: 14 },
    Pin { port: 1, num: 15 },
    Pin { port: 1, num: 12 },
    Pin { port: 0, num: 14 },
    // Akku und Strom
    Pin { port: 1, num: 0 },
    Pin { port: 1, num: 1 },
    // UART1 und UART2
    Pin { port: 0, num: 9 },
    Pin { port: 0, num: 10 },
    Pin { port: 0, num: 2 },
    Pin { port: 0, num: 3 },
    // Summer
    Pin { port: 2, num: 15 },
];

/// Board-Definition für den Startablauf.
///
/// C: `src/platform/STM32/target/STM32F411/target.h` und
/// `src/config/configs/HAMO/CRAZYBEEF4DX/config.h`.
#[allow(dead_code)]
pub static BOARD: BoardDef = BoardDef {
    hse_mhz: HSE_MHZ as u8,
    target_name: "STM32F411",
    board_identifier: *b"F411",
    mcu_type_name: "STM32F411xE",
    board_name: "CRAZYBEEF4DX",
    manufacturer_id: "HAMO",
    usb_product: "Betaflight (CRAZYBEEF4DX)",
    led: Some(LED),
    allowed_pins: ALLOWED_PINS,
    defaults: &CRAZYBEEF4DX,
    // C: `USE_GYRO_SPI_…` und `USE_ACCGYRO_…` in `configs/HAMO/CRAZYBEEF4DX/config.h`
    gyros: GyroDrivers::MPU6000
        .with(GyroDrivers::BMI270)
        .with(GyroDrivers::ICM426XX),
};
