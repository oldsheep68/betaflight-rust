// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/build/version.h

/// C: src/main/build/version.h:23
pub const FC_FIRMWARE_NAME: &str = "Betaflight";

/// C: src/main/build/version.h:26
pub const FC_FIRMWARE_IDENTIFIER: &str = "BTFL";

/// C: src/main/build/version.h:28
pub const FC_CALVER_BASE_YEAR: u32 = 2000;

/// C: src/main/build/version.h:31
pub const FC_VERSION_YEAR: u32 = 2026;

/// C: src/main/build/version.h:33
pub const FC_VERSION_MONTH: u8 = 12;

/// C: src/main/build/version.h:37 (`FC_VERSION_PATCH_LEVEL`, aus dem
/// Release-Tag `2026.12.2` gesetzt)
pub const FC_VERSION_PATCH_LEVEL: u8 = 2;

/// C: src/main/build/version.h:52 (`FC_VERSION_STRING`)
pub const FC_VERSION_STRING: &str = "2026.12.2";

/// C: src/main/msp/msp_protocol.h:59
pub const MSP_PROTOCOL_VERSION: u8 = 0;

/// C: src/main/msp/msp_protocol.h:61
pub const API_VERSION_MAJOR: u8 = 1;

/// C: src/main/msp/msp_protocol.h:62
pub const API_VERSION_MINOR: u8 = 49;
