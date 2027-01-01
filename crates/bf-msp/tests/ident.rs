// SPDX-License-Identifier: GPL-3.0-or-later
// Tests fuer T-180: MSP-Kennung der Firmware (src/main/msp/msp.c:706)

use bf_common::sbuf::Writer;
use bf_config::version::{
    API_VERSION_MAJOR, API_VERSION_MINOR, FC_FIRMWARE_IDENTIFIER, FC_VERSION_MONTH,
    FC_VERSION_PATCH_LEVEL, FC_VERSION_STRING, FC_VERSION_YEAR, MSP_PROTOCOL_VERSION,
};
use bf_msp::ident::{reply, BoardInfo};

fn hex_to_bytes(hex: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let bytes = hex.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        let hi = (bytes[i] as char).to_digit(16).unwrap_or(0) as u8;
        let lo = (bytes[i + 1] as char).to_digit(16).unwrap_or(0) as u8;
        out.push((hi << 4) | lo);
        i += 2;
    }
    out
}

fn sitl_info() -> (BoardInfo<'static>, &'static [u16]) {
    // Build-Optionen aus contracts/golden/sitl-msp.toml (ID 5):
    // 16422, 16427, 16412, 16415, 16425, 8235.
    let options: &'static [u16] = &[16422, 16427, 16412, 16415, 16425, 8235];
    let info = BoardInfo {
        board_identifier: *b"SITL",
        hardware_revision: 0,
        has_max7456: false,
        capabilities: 0,
        target_name: "SITL",
        board_name: "",
        manufacturer_id: "",
        signature: [0; 32],
        mcu_type_name: "SIMULATOR",
        configuration_state: 1,
        gyro_rate_hz: 1000,
        problems: 0,
        spi_devices: 0,
        i2c_devices: 0,
        build_date: b"Dec 27 2026",
        build_time: b"16:45:00",
        git_revision: b"f2dcc02",
        build_options: options,
        uid: [0, 1, 2],
    };
    (info, options)
}

fn answer(cmd: u16, info: &BoardInfo) -> (bool, Vec<u8>) {
    let mut buf = [0u8; 512];
    let mut w = Writer::new(&mut buf);
    let handled = reply(cmd, info, &mut w);
    (handled, w.as_slice().to_vec())
}

#[test]
fn version_constants() {
    assert_eq!(FC_VERSION_YEAR, 2026);
    assert_eq!(FC_VERSION_MONTH, 12);
    assert_eq!(FC_VERSION_PATCH_LEVEL, 2);
    assert_eq!(FC_VERSION_STRING, "2026.12.2");
    assert_eq!(FC_FIRMWARE_IDENTIFIER, "BTFL");
    assert_eq!(MSP_PROTOCOL_VERSION, 0);
    assert_eq!(API_VERSION_MAJOR, 1);
    assert_eq!(API_VERSION_MINOR, 49);
}

#[test]
fn golden_sitl_replies() {
    let (info, _) = sitl_info();
    // contracts/golden/sitl-msp.toml
    let cases: &[(u16, &str)] = &[
        (1, "000131"),
        (2, "4254464c"),
        (3, "1a0c0209323032362e31322e32"),
        (
            4,
            "5349544c00000000045349544c00000000000000000000000000000000000000000000000000000000000000000000fe01e803000000000000",
        ),
        (
            5,
            "446563203237203230323631363a34353a30306632646363303226402b401c401f4029402b20",
        ),
        (160, "000000000100000002000000"),
        (0x300C, "fe0953494d554c41544f52"),
    ];
    for (cmd, hex) in cases {
        let (handled, bytes) = answer(*cmd, &info);
        assert!(handled, "cmd {cmd} nicht beantwortet");
        assert_eq!(bytes, hex_to_bytes(hex), "cmd {cmd} gegen golden");
    }
}

#[test]
fn build_info_length_is_26_plus_two_per_option() {
    let (info, options) = sitl_info();
    let (_, bytes) = answer(5, &info);
    assert_eq!(bytes.len(), 26 + 2 * options.len());

    // Ohne Build-Optionen: nur Datum, Zeit und Revision (26 Byte).
    let mut empty = info;
    empty.build_options = &[];
    let (_, bytes) = answer(5, &empty);
    assert_eq!(bytes.len(), 26);
    assert_eq!(
        bytes,
        hex_to_bytes("446563203237203230323631363a34353a303066326463633032")
    );
}

#[test]
fn unknown_command_is_not_answered() {
    let (info, _) = sitl_info();
    let (handled, bytes) = answer(99, &info);
    assert!(!handled);
    assert!(bytes.is_empty());
}

#[test]
fn board_info_fields_are_passed_through() {
    let (mut info, _) = sitl_info();
    info.has_max7456 = true;
    info.capabilities = 0b101;
    info.hardware_revision = 0x1234;
    info.signature = [7; 32];
    let (_, bytes) = answer(4, &info);
    assert_eq!(&bytes[4..6], &0x1234u16.to_le_bytes());
    assert_eq!(bytes.get(6), Some(&2)); // MAX7456
    assert_eq!(bytes.get(7), Some(&0b101)); // capabilities
    assert_eq!(&bytes[15..47], &[7u8; 32]);
}
