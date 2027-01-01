// SPDX-License-Identifier: GPL-3.0-or-later
//! Boarddaten für den JHEF405PRO (STM32F405, T-325).

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_fw_stm32::board::{BoardDef, GyroDrivers};
use bf_hal_stm32::gpio::Pin;

/// Quarzfrequenz in MHz: 8 MHz.
pub const HSE_MHZ: u32 = 8;

/// Status-LED: PC14.
pub const LED: Pin = Pin { port: 2, num: 14 };

/// Erlaubte Pins: PA11, PA12 (USB), die Status-LED PC14 und der
/// Gyro über SPI1: PA5 (SCK), PA6 (SDI), PA7 (SDO), PB12 (CS)
/// und PB13 (EXTI), dazu I2C1 mit dem Barometer: PB8 (SCL) und PB9 (SDA)
/// und SPI3 mit Flash und OSD: PC10, PC11, PC12, PB3 (Flash-CS), PB14 (OSD-CS),
/// dazu die Analogeingänge PC3 (Akku), PC2 (Strom) und PC0 (RSSI),
/// dazu die seriellen Schnittstellen PB6/PA10, PD5/PD6, PB10/PB11, PA0/PA1 und PC6/PC7 (TX/RX).
/// PB0, PB1, PA2 und PA3 tragen die Motoren und bleiben Eingänge.
pub static ALLOWED_PINS: &[Pin] = &[
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
    LED,
    Pin { port: 0, num: 5 },
    Pin { port: 0, num: 6 },
    Pin { port: 0, num: 7 },
    Pin { port: 1, num: 12 },
    Pin { port: 1, num: 13 },
    Pin { port: 1, num: 8 },
    Pin { port: 1, num: 9 },
    Pin { port: 2, num: 10 },
    Pin { port: 2, num: 11 },
    Pin { port: 2, num: 12 },
    Pin { port: 1, num: 3 },
    Pin { port: 1, num: 14 },
    Pin { port: 2, num: 3 },
    Pin { port: 2, num: 2 },
    Pin { port: 2, num: 0 },
    Pin { port: 1, num: 6 },
    Pin { port: 0, num: 10 },
    Pin { port: 3, num: 5 },
    Pin { port: 3, num: 6 },
    Pin { port: 1, num: 10 },
    Pin { port: 1, num: 11 },
    Pin { port: 0, num: 0 },
    Pin { port: 0, num: 1 },
    Pin { port: 2, num: 6 },
    Pin { port: 2, num: 7 },
    // Summer
    Pin { port: 2, num: 13 },
];

/// Board-Definition für den Startablauf.
///
/// C: `src/platform/STM32/target/STM32F405/target.h`
/// (`TARGET_BOARD_IDENTIFIER`, `TARGET_MCU_NAME`) und
/// `src/config/configs/JHEF/JHEF405PRO/config.h`
/// (`BOARD_NAME`, `MANUFACTURER_ID`).
#[allow(dead_code)]
pub static BOARD: BoardDef = BoardDef {
    hse_mhz: HSE_MHZ as u8,
    target_name: "STM32F405",
    board_identifier: *b"F405",
    mcu_type_name: "STM32F405xx",
    board_name: "JHEF405PRO",
    manufacturer_id: "JHEF",
    usb_product: "Betaflight (JHEF405PRO)",
    led: Some(LED),
    allowed_pins: ALLOWED_PINS,
    defaults: &JHEF405PRO,
    // C: `USE_GYRO_SPI_…` und `USE_ACCGYRO_…` in `configs/JHEF/JHEF405PRO/config.h`
    gyros: GyroDrivers::LSM6DSK320X
        .with(GyroDrivers::MPU6000)
        .with(GyroDrivers::BMI270)
        .with(GyroDrivers::ICM426XX),
};
