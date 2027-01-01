// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_io::huffman::{Encoder, Full};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::assert_bytes;
use std::ffi::c_void;

/// C: `huffmanState_t` aus src/main/common/huffman.h:31
#[repr(C)]
struct State {
    out_byte: *mut u8,
    bytes_written: u16,
    out_buf_len: u16,
    out_bit: u8,
}

/// C: `huffmanEncodeBufStreaming` aus src/main/common/huffman.h:47
type Encode = unsafe extern "C" fn(*mut State, *const u8, i32, *const c_void) -> i32;

/// Lädt die C-Funktion und die Adresse von `huffmanTable` aus der vollen Bibliothek.
fn c_side(fc: &Fc) -> (Encode, *const c_void) {
    // SAFETY: Signatur aus src/main/common/huffman.h:47.
    let encode = unsafe { fc.func::<Encode>("huffmanEncodeBufStreaming") };
    (encode, fc.addr("huffmanTable").cast_const())
}

/// Lässt dieselbe Stückfolge durch C und Rust laufen und vergleicht nach jedem Aufruf
/// Rückgabe, `bytes_written` und `out_bit`; am Ende alle Ausgabebytes.
/// Wie der Aufrufer in `msp.c` bricht die Folge beim ersten Überlauf ab.
fn run(fc: &Fc, chunks: &[Vec<u8>], out_len: usize, rng: &mut Rng) {
    let (encode, table) = c_side(fc);
    // Der C-Puffer braucht 8 Byte Reserve hinter `out_buf_len`, weil C beim
    // Weiterschalten auch das erste Byte hinter dem Ende auf 0 setzt.
    let mut c_buf = vec![0u8; out_len + 8];
    rng.bytes(&mut c_buf);
    let mut rust_buf = c_buf[..out_len].to_vec();
    // Wie `msp.c`: das Byte, in dem der erste Aufruf beginnt, steht auf 0;
    // `Encoder::new` tut dasselbe auf der Rust-Seite.
    c_buf[0] = 0;
    let mut state = State {
        out_byte: c_buf.as_mut_ptr(),
        bytes_written: 0,
        out_buf_len: out_len as u16,
        out_bit: 0x80,
    };
    let mut encoder = Encoder::new(&mut rust_buf);

    for (n, chunk) in chunks.iter().enumerate() {
        // SAFETY: `state` zeigt in `c_buf` (mit Reserve), `chunk` lebt während des
        // Aufrufs, `table` ist `huffmanTable` aus derselben Bibliothek.
        let c_ret = unsafe { encode(&mut state, chunk.as_ptr(), chunk.len() as i32, table) };
        let rust_ret = encoder.encode(chunk);
        let what = format!(
            "Folge mit Ausgabe {out_len}, Aufruf {n} ({} Byte)",
            chunk.len()
        );
        assert_eq!(
            c_ret == -1,
            matches!(rust_ret, Err(Full)),
            "{what}: Rückgabe"
        );
        assert_eq!(
            usize::from(state.bytes_written),
            encoder.bytes_written(),
            "{what}: bytes_written"
        );
        assert_eq!(state.out_bit, encoder.out_bit(), "{what}: out_bit");
        if c_ret == -1 {
            break;
        }
    }
    // Ab hier wird `encoder` nicht mehr benutzt; die Ausleihe von `rust_buf` endet.
    assert_bytes(&rust_buf, &c_buf[..out_len], "Ausgabe");
}

#[test]
fn matches_c() {
    let fc = Fc::full();
    let mut rng = Rng::new(1);
    for _ in 0..2000 {
        let out_len = 1 + (rng.next_u32() % 1024) as usize;
        let count = 1 + (rng.next_u32() % 6) as usize;
        let mut chunks = Vec::new();
        for _ in 0..count {
            let mut chunk = vec![0u8; (rng.next_u32() % 301) as usize];
            rng.bytes(&mut chunk);
            chunks.push(chunk);
        }
        run(&fc, &chunks, out_len, &mut rng);
    }
}

#[test]
fn special_data() {
    let fc = Fc::full();
    let mut rng = Rng::new(2);
    let all_zero = vec![0u8; 300];
    let all_255 = vec![255u8; 300];
    let all_values: Vec<u8> = (0..=255).collect();
    for (data, out_len) in [
        (&all_zero, 1),
        (&all_zero, 100),
        (&all_zero, 1024),
        (&all_255, 1),
        (&all_255, 300),
        (&all_values, 1),
        (&all_values, 64),
        (&all_values, 1024),
    ] {
        run(&fc, std::slice::from_ref(data), out_len, &mut rng);
    }
}

/// Wie `run`, bricht aber nach `Full` nicht ab: Auch Aufrufe nach einem Überlauf
/// werden auf beiden Seiten verglichen (Zustand und Ausgabe je Aufruf).
fn run_continue(fc: &Fc, chunks: &[Vec<u8>], out_len: usize, rng: &mut Rng) {
    let (encode, table) = c_side(fc);
    // Reserve hinter `out_buf_len`: C schreibt nach `Full` weiter hinter das Ende,
    // Rust nur innerhalb von `out` (Vorgabe aus T-1200). Verglichen wird nur `out`.
    let mut c_buf = vec![0u8; out_len + 128];
    rng.bytes(&mut c_buf);
    let mut rust_buf = c_buf[..out_len].to_vec();
    c_buf[0] = 0;
    let mut state = State {
        out_byte: c_buf.as_mut_ptr(),
        bytes_written: 0,
        out_buf_len: out_len as u16,
        out_bit: 0x80,
    };
    let mut encoder = Encoder::new(&mut rust_buf);

    for (n, chunk) in chunks.iter().enumerate() {
        // SAFETY: wie in `run`.
        let c_ret = unsafe { encode(&mut state, chunk.as_ptr(), chunk.len() as i32, table) };
        let rust_ret = encoder.encode(chunk);
        let what = format!(
            "Folge mit Ausgabe {out_len}, Aufruf {n} ({} Byte)",
            chunk.len()
        );
        assert_eq!(
            c_ret == -1,
            matches!(rust_ret, Err(Full)),
            "{what}: Rückgabe"
        );
        assert_eq!(
            usize::from(state.bytes_written),
            encoder.bytes_written(),
            "{what}: bytes_written"
        );
        assert_eq!(state.out_bit, encoder.out_bit(), "{what}: out_bit");
    }
    assert_bytes(&rust_buf, &c_buf[..out_len], "Ausgabe");
}

#[test]
fn exact_fill() {
    let fc = Fc::full();
    let mut rng = Rng::new(3);
    // 0x00 hat den Code `11` (2 Bit): vier Byte füllen genau ein Ausgabebyte,
    // der letzte Bit macht es voll, ohne Überlauf zu melden.
    run(&fc, &[vec![0, 0, 0, 0]], 1, &mut rng);
    // Dieselbe Folge auf zwei Aufrufe verteilt.
    run(&fc, &[vec![0, 0], vec![0, 0]], 1, &mut rng);
    // 0x13 hat einen 8-Bit-Code: zwei Byte füllen genau zwei Ausgabebytes.
    run(&fc, &[vec![0x13, 0x13]], 2, &mut rng);
    // Acht Byte 0x00 füllen genau zwei Ausgabebytes, über drei Aufrufe verteilt.
    run(
        &fc,
        &[vec![0, 0, 0], vec![0, 0], vec![0, 0, 0]],
        2,
        &mut rng,
    );
}

/// Vergleicht alle 257 Einträge von `TABLE` mit der kompilierten C-Tabelle `huffmanTable`.
/// Der Eintrag 256 (Dateiende) wird beim Kodieren nie indiziert und ist nur so prüfbar.
#[test]
fn table_matches_c() {
    let fc = Fc::full();
    // SAFETY: `huffmanTable` ist in derselben Bibliothek ein Array aus 257 `huffmanTable_t`.
    // Je Eintrag ein u16: Bits 0..3 `codeLen`, Bits 4..15 `code` (GCC, little-endian).
    let c_table = unsafe { std::slice::from_raw_parts(fc.addr("huffmanTable").cast::<u16>(), 257) };
    for (i, &(len, code)) in bf_io::huffman::TABLE.iter().enumerate() {
        let word = c_table[i];
        assert_eq!(len, (word & 0xF) as u8, "Eintrag {i}: Länge");
        // C rechnet zur Laufzeit `code << 4` aus dem 12-Bit-Feld zurück (huffman.c:75).
        assert_eq!(code, word & 0xFFF0, "Eintrag {i}: Code");
    }
}

/// Rufe nach einem Überlauf und nach genau vollem Puffer: Zustand und Ausgabe
/// müssen auf beiden Seiten gleich bleiben, auch über leere Stücke hinweg.
#[test]
fn continues_after_full() {
    let fc = Fc::full();
    let mut rng = Rng::new(4);
    // Überlauf mitten im ersten Stück, danach weitere Aufrufe.
    run_continue(
        &fc,
        &[
            vec![0x13; 40],
            vec![0; 10],
            vec![],
            vec![0xFF, 0x00],
            vec![0x13],
        ],
        4,
        &mut rng,
    );
    // Genau voller Puffer am Ende eines Aufrufs, dann weitere Aufrufe.
    run_continue(
        &fc,
        &[vec![0, 0, 0, 0], vec![0x13], vec![0, 0]],
        1,
        &mut rng,
    );
    // Leere Stücke am Anfang, in der Mitte und am Ende.
    run_continue(
        &fc,
        &[vec![], vec![0x13, 0x13], vec![], vec![]],
        2,
        &mut rng,
    );
    // Viele kurze Aufrufe, die über den Überlauf hinauslaufen.
    let chunks: Vec<Vec<u8>> = (0..40)
        .map(|i| vec![(i * 37) as u8; (i % 3) as usize])
        .collect();
    run_continue(&fc, &chunks, 3, &mut rng);
}
