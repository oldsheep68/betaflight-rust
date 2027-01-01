// SPDX-License-Identifier: GPL-3.0-or-later
// Tests für T-150: Golden-Abbild laden und bytegleich schreiben,
// beschädigte Abbilder ablehnen.

use bf_config::eeprom::{check, load, save, Invalid, SaveError};
use bf_config::pg::Config;
use bf_hal_api::storage::Storage;

#[derive(Debug, PartialEq)]
enum StorageError {
    Misaligned,
    OutOfBounds,
    NotErased,
}

/// Speicher im RAM: `begin` löscht auf 0xFF, Schreiben auf ein
/// nicht gelöschtes Wort ist ein Fehler.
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

fn golden() -> Vec<u8> {
    for path in [
        "spec/contracts/golden/f405-config.bin",
        "../../spec/contracts/golden/f405-config.bin",
        "../spec/contracts/golden/f405-config.bin",
    ] {
        if let Ok(data) = std::fs::read(path) {
            assert_eq!(data.len(), 16384);
            return data;
        }
    }
    panic!("Golden-Abbild nicht gefunden")
}

#[test]
fn roundtrip() {
    let img = golden();
    assert_eq!(check(&img), Ok(4760));

    let mut cfg = Config::new();
    assert_eq!(load(&img, &mut cfg), Ok(true));
    assert!(!cfg.is_dirty());

    // Gelöschter Speicher ist ungültig, also wird geschrieben.
    let mut st = RamStorage::erased(16384);
    assert_eq!(save(&mut st, &mut cfg), Ok(true));
    assert_eq!(&st.image()[..4760], &img[..4760]);

    // Gültiges Abbild und unveränderter Zustand: nichts schreiben.
    assert_eq!(save(&mut st, &mut cfg), Ok(false));
    assert_eq!(&st.image()[..4760], &img[..4760]);

    // Änderung in einer Gruppe: Schreiben, CRC stimmt wieder.
    let mut idx = 0usize;
    while idx < 98 && cfg.bytes(idx).is_empty() {
        idx += 1;
    }
    cfg.set_u8(idx, 0, cfg.u8_at(idx, 0).wrapping_add(1));
    assert!(cfg.is_dirty());
    assert_eq!(save(&mut st, &mut cfg), Ok(true));
    assert_eq!(check(st.image()), Ok(4760));
    assert_ne!(&st.image()[..4760], &img[..4760]);
}

#[test]
fn corrupt() {
    let img = golden();

    assert_eq!(check(&img), Ok(4760));
    let mut bad_version = img.clone();
    bad_version[0] = 177;
    assert_eq!(check(&bad_version), Err(Invalid::Version(177)));
    let mut bad_magic = img.clone();
    bad_magic[1] = 0x00;
    assert_eq!(check(&bad_magic), Err(Invalid::Magic));

    // Deterministischer Zufallsgenerator.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545F4914F6CDD1D)
        }
        fn usize(&mut self, bound: usize) -> usize {
            (self.next() % bound as u64) as usize
        }
        fn byte(&mut self) -> u8 {
            (self.next() % 256) as u8
        }
    }

    let mut rng = Rng(1);
    let mut exceptions = 0usize;
    for _ in 0..100_000 {
        let mut mutated = img.clone();
        let changes = 1 + rng.usize(8);
        for _ in 0..changes {
            let pos = rng.usize(4760);
            let mut value = rng.byte();
            if value == mutated[pos] {
                value = value.wrapping_add(1);
            }
            mutated[pos] = value;
        }
        if check(&mutated).is_ok() {
            exceptions += 1;
        }
    }
    assert!(exceptions <= 10, "CRC-Kollisionen: {exceptions}");

    // Jedes gekürzte Abbild wird abgelehnt.
    for len in 0..4760 {
        assert!(check(&img[..len]).is_err(), "Länge {len} akzeptiert");
    }
    // load lehnt beschädigte Abbilder ebenfalls ab.
    let mut bad_crc = img.clone();
    bad_crc[4758] ^= 0x01;
    let mut cfg = Config::new();
    assert_eq!(load(&bad_crc, &mut cfg), Err(Invalid::Crc));
    assert!(matches!(
        save(&mut RamStorage::erased(16), &mut cfg),
        Err(SaveError::Storage(_)) | Err(SaveError::Verify)
    ));
}

/// Datensätze eines Abbilds, im Test selbst gelesen: (pgn, Daten) und Ende der Daten.
fn records(img: &[u8]) -> (Vec<(u16, Vec<u8>)>, usize) {
    let (mut pos, mut out) = (2, Vec::new());
    loop {
        let size = u16::from_le_bytes([img[pos], img[pos + 1]]) as usize;
        if size == 0 {
            return (out, pos + 4);
        }
        let pgn = u16::from_le_bytes([img[pos + 2], img[pos + 3]]);
        out.push((pgn, img[pos + 6..pos + size].to_vec()));
        pos += size;
    }
}

/// Je eine Gruppe ohne Reset-Funktion fehlt: Sie wird weggelassen, alle anderen
/// bleiben gleich, und das letzte Wort wird bei jeder Restlänge mit 0 aufgefüllt.
#[test]
fn unported_groups_are_omitted_and_last_word_is_padded() {
    let (all, _) = records(&golden());
    let mut remainders = [false; 4];
    for (idx, meta) in bf_config::gen_pg::PG_META.iter().enumerate() {
        if !matches!(meta.reset, bf_config::gen_pg::ResetKind::Function) {
            continue;
        }
        let mut cfg = Config::new();
        assert_eq!(load(&golden(), &mut cfg), Ok(true));
        cfg.reset(idx);
        let mut st = RamStorage::erased(16384);
        assert_eq!(save(&mut st, &mut cfg), Ok(true));

        let (got, end) = records(st.image());
        let want: Vec<_> = all
            .iter()
            .filter(|(pgn, _)| *pgn != meta.pgn)
            .cloned()
            .collect();
        assert_eq!(got, want);
        assert_eq!(check(st.image()), Ok(end));
        let word_end = end.next_multiple_of(4);
        assert!(st.image()[end..word_end].iter().all(|&b| b == 0));
        assert!(st.image()[word_end..].iter().all(|&b| b == 0xFF));
        remainders[end % 4] = true;

        let mut again = Config::new();
        assert_eq!(load(st.image(), &mut again), Ok(false));
    }
    assert_eq!(remainders, [true; 4], "nicht jede Restlänge geprüft");
}

/// C: `config_streamer_finish` sperrt den Speicher auch nach einem Schreibfehler.
#[test]
fn storage_is_locked_after_write_error() {
    struct Failing {
        begins: u32,
        finishes: u32,
    }
    impl Storage for Failing {
        type Error = ();
        fn image(&self) -> &[u8] {
            &[]
        }
        fn begin(&mut self) -> Result<(), ()> {
            self.begins += 1;
            Ok(())
        }
        fn write_word(&mut self, offset: usize, _word: u32) -> Result<(), ()> {
            if offset == 8 {
                Err(())
            } else {
                Ok(())
            }
        }
        fn finish(&mut self) -> Result<(), ()> {
            self.finishes += 1;
            Ok(())
        }
    }
    let mut st = Failing {
        begins: 0,
        finishes: 0,
    };
    let result = save(&mut st, &mut Config::new());
    assert_eq!(result, Err(SaveError::Storage(())));
    assert_eq!((st.begins, st.finishes), (3, 3));
}
