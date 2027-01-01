// SPDX-License-Identifier: GPL-3.0-or-later
// Tests fuer T-170: MSP-Antworten (src/main/msp/msp_serial.c)

use bf_common::crc::crc8_dvb_s2_update;
use bf_msp::encoder::{encode, MspResult};
use bf_msp::parser::Version;

fn xor(data: &[u8]) -> u8 {
    let mut checksum = 0u8;
    for byte in data {
        checksum ^= *byte;
    }
    checksum
}

/// Deterministisches Muster mit vielen verschiedenen Bytewerten.
fn pattern_payload(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 37 + 11) as u8).collect()
}

/// Erwarteter Gesamtrahmen fuer grosse Laengen, unabhaengig
/// aufgebaut: Kopf und Pruefsummen nach den Regeln aus
/// `mspSerialEncode` (`msp_serial.c:384`), mit `crc8_dvb_s2_update`
/// aus `bf-common` statt eigener CRC-Implementierung.
fn expected_frame(
    version: Version,
    cmd: u16,
    flags: u8,
    result: MspResult,
    payload: &[u8],
) -> Vec<u8> {
    let dir = if result == MspResult::Error {
        b'!'
    } else {
        b'>'
    };
    let mut frame = vec![
        b'$',
        match version {
            Version::V2Native => b'X',
            _ => b'M',
        },
        dir,
    ];
    match version {
        Version::V1 => {
            let mut header = vec![0u8, cmd as u8];
            if payload.len() >= 255 {
                header[0] = 255;
                header.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            } else {
                header[0] = payload.len() as u8;
            }
            frame.extend_from_slice(&header);
            let mut crc = xor(&header);
            for byte in payload {
                crc ^= *byte;
            }
            frame.extend_from_slice(payload);
            frame.push(crc);
        }
        Version::V2OverV1 => {
            let mut header = vec![flags];
            header.extend_from_slice(&cmd.to_le_bytes());
            header.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            let v1_payload_size = 5 + payload.len() + 1;
            let mut v1_header = vec![0u8, 255];
            if v1_payload_size >= 255 {
                v1_header[0] = 255;
                frame.extend_from_slice(&v1_header);
                frame.extend_from_slice(&header);
                frame.extend_from_slice(&(v1_payload_size as u16).to_le_bytes());
            } else {
                v1_header[0] = v1_payload_size as u8;
                frame.extend_from_slice(&v1_header);
                frame.extend_from_slice(&header);
            }
            let mut crc2 = crc8_dvb_s2_update(0, &header);
            crc2 = crc8_dvb_s2_update(crc2, payload);
            let mut xor_checksum = xor(&frame[3..]);
            for byte in payload {
                xor_checksum ^= *byte;
            }
            xor_checksum ^= crc2;
            frame.extend_from_slice(payload);
            frame.push(crc2);
            frame.push(xor_checksum);
        }
        Version::V2Native => {
            let mut header = vec![flags];
            header.extend_from_slice(&cmd.to_le_bytes());
            header.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            frame.extend_from_slice(&header);
            let mut crc = crc8_dvb_s2_update(0, &header);
            crc = crc8_dvb_s2_update(crc, payload);
            frame.extend_from_slice(payload);
            frame.push(crc);
        }
    }
    frame
}

/// Rahmen als header + payload + trailer zusammensetzen.
fn full_frame(
    version: Version,
    cmd: u16,
    flags: u8,
    result: MspResult,
    request: bool,
    payload: &[u8],
) -> Vec<u8> {
    let frame = encode(version, cmd, flags, result, request, payload);
    let mut out = Vec::from(frame.header());
    out.extend_from_slice(payload);
    out.extend_from_slice(frame.trailer());
    out
}

#[test]
fn v1_golden_small() {
    // Laenge 0: $ M > 0 42, XOR ueber [0, 42] = 42.
    let frame = encode(Version::V1, 42, 0, MspResult::Ack, false, &[]);
    assert_eq!(frame.header(), &[b'$', b'M', b'>', 0, 42]);
    assert_eq!(frame.trailer(), &[42]);

    // Laenge 1: $ M > 1 1, XOR ueber [1, 1, 0xAA] = 0xAA.
    let frame = encode(Version::V1, 1, 0, MspResult::Ack, false, &[0xAA]);
    assert_eq!(frame.header(), &[b'$', b'M', b'>', 1, 1]);
    assert_eq!(frame.trailer(), &[0xAA]);

    // Fehler: Richtung `!`, Pruefsumme wie bei Ack.
    let frame = encode(Version::V1, 1, 0, MspResult::Error, false, &[0xAA]);
    assert_eq!(frame.header(), &[b'$', b'M', b'!', 1, 1]);
    assert_eq!(frame.trailer(), &[0xAA]);
}

#[test]
fn v1_jumbo_boundaries() {
    // Laenge 254: kein Jumbo, XOR ueber [254, 42] = 0xD4.
    let frame = encode(Version::V1, 42, 0, MspResult::Ack, false, &vec![0u8; 254]);
    assert_eq!(frame.header(), &[b'$', b'M', b'>', 254, 42]);
    assert_eq!(frame.trailer(), &[0xD4]);

    // Laenge 255: Jumbo-Kopf, Groesse 255 LE = FF 00,
    // XOR ueber [255, 42, 255, 0] = 42.
    let frame = encode(Version::V1, 42, 0, MspResult::Ack, false, &vec![0u8; 255]);
    assert_eq!(frame.header(), &[b'$', b'M', b'>', 255, 42, 255, 0]);
    assert_eq!(frame.trailer(), &[42]);

    // Laenge 256: Jumbo LE 00 01, XOR ueber [255, 42, 0, 1] = 0xD4.
    let frame = encode(Version::V1, 42, 0, MspResult::Ack, false, &vec![0u8; 256]);
    assert_eq!(frame.header(), &[b'$', b'M', b'>', 255, 42, 0, 1]);
    assert_eq!(frame.trailer(), &[0xD4]);
}

#[test]
fn v1_cmd_truncated_to_u8() {
    // C: `hdrV1->cmd = packet->cmd` in uint8_t, also nur das
    // niedrige Byte von 0x1234.
    let frame = encode(Version::V1, 0x1234, 0xff, MspResult::Ack, false, &[]);
    assert_eq!(frame.header(), &[b'$', b'M', b'>', 0, 0x34]);
    assert_eq!(frame.trailer(), &[0x34]);
}

#[test]
fn v2_native_golden() {
    // Laenge 0, cmd 0x1234, Flags 0xAB: CRC ueber
    // [0xAB, 0x34, 0x12, 0, 0] = 0xE7.
    let frame = encode(Version::V2Native, 0x1234, 0xAB, MspResult::Ack, false, &[]);
    assert_eq!(frame.header(), &[b'$', b'X', b'>', 0xAB, 0x34, 0x12, 0, 0]);
    assert_eq!(frame.trailer(), &[0xE7]);

    // Laenge 1, Inhalt 0xAA: CRC = 0x1C.
    let frame = encode(
        Version::V2Native,
        0x1234,
        0xAB,
        MspResult::Ack,
        false,
        &[0xAA],
    );
    assert_eq!(frame.header(), &[b'$', b'X', b'>', 0xAB, 0x34, 0x12, 1, 0]);
    assert_eq!(frame.trailer(), &[0x1C]);

    // Laenge 255: kein Jumbo (V2 nativ), Groesse FF 00, CRC 0xE1.
    let frame = encode(
        Version::V2Native,
        0x1234,
        0xAB,
        MspResult::Ack,
        false,
        &vec![0u8; 255],
    );
    assert_eq!(
        frame.header(),
        &[b'$', b'X', b'>', 0xAB, 0x34, 0x12, 255, 0]
    );
    assert_eq!(frame.trailer(), &[0xE1]);

    // Laenge 256: Groesse 00 01, CRC 0xC8.
    let frame = encode(
        Version::V2Native,
        0x1234,
        0xAB,
        MspResult::Ack,
        false,
        &vec![0u8; 256],
    );
    assert_eq!(frame.header(), &[b'$', b'X', b'>', 0xAB, 0x34, 0x12, 0, 1]);
    assert_eq!(frame.trailer(), &[0xC8]);
}

#[test]
fn v2_over_v1_golden() {
    // Laenge 0: V1-Groesse 6, V2-CRC 0xE7, XOR ueber
    // [6, 255, 0xAB, 0x34, 0x12, 0, 0, 0xE7] = 0x93.
    let frame = encode(Version::V2OverV1, 0x1234, 0xAB, MspResult::Ack, false, &[]);
    assert_eq!(
        frame.header(),
        &[b'$', b'M', b'>', 6, 255, 0xAB, 0x34, 0x12, 0, 0]
    );
    assert_eq!(frame.trailer(), &[0xE7, 0x93]);

    // Laenge 248: V1-Groesse 254, kein Jumbo, V2-CRC 0x67,
    // XOR = 0x13.
    let frame = encode(
        Version::V2OverV1,
        0x1234,
        0xAB,
        MspResult::Ack,
        false,
        &vec![0u8; 248],
    );
    assert_eq!(
        frame.header(),
        &[b'$', b'M', b'>', 254, 255, 0xAB, 0x34, 0x12, 248, 0]
    );
    assert_eq!(frame.trailer(), &[0x67, 0x13]);

    // Laenge 249: V1-Groesse 255, Jumbo-Kopf mit 255 LE,
    // V2-CRC 0x27, XOR = 0xAC.
    let frame = encode(
        Version::V2OverV1,
        0x1234,
        0xAB,
        MspResult::Ack,
        false,
        &vec![0u8; 249],
    );
    assert_eq!(
        frame.header(),
        &[b'$', b'M', b'>', 255, 255, 0xAB, 0x34, 0x12, 249, 0, 255, 0]
    );
    assert_eq!(frame.trailer(), &[0x27, 0xAC]);
}

#[test]
fn all_lengths_all_versions() {
    for len in [0usize, 1, 254, 255, 256, 4112] {
        let payload = pattern_payload(len);
        for version in [Version::V1, Version::V2OverV1, Version::V2Native] {
            let expected = expected_frame(version, 0x1234, 0xAB, MspResult::Ack, &payload);
            let actual = full_frame(version, 0x1234, 0xAB, MspResult::Ack, false, &payload);
            assert_eq!(actual, expected, "Version {version:?}, Laenge {len}");
        }
    }
}

#[test]
fn error_and_unknown_direction() {
    // Fehler: `!` in allen Versionen.
    for version in [Version::V1, Version::V2OverV1, Version::V2Native] {
        let frame = encode(version, 7, 3, MspResult::Error, false, &[1, 2]);
        assert_eq!(frame.header().get(2), Some(&b'!'), "Version {version:?}");
    }
    // Ack, NoReply und Unknown: `>`. In C prueft
    // `mspSerialEncode` nur `result == MSP_RESULT_ERROR`.
    for result in [MspResult::Ack, MspResult::NoReply, MspResult::Unknown] {
        for version in [Version::V1, Version::V2OverV1, Version::V2Native] {
            let frame = encode(version, 7, 3, result, false, &[1, 2]);
            assert_eq!(
                frame.header().get(2),
                Some(&b'>'),
                "Result {result:?}, Version {version:?}"
            );
        }
    }
}

#[test]
fn request_flag_is_ignored_like_in_c() {
    // C: `mspSerialEncode` wertet `packet->direction` nicht aus.
    for version in [Version::V1, Version::V2OverV1, Version::V2Native] {
        let payload = pattern_payload(20);
        let as_request = full_frame(version, 0x1234, 0xAB, MspResult::Ack, true, &payload);
        let as_reply = full_frame(version, 0x1234, 0xAB, MspResult::Ack, false, &payload);
        assert_eq!(as_request, as_reply, "Version {version:?}");
        let error_request = full_frame(version, 0x1234, 0xAB, MspResult::Error, true, &payload);
        let error_reply = full_frame(version, 0x1234, 0xAB, MspResult::Error, false, &payload);
        assert_eq!(error_request, error_reply, "Version {version:?}");
    }
}

#[test]
fn jumbo_header_lengths_4112() {
    // V1: Jumbo mit Groesse 4112 LE = 10 10.
    let frame = encode(Version::V1, 42, 0, MspResult::Ack, false, &vec![0u8; 4112]);
    assert_eq!(frame.header(), &[b'$', b'M', b'>', 255, 42, 0x10, 0x10]);
    assert_eq!(frame.trailer().len(), 1);

    // V2 ueber V1: Jumbo mit V1-Groesse 4118 LE = 16 10.
    let frame = encode(
        Version::V2OverV1,
        0x1234,
        0xAB,
        MspResult::Ack,
        false,
        &vec![0u8; 4112],
    );
    assert_eq!(
        frame.header(),
        &[b'$', b'M', b'>', 255, 255, 0xAB, 0x34, 0x12, 0x10, 0x10, 0x16, 0x10,]
    );
    assert_eq!(frame.trailer().len(), 2);

    // V2 nativ: keine Jumbo, Groesse 4112 LE = 10 10.
    let frame = encode(
        Version::V2Native,
        0x1234,
        0xAB,
        MspResult::Ack,
        false,
        &vec![0u8; 4112],
    );
    assert_eq!(
        frame.header(),
        &[b'$', b'X', b'>', 0xAB, 0x34, 0x12, 0x10, 0x10]
    );
    assert_eq!(frame.trailer().len(), 1);
}
