// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c

/// C: src/main/pg/pg.c:47 (`pgReset` / `pgResetFn_*`)
/// Board-spezifische Änderung eines Standardwertes: `bytes` ab
/// `offset` in der Gruppe `pgn` überschreiben.
pub struct Patch {
    pub pgn: u16,
    pub offset: u16,
    pub bytes: &'static [u8],
}

/// C: src/main/pg/pg.c:47 (`pgReset` / `pgResetFn_*`)
/// Standardwerte eines Boards: Name und Änderungen (Patches) in
/// Reihenfolge. Spätere Patches überschreiben frühere.
pub struct BoardDefaults {
    pub name: &'static str,
    pub patches: &'static [Patch],
}
