// SPDX-License-Identifier: GPL-3.0-or-later
// Tests für T-505: Konfiguration mit Boardvorgaben.

use bf_common::crc::crc16_ccitt_update;
use bf_config::board::{BoardDefaults, Patch};
use bf_config::eeprom::{load, save};
use bf_config::gen_defaults::BASE_DEFAULTS;
use bf_config::gen_pg::{ResetKind, PG_META};
use bf_config::pg::{find, Config, PgState};
use bf_hal_api::storage::Storage;

static PATCHES: &[Patch] = &[
    Patch {
        pgn: 18,
        offset: 7,
        bytes: b"F405",
    },
    Patch {
        pgn: 6,
        offset: 8,
        bytes: &[10, 11, 12, 13],
    },
    Patch {
        pgn: 5,
        offset: 0,
        bytes: &[1, 2, 3, 4],
    },
    Patch {
        pgn: 5,
        offset: 2,
        bytes: &[9, 9],
    },
    // Zu lang: 10 + 3 > 12 (Gruppe 5), wird ganz übersprungen.
    Patch {
        pgn: 5,
        offset: 10,
        bytes: &[1, 2, 3],
    },
];

static BOARD: BoardDefaults = BoardDefaults {
    name: "TEST",
    patches: PATCHES,
};

fn idx_of(pgn: u16) -> usize {
    find(pgn).expect("PGN vorhanden")
}

fn base_entry(pgn: u16) -> &'static [u8] {
    BASE_DEFAULTS
        .iter()
        .find(|(entry_pgn, _)| *entry_pgn == pgn)
        .map(|(_, entry)| entry)
        .expect("Eintrag in BASE_DEFAULTS")
}

#[test]
fn with_board_patched() {
    let cfg = Config::with_board(&BOARD);
    for idx in 0..98 {
        assert_ne!(cfg.state(idx), PgState::Unported, "Gruppe {idx} Unported");
    }
    assert!(!cfg.is_dirty());

    let system = idx_of(18);
    assert_eq!(&cfg.bytes(system)[7..11], b"F405");

    let motor = idx_of(6);
    let base = base_entry(6);
    assert_eq!(&cfg.bytes(motor)[8..12], &[10, 11, 12, 13]);
    assert_eq!(&cfg.bytes(motor)[..8], &base[..8]);
    assert_eq!(&cfg.bytes(motor)[12..], &base[12..]);

    let gyro = idx_of(10);
    assert_eq!(cfg.bytes(gyro), base_entry(10));

    let blackbox = idx_of(5);
    assert_eq!(
        cfg.bytes(blackbox),
        &[1, 2, 9, 9, 2, 0, 0, 0, 0xff, 5, 0, 0]
    );
}

#[test]
fn later_patches_overwrite_and_too_long_skipped() {
    let cfg = Config::with_board(&BOARD);
    let blackbox = idx_of(5);
    // Zweiter Patch (Offset 2) überschreibt den ersten.
    assert_eq!(&cfg.bytes(blackbox)[0..4], &[1, 2, 9, 9]);
    // Zu langer Patch ändert kein Byte (Vorlage bleibt).
    assert_eq!(cfg.u8_at(blackbox, 10), 0);
    assert_eq!(cfg.u8_at(blackbox, 11), 0);
}

#[test]
fn reset_restores_board_value() {
    let mut cfg = Config::with_board(&BOARD);
    let system = idx_of(18);
    cfg.set_u8(system, 7, 0x58);
    assert!(cfg.is_dirty());
    cfg.reset(system);
    assert_eq!(cfg.u8_at(system, 7), b'F');
    assert_eq!(cfg.state(system), PgState::Reset);

    let motor = idx_of(6);
    cfg.set_u8(motor, 8, 99);
    assert!(cfg.is_dirty());
    cfg.reset(motor);
    assert_eq!(cfg.u8_at(motor, 8), 10);
}

#[test]
fn default_bytes_behaviour() {
    let mut cfg = Config::with_board(&BOARD);
    let motor = idx_of(6);
    cfg.set_u8(motor, 8, 99);
    let mut out = [0xAAu8; 38];
    assert!(cfg.default_bytes(motor, &mut out));
    let base = base_entry(6);
    assert_eq!(&out[8..12], &[10, 11, 12, 13]);
    assert_eq!(&out[..8], &base[..8]);
    assert_eq!(&out[12..], &base[12..]);

    let plain = Config::new();
    let gyro = idx_of(10);
    let mut out = [0xAAu8; 36];
    assert!(!plain.default_bytes(gyro, &mut out));
    assert_eq!(out, [0xAAu8; 36]);

    let blackbox = idx_of(5);
    let mut out = [0xAAu8; 12];
    assert!(plain.default_bytes(blackbox, &mut out));
    assert_eq!(out, [0, 0, 0, 0, 2, 0, 0, 0, 0xff, 5, 0, 0]);

    let mut short = [0xAAu8; 11];
    assert!(!plain.default_bytes(blackbox, &mut short));
    assert_eq!(short, [0xAAu8; 11]);

    let mut out = [0xAAu8; 12];
    assert!(!plain.default_bytes(999, &mut out));
    assert_eq!(out, [0xAAu8; 12]);
}

#[derive(Debug, PartialEq)]
enum StorageError {
    Misaligned,
    OutOfBounds,
    NotErased,
}

struct RamStorage {
    data: Vec<u8>,
}

impl RamStorage {
    fn erased(size: usize) -> Self {
        Self {
            data: vec![0xFF; size],
        }
    }
}

impl Storage for RamStorage {
    type Error = StorageError;

    fn image(&self) -> &[u8] {
        &self.data
    }

    fn begin(&mut self) -> Result<(), Self::Error> {
        self.data.fill(0xFF);
        Ok(())
    }

    fn write_word(&mut self, offset: usize, word: u32) -> Result<(), Self::Error> {
        if !offset.is_multiple_of(4) {
            return Err(StorageError::Misaligned);
        }
        let Some(end) = offset.checked_add(4) else {
            return Err(StorageError::OutOfBounds);
        };
        let Some(existing) = self.data.get(offset..end) else {
            return Err(StorageError::OutOfBounds);
        };
        if existing.iter().any(|&b| b != 0xFF) {
            return Err(StorageError::NotErased);
        }
        if let Some(slot) = self.data.get_mut(offset..end) {
            slot.copy_from_slice(&word.to_le_bytes());
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

fn record_pghs(img: &[u8]) -> Vec<u16> {
    let mut pos = 2usize;
    let mut out = Vec::new();
    loop {
        let size = u16::from_le_bytes([img[pos], img[pos + 1]]) as usize;
        if size == 0 {
            break;
        }
        out.push(u16::from_le_bytes([img[pos + 2], img[pos + 3]]));
        pos += size;
    }
    out
}

#[test]
fn empty_image_roundtrip() {
    let mut cfg = Config::with_board(&BOARD);
    let mut storage = RamStorage::erased(16384);
    assert_eq!(save(&mut storage, &mut cfg), Ok(true));
    assert_eq!(record_pghs(storage.image()).len(), 98);

    let mut fresh = Config::with_board(&BOARD);
    assert_eq!(load(storage.image(), &mut fresh), Ok(true));
    for idx in 0..98 {
        assert_eq!(fresh.bytes(idx), cfg.bytes(idx), "Gruppe {idx}");
    }
}

// Abbild mit nur einer Gruppe (PGN 5): Kopf, ein Datensatz,
// Abschluss und invertierte CRC wie in `eeprom::write_image`.
fn single_group_image() -> Vec<u8> {
    let mut img = vec![178, 0xBE];
    let mut crc = crc16_ccitt_update(0xFFFF, &img);
    let mut record = Vec::new();
    record.extend_from_slice(&18u16.to_le_bytes());
    record.extend_from_slice(&5u16.to_le_bytes());
    record.push(4);
    record.push(0);
    record.extend_from_slice(&[9u8; 12]);
    crc = crc16_ccitt_update(crc, &record);
    img.extend(record);
    crc = crc16_ccitt_update(crc, &[0, 0]);
    img.extend([0, 0]);
    let inverted = !(((crc & 0xFF) << 8) | (crc >> 8));
    img.extend(inverted.to_le_bytes());
    img
}

static EDGE_PATCHES: &[Patch] = &[
    // Genau bis zum Gruppenende: 10 + 2 == 12 (Gruppe 5).
    Patch {
        pgn: 5,
        offset: 10,
        bytes: &[0xA1, 0xA2],
    },
    // Start am Gruppenende: 12 + 2 > 12, ganz überspringen.
    Patch {
        pgn: 5,
        offset: 12,
        bytes: &[0xFF, 0xFF],
    },
    // Start hinter dem Gruppenende: 13 > 12, ganz überspringen.
    Patch {
        pgn: 5,
        offset: 13,
        bytes: &[0xFF, 0xFF],
    },
    // Genau bis zum Gruppenende: 36 + 2 == 38 (Gruppe 6).
    Patch {
        pgn: 6,
        offset: 36,
        bytes: &[0xB1, 0xB2],
    },
    // Start hinter dem Gruppenende: 39 > 38, ganz überspringen.
    Patch {
        pgn: 6,
        offset: 39,
        bytes: &[0xFF],
    },
    // Genau bis zum Gruppenende: 110 + 2 == 112 (Gruppe 21, Zero).
    Patch {
        pgn: 21,
        offset: 110,
        bytes: &[0xC1, 0xC2],
    },
    // Start hinter dem Gruppenende: 113 > 112, ganz überspringen.
    Patch {
        pgn: 21,
        offset: 113,
        bytes: &[0xFF],
    },
];

static EDGE_BOARD: BoardDefaults = BoardDefaults {
    name: "EDGE",
    patches: EDGE_PATCHES,
};

#[test]
fn patch_ending_exactly_at_group_end_applies() {
    let cfg = Config::with_board(&EDGE_BOARD);
    for idx in 0..98 {
        assert_ne!(cfg.state(idx), PgState::Unported, "Gruppe {idx} Unported");
    }
    assert!(!cfg.is_dirty());

    let blackbox = idx_of(5);
    assert_eq!(
        cfg.bytes(blackbox),
        &[0, 0, 0, 0, 2, 0, 0, 0, 0xff, 5, 0xA1, 0xA2]
    );

    let motor = idx_of(6);
    let mut expected = base_entry(6).to_vec();
    expected[36] = 0xB1;
    expected[37] = 0xB2;
    assert_eq!(cfg.bytes(motor), &expected);

    let mixers = idx_of(21);
    assert_eq!(cfg.bytes(mixers).len(), 112);
    assert!(cfg.bytes(mixers)[..110].iter().all(|&b| b == 0));
    assert_eq!(&cfg.bytes(mixers)[110..], &[0xC1, 0xC2]);
}

#[test]
fn patch_starting_past_group_end_is_skipped() {
    // Patches mit Start >= Gruppenende ändern kein Byte; insbesondere
    // darf `size - start` für Start > size nicht ausgewertet werden.
    let cfg = Config::with_board(&EDGE_BOARD);
    let blackbox = idx_of(5);
    assert_eq!(cfg.u8_at(blackbox, 10), 0xA1);
    assert_eq!(cfg.u8_at(blackbox, 11), 0xA2);

    let mut cfg = cfg;
    cfg.set_u8(blackbox, 11, 0x00);
    cfg.reset(blackbox);
    assert_eq!(cfg.u8_at(blackbox, 11), 0xA2);
    assert_eq!(cfg.state(blackbox), PgState::Reset);
}

#[test]
fn default_bytes_exact_end_and_longer_buffer() {
    let cfg = Config::with_board(&EDGE_BOARD);
    let motor = idx_of(6);
    let mut out = [0xAAu8; 38];
    assert!(cfg.default_bytes(motor, &mut out));
    assert_eq!(&out[36..38], &[0xB1, 0xB2]);
    assert_eq!(&out[..36], &base_entry(6)[..36]);

    // Puffer länger als die Gruppe: nur der Gruppenkopf wird
    // geschrieben, der Rest bleibt unverändert.
    let blackbox = idx_of(5);
    let mut out = [0xAAu8; 13];
    assert!(cfg.default_bytes(blackbox, &mut out));
    assert_eq!(&out[..12], &[0, 0, 0, 0, 2, 0, 0, 0, 0xff, 5, 0xA1, 0xA2]);
    assert_eq!(out[12], 0xAA);
}

#[test]
fn plain_reset_function_stays_unported() {
    let mut cfg = Config::new();
    let gyro = idx_of(10);
    cfg.set_u8(gyro, 0, 0x42);
    cfg.reset(gyro);
    assert_eq!(cfg.state(gyro), PgState::Unported);
    assert_eq!(cfg.bytes(gyro).len(), 36);
    assert!(cfg.bytes(gyro).iter().all(|&b| b == 0));

    let blackbox = idx_of(5);
    cfg.reset(blackbox);
    assert_eq!(cfg.state(blackbox), PgState::Reset);
    assert_eq!(
        cfg.bytes(blackbox),
        &[0, 0, 0, 0, 2, 0, 0, 0, 0xff, 5, 0, 0]
    );

    let mixers = idx_of(21);
    cfg.reset(mixers);
    assert_eq!(cfg.state(mixers), PgState::Reset);
    assert_eq!(cfg.bytes(mixers).len(), 112);
    assert!(cfg.bytes(mixers).iter().all(|&b| b == 0));

    cfg.reset(999);
    assert_eq!(cfg.state(999), PgState::Unported);
}

#[test]
fn single_group_image_keeps_board_defaults() {
    let img = single_group_image();
    assert_eq!(record_pghs(&img), vec![5]);
    let blackbox = idx_of(5);

    let mut cfg = Config::with_board(&BOARD);
    assert_eq!(load(&img, &mut cfg), Ok(false));
    assert_eq!(cfg.bytes(blackbox), &[9u8; 12]);
    assert_eq!(cfg.state(blackbox), PgState::Loaded);

    let expected = Config::with_board(&BOARD);
    for idx in 0..98 {
        if idx == blackbox {
            continue;
        }
        assert_eq!(cfg.bytes(idx), expected.bytes(idx), "Gruppe {idx}");
        assert_eq!(cfg.state(idx), PgState::Reset, "Gruppe {idx}");
    }
}

fn meta_of(pgn: u16) -> &'static bf_config::gen_pg::PgMeta {
    PG_META.get(idx_of(pgn)).expect("PGN vorhanden")
}

fn group_size(meta: &bf_config::gen_pg::PgMeta) -> usize {
    (meta.count as usize) * (meta.elem_size as usize)
}

/// Erwartete Bytes ohne Patches: Vorlage (auf die Gruppen­grösse
/// gekürzt, Rest Nullen), Nullen oder `BASE_DEFAULTS`-Eintrag.
fn expected_without_patches(idx: usize) -> Vec<u8> {
    let meta = PG_META.get(idx).expect("Index gültig");
    let size = group_size(meta);
    match meta.reset {
        ResetKind::Template(template) => {
            let mut out = vec![0u8; size];
            let take = template.len().min(size);
            out[..take].copy_from_slice(&template[..take]);
            out
        }
        ResetKind::Zero => vec![0u8; size],
        ResetKind::Function => base_entry(meta.pgn).to_vec(),
    }
}

static EMPTY_BOARD: BoardDefaults = BoardDefaults {
    name: "EMPTY",
    patches: &[],
};

#[test]
fn empty_board_matches_base_defaults_for_all_groups() {
    let cfg = Config::with_board(&EMPTY_BOARD);
    assert!(!cfg.is_dirty());
    for idx in 0..98 {
        assert_eq!(cfg.state(idx), PgState::Reset, "Gruppe {idx}");
        assert_eq!(
            cfg.bytes(idx),
            &expected_without_patches(idx)[..],
            "Gruppe {idx}"
        );
    }
}

#[test]
fn default_bytes_without_board_for_all_groups() {
    let cfg = Config::new();
    for (idx, meta) in PG_META.iter().enumerate() {
        let size = group_size(meta);
        let mut out = vec![0xAAu8; size];
        if matches!(meta.reset, ResetKind::Function) {
            assert!(
                !cfg.default_bytes(idx, &mut out),
                "Function-Gruppe {idx} ohne Board muss false sein"
            );
            assert_eq!(
                out,
                vec![0xAAu8; size],
                "out bei Function-Gruppe {idx} unverändert"
            );
        } else {
            assert!(
                cfg.default_bytes(idx, &mut out),
                "Gruppe {idx} muss true sein"
            );
            assert_eq!(out, expected_without_patches(idx), "Gruppe {idx}");
        }
    }
    // Index-Grenze: 98 ist der erste ungültige Index.
    let mut out = [0xAAu8; 4];
    assert!(!cfg.default_bytes(98, &mut out));
    assert_eq!(out, [0xAAu8; 4]);
    // Leerer Puffer ist kürzer als jede Gruppe.
    let mut empty: [u8; 0] = [];
    assert!(!cfg.default_bytes(idx_of(5), &mut empty));
}

#[test]
fn default_bytes_with_board_matches_config_for_all_groups() {
    let cfg = Config::with_board(&BOARD);
    for (idx, meta) in PG_META.iter().enumerate() {
        let size = group_size(meta);
        // Genau Gruppen­grösse.
        let mut out = vec![0xAAu8; size];
        assert!(
            cfg.default_bytes(idx, &mut out),
            "Gruppe {idx} muss true sein"
        );
        assert_eq!(out, cfg.bytes(idx), "Gruppe {idx}");
        // Ein Byte länger: nur der Gruppenkopf wird geschrieben.
        let mut longer = vec![0xAAu8; size + 1];
        assert!(
            cfg.default_bytes(idx, &mut longer),
            "Gruppe {idx} muss true sein"
        );
        assert_eq!(&longer[..size], cfg.bytes(idx), "Gruppe {idx}");
        assert_eq!(longer[size], 0xAA, "Schwanz bei Gruppe {idx} unverändert");
        // Ein Byte kürzer: false und unverändert.
        let mut short = vec![0xAAu8; size - 1];
        assert!(
            !cfg.default_bytes(idx, &mut short),
            "Gruppe {idx} kurz muss false sein"
        );
        assert_eq!(
            short,
            vec![0xAAu8; size - 1],
            "kurzer Puffer bei Gruppe {idx} unverändert"
        );
    }
}

static BOUNDARY_PATCHES: &[Patch] = &[
    // Übel: Länge 2 bei Rest 1 (Offset 37, Gruppe 6, Grösse 38) -> ganz überspringen.
    Patch {
        pgn: 6,
        offset: 37,
        bytes: &[0xEE, 0xEE],
    },
    // Genau das letzte Byte (37 + 1 == 38).
    Patch {
        pgn: 6,
        offset: 37,
        bytes: &[0x77],
    },
    // Start am Gruppenende (38), Länge 1 -> überspringen.
    Patch {
        pgn: 6,
        offset: 38,
        bytes: &[0xEE],
    },
    // Ganze Gruppe (0 + 12 == 12).
    Patch {
        pgn: 5,
        offset: 0,
        bytes: &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
    },
    // Leerer Patch am Gruppenende (12).
    Patch {
        pgn: 5,
        offset: 12,
        bytes: &[],
    },
    // Zero-Gruppe (21, Grösse 112): erstes und letztes Byte.
    Patch {
        pgn: 21,
        offset: 0,
        bytes: &[0xD1],
    },
    Patch {
        pgn: 21,
        offset: 111,
        bytes: &[0xD2],
    },
    // Function-Gruppe (10): erstes Byte gepatcht, überlanger Patch am Ende überspringen.
    Patch {
        pgn: 10,
        offset: 0,
        bytes: &[0xFF],
    },
    Patch {
        pgn: 10,
        offset: 36,
        bytes: &[0xEE, 0xEE],
    },
    // Unbekannte PGN: trifft keine Gruppe.
    Patch {
        pgn: 9999,
        offset: 0,
        bytes: &[0xFF, 0xFF],
    },
];

static BOUNDARY_BOARD: BoardDefaults = BoardDefaults {
    name: "BOUNDARY",
    patches: BOUNDARY_PATCHES,
};

#[test]
fn boundary_patches_exact_end_and_overflow() {
    let cfg = Config::with_board(&BOUNDARY_BOARD);
    assert!(!cfg.is_dirty());

    let blackbox = idx_of(5);
    assert_eq!(
        cfg.bytes(blackbox),
        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]
    );
    let mut out = [0xAAu8; 12];
    assert!(cfg.default_bytes(blackbox, &mut out));
    assert_eq!(out, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);

    let motor = idx_of(6);
    let base = base_entry(6);
    assert_eq!(cfg.u8_at(motor, 36), base[36]);
    assert_eq!(cfg.u8_at(motor, 37), 0x77);
    let mut out = [0xAAu8; 38];
    assert!(cfg.default_bytes(motor, &mut out));
    assert_eq!(out[37], 0x77);
    assert_eq!(&out[..37], &base[..37]);

    let mixers = idx_of(21);
    assert_eq!(cfg.u8_at(mixers, 0), 0xD1);
    assert_eq!(cfg.u8_at(mixers, 111), 0xD2);
    assert!(cfg.bytes(mixers)[1..111].iter().all(|&b| b == 0));

    let gyro = idx_of(10);
    assert_eq!(cfg.u8_at(gyro, 0), 0xFF);
    assert_eq!(&cfg.bytes(gyro)[1..], &base_entry(10)[1..]);
}

#[test]
fn reset_all_restores_all_board_values() {
    let mut cfg = Config::with_board(&BOUNDARY_BOARD);
    for idx in 0..98 {
        let other = if cfg.u8_at(idx, 0) == 0xAB {
            0x55
        } else {
            0xAB
        };
        cfg.set_u8(idx, 0, other);
    }
    assert!(cfg.is_dirty());
    cfg.reset_all();
    let expected = Config::with_board(&BOUNDARY_BOARD);
    assert!(!cfg.is_dirty());
    for idx in 0..98 {
        assert_eq!(cfg.state(idx), PgState::Reset, "Gruppe {idx}");
        assert_eq!(cfg.bytes(idx), expected.bytes(idx), "Gruppe {idx}");
    }
    cfg.reset(98);
    assert_eq!(cfg.state(98), PgState::Unported);
}

#[test]
fn load_with_board_keeps_board_values_in_rest() {
    let mut cfg = Config::with_board(&BOARD);
    let motor = idx_of(6);
    let version = meta_of(6).version;
    // Einzelgruppe kürzer: Anfang übernehmen, Rest Boardwerte (inkl. Pins).
    assert!(cfg.load(motor, &[0x55], version));
    assert_eq!(cfg.state(motor), PgState::Loaded);
    assert_eq!(cfg.u8_at(motor, 0), 0x55);
    assert_eq!(&cfg.bytes(motor)[1..8], &base_entry(6)[1..8]);
    assert_eq!(&cfg.bytes(motor)[8..12], &[10, 11, 12, 13]);
    assert_eq!(&cfg.bytes(motor)[12..], &base_entry(6)[12..]);

    // Einzelgruppe länger: abschneiden.
    let long_data = [0x42u8; 39];
    assert!(cfg.load(motor, &long_data, version));
    assert_eq!(cfg.bytes(motor), &[0x42u8; 38]);

    // Falsche Version: false, Boardwerte bleiben (Reset zuerst).
    let mut cfg2 = Config::with_board(&BOARD);
    assert!(!cfg2.load(motor, &[0x55], version.wrapping_add(1)));
    assert_eq!(cfg2.bytes(motor), Config::with_board(&BOARD).bytes(motor));
    assert_eq!(cfg2.state(motor), PgState::Reset);

    // count > 1 mit anderer Grösse (kürzer und länger): false, Boardwerte bleiben.
    let mut cfg3 = Config::with_board(&BOUNDARY_BOARD);
    let mixers = idx_of(21);
    let version21 = meta_of(21).version;
    assert!(!cfg3.load(mixers, &[1, 2, 3, 4, 5], version21));
    assert_eq!(
        cfg3.bytes(mixers),
        Config::with_board(&BOUNDARY_BOARD).bytes(mixers)
    );
    let long21 = vec![0x99u8; 113];
    assert!(!cfg3.load(mixers, &long21, version21));
    assert_eq!(
        cfg3.bytes(mixers),
        Config::with_board(&BOUNDARY_BOARD).bytes(mixers)
    );
    // Exakte Grösse: true.
    let exact21 = vec![0x99u8; 112];
    assert!(cfg3.load(mixers, &exact21, version21));
    assert_eq!(cfg3.state(mixers), PgState::Loaded);
    assert_eq!(cfg3.bytes(mixers), &exact21[..]);
}
