// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/streambuf.c

use bf_common::sbuf::{Reader, Writer};
use core::ffi::{c_char, c_void};

const CAP: usize = 512;

/// Erzeugt ein C-`sbuf_t` über `buf` und gibt es zurück.
/// SAFETY: `buf` muss bis zum Aufruf der C-Funktionen gültig bleiben.
fn c_init(buf: &mut [u8]) -> bf_oracle::Sbuf {
    // SAFETY: `add(len)` bleibt innerhalb von `buf` (einschliesslich des Endzeigers).
    unsafe {
        let base = buf.as_mut_ptr();
        let end = base.add(buf.len());
        let mut sbuf = bf_oracle::Sbuf { ptr: base, end };
        bf_oracle::sbufInit(&mut sbuf, base, end);
        sbuf
    }
}

fn nonzero_bytes(rng: &mut bf_oracle::Rng, out: &mut [u8]) {
    for byte in out.iter_mut() {
        *byte = 1 + (rng.next_u32() % 255) as u8;
    }
}

#[test]
fn writer_matches_c_random_sequences() {
    let mut rng = bf_oracle::Rng::new(110);
    for _ in 0..10_000 {
        let mut rbuf = [0u8; CAP];
        let mut cbuf = [0u8; CAP];
        let mut writer = Writer::new(&mut rbuf);
        let mut csbuf = c_init(&mut cbuf);
        let mut expected_len = 0usize;
        for _ in 0..20 {
            let kind = rng.next_u32() % 7;
            let cost = match kind {
                0 => 1,
                1 => 2,
                2 => 4,
                3 => 2,
                4 => 4,
                5 => (rng.next_u32() % 21) as usize,
                _ => 1 + ((rng.next_u32() % 21) as usize).min(255),
            };
            if cost > CAP - expected_len {
                continue;
            }
            match kind {
                0 => {
                    let v = rng.next_u32() as u8;
                    writer.u8(v);
                    // SAFETY: `csbuf` zeigt in `cbuf`.
                    unsafe { bf_oracle::sbufWriteU8(&mut csbuf, v) };
                }
                1 => {
                    let v = rng.next_u32() as u16;
                    writer.u16(v);
                    // SAFETY: `csbuf` zeigt in `cbuf`.
                    unsafe { bf_oracle::sbufWriteU16(&mut csbuf, v) };
                }
                2 => {
                    let v = rng.next_u32();
                    writer.u32(v);
                    // SAFETY: `csbuf` zeigt in `cbuf`.
                    unsafe { bf_oracle::sbufWriteU32(&mut csbuf, v) };
                }
                3 => {
                    let v = rng.next_u32() as u16;
                    writer.u16_be(v);
                    // SAFETY: `csbuf` zeigt in `cbuf`.
                    unsafe { bf_oracle::sbufWriteU16BigEndian(&mut csbuf, v) };
                }
                4 => {
                    let v = rng.next_u32();
                    writer.u32_be(v);
                    // SAFETY: `csbuf` zeigt in `cbuf`.
                    unsafe { bf_oracle::sbufWriteU32BigEndian(&mut csbuf, v) };
                }
                5 => {
                    let mut data = [0u8; 21];
                    rng.bytes(&mut data[..cost]);
                    writer.data(&data[..cost]);
                    // SAFETY: `data` zeigt auf `cost` lesbare Byte.
                    unsafe {
                        bf_oracle::sbufWriteData(
                            &mut csbuf,
                            data.as_ptr() as *const c_void,
                            cost as i32,
                        )
                    };
                }
                _ => {
                    let mut text = [0u8; 21];
                    nonzero_bytes(&mut rng, &mut text[..cost - 1]);
                    writer.pstring(&text[..cost - 1]);
                    let mut cstr = [0u8; 22];
                    cstr[..cost - 1].copy_from_slice(&text[..cost - 1]);
                    // SAFETY: `cstr` ist ein gültiger, mit 0 terminierter C-String.
                    unsafe {
                        bf_oracle::sbufWritePString(&mut csbuf, cstr.as_ptr() as *const c_char)
                    };
                }
            }
            expected_len += cost;
            assert_eq!(writer.len(), expected_len);
            assert_eq!(writer.free(), CAP - expected_len);
            assert!(!writer.overflow());
            assert_eq!(writer.as_slice(), &cbuf[..expected_len]);
            // SAFETY: `csbuf` zeigt in `cbuf`.
            assert_eq!(
                unsafe { bf_oracle::sbufBytesRemaining(&mut csbuf) },
                (CAP - expected_len) as i32
            );
        }
    }
}

#[test]
fn reader_matches_c_random_sequences() {
    let mut rng = bf_oracle::Rng::new(111);
    for _ in 0..10_000 {
        let mut data = [0u8; 64];
        rng.bytes(&mut data);
        let len = (rng.next_u32() % 65) as usize;
        let mut reader = Reader::new(&data[..len]);
        // SAFETY: `data` zeigt auf `len` lesbare Byte; der Endzeiger bleibt
        // innerhalb von `data` (einschliesslich des Endzeigers).
        let mut csbuf = unsafe {
            let base = data.as_ptr() as *mut u8;
            let end = base.add(len);
            let mut csbuf = bf_oracle::Sbuf { ptr: base, end };
            bf_oracle::sbufInit(&mut csbuf, base, end);
            csbuf
        };
        let mut pos = 0usize;
        let mut expected_overrun = false;
        for _ in 0..20 {
            let kind = rng.next_u32() % 4;
            let request = match kind {
                0 => 1,
                1 => 2,
                2 => 4,
                _ => (rng.next_u32() % 13) as usize,
            };
            let remaining_before = len - pos;
            if request > remaining_before {
                expected_overrun = true;
            }
            let advance = request.min(remaining_before);
            match kind {
                0 => {
                    let expected = unsafe { bf_oracle::sbufReadU8(&mut csbuf) };
                    assert_eq!(reader.u8(), expected);
                }
                1 => {
                    let expected = unsafe { bf_oracle::sbufReadU16(&mut csbuf) };
                    assert_eq!(reader.u16(), expected);
                }
                2 => {
                    let expected = unsafe { bf_oracle::sbufReadU32(&mut csbuf) };
                    assert_eq!(reader.u32(), expected);
                }
                _ => {
                    let mut rust_out = [0xAAu8; 13];
                    let mut c_out = [0xAAu8; 13];
                    reader.data(&mut rust_out[..request]);
                    // SAFETY: `c_out` zeigt auf `request` Byte.
                    unsafe {
                        bf_oracle::sbufReadData(
                            &mut csbuf,
                            c_out.as_mut_ptr() as *mut c_void,
                            request as i32,
                        )
                    };
                    assert_eq!(&rust_out[..request], &c_out[..request]);
                }
            }
            pos += advance;
            assert_eq!(reader.remaining(), len - pos);
            assert_eq!(reader.overrun(), expected_overrun);
            // SAFETY: `csbuf` zeigt in `data`.
            assert_eq!(
                unsafe { bf_oracle::sbufBytesRemaining(&mut csbuf) },
                (len - pos) as i32
            );
        }
    }
}

#[test]
fn reader_beyond_end_returns_zero_and_sets_overrun() {
    let mut reader = Reader::new(&[0x34]);
    assert_eq!(reader.u16(), 0x34);
    assert!(reader.overrun());
    assert_eq!(reader.remaining(), 0);
    assert_eq!(reader.u8(), 0);
    assert_eq!(reader.u32(), 0);
    assert!(reader.overrun());

    let mut empty = Reader::new(&[]);
    assert_eq!(empty.u8(), 0);
    assert_eq!(empty.u16(), 0);
    assert_eq!(empty.u32(), 0);
    assert!(empty.overrun());
    assert_eq!(empty.remaining(), 0);

    let mut reader = Reader::new(&[1, 2]);
    let mut out = [0xAAu8; 4];
    reader.data(&mut out);
    assert_eq!(out, [1, 2, 0, 0]);
    assert!(reader.overrun());
    assert_eq!(reader.remaining(), 0);

    let mut exact = Reader::new(&[1, 2]);
    let mut out = [0xAAu8; 2];
    exact.data(&mut out);
    assert_eq!(out, [1, 2]);
    assert!(!exact.overrun());
}

#[test]
fn writer_beyond_end_is_atomic_and_sets_overflow() {
    let mut buf = [0u8; 3];
    let mut writer = Writer::new(&mut buf);
    writer.u32(0x12345678);
    assert!(writer.overflow());
    assert_eq!(writer.len(), 0);
    assert_eq!(writer.free(), 3);
    assert_eq!(writer.as_slice(), &[] as &[u8]);

    writer.u8(0xAB);
    assert_eq!(writer.len(), 1);
    writer.data(&[1, 2, 3]);
    assert!(writer.overflow());
    assert_eq!(writer.len(), 1);
    assert_eq!(writer.as_slice(), &[0xAB]);

    let mut buf = [0u8; 4];
    let mut writer = Writer::new(&mut buf);
    writer.u16(0x1234);
    writer.u16(0x5678);
    assert!(!writer.overflow());
    assert_eq!(writer.len(), 4);
    writer.u8(0xFF);
    assert!(writer.overflow());
    assert_eq!(writer.as_slice(), &[0x34, 0x12, 0x78, 0x56]);
    assert_eq!(writer.len(), 4);
}

#[test]
fn pstring_truncates_to_255_and_is_atomic() {
    let mut buf = [0u8; 300];
    let mut writer = Writer::new(&mut buf);
    let text = [0x55u8; 300];
    writer.pstring(&text);
    assert!(!writer.overflow());
    assert_eq!(writer.len(), 256);
    assert_eq!(writer.as_slice()[0], 255);
    assert!(writer.as_slice()[1..].iter().all(|b| *b == 0x55));

    let mut buf = [0u8; 2];
    let mut writer = Writer::new(&mut buf);
    writer.pstring(b"abc");
    assert!(writer.overflow());
    assert_eq!(writer.len(), 0);
    assert_eq!(buf, [0, 0]);

    let mut buf = [0u8; 4];
    let mut writer = Writer::new(&mut buf);
    writer.pstring(b"hi");
    assert_eq!(writer.as_slice(), &[2, b'h', b'i']);
}

#[test]
fn byte_order() {
    let mut buf = [0u8; 12];
    let mut writer = Writer::new(&mut buf);
    writer.u16(0x1234);
    writer.u16_be(0x1234);
    writer.u32(0x12345678);
    writer.u32_be(0x12345678);
    assert_eq!(
        writer.as_slice(),
        &[0x34, 0x12, 0x12, 0x34, 0x78, 0x56, 0x34, 0x12, 0x12, 0x34, 0x56, 0x78]
    );
}

#[test]
fn append_crc8_dvb_s2_matches_c() {
    let mut rng = bf_oracle::Rng::new(112);
    for _ in 0..1_000 {
        let mut rbuf = [0u8; 64];
        let mut cbuf = [0u8; 64];
        let len = (rng.next_u32() % 50) as usize;
        let start = if len == 0 {
            0
        } else {
            (rng.next_u32() % len as u32) as usize
        };
        let mut data = [0u8; 50];
        rng.bytes(&mut data[..len]);
        let mut writer = Writer::new(&mut rbuf);
        writer.data(&data[..len]);
        let mut csbuf = c_init(&mut cbuf);
        // SAFETY: `data` zeigt auf `len` lesbare Byte; `csbuf` zeigt in `cbuf`.
        unsafe { bf_oracle::sbufWriteData(&mut csbuf, data.as_ptr() as *const c_void, len as i32) };
        writer.append_crc8_dvb_s2(start);
        // SAFETY: `start` zeigt innerhalb von `cbuf`.
        unsafe {
            let start_ptr = cbuf.as_mut_ptr().add(start);
            bf_oracle::crc8_dvb_s2_sbuf_append(&mut csbuf, start_ptr)
        };
        assert_eq!(writer.as_slice(), &cbuf[..len + 1]);
    }
}

#[test]
fn append_crc8_xor_matches_c() {
    let mut rng = bf_oracle::Rng::new(113);
    for _ in 0..1_000 {
        let mut rbuf = [0u8; 64];
        let mut cbuf = [0u8; 64];
        let len = (rng.next_u32() % 50) as usize;
        let start = if len == 0 {
            0
        } else {
            (rng.next_u32() % len as u32) as usize
        };
        let mut data = [0u8; 50];
        rng.bytes(&mut data[..len]);
        let mut writer = Writer::new(&mut rbuf);
        writer.data(&data[..len]);
        let mut csbuf = c_init(&mut cbuf);
        // SAFETY: `data` zeigt auf `len` lesbare Byte; `csbuf` zeigt in `cbuf`.
        unsafe { bf_oracle::sbufWriteData(&mut csbuf, data.as_ptr() as *const c_void, len as i32) };
        writer.append_crc8_xor(start);
        // SAFETY: `start` zeigt innerhalb von `cbuf`.
        unsafe {
            let start_ptr = cbuf.as_mut_ptr().add(start);
            bf_oracle::crc8_xor_sbuf_append(&mut csbuf, start_ptr)
        };
        assert_eq!(writer.as_slice(), &cbuf[..len + 1]);
    }

    // Start hinter der geschriebenen Position: CRC über leeren Bereich ist 0.
    let mut buf = [0u8; 8];
    let mut writer = Writer::new(&mut buf);
    writer.u8(0x42);
    writer.append_crc8_dvb_s2(5);
    assert_eq!(writer.as_slice(), &[0x42, 0]);
    assert!(!writer.overflow());

    // Voller Puffer: CRC-Byte wird verworfen.
    let mut buf = [0u8; 1];
    let mut writer = Writer::new(&mut buf);
    writer.u8(0x42);
    writer.append_crc8_xor(0);
    assert!(writer.overflow());
    assert_eq!(writer.as_slice(), &[0x42]);
}

#[test]
fn pstring_exact_fit_and_one_byte_short() {
    let mut buf = [0xEEu8; 4];
    let mut w = bf_common::sbuf::Writer::new(&mut buf);
    w.pstring(b"abc");
    assert!(!w.overflow());
    assert_eq!(w.as_slice(), b"\x03abc");

    let mut buf = [0xEEu8; 3];
    let mut w = bf_common::sbuf::Writer::new(&mut buf);
    w.pstring(b"abc");
    assert!(w.overflow());
    assert_eq!(w.len(), 0);
    assert_eq!(buf, [0xEE; 3]);
}

#[test]
fn spare_und_advance() {
    let mut buf = [0u8; 4];
    let mut w = bf_common::sbuf::Writer::new(&mut buf);
    w.u8(9);
    assert_eq!(w.spare().len(), 3);
    w.spare()[..2].copy_from_slice(&[7, 8]);
    w.advance(2);
    assert_eq!((w.len(), w.free(), w.overflow()), (3, 1, false));
    w.advance(5);
    assert_eq!((w.len(), w.free(), w.overflow()), (4, 0, true));
    assert_eq!(buf, [9, 7, 8, 0]);
}
