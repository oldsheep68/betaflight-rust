// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/typeconversion.c

use bf_common::typeconv::{fast_a2f, ftoa, i2a, ui2a};
use core::ffi::c_char;

fn c_string(buf: &[u8]) -> &[u8] {
    match buf.iter().position(|&byte| byte == 0) {
        Some(pos) => buf.get(..pos).unwrap_or(&[]),
        None => buf,
    }
}

fn assert_i2a_matches_c(num: i32) {
    let mut rust_buf = [0u8; 16];
    let len = i2a(num, &mut rust_buf);
    assert_ne!(len, 0, "i2a({num})");
    let mut c_buf = [0u8; 16];
    // SAFETY: `c_buf` ist ein gültiges, veränderbares Objekt von 16 Byte.
    unsafe { bf_oracle::i2a(num, c_buf.as_mut_ptr() as *mut c_char) };
    assert_eq!(
        rust_buf.get(..len).unwrap_or(&[]),
        c_string(&c_buf),
        "i2a({num})"
    );
    assert_eq!(
        rust_buf.get(len).copied().unwrap_or(1),
        0,
        "i2a({num}) terminator"
    );
}

fn assert_ui2a_matches_c(num: u32, base: u32, uppercase: bool) {
    let mut rust_buf = [0u8; 33];
    let len = ui2a(num, base, uppercase, &mut rust_buf);
    assert_ne!(len, 0, "ui2a({num}, {base}, {uppercase})");
    let mut c_buf = [0u8; 33];
    // SAFETY: `c_buf` ist ein gültiges, veränderbares Objekt von 33 Byte.
    unsafe {
        bf_oracle::ui2a(
            num,
            base,
            if uppercase { 1 } else { 0 },
            c_buf.as_mut_ptr() as *mut c_char,
        )
    };
    assert_eq!(
        rust_buf.get(..len).unwrap_or(&[]),
        c_string(&c_buf),
        "ui2a({num}, {base}, {uppercase})"
    );
    assert_eq!(
        rust_buf.get(len).copied().unwrap_or(1),
        0,
        "ui2a terminator"
    );
}

fn assert_ftoa_matches_c(x: f32) {
    let mut rust_buf = [0u8; 32];
    let len = ftoa(x, &mut rust_buf);
    assert_ne!(len, 0, "ftoa({x})");
    let mut c_buf = [0u8; 32];
    // SAFETY: `c_buf` ist ein gültiges, veränderbares Objekt von 32 Byte.
    unsafe { bf_oracle::ftoa(x, c_buf.as_mut_ptr() as *mut c_char) };
    assert_eq!(
        rust_buf.get(..len).unwrap_or(&[]),
        c_string(&c_buf),
        "ftoa({x})"
    );
    assert_eq!(
        rust_buf.get(len).copied().unwrap_or(1),
        0,
        "ftoa({x}) terminator"
    );
}

fn assert_fast_a2f_matches_c(s: &[u8]) {
    let got = fast_a2f(s);
    let mut buf = [0u8; 32];
    buf.get_mut(..s.len()).unwrap_or(&mut []).copy_from_slice(s);
    // SAFETY: `buf` ist ein gültiges, lesbares Objekt; das Null-Byte
    // hinter `s` beendet die Zahl wie im C-Original.
    let expected = unsafe { bf_oracle::fastA2F(buf.as_ptr() as *const c_char) };
    assert_eq!(got.to_bits(), expected.to_bits(), "fast_a2f({s:?})");
}

#[test]
fn i2a_matches_c_random() {
    let mut rng = bf_oracle::Rng::new(1);
    for _ in 0..100_000 {
        assert_i2a_matches_c(rng.next_u32() as i32);
    }
}

#[test]
fn i2a_matches_c_edge_values() {
    for num in [
        0,
        1,
        -1,
        9,
        10,
        -10,
        999,
        -999,
        i32::MAX,
        i32::MIN,
        i32::MIN + 1,
    ] {
        assert_i2a_matches_c(num);
    }
    let mut short = [0u8; 15];
    assert_eq!(i2a(42, &mut short), 0);
    assert!(short.iter().all(|&byte| byte == 0));
}

#[test]
fn ui2a_matches_c_random() {
    let mut rng = bf_oracle::Rng::new(2);
    for _ in 0..100_000 {
        let num = rng.next_u32();
        let base = 2 + (rng.next_u32() % 15);
        let uppercase = rng.next_u32().is_multiple_of(2);
        assert_ui2a_matches_c(num, base, uppercase);
    }
}

#[test]
fn ui2a_matches_c_edge_values() {
    for (num, base, uppercase) in [
        (0, 2, false),
        (0, 16, true),
        (1, 2, false),
        (255, 16, true),
        (255, 16, false),
        (u32::MAX, 2, false),
        (u32::MAX, 10, false),
        (u32::MAX, 16, true),
        (u32::MAX, 16, false),
        (123456789, 8, true),
    ] {
        assert_ui2a_matches_c(num, base, uppercase);
    }
    let mut short = [0u8; 32];
    assert_eq!(ui2a(42, 10, false, &mut short), 0);
    assert!(short.iter().all(|&byte| byte == 0));
    let mut buf = [0u8; 33];
    assert_eq!(ui2a(42, 1, false, &mut buf), 0);
    assert_eq!(ui2a(42, 17, false, &mut buf), 0);
    assert!(buf.iter().all(|&byte| byte == 0));
}

#[test]
fn ftoa_matches_c_random() {
    let mut rng = bf_oracle::Rng::new(3);
    for _ in 0..100_000 {
        // Vergleich nur für |x| < 2_000_000 (F-008).
        assert_ftoa_matches_c(rng.f32_range(-1_999_999.0, 1_999_999.0));
    }
}

#[test]
fn ftoa_matches_c_edge_values() {
    for x in [
        -0.0, 0.0, 0.0005, -0.0005, 999.9995, -999.9995, 1.0, -1.5, 2.5, 0.5, 123.456,
    ] {
        assert_ftoa_matches_c(x);
    }
    let mut buf = [0u8; 32];
    assert_eq!(ftoa(1.0, &mut buf), 6);
    assert_eq!(buf.get(..6).unwrap_or(&[]), b" 1.000");
    assert_eq!(ftoa(-0.0, &mut buf), 6);
    assert_eq!(buf.get(..6).unwrap_or(&[]), b" 0.000");
}

#[test]
fn ftoa_saturated_values_do_not_panic() {
    let mut buf = [0u8; 32];
    assert_eq!(ftoa(1e30, &mut buf), 12);
    assert_eq!(buf.get(..12).unwrap_or(&[]), b" 2147483.647");
    assert_ne!(ftoa(f32::NAN, &mut buf), 0);
    assert_eq!(buf.get(..6).unwrap_or(&[]), b" 0.000");
    assert_ne!(ftoa(f32::INFINITY, &mut buf), 0);
    assert_ne!(ftoa(f32::NEG_INFINITY, &mut buf), 0);
    let mut short = [0u8; 2];
    assert_eq!(ftoa(1.0, &mut short), 0);
    assert!(short.iter().all(|&byte| byte == 0));
}

fn set_byte(buf: &mut [u8], pos: usize, byte: u8) {
    if let Some(slot) = buf.get_mut(pos) {
        *slot = byte;
    }
}

#[test]
fn fast_a2f_matches_c_random() {
    let mut rng = bf_oracle::Rng::new(4);
    for _ in 0..100_000 {
        let mut buf = [0u8; 32];
        let mut pos = 0usize;
        if rng.next_u32().is_multiple_of(3) {
            set_byte(&mut buf, pos, b' ');
            pos += 1;
        }
        match rng.next_u32() % 3 {
            0 => {
                set_byte(&mut buf, pos, b'-');
                pos += 1;
            }
            1 => {
                set_byte(&mut buf, pos, b'+');
                pos += 1;
            }
            _ => {}
        }
        let int_digits = 1 + (rng.next_u32() % 5) as usize;
        for _ in 0..int_digits {
            set_byte(&mut buf, pos, b'0' + (rng.next_u32() % 10) as u8);
            pos += 1;
        }
        if rng.next_u32().is_multiple_of(2) {
            set_byte(&mut buf, pos, b'.');
            pos += 1;
            let frac_digits = 1 + (rng.next_u32() % 4) as usize;
            for _ in 0..frac_digits {
                set_byte(&mut buf, pos, b'0' + (rng.next_u32() % 10) as u8);
                pos += 1;
            }
        }
        if rng.next_u32().is_multiple_of(2) {
            set_byte(
                &mut buf,
                pos,
                if rng.next_u32().is_multiple_of(2) {
                    b'e'
                } else {
                    b'E'
                },
            );
            pos += 1;
            if rng.next_u32().is_multiple_of(2) {
                set_byte(
                    &mut buf,
                    pos,
                    if rng.next_u32().is_multiple_of(2) {
                        b'-'
                    } else {
                        b'+'
                    },
                );
                pos += 1;
            }
            let exp_digits = 1 + (rng.next_u32() % 2) as usize;
            for _ in 0..exp_digits {
                set_byte(&mut buf, pos, b'0' + (rng.next_u32() % 10) as u8);
                pos += 1;
            }
        }
        assert_fast_a2f_matches_c(buf.get(..pos).unwrap_or(&[]));
    }
}

#[test]
fn fast_a2f_matches_c_edge_values() {
    for s in [
        &b""[..],
        &b"0"[..],
        &b"-0.0"[..],
        &b"  \t-12.34e2"[..],
        &b"1e308"[..],
        &b"1e309"[..],
        &b"1e-3"[..],
        &b"0.0005"[..],
        &b"999.9995"[..],
        &b"+42"[..],
        &b"  3.14159"[..],
        &b"1E5"[..],
        &b"12.34e999"[..],
        &b"1.5e-999"[..],
        &b".5"[..],
        &b"5."[..],
        &b"e5"[..],
        &b"  "[..],
    ] {
        assert_fast_a2f_matches_c(s);
    }
}

#[test]
fn ftoa_exact_fit_and_one_byte_short() {
    // " 1.500" plus Null-Byte braucht genau 7 Byte.
    let mut buf = [0xEEu8; 7];
    assert_eq!(bf_common::typeconv::ftoa(1.5, &mut buf), 6);
    assert_eq!(&buf, b" 1.500\0");

    let mut buf = [0xEEu8; 6];
    assert_eq!(bf_common::typeconv::ftoa(1.5, &mut buf), 0);
    assert_eq!(buf, [0xEE; 6]);
}
