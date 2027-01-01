// SPDX-License-Identifier: GPL-3.0-or-later
//! Boarddaten für das JHEF411 (STM32F411).

use bf_config::boards::jhef411::JHEF411;
use bf_fw_stm32::board::{BoardDef, GyroDrivers};
use bf_hal_stm32::gpio::Pin;

/// Quarzfrequenz in MHz: 8 MHz.
pub const HSE_MHZ: u32 = 8;

/// Status-LED: PC13.
pub const LED: Pin = Pin { port: 2, num: 13 };

/// Erlaubte Pins: PA11, PA12 (USB), die Status-LED PC13 und der
/// Gyro über SPI1: PA5 (SCK), PA6 (SDI), PA7 (SDO), PA4 (CS) und PB3 (EXTI),
/// I2C1 mit dem Barometer: PB8 (SCL) und PB9 (SDA),
/// SPI2 mit Flash und OSD: PB13, PB14, PB15, PB2 (Flash-CS), PB12 (OSD-CS),
/// die Analogeingänge PA0 (Akku), PA1 (Strom) und PB1 (RSSI),
/// die seriellen Schnittstellen PB6/PB7 und PA2/PA3 (TX/RX).
/// PA8, PA9, PA10, PB0 und PB4 tragen die Motoren und bleiben Eingänge.
pub static ALLOWED_PINS: &[Pin] = &[
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
    LED,
    Pin { port: 0, num: 5 },
    Pin { port: 0, num: 6 },
    Pin { port: 0, num: 7 },
    Pin { port: 0, num: 4 },
    Pin { port: 1, num: 3 },
    Pin { port: 1, num: 8 },
    Pin { port: 1, num: 9 },
    Pin { port: 1, num: 13 },
    Pin { port: 1, num: 14 },
    Pin { port: 1, num: 15 },
    Pin { port: 1, num: 2 },
    Pin { port: 1, num: 12 },
    Pin { port: 0, num: 0 },
    Pin { port: 0, num: 1 },
    Pin { port: 1, num: 1 },
    Pin { port: 1, num: 6 },
    Pin { port: 1, num: 7 },
    Pin { port: 0, num: 2 },
    Pin { port: 0, num: 3 },
    // Summer
    Pin { port: 2, num: 14 },
    // Schaltausgang 1
    Pin { port: 1, num: 5 },
];

/// Board-Definition für den Startablauf.
///
/// C: `src/platform/STM32/target/STM32F411/target.h` und
/// `src/config/configs/JHEF/JHEF411/config.h`.
#[allow(dead_code)]
pub static BOARD: BoardDef = BoardDef {
    hse_mhz: HSE_MHZ as u8,
    target_name: "STM32F411",
    board_identifier: *b"F411",
    mcu_type_name: "STM32F411xE",
    board_name: "JHEF411",
    manufacturer_id: "JHEF",
    usb_product: "Betaflight (JHEF411)",
    led: Some(LED),
    allowed_pins: ALLOWED_PINS,
    defaults: &JHEF411,
    // C: `USE_GYRO_SPI_…` und `USE_ACCGYRO_…` in `configs/JHEF/JHEF411/config.h`
    gyros: GyroDrivers::LSM6DSK320X
        .with(GyroDrivers::MPU6000)
        .with(GyroDrivers::BMI270)
        .with(GyroDrivers::ICM426XX),
};
