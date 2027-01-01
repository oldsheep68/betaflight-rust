// SPDX-License-Identifier: GPL-3.0-or-later

use bf_io::gps::plus_code::{encode, LEN};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

/// C: `OLC_Encode` (lib/main/google/olc/olc.c:85)
type CEncode = extern "C" fn(*const [f64; 2], usize, *mut u8) -> i32;

/// Code aus C für `lat`, `lon` in 1e-7 Grad, Länge 11; Rückgabewert muss 12 sein.
fn c_encode(encode_c: CEncode, lat: i32, lon: i32) -> [u8; LEN] {
    let location = [f64::from(lat) / 10_000_000.0, f64::from(lon) / 10_000_000.0];
    let mut buf = [0u8; 32];
    let n = encode_c(&location, 11, buf.as_mut_ptr());
    assert_eq!(n, 12, "OLC_Encode muss 12 Zeichen liefern");
    let mut out = [0u8; LEN];
    for i in 0..LEN {
        if let Some(slot) = out.get_mut(i) {
            *slot = buf.get(i).copied().unwrap_or(0);
        }
    }
    out
}

fn assert_matches(encode_c: CEncode, lat: i32, lon: i32) {
    assert_eq!(
        encode(lat, lon),
        c_encode(encode_c, lat, lon),
        "lat={lat} lon={lon}"
    );
}

#[test]
fn hand_checked_value_starts_with_8fvc9g8f() {
    // 47.365590, 8.524997 in 1e-7 Grad.
    let code = encode(473_655_900, 85_249_970);
    assert_eq!(&code[..9], b"8FVC9G8F+");
    assert_eq!(code.get(8), Some(&b'+'));
}

#[test]
fn random_positions_match_c() {
    let fc = Fc::full();
    // SAFETY: Signatur aus lib/main/google/olc/olc.h:40 (`OLC_LatLon` als `[f64; 2]`).
    let encode_c = unsafe { fc.func::<CEncode>("OLC_Encode") };
    let mut rng = Rng::new(1);
    for _ in 0..200_000 {
        // Breite -90..=90 Grad, Länge -180..=180 Grad, je in 1e-7 Grad.
        let lat = ((rng.next_u32() % 1_800_000_001) as i64 - 900_000_000) as i32;
        let lon = ((rng.next_u32() % 3_600_000_001) as i64 - 1_800_000_000) as i32;
        assert_matches(encode_c, lat, lon);
    }
}

#[test]
fn boundary_combinations_match_c() {
    let fc = Fc::full();
    // SAFETY: Signatur aus lib/main/google/olc/olc.h:40 (`OLC_LatLon` als `[f64; 2]`).
    let encode_c = unsafe { fc.func::<CEncode>("OLC_Encode") };
    // ±90 Grad, ±90 Grad ∓ 1 (1e-7 Grad), 0, ±1, i32::MIN, i32::MAX.
    let lats = [
        900_000_000,
        -900_000_000,
        899_999_999,
        -899_999_999,
        0,
        1,
        -1,
        i32::MIN,
        i32::MAX,
    ];
    // ±180 Grad, ±180 Grad ∓ 1 (1e-7 Grad), 0, ±1, i32::MIN, i32::MAX.
    let lons = [
        1_800_000_000,
        -1_800_000_000,
        1_799_999_999,
        -1_799_999_999,
        0,
        1,
        -1,
        i32::MIN,
        i32::MAX,
    ];
    for lat in lats {
        for lon in lons {
            assert_matches(encode_c, lat, lon);
        }
    }
}

#[test]
fn consecutive_values_around_cell_boundary_match_c() {
    let fc = Fc::full();
    // SAFETY: Signatur aus lib/main/google/olc/olc.h:40 (`OLC_LatLon` als `[f64; 2]`).
    let encode_c = unsafe { fc.func::<CEncode>("OLC_Encode") };
    // Zellgrenze bei 0 Grad (lat_val / lng_val Vielfaches der Grid-Schritte);
    // 2000 aufeinanderfolgende Werte, einmal für die Breite, einmal für die Länge.
    for lat in -1000..1000 {
        assert_matches(encode_c, lat, 85_249_970);
    }
    for lon in -1000..1000 {
        assert_matches(encode_c, 473_655_900, lon);
    }
}
