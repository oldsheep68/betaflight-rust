// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/crc.c

/// C: src/main/common/crc.h:42
pub const FNV_PRIME: u32 = 16777619;

/// C: src/main/common/crc.h:43
pub const FNV_OFFSET_BASIS: u32 = 2166136261;

/// C: src/main/common/crc.c:29
pub fn crc16_ccitt(crc: u16, a: u8) -> u16 {
    let mut crc = crc ^ ((a as u16) << 8);
    for _ in 0..8 {
        if crc & 0x8000 != 0 {
            crc = (crc << 1) ^ 0x1021;
        } else {
            crc <<= 1;
        }
    }
    crc
}

/// C: src/main/common/crc.c:42
pub fn crc16_ccitt_update(crc: u16, data: &[u8]) -> u16 {
    let mut crc = crc;
    for &byte in data {
        crc = crc16_ccitt(crc, byte);
    }
    crc
}

/// C: src/main/common/crc.c:63
pub fn crc8_calc(crc: u8, a: u8, poly: u8) -> u8 {
    let mut crc = crc ^ a;
    for _ in 0..8 {
        if crc & 0x80 != 0 {
            crc = (crc << 1) ^ poly;
        } else {
            crc <<= 1;
        }
    }
    crc
}

/// C: src/main/common/crc.c:76
pub fn crc8_update(crc: u8, data: &[u8], poly: u8) -> u8 {
    let mut crc = crc;
    for &byte in data {
        crc = crc8_calc(crc, byte, poly);
    }
    crc
}

/// C: src/main/common/crc.h:33
pub fn crc8_dvb_s2(crc: u8, a: u8) -> u8 {
    crc8_calc(crc, a, 0xD5)
}

/// C: src/main/common/crc.h:34
pub fn crc8_dvb_s2_update(crc: u8, data: &[u8]) -> u8 {
    crc8_update(crc, data, 0xD5)
}

/// C: src/main/common/crc.h:36
pub fn crc8_poly_0xba(crc: u8, a: u8) -> u8 {
    crc8_calc(crc, a, 0xBA)
}

/// C: src/main/common/crc.c:97
pub fn crc8_xor_update(crc: u8, data: &[u8]) -> u8 {
    let mut crc = crc;
    for &byte in data {
        crc ^= byte;
    }
    crc
}

/// C: src/main/common/crc.c:119
/// Fowler–Noll–Vo hash function; see https://en.wikipedia.org/wiki/Fowler–Noll–Vo_hash_function
pub fn fnv_update(hash: u32, data: &[u8]) -> u32 {
    let mut hash = hash;
    for &byte in data {
        hash = hash.wrapping_mul(FNV_PRIME);
        hash ^= byte as u32;
    }
    hash
}
