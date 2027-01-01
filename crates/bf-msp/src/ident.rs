// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c

use bf_common::sbuf::Writer;
use bf_config::version::{
    API_VERSION_MAJOR, API_VERSION_MINOR, FC_CALVER_BASE_YEAR, FC_FIRMWARE_IDENTIFIER,
    FC_VERSION_MONTH, FC_VERSION_PATCH_LEVEL, FC_VERSION_STRING, FC_VERSION_YEAR,
    MSP_PROTOCOL_VERSION,
};

/// C: src/main/msp/msp_protocol.h:94
pub const MSP_API_VERSION: u16 = 1;

/// C: src/main/msp/msp_protocol.h:95
pub const MSP_FC_VARIANT: u16 = 2;

/// C: src/main/msp/msp_protocol.h:96
pub const MSP_FC_VERSION: u16 = 3;

/// C: src/main/msp/msp_protocol.h:97
pub const MSP_BOARD_INFO: u16 = 4;

/// C: src/main/msp/msp_protocol.h:98
pub const MSP_BUILD_INFO: u16 = 5;

/// C: src/main/msp/msp_protocol.h:218
pub const MSP_UID: u16 = 160;

/// C: src/main/msp/msp_protocol_v2_betaflight.h:33
pub const MSP2_MCU_INFO: u16 = 0x300C;

/// C: src/main/build/build_config.h:42
pub const MCU_TYPE_ID_PROVIDED_BY_NAME: u8 = 254;

/// C: src/main/pg/board.h:27
pub const SIGNATURE_LENGTH: usize = 32;

/// C: src/main/msp/msp_protocol.h:72
pub const FLIGHT_CONTROLLER_IDENTIFIER_LENGTH: usize = 4;

/// Die von `mspCommonProcessOutCommand` (`msp.c:706`) benoetigten
/// Kennungsdaten. Leere `board_name`/`manufacturer_id` ergeben wie
/// im C-Code (ohne `USE_BOARD_INFO` zwei `0`-Byte) je ein
/// `pstring` der Laenge 0.
#[derive(Debug, Clone)]
pub struct BoardInfo<'a> {
    pub board_identifier: [u8; 4],
    pub hardware_revision: u16,
    pub has_max7456: bool,
    pub capabilities: u8,
    pub target_name: &'a str,
    pub board_name: &'a str,
    pub manufacturer_id: &'a str,
    pub signature: [u8; 32],
    pub mcu_type_name: &'a str,
    pub configuration_state: u8,
    pub gyro_rate_hz: u16,
    pub problems: u32,
    pub spi_devices: u8,
    pub i2c_devices: u8,
    pub build_date: &'a [u8; 11],
    pub build_time: &'a [u8; 8],
    pub git_revision: &'a [u8; 7],
    pub build_options: &'a [u16],
    pub uid: [u32; 3],
}

/// C: src/main/msp/msp.c:706 (`mspCommonProcessOutCommand`).
/// true, wenn cmd zu diesem Modul gehoert und beantwortet wurde.
/// Die Antwort an VTX-Ports (kurze `MSP_FC_VERSION`) ist nicht
/// im Umfang: die volle Antwort wird immer gesendet.
pub fn reply(cmd: u16, info: &BoardInfo, w: &mut Writer) -> bool {
    match cmd {
        // C: src/main/msp/msp.c:715
        MSP_API_VERSION => {
            w.u8(MSP_PROTOCOL_VERSION);
            w.u8(API_VERSION_MAJOR);
            w.u8(API_VERSION_MINOR);
            true
        }
        // C: src/main/msp/msp.c:721
        MSP_FC_VARIANT => {
            w.data(
                FC_FIRMWARE_IDENTIFIER
                    .as_bytes()
                    .get(..FLIGHT_CONTROLLER_IDENTIFIER_LENGTH)
                    .unwrap_or(&[]),
            );
            true
        }
        // C: src/main/msp/msp.c:725
        MSP_FC_VERSION => {
            w.u8((FC_VERSION_YEAR - FC_CALVER_BASE_YEAR) as u8);
            w.u8(FC_VERSION_MONTH);
            w.u8(FC_VERSION_PATCH_LEVEL);
            w.pstring(FC_VERSION_STRING.as_bytes());
            true
        }
        // C: src/main/msp/msp.c:734 (`MSP2_MCU_INFO`)
        MSP2_MCU_INFO => {
            w.u8(MCU_TYPE_ID_PROVIDED_BY_NAME);
            w.pstring(info.mcu_type_name.as_bytes());
            true
        }
        // C: src/main/msp/msp.c:741 (`MSP_BOARD_INFO`)
        MSP_BOARD_INFO => {
            w.data(&info.board_identifier);
            w.u16(info.hardware_revision);
            // C: `2 == FC with MAX7456`, sonst `0 == FC`.
            w.u8(if info.has_max7456 { 2 } else { 0 });
            w.u8(info.capabilities);
            w.pstring(info.target_name.as_bytes());
            w.pstring(info.board_name.as_bytes());
            w.pstring(info.manufacturer_id.as_bytes());
            // C: `getSignature()` mit `SIGNATURE_LENGTH` (32);
            // ohne `USE_SIGNATURE` dieselbe Laenge mit Nullen.
            w.data(&info.signature);
            w.u8(MCU_TYPE_ID_PROVIDED_BY_NAME);
            w.u8(info.configuration_state);
            w.u16(info.gyro_rate_hz);
            w.u32(info.problems);
            w.u8(info.spi_devices);
            w.u8(info.i2c_devices);
            true
        }
        // C: src/main/msp/msp.c:842 (`MSP_BUILD_INFO`)
        MSP_BUILD_INFO => {
            w.data(info.build_date);
            w.data(info.build_time);
            w.data(info.git_revision);
            // C: src/main/msp/msp_build_info.c:208 (`sbufWriteBuildInfoFlags`):
            // je ein `u16` je Build-Option, nur die vorhandenen.
            for option in info.build_options {
                w.u16(*option);
            }
            true
        }
        // C: src/main/msp/msp.c:864 (`MSP_UID`)
        MSP_UID => {
            for value in info.uid {
                w.u32(value);
            }
            true
        }
        _ => false,
    }
}
