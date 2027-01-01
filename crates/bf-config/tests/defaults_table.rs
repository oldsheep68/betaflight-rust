// SPDX-License-Identifier: GPL-3.0-or-later
// Tests für T-500: neutrale Standardwerte (BASE_DEFAULTS).

use bf_config::gen_defaults::BASE_DEFAULTS;
use bf_config::gen_pg::{ResetKind, PG_META};
use bf_config::pg::find;

fn entry(pgn: u16) -> &'static [u8] {
    BASE_DEFAULTS
        .iter()
        .find(|(candidate, _)| *candidate == pgn)
        .map(|(_, bytes)| *bytes)
        .expect("PGN muss in BASE_DEFAULTS stehen")
}

#[test]
fn defaults_table_has_49_sorted_unique_entries() {
    assert_eq!(BASE_DEFAULTS.len(), 49);
    for pair in BASE_DEFAULTS.windows(2) {
        assert!(
            pair[0].0 < pair[1].0,
            "PGN muss aufsteigend und eindeutig sein: {} < {}",
            pair[0].0,
            pair[1].0
        );
    }
}

#[test]
fn defaults_table_entries_match_pg_meta() {
    for (pgn, bytes) in BASE_DEFAULTS {
        let idx = find(*pgn).expect("PGN muss in PG_META stehen");
        let meta = &PG_META[idx];
        assert_eq!(meta.pgn, *pgn);
        assert!(
            matches!(meta.reset, ResetKind::Function),
            "PGN {pgn} muss ResetKind::Function haben"
        );
        assert_eq!(
            bytes.len(),
            (meta.count as usize) * (meta.elem_size as usize),
            "PGN {pgn}: Länge muss count * elem_size sein"
        );
    }
}

#[test]
fn defaults_table_gyro_and_serial_values() {
    let gyro = entry(10);
    assert_eq!(gyro.len(), 36);
    assert_eq!(&gyro[4..6], &[0xfa, 0x00]);
    assert_eq!(&gyro[22..24], &[0x9e, 0x07]);
    assert_eq!(entry(13), &[0x64, 0x00, 0x52, 0x00]);
}

#[test]
fn defaults_table_total_byte_count_matches_function_groups() {
    let total: usize = BASE_DEFAULTS.iter().map(|(_, bytes)| bytes.len()).sum();
    let expected: usize = PG_META
        .iter()
        .filter(|meta| matches!(meta.reset, ResetKind::Function))
        .map(|meta| (meta.count as usize) * (meta.elem_size as usize))
        .sum();
    assert_eq!(total, expected);
}
