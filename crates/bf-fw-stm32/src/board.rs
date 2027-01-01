// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/target/STM32F411/target.h

use bf_config::board::BoardDefaults;
use bf_core::app::BoardData;
pub use bf_drivers::detect::GyroDrivers;
use bf_hal_stm32::gpio::Pin;

/// Board-Definition fuer den Startablauf.
///
/// C: `TARGET_BOARD_IDENTIFIER`, `TARGET_MCU_NAME` und die Boardnamen in
/// `src/platform/STM32/target/*/target.h`.
#[derive(Clone, Copy)]
pub struct BoardDef {
    pub hse_mhz: u8,
    pub target_name: &'static str,
    pub board_identifier: [u8; 4],
    pub mcu_type_name: &'static str,
    pub board_name: &'static str,
    pub manufacturer_id: &'static str,
    pub usb_product: &'static str,
    pub led: Option<Pin>,
    pub allowed_pins: &'static [Pin],
    pub defaults: &'static BoardDefaults,
    /// Gyros, die das Board sucht (`USE_GYRO_…`/`USE_ACCGYRO_…` in der `config.h`)
    pub gyros: GyroDrivers,
}

// `BoardDefaults` implementiert weder `Debug` noch `PartialEq`/`Eq`;
// `defaults` wird daher als statische Referenz verglichen und nur
// der Name in die Ausgabe genommen.
impl core::fmt::Debug for BoardDef {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BoardDef")
            .field("hse_mhz", &self.hse_mhz)
            .field("target_name", &self.target_name)
            .field("board_identifier", &self.board_identifier)
            .field("mcu_type_name", &self.mcu_type_name)
            .field("board_name", &self.board_name)
            .field("manufacturer_id", &self.manufacturer_id)
            .field("usb_product", &self.usb_product)
            .field("led", &self.led)
            .field("allowed_pins", &self.allowed_pins)
            .field("defaults", &self.defaults.name)
            .field("gyros", &self.gyros)
            .finish()
    }
}

impl PartialEq for BoardDef {
    fn eq(&self, other: &Self) -> bool {
        self.hse_mhz == other.hse_mhz
            && self.target_name == other.target_name
            && self.board_identifier == other.board_identifier
            && self.mcu_type_name == other.mcu_type_name
            && self.board_name == other.board_name
            && self.manufacturer_id == other.manufacturer_id
            && self.usb_product == other.usb_product
            && self.led == other.led
            && self.allowed_pins == other.allowed_pins
            && core::ptr::eq(self.defaults, other.defaults)
            && self.gyros == other.gyros
    }
}

impl Eq for BoardDef {}

/// Kennungsdaten fuer die App, aus der Board-Definition und der
/// Chip-UID.
///
/// C: `src/main/msp/msp.c` (`msp::board_data` bzw. die Kennungsnachrichten
/// 1, 2, 3, 4, 5, 160 und 0x300C).
pub fn board_data(def: &BoardDef, uid: [u32; 3]) -> BoardData {
    BoardData {
        board_identifier: def.board_identifier,
        hardware_revision: 0,
        has_max7456: false,
        capabilities: 1,
        target_name: def.target_name,
        board_name: def.board_name,
        manufacturer_id: def.manufacturer_id,
        signature: [0; 32],
        mcu_type_name: def.mcu_type_name,
        configuration_state: 0,
        gyro_rate_hz: 0,
        problems: 0,
        spi_devices: 0,
        i2c_devices: 0,
        build_date: *b"Dec 27 2026",
        build_time: *b"16:45:00",
        git_revision: *b"f2dcc02",
        build_options: &[0x4026, 0x402b, 0x401c, 0x401f, 0x0294, 0x202b],
        uid,
    }
}
