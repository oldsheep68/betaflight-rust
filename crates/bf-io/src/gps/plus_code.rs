// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, lib/main/google/olc/olc.c
//! Position als Open Location Code (Plus Code), nur die Länge 11.
//! C: `OLC_Encode` mit `PLUS_CODE_DIGITS` 11 (src/main/osd/osd_elements.c:394).

/// Zeichen eines Codes mit 11 Stellen und dem `+`
pub const LEN: usize = 12;

/// C: `kAlphabet` (lib/main/google/olc/olc_private.h:22)
const ALPHABET: &[u8] = b"23456789CFGHJMPQRVWX";
/// C: `kSeparator` (lib/main/google/olc/olc_private.h:18)
const SEPARATOR: u8 = b'+';
/// C: `kEncodingBase` (lib/main/google/olc/olc_private.h:11)
const ENCODING_BASE: i64 = 20;
/// C: `kGridCols` (lib/main/google/olc/olc_private.h:12)
const GRID_COLS: i64 = 4;
/// C: `kGridRows` (lib/main/google/olc/olc_private.h:31)
const GRID_ROWS: i64 = ENCODING_BASE / GRID_COLS;
/// C: `kMaximumDigitCount` (lib/main/google/olc/olc_private.h:25)
const MAXIMUM_DIGIT_COUNT: usize = 15;
/// C: `kPairCodeLength` (lib/main/google/olc/olc_private.h:27)
const PAIR_CODE_LENGTH: usize = 10;
/// C: `kGridCodeLength` (lib/main/google/olc/olc_private.h:30)
const GRID_CODE_LENGTH: usize = 5;
/// C: `kLatMaxDegrees` (lib/main/google/olc/olc_private.h:37)
const LAT_MAX_DEGREES: f64 = 90.0;
/// C: `kLonMaxDegrees` (lib/main/google/olc/olc_private.h:42)
const LON_MAX_DEGREES: f64 = 180.0;
/// C: `kLonMaxDegreesT2` (lib/main/google/olc/olc_private.h:43)
const LON_MAX_DEGREES_T2: f64 = 2.0 * LON_MAX_DEGREES;
/// C: `compute_latitude_precision(11)` (lib/main/google/olc/olc.c:570):
/// `pow_neg(20, -3) / pow(5, 1)`, also `(1 / 20^3) / 5`.
const LATITUDE_PRECISION_11: f64 = (1.0 / 8000.0) / 5.0;

/// C: `normalize_longitude` (lib/main/google/olc/olc.c:580)
fn normalize_longitude(lon_degrees: f64) -> f64 {
    let mut lon = lon_degrees;
    while lon < -LON_MAX_DEGREES {
        lon += LON_MAX_DEGREES_T2;
    }
    while lon >= LON_MAX_DEGREES {
        lon -= LON_MAX_DEGREES_T2;
    }
    lon
}

/// C: `adjust_latitude` (lib/main/google/olc/olc.c:592), Länge 11.
/// 90 Grad Nord wird um die halbe Genauigkeit der Länge 11 herabgesetzt,
/// damit ein legaler Code entsteht.
fn adjust_latitude(lat_degrees: f64) -> f64 {
    // Eingang aus `i32`, nie NaN; `-LAT_MAX_DEGREES <= LAT_MAX_DEGREES`.
    let lat = lat_degrees.clamp(-LAT_MAX_DEGREES, LAT_MAX_DEGREES);
    if lat < LAT_MAX_DEGREES {
        return lat;
    }
    lat - LATITUDE_PRECISION_11 / 2.0
}

/// `lat`, `lon` in 1e-7 Grad wie `gpsSol.llh`. C: `OLC_Encode` mit `PLUS_CODE_DIGITS` 11
/// (lib/main/google/olc/olc.c:85)
pub fn encode(lat: i32, lon: i32) -> [u8; LEN] {
    let latitude = adjust_latitude(f64::from(lat) / 10_000_000.0);
    let longitude = normalize_longitude(f64::from(lon) / 10_000_000.0);

    // C: `lat_val` / `lng_val` in `long long int`; die Zuweisung und die
    // Addition rechnen in `double` und schneiden dann nach `long long`
    // ab (Summe als `f64`, dann nach `i64` abschneiden).
    let mut lat_val = (LAT_MAX_DEGREES * 2.5e7) as i64;
    let mut lng_val = (LON_MAX_DEGREES * 8.192e6) as i64;
    lat_val = (lat_val as f64 + latitude * 2.5e7) as i64;
    lng_val = (lng_val as f64 + longitude * 8.192e6) as i64;

    // C: `char fullcode[] = "12345678901234567"`.
    let mut fullcode = *b"12345678901234567";
    // Position als `i32`, damit die letzte Abnahme nach dem Schreiben an
    // Index 0 nicht überläuft; C nutzt `size_t` und endet danach.
    let mut pos: i32 = MAXIMUM_DIGIT_COUNT as i32;

    // Länge 11 ist grösser als `kPairCodeLength`: Grid-Teil, 5 Schritte.
    for _ in 0..GRID_CODE_LENGTH {
        let ndx = (lat_val % GRID_ROWS) * GRID_COLS + lng_val % GRID_COLS;
        let digit = ALPHABET.get(ndx as usize).copied().unwrap_or(0);
        if let Some(slot) = fullcode.get_mut(pos as usize) {
            *slot = digit;
        }
        if pos > 0 {
            pos -= 1;
        }
        // Note! Integer division.
        lat_val /= GRID_ROWS;
        lng_val /= GRID_COLS;
    }
    pos = PAIR_CODE_LENGTH as i32;
    // Paar-Teil: 5 Paare, nach dem ersten Paar das Trennzeichen.
    for i in 0..PAIR_CODE_LENGTH / 2 {
        let lat_ndx = lat_val % ENCODING_BASE;
        let lng_ndx = lng_val % ENCODING_BASE;
        let lng_digit = ALPHABET.get(lng_ndx as usize).copied().unwrap_or(0);
        if let Some(slot) = fullcode.get_mut(pos as usize) {
            *slot = lng_digit;
        }
        if pos > 0 {
            pos -= 1;
        }
        let lat_digit = ALPHABET.get(lat_ndx as usize).copied().unwrap_or(0);
        if let Some(slot) = fullcode.get_mut(pos as usize) {
            *slot = lat_digit;
        }
        if pos > 0 {
            pos -= 1;
        }
        // Note! Integer division.
        lat_val /= ENCODING_BASE;
        lng_val /= ENCODING_BASE;
        if i == 0 {
            if let Some(slot) = fullcode.get_mut(pos as usize) {
                *slot = SEPARATOR;
            }
            if pos > 0 {
                pos -= 1;
            }
        }
    }

    // C: `char_count = length + 1` für Länge 11, also 12 Zeichen.
    let mut out = [0u8; LEN];
    for i in 0..LEN {
        if let Some(slot) = out.get_mut(i) {
            *slot = fullcode.get(i).copied().unwrap_or(0);
        }
    }
    out
}
