// SPDX-License-Identifier: GPL-3.0-or-later
//! Boarddaten für den STM32F411: Black Pill (T-405), mit Feature `jhef411` JHEF411, mit `crazybeef4dx` CRAZYBEEF4DX.

#[cfg(feature = "crazybeef4dx")]
#[path = "board_crazybeef4dx.rs"]
mod selected;
#[cfg(all(feature = "jhef411", not(feature = "crazybeef4dx")))]
#[path = "board_jhef411.rs"]
mod selected;
#[cfg(not(any(feature = "jhef411", feature = "crazybeef4dx")))]
#[allow(unused_imports)]
pub use blackpill::*;
#[cfg(any(feature = "jhef411", feature = "crazybeef4dx"))]
#[allow(unused_imports)]
pub use selected::*;

#[cfg(not(any(feature = "jhef411", feature = "crazybeef4dx")))]
mod blackpill {

    use bf_config::board::{BoardDefaults, Patch};
    use bf_fw_stm32::board::{BoardDef, GyroDrivers};
    use bf_hal_stm32::gpio::Pin;

    /// Quarzfrequenz in MHz: 25 MHz, mit Feature `hse8` 8 MHz.
    #[cfg(feature = "hse8")]
    pub const HSE_MHZ: u32 = 8;
    #[cfg(not(feature = "hse8"))]
    pub const HSE_MHZ: u32 = 25;

    /// Status-LED: PC13.
    pub const LED: Pin = Pin { port: 2, num: 13 };

    /// Erlaubte Pins: PA11, PA12 (USB) und die Status-LED PC13.
    pub static ALLOWED_PINS: &[Pin] = &[Pin { port: 0, num: 11 }, Pin { port: 0, num: 12 }, LED];

    /// Boardvorgaben für die Black Pill: nur Gruppe 18 (systemConfig)
    /// wird von der Vorlage abweichend gepatcht. Offset 7 ist die
    /// Kennung, Offset 13 der Quarz in MHz (die bisherigen Werte aus
    /// `BoardDef`: `*b"F411"` und `HSE_MHZ`).
    #[cfg(feature = "hse8")]
    static PATCHES: &[Patch] = &[
        Patch {
            pgn: 18,
            offset: 7,
            bytes: b"F411",
        },
        Patch {
            pgn: 18,
            offset: 13,
            bytes: &[8],
        },
    ];
    #[cfg(not(feature = "hse8"))]
    static PATCHES: &[Patch] = &[
        Patch {
            pgn: 18,
            offset: 7,
            bytes: b"F411",
        },
        Patch {
            pgn: 18,
            offset: 13,
            bytes: &[25],
        },
    ];

    /// Boardvorgaben (T-520).
    #[allow(dead_code)]
    pub static DEFAULTS: BoardDefaults = BoardDefaults {
        name: "BLACKPILLF411",
        patches: PATCHES,
    };

    /// Board-Definition für den Startablauf.
    ///
    /// C: `src/platform/STM32/target/STM32F411/target.h`
    /// (`TARGET_BOARD_IDENTIFIER`, `TARGET_MCU_NAME`).
    #[allow(dead_code)]
    pub static BOARD: BoardDef = BoardDef {
        hse_mhz: HSE_MHZ as u8,
        target_name: "STM32F411",
        board_identifier: *b"F411",
        mcu_type_name: "STM32F411xE",
        board_name: "BLACKPILLF411",
        manufacturer_id: "CUST",
        usb_product: "Betaflight (BLACKPILLF411)",
        led: Some(LED),
        allowed_pins: ALLOWED_PINS,
        defaults: &DEFAULTS,
        // Auf der Black Pill sitzt kein Gyro
        gyros: GyroDrivers::NONE,
    };
}
