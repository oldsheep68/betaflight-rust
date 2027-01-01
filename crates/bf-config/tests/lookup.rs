// SPDX-License-Identifier: GPL-3.0-or-later
//! Auswahllisten je Chip.
use bf_config::gen_cli::{Mode, CLI_VALUES, LOOKUP};
use bf_config::lookup::lookup_for;

#[test]
fn overclock_names_follow_the_chip() {
    let value = CLI_VALUES.iter().find(|v| v.name == "cpu_overclock");
    let Some(Mode::Lookup { table }) = value.map(|v| &v.mode) else {
        panic!("cpu_overclock ist keine Auswahl");
    };
    let table = usize::from(*table);
    assert_eq!(
        lookup_for(true, table).unwrap(),
        ["OFF", "108MHZ", "120MHZ"]
    );
    assert_eq!(lookup_for(false, table).unwrap()[1], "192MHZ");
    for i in (0..LOOKUP.len()).filter(|&i| i != table) {
        assert_eq!(lookup_for(true, i), lookup_for(false, i));
    }
    assert!(lookup_for(true, LOOKUP.len()).is_none());
}
