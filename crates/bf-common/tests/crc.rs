// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/crc.c

use bf_common::crc::{
    crc16_ccitt, crc16_ccitt_update, crc8_calc, crc8_dvb_s2, crc8_dvb_s2_update, crc8_poly_0xba,
    crc8_update, crc8_xor_update, fnv_update, FNV_OFFSET_BASIS, FNV_PRIME,
};
use core::ffi::c_void;

fn c_crc16_ccitt_update(crc: u16, data: &[u8]) -> u16 {
    // SAFETY: `data` zeigt auf ein lesbares Slice, `data.len()` Byte lang.
    unsafe { bf_oracle::crc16_ccitt_update(crc, data.as_ptr() as *const c_void, data.len() as u32) }
}

fn c_crc8_update(crc: u8, data: &[u8], poly: u8) -> u8 {
    // SAFETY: `data` zeigt auf ein lesbares Slice, `data.len()` Byte lang.
    unsafe { bf_oracle::crc8_update(crc, data.as_ptr() as *const c_void, data.len() as u32, poly) }
}

fn c_crc8_dvb_s2_update(crc: u8, data: &[u8]) -> u8 {
    // SAFETY: `data` zeigt auf ein lesbares Slice, `data.len()` Byte lang.
    unsafe { bf_oracle::crc8_dvb_s2_update(crc, data.as_ptr() as *const c_void, data.len() as u32) }
}

fn c_crc8_xor_update(crc: u8, data: &[u8]) -> u8 {
    // SAFETY: `data` zeigt auf ein lesbares Slice, `data.len()` Byte lang.
    unsafe { bf_oracle::crc8_xor_update(crc, data.as_ptr() as *const c_void, data.len() as u32) }
}

fn c_fnv_update(hash: u32, data: &[u8]) -> u32 {
    // SAFETY: `data` zeigt auf ein lesbares Slice, `data.len()` Byte lang.
    unsafe { bf_oracle::fnv_update(hash, data.as_ptr() as *const c_void, data.len() as u32) }
}

#[test]
fn fnv_constants_match_c() {
    assert_eq!(FNV_PRIME, bf_oracle::FNV_PRIME);
    assert_eq!(FNV_OFFSET_BASIS, bf_oracle::FNV_OFFSET_BASIS);
    assert_eq!(FNV_PRIME, 16777619);
    assert_eq!(FNV_OFFSET_BASIS, 2166136261);
}

#[test]
fn crc16_ccitt_123456789() {
    assert_eq!(crc16_ccitt_update(0, b"123456789"), 0x31C3);
}

#[test]
fn empty_buffers_return_start_value() {
    assert_eq!(crc16_ccitt_update(0xABCD, &[]), 0xABCD);
    assert_eq!(crc8_update(0xAB, &[], 0xD5), 0xAB);
    assert_eq!(crc8_dvb_s2_update(0xAB, &[]), 0xAB);
    assert_eq!(crc8_xor_update(0xAB, &[]), 0xAB);
    assert_eq!(fnv_update(FNV_OFFSET_BASIS, &[]), FNV_OFFSET_BASIS);
    assert_eq!(fnv_update(0, &[]), 0);
}

#[test]
fn crc16_ccitt_matches_c() {
    let mut rng = bf_oracle::Rng::new(1);
    for _ in 0..10_000 {
        let crc = rng.next_u32() as u16;
        let a = rng.next_u32() as u8;
        // SAFETY: Reiner Wertaufruf, keine Zeiger werden dereferenziert.
        let expected = unsafe { bf_oracle::crc16_ccitt(crc, a) };
        assert_eq!(crc16_ccitt(crc, a), expected);
    }
}

#[test]
fn crc16_ccitt_update_matches_c() {
    let mut rng = bf_oracle::Rng::new(2);
    let mut buf = [0u8; 300];
    for _ in 0..10_000 {
        let crc = rng.next_u32() as u16;
        let len = (rng.next_u32() % 301) as usize;
        rng.bytes(&mut buf[..len]);
        let data = &buf[..len];
        assert_eq!(
            crc16_ccitt_update(crc, data),
            c_crc16_ccitt_update(crc, data)
        );
    }
}

#[test]
fn crc8_calc_matches_c() {
    let mut rng = bf_oracle::Rng::new(3);
    for _ in 0..10_000 {
        let crc = rng.next_u32() as u8;
        let a = rng.next_u32() as u8;
        let poly = rng.next_u32() as u8;
        // SAFETY: Reiner Wertaufruf, keine Zeiger werden dereferenziert.
        let expected = unsafe { bf_oracle::crc8_calc(crc, a, poly) };
        assert_eq!(crc8_calc(crc, a, poly), expected);
    }
}

#[test]
fn crc8_update_matches_c() {
    let mut rng = bf_oracle::Rng::new(4);
    let mut buf = [0u8; 300];
    for _ in 0..10_000 {
        let crc = rng.next_u32() as u8;
        let poly = rng.next_u32() as u8;
        let len = (rng.next_u32() % 301) as usize;
        rng.bytes(&mut buf[..len]);
        let data = &buf[..len];
        assert_eq!(crc8_update(crc, data, poly), c_crc8_update(crc, data, poly));
    }
}

#[test]
fn crc8_dvb_s2_matches_c() {
    let mut rng = bf_oracle::Rng::new(5);
    for _ in 0..10_000 {
        let crc = rng.next_u32() as u8;
        let a = rng.next_u32() as u8;
        // SAFETY: Reiner Wertaufruf, keine Zeiger werden dereferenziert.
        let expected = unsafe { bf_oracle::crc8_dvb_s2(crc, a) };
        assert_eq!(crc8_dvb_s2(crc, a), expected);
    }
}

#[test]
fn crc8_dvb_s2_update_matches_c() {
    let mut rng = bf_oracle::Rng::new(6);
    let mut buf = [0u8; 300];
    for _ in 0..10_000 {
        let crc = rng.next_u32() as u8;
        let len = (rng.next_u32() % 301) as usize;
        rng.bytes(&mut buf[..len]);
        let data = &buf[..len];
        assert_eq!(
            crc8_dvb_s2_update(crc, data),
            c_crc8_dvb_s2_update(crc, data)
        );
    }
}

#[test]
fn crc8_poly_0xba_matches_c() {
    let mut rng = bf_oracle::Rng::new(7);
    for _ in 0..10_000 {
        let crc = rng.next_u32() as u8;
        let a = rng.next_u32() as u8;
        // SAFETY: Reiner Wertaufruf, keine Zeiger werden dereferenziert.
        let expected = unsafe { bf_oracle::crc8_poly_0xba(crc, a) };
        assert_eq!(crc8_poly_0xba(crc, a), expected);
    }
}

#[test]
fn crc8_xor_update_matches_c() {
    let mut rng = bf_oracle::Rng::new(8);
    let mut buf = [0u8; 300];
    for _ in 0..10_000 {
        let crc = rng.next_u32() as u8;
        let len = (rng.next_u32() % 301) as usize;
        rng.bytes(&mut buf[..len]);
        let data = &buf[..len];
        assert_eq!(crc8_xor_update(crc, data), c_crc8_xor_update(crc, data));
    }
}

#[test]
fn fnv_update_matches_c() {
    let mut rng = bf_oracle::Rng::new(9);
    let mut buf = [0u8; 300];
    for _ in 0..10_000 {
        let hash = rng.next_u32();
        let len = (rng.next_u32() % 301) as usize;
        rng.bytes(&mut buf[..len]);
        let data = &buf[..len];
        assert_eq!(fnv_update(hash, data), c_fnv_update(hash, data));
    }
    // Startwert aus dem Header, auch mit Daten.
    assert_eq!(
        fnv_update(FNV_OFFSET_BASIS, b"123456789"),
        c_fnv_update(FNV_OFFSET_BASIS, b"123456789")
    );
}
