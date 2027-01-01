// SPDX-License-Identifier: GPL-3.0-or-later
// Tests für T-140: Laden mit richtiger, kürzerer, längerer Grösse und
// falscher Version, je für Einzelgruppe und Array, nach pgLoad.

use bf_config::gen_pg::{PG_META, PG_RAM_SIZE};
use bf_config::pg::{find, Config, PgRam, PgState};

fn idx_of(pgn: u16) -> usize {
    find(pgn).expect("Gruppe vorhanden")
}

#[test]
fn find_returns_meta_index() {
    assert_eq!(find(5), Some(0)); // blackboxConfig
    assert_eq!(find(520), Some(3)); // spiPinConfig
    assert_eq!(find(9999), None);
    assert_eq!(find(0), None);
    for (i, meta) in PG_META.iter().enumerate() {
        assert_eq!(find(meta.pgn), Some(i), "pgn {}", meta.pgn);
    }
}

#[test]
fn pg_ram_layout() {
    assert_eq!(core::mem::align_of::<PgRam>(), 4);
    assert_eq!(core::mem::size_of::<PgRam>(), PG_RAM_SIZE);
}

#[test]
fn new_starts_reset_or_unported() {
    let cfg = Config::new();
    let blackbox = idx_of(5);
    assert_eq!(cfg.state(blackbox), PgState::Reset);
    assert_eq!(
        cfg.bytes(blackbox),
        &[0, 0, 0, 0, 2, 0, 0, 0, 0xff, 5, 0, 0]
    );
    let spi = idx_of(520);
    assert_eq!(cfg.state(spi), PgState::Unported);
    assert!(cfg.bytes(spi).iter().all(|&b| b == 0));
    let mixers = idx_of(21);
    assert_eq!(cfg.state(mixers), PgState::Reset);
    assert!(cfg.bytes(mixers).iter().all(|&b| b == 0));
    assert!(!cfg.is_dirty());
}

#[test]
fn load_single_correct_shorter_and_longer() {
    let idx = idx_of(5); // blackboxConfig, Version 4, 12 Byte
    let mut cfg = Config::new();

    assert!(cfg.load(idx, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12], 4));
    assert_eq!(cfg.bytes(idx), &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    assert_eq!(cfg.state(idx), PgState::Loaded);
    assert!(!cfg.is_dirty());

    // Kürzer: Anfang übernehmen, Rest bleibt Standard (Template).
    assert!(cfg.load(idx, &[1, 2, 3, 4, 5], 4));
    assert_eq!(cfg.bytes(idx), &[1, 2, 3, 4, 5, 0, 0, 0, 0xff, 5, 0, 0]);
    assert_eq!(cfg.state(idx), PgState::Loaded);
    assert!(!cfg.is_dirty());

    // Länger: abschneiden.
    let long: Vec<u8> = (0..20u8).collect();
    assert!(cfg.load(idx, &long, 4));
    assert_eq!(cfg.bytes(idx), &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    assert_eq!(cfg.state(idx), PgState::Loaded);
}

#[test]
fn load_single_wrong_version_keeps_defaults() {
    let idx = idx_of(5);
    let mut cfg = Config::new();
    assert!(!cfg.load(idx, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12], 3));
    assert_eq!(cfg.bytes(idx), &[0, 0, 0, 0, 2, 0, 0, 0, 0xff, 5, 0, 0]);
    assert_eq!(cfg.state(idx), PgState::Reset);
}

#[test]
fn load_array_correct_and_wrong_size() {
    let idx = idx_of(520); // spiPinConfig, Version 1, 3 * 5 = 15 Byte
    let mut cfg = Config::new();

    let data: Vec<u8> = (0..15u8).collect();
    assert!(cfg.load(idx, &data, 1));
    assert_eq!(cfg.bytes(idx), &data[..]);
    assert_eq!(cfg.state(idx), PgState::Loaded);
    assert!(!cfg.is_dirty());

    // Kürzer: Array mit anderer Grösse wird verworfen, Nullen (Function).
    assert!(!cfg.load(idx, &data[..14], 1));
    assert!(cfg.bytes(idx).iter().all(|&b| b == 0));
    assert_eq!(cfg.state(idx), PgState::Unported);

    // Länger: ebenfalls verworfen.
    let longer: Vec<u8> = (0..16u8).collect();
    assert!(!cfg.load(idx, &longer, 1));
    assert!(cfg.bytes(idx).iter().all(|&b| b == 0));
    assert_eq!(cfg.state(idx), PgState::Unported);

    // Richtige Grösse, falsche Version.
    assert!(!cfg.load(idx, &data, 0));
    assert!(cfg.bytes(idx).iter().all(|&b| b == 0));
    assert_eq!(cfg.state(idx), PgState::Unported);
}

#[test]
fn load_zero_array_wrong_size_keeps_reset() {
    let idx = idx_of(21); // customServoMixers, Version 0, 16 * 7 = 112 Byte
    let mut cfg = Config::new();
    assert!(!cfg.load(idx, &[1u8; 111], 0));
    assert_eq!(cfg.state(idx), PgState::Reset);
    assert!(cfg.bytes(idx).iter().all(|&b| b == 0));
    assert!(!cfg.load(idx, &[1u8; 113], 0));
    assert_eq!(cfg.state(idx), PgState::Reset);
    assert!(cfg.load(idx, &[7u8; 112], 0));
    assert!(cfg.bytes(idx).iter().all(|&b| b == 7));
    assert_eq!(cfg.state(idx), PgState::Loaded);
}

#[test]
fn reset_and_reset_all() {
    let blackbox = idx_of(5);
    let spi = idx_of(520);
    let mut cfg = Config::new();
    assert!(cfg.load(blackbox, &[9; 12], 4));
    assert!(cfg.load(spi, &[8; 15], 1));

    cfg.reset(blackbox);
    assert_eq!(
        cfg.bytes(blackbox),
        &[0, 0, 0, 0, 2, 0, 0, 0, 0xff, 5, 0, 0]
    );
    assert_eq!(cfg.state(blackbox), PgState::Reset);

    cfg.reset(spi);
    assert!(cfg.bytes(spi).iter().all(|&b| b == 0));
    assert_eq!(cfg.state(spi), PgState::Unported);

    cfg.reset_all();
    assert_eq!(cfg.state(blackbox), PgState::Reset);
    assert_eq!(cfg.state(spi), PgState::Unported);
    assert_eq!(
        cfg.bytes(blackbox),
        &[0, 0, 0, 0, 2, 0, 0, 0, 0xff, 5, 0, 0]
    );
}

#[test]
fn typed_access_is_little_endian_and_bounds_checked() {
    let idx = idx_of(5);
    let mut cfg = Config::new();
    assert_eq!(cfg.u32_at(idx, 0), 0);
    assert_eq!(cfg.u16_at(idx, 4), 2);
    assert_eq!(cfg.u8_at(idx, 8), 0xff);

    cfg.set_u32(idx, 0, 0x1234_5678);
    assert_eq!(cfg.bytes(idx)[..4], [0x78, 0x56, 0x34, 0x12]);
    assert_eq!(cfg.u32_at(idx, 0), 0x1234_5678);

    cfg.set_u16(idx, 4, 0xabcd);
    assert_eq!(cfg.bytes(idx)[4..6], [0xcd, 0xab]);
    assert_eq!(cfg.u16_at(idx, 4), 0xabcd);

    cfg.set_u8(idx, 8, 42);
    assert_eq!(cfg.u8_at(idx, 8), 42);

    // Ausserhalb der Gruppe: Lesen 0, Schreiben ohne Wirkung.
    assert_eq!(cfg.u16_at(idx, 11), 0);
    assert_eq!(cfg.u32_at(idx, 10), 0);
    cfg.set_u16(idx, 11, 0x1111);
    cfg.set_u32(idx, 10, 0x2222_2222);
    assert_eq!(cfg.bytes(idx)[11], 0);
}

#[test]
fn bytes_mut_keeps_unported_and_dirty_mark_clean() {
    let spi = idx_of(520);
    let mut cfg = Config::new();
    assert_eq!(cfg.state(spi), PgState::Unported);
    cfg.bytes_mut(spi)[0] = 1;
    assert_eq!(cfg.state(spi), PgState::Unported);
    assert!(cfg.is_dirty());
    cfg.mark_clean();
    assert!(!cfg.is_dirty());

    // Nach einem Load macht eine Änderung dirty, mark_clean hebt das auf.
    assert!(cfg.load(spi, &[3; 15], 1));
    assert!(!cfg.is_dirty());
    cfg.set_u8(spi, 0, 4);
    assert!(cfg.is_dirty());
    cfg.mark_clean();
    assert!(!cfg.is_dirty());
}

#[test]
fn invalid_index_is_safe() {
    let mut cfg = Config::new();
    assert!(cfg.bytes(999).is_empty());
    assert!(cfg.bytes_mut(999).is_empty());
    assert_eq!(cfg.state(999), PgState::Unported);
    assert!(!cfg.load(999, &[1, 2, 3], 0));
    cfg.reset(999);
    assert_eq!(cfg.u8_at(999, 0), 0);
    cfg.set_u8(999, 0, 1);
    assert!(!cfg.is_dirty());
}
