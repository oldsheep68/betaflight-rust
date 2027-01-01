// SPDX-License-Identifier: GPL-3.0-or-later
//! Boarddaten für den BETAFPVF405 (STM32F405).

use bf_config::boards::betafpvf405::BETAFPVF405;
use bf_fw_stm32::board::{BoardDef, GyroDrivers};
use bf_hal_stm32::gpio::Pin;

/// Quarzfrequenz in MHz: 8 MHz.
pub const HSE_MHZ: u32 = 8;

/// Status-LED: PB5.
pub const LED: Pin = Pin { port: 1, num: 5 };

/// Erlaubte Pins: PA11, PA12 (USB), die Status-LED PB5 und der
/// Gyro über SPI1: PA5 (SCK), PA6 (SDI), PA7 (SDO), PA4 (CS) und PC4 (EXTI),
/// SPI2 mit dem Flash: PB13, PB14, PB15, PB12 (CS),
/// SPI3 mit Barometer und OSD: PC10, PC11, PC12, PB3 (Baro-CS), PA15 (OSD-CS),
/// die Analogeingänge PC2 (Akku), PC1 (Strom) und PC0 (RSSI),
/// die seriellen Schnittstellen PA9/PA10, PB10/PB11, PA0/PA1, PD2 (nur RX) und PC6/PC7 (TX/RX).
/// PB0, PB1, PA3, PA2, PC8 und PA8 tragen die Motoren und bleiben Eingänge.
pub static ALLOWED_PINS: &[Pin] = &[
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
    LED,
    Pin { port: 0, num: 5 },
    Pin { port: 0, num: 6 },
    Pin { port: 0, num: 7 },
    Pin { port: 0, num: 4 },
    Pin { port: 2, num: 4 },
    Pin { port: 1, num: 13 },
    Pin { port: 1, num: 14 },
    Pin { port: 1, num: 15 },
    Pin { port: 1, num: 12 },
    Pin { port: 2, num: 10 },
    Pin { port: 2, num: 11 },
    Pin { port: 2, num: 12 },
    Pin { port: 1, num: 3 },
    Pin { port: 0, num: 15 },
    Pin { port: 2, num: 2 },
    Pin { port: 2, num: 1 },
    Pin { port: 2, num: 0 },
    Pin { port: 0, num: 9 },
    Pin { port: 0, num: 10 },
    Pin { port: 1, num: 10 },
    Pin { port: 1, num: 11 },
    Pin { port: 0, num: 0 },
    Pin { port: 0, num: 1 },
    Pin { port: 3, num: 2 },
    Pin { port: 2, num: 6 },
    Pin { port: 2, num: 7 },
    // Summer
    Pin { port: 1, num: 4 },
];

/// Board-Definition für den Startablauf.
///
/// C: `src/platform/STM32/target/STM32F405/target.h` und
/// `src/config/configs/BEFH/BETAFPVF405/config.h`.
#[allow(dead_code)]
pub static BOARD: BoardDef = BoardDef {
    hse_mhz: HSE_MHZ as u8,
    target_name: "STM32F405",
    board_identifier: *b"F405",
    mcu_type_name: "STM32F405xx",
    board_name: "BETAFPVF405",
    manufacturer_id: "BEFH",
    usb_product: "Betaflight (BETAFPVF405)",
    led: Some(LED),
    allowed_pins: ALLOWED_PINS,
    defaults: &BETAFPVF405,
    // C: `USE_GYRO_SPI_…` und `USE_ACCGYRO_…` in `configs/BEFH/BETAFPVF405/config.h`
    gyros: GyroDrivers::MPU6000
        .with(GyroDrivers::BMI270)
        .with(GyroDrivers::ICM426XX),
};
