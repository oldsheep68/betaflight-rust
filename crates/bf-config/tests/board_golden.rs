// SPDX-License-Identifier: GPL-3.0-or-later
// Tests für T-512: Boardtabelle gegen das vom C-Original nach
// vollständigem Löschen geschriebene Abbild (Golden).

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::pg::{find, Config};

static GOLDEN: &[u8] = include_bytes!("../../../spec/contracts/golden/jhef405pro-config.bin");

// Laufzeitwerte des C-Originals: (PGN, Offset, Standardwert, Abbildwert).
// Diese sieben Bytes ändert das C-Original zur Laufzeit; sie stehen
// nicht in der Boardtabelle und müssen daher abweichen.
const RUNTIME_DEVIATIONS: &[(u16, u16, u8, u8)] = &[
    (10, 31, 0, 1),
    (18, 14, 0, 1),
    (18, 17, 0, 3),
    (18, 18, 0, 177),
    (19, 1, 0, 4),
    (19, 2, 64, 69),
    (510, 3, 1, 0),
];

fn u16_le(bytes: &[u8], pos: usize) -> u16 {
    u16::from_le_bytes([
        *bytes.get(pos).expect("Header-Byte"),
        *bytes.get(pos + 1).expect("Header-Byte"),
    ])
}

#[test]
fn jhef405pro_matches_golden_except_runtime_values() {
    let cfg = Config::with_board(&JHEF405PRO);
    let mut pos = 2usize;
    let mut records = 0usize;
    let mut deviations: Vec<(u16, u16, u8, u8)> = Vec::new();
    while pos < GOLDEN.len() {
        let total_len = u16_le(GOLDEN, pos) as usize;
        if total_len == 0 {
            break;
        }
        assert!(total_len >= 6, "Datensatzlänge {total_len} < 6");
        assert!(
            pos + total_len <= GOLDEN.len(),
            "Datensatz bei {pos} läuft über das Abbild hinaus"
        );
        let pgn = u16_le(GOLDEN, pos + 2);
        let data = GOLDEN
            .get(pos + 6..pos + total_len)
            .expect("Datensatzdaten");
        let idx = find(pgn).expect("PGN im Abbild ist bekannt");
        let expected = cfg.bytes(idx);
        assert_eq!(
            data.len(),
            expected.len(),
            "PGN {pgn}: Abbildlänge {} != Gruppenlänge {}",
            data.len(),
            expected.len()
        );
        for offset in 0..data.len() {
            let standard = *expected.get(offset).expect("Standardwert");
            let image = *data.get(offset).expect("Abbildwert");
            if standard != image {
                deviations.push((pgn, offset as u16, standard, image));
            }
        }
        pos += total_len;
        records += 1;
    }
    assert_eq!(records, 91, "91 Datensätze im Abbild");
    deviations.sort();
    let mut allowed: Vec<(u16, u16, u8, u8)> = RUNTIME_DEVIATIONS.to_vec();
    allowed.sort();
    assert_eq!(
        deviations, allowed,
        "Abweichungen nur die sieben Laufzeitwerte (Standard → Abbild)"
    );
}
