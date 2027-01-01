// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp_serial.c

use crate::parser::Version;
use bf_common::crc::crc8_dvb_s2_update;

/// C: src/main/msp/msp.h:37 (`mspResult_e`).
/// `MSP_RESULT_ACK = 1`, `MSP_RESULT_ERROR = -1`,
/// `MSP_RESULT_NO_REPLY = 0`, `MSP_RESULT_CMD_UNKNOWN = -2`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MspResult {
    Ack,
    Error,
    NoReply,
    Unknown,
}

/// C: `hdrBuf[16]` in `mspSerialEncode` (`msp_serial.c:388`).
/// Maximaler Kopf ist 12 Byte: 3 Praefix + 2 V1 + 5 V2 + 2 JUMBO
/// (V2 ueber V1 mit Jumbo). Die in der Aufgabenstellung genannte
/// Groesse 9 ist fuer diesen Fall zu klein.
/// Die Daten werden nicht kopiert: Der Aufrufer sendet `header`,
/// `payload` und `trailer` nacheinander.
pub struct Frame {
    hdr: [u8; 12],
    hdr_len: u8,
    crc: [u8; 2],
    crc_len: u8,
}

impl Frame {
    /// C: `hdrBuf` mit `hdrLen` in `mspSerialSendFrame` (`msp_serial.c:365`).
    pub fn header(&self) -> &[u8] {
        match self.hdr.get(..self.hdr_len as usize) {
            Some(slice) => slice,
            None => &[],
        }
    }

    /// C: `crcBuf` mit `crcLen` in `mspSerialSendFrame` (`msp_serial.c:365`).
    pub fn trailer(&self) -> &[u8] {
        match self.crc.get(..self.crc_len as usize) {
            Some(slice) => slice,
            None => &[],
        }
    }
}

/// C: src/main/msp/msp_serial.c:354 (`mspSerialChecksumBuf`).
fn checksum_xor(mut checksum: u8, data: &[u8]) -> u8 {
    for byte in data {
        checksum ^= *byte;
    }
    checksum
}

/// C: src/main/msp/msp.h:34 (`MSP_VERSION_MAGIC_INITIALIZER`).
fn magic(version: Version) -> u8 {
    match version {
        Version::V1 | Version::V2OverV1 => b'M',
        Version::V2Native => b'X',
    }
}

/// C: src/main/msp/msp_serial.c:384 (`mspSerialEncode`).
/// Die Richtung wird nur aus `result` bestimmt:
/// `MSP_RESULT_ERROR` ergibt `!`, alles andere `>`. `request`
/// entspricht `packet->direction`, das der C-Code nicht auswertet
/// (`msp.h:54`); daher ist es ohne Wirkung.
/// `Unknown` (`MSP_RESULT_CMD_UNKNOWN`) wird in C nicht wie `Error`
/// gesendet: Die Pruefung lautet `result == MSP_RESULT_ERROR`,
/// also bleibt die Richtung `>`.
pub fn encode(
    version: Version,
    cmd: u16,
    flags: u8,
    result: MspResult,
    request: bool,
    payload: &[u8],
) -> Frame {
    let _ = request;
    let data_len = payload.len();
    let mut hdr = [0u8; 12];
    let mut crc = [0u8; 2];
    hdr[0] = b'$';
    hdr[1] = magic(version);
    hdr[2] = if result == MspResult::Error {
        b'!'
    } else {
        b'>'
    };
    let mut hdr_len = 3usize;
    let mut crc_len = 0usize;

    match version {
        Version::V1 => {
            // C: `mspHeaderV1_t` (`msp_serial.h:114`), `size` dann `cmd`.
            hdr_len += 2;
            hdr[4] = cmd as u8;
            if data_len >= 255 {
                // JUMBO: `hdrV1->size = JUMBO_FRAME_SIZE_LIMIT`.
                hdr[3] = 255;
                hdr_len += 2;
                hdr[5..7].copy_from_slice(&(data_len as u16).to_le_bytes());
            } else {
                hdr[3] = data_len as u8;
            }
            let mut checksum = checksum_xor(0, hdr.get(3..hdr_len).unwrap_or(&[]));
            checksum = checksum_xor(checksum, payload);
            crc[crc_len] = checksum;
            crc_len += 1;
        }
        Version::V2OverV1 => {
            // C: `mspHeaderV1_t` (`msp_serial.h:114`), `cmd = MSP_V2_FRAME_ID`.
            hdr[4] = 255;
            hdr_len += 2;
            // C: `mspHeaderV2_t` (`msp_serial.h:124`) an `hdrLen`.
            hdr[5] = flags;
            hdr[6..8].copy_from_slice(&cmd.to_le_bytes());
            hdr[8..10].copy_from_slice(&(data_len as u16).to_le_bytes());
            hdr_len += 5;
            let v1_payload_size = 5 + data_len + 1;
            if v1_payload_size >= 255 {
                // JUMBO: V1-Groesse 255, echte Groesse im Jumbo-Kopf.
                hdr[3] = 255;
                hdr_len += 2;
                hdr[10..12].copy_from_slice(&(v1_payload_size as u16).to_le_bytes());
            } else {
                hdr[3] = v1_payload_size as u8;
            }
            // V2 CRC: nur V2-Kopf + Daten.
            let mut checksum = crc8_dvb_s2_update(0, hdr.get(5..10).unwrap_or(&[]));
            checksum = crc8_dvb_s2_update(checksum, payload);
            crc[crc_len] = checksum;
            crc_len += 1;
            // V1 CRC: alle Kopfe + Daten + V2-CRC-Byte.
            let mut checksum = checksum_xor(0, hdr.get(3..hdr_len).unwrap_or(&[]));
            checksum = checksum_xor(checksum, payload);
            checksum = checksum_xor(checksum, crc.get(..crc_len).unwrap_or(&[]));
            crc[crc_len] = checksum;
            crc_len += 1;
        }
        Version::V2Native => {
            // C: `mspHeaderV2_t` (`msp_serial.h:124`).
            hdr[3] = flags;
            hdr[4..6].copy_from_slice(&cmd.to_le_bytes());
            hdr[6..8].copy_from_slice(&(data_len as u16).to_le_bytes());
            hdr_len += 5;
            let mut checksum = crc8_dvb_s2_update(0, hdr.get(3..8).unwrap_or(&[]));
            checksum = crc8_dvb_s2_update(checksum, payload);
            crc[crc_len] = checksum;
            crc_len += 1;
        }
    }

    Frame {
        hdr,
        hdr_len: hdr_len as u8,
        crc,
        crc_len: crc_len as u8,
    }
}
