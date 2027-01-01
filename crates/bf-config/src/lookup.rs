// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/settings.c (`lookupTables`, `lookupOverclock`)

//! Auswahllisten der Einstellungen, mit den Abweichungen je Chip. `gen_cli` gilt für den STM32F405.

use crate::gen_cli::LOOKUP;

/// Nummer von `TABLE_OVERCLOCK`
const OVERCLOCK: usize = 40;
/// C: `ENABLE_OVERCLOCK_108_MHZ`, `ENABLE_OVERCLOCK_120_MHZ` (src/platform/STM32/include/platform/platform.h:290)
const OVERCLOCK_F411: &[&str] = &["OFF", "108MHZ", "120MHZ"];

/// Namen zu einer Auswahlliste des eingestellten Chips.
pub fn lookup(table: usize) -> Option<&'static [&'static str]> {
    lookup_for(cfg!(feature = "stm32f411"), table)
}

/// Wie [`lookup`], mit dem Chip als Angabe.
pub fn lookup_for(f411: bool, table: usize) -> Option<&'static [&'static str]> {
    if f411 && table == OVERCLOCK {
        return Some(OVERCLOCK_F411);
    }
    LOOKUP.get(table).copied()
}
