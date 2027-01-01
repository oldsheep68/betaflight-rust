// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c

use crate::board::BoardDefaults;
use crate::gen_defaults::BASE_DEFAULTS;
use crate::gen_pg::{PgMeta, ResetKind, PG_META, PG_RAM_SIZE};
use bf_common::crc::{fnv_update, FNV_OFFSET_BASIS};

/// C: src/main/pg/pg.h:61
/// Speicherabbild aller Parametergruppen, in der Reihenfolge von `PG_META`.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug)]
pub struct PgRam {
    pub bytes: [u8; PG_RAM_SIZE],
}

/// C: src/main/pg/pg.c:47
/// Zustand einer Gruppe. `Unported`: die Reset-Funktion fehlt und
/// nichts wurde geladen (die Gruppe enthält nur Nullen).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PgState {
    Reset,
    Loaded,
    Unported,
}

/// C: src/main/pg/pg.c:47
/// Grösse einer Gruppe in Bytes (`count * elem_size`).
const fn group_size(meta: &PgMeta) -> usize {
    (meta.count as usize) * (meta.elem_size as usize)
}

/// C: src/main/pg/pg.c:42
/// Bereich der Gruppe im `PgRam`, falls `idx` gültig ist.
fn group_range(meta: &PgMeta) -> Option<core::ops::Range<usize>> {
    let start = meta.offset as usize;
    let end = start.checked_add(group_size(meta))?;
    Some(start..end)
}

/// C: src/main/pg/pg.c:32
/// Index der Gruppe mit der PGN, oder `None`, wenn es sie nicht gibt.
pub fn find(pgn: u16) -> Option<usize> {
    PG_META.iter().position(|meta| meta.pgn == pgn)
}

/// C: src/main/pg/pg.c:47
/// Konfiguration: `PgRam` plus je Gruppe Zustand und fnv-Hash des
/// zuletzt geladenen (oder zurückgesetzten bzw. als sauber markierten)
/// Zustands.
pub struct Config {
    ram: PgRam,
    states: [PgState; 98],
    hashes: [u32; 98],
    board: Option<&'static BoardDefaults>,
}

/// C: src/main/pg/pg.c:47 (`pgReset` / `pgResetFn_*`)
/// Standardwerte einer Gruppe in `out` schreiben: Vorlage, Nullen
/// oder Eintrag aus `BASE_DEFAULTS`, danach die Patches des Boards
/// für diese PGN in Listenreihenfolge (auch für Vorlagen- und
/// Nullgruppen). Patches, die über das Gruppenende reichen,
/// werden ganz übersprungen. `out` muss die Gruppen­grösse
/// haben. `false`, wenn es keinen Standardwert gibt; `out`
/// bleibt dann unverändert.
fn fill_default(board: Option<&'static BoardDefaults>, idx: usize, out: &mut [u8]) -> bool {
    let Some(meta) = PG_META.get(idx) else {
        return false;
    };
    let size = group_size(meta);
    if out.len() != size {
        return false;
    }
    let base: &[u8] = match meta.reset {
        ResetKind::Template(template) => template,
        ResetKind::Zero => &[],
        ResetKind::Function => {
            if board.is_none() {
                return false;
            }
            let Some(entry) = BASE_DEFAULTS
                .iter()
                .find(|(pgn, _)| *pgn == meta.pgn)
                .map(|(_, entry)| entry)
            else {
                return false;
            };
            entry
        }
    };
    out.fill(0);
    let take = base.len().min(size);
    if let Some(dst) = out.get_mut(..take) {
        if let Some(src) = base.get(..take) {
            dst.copy_from_slice(src);
        }
    }
    if let Some(board) = board {
        for patch in board.patches {
            if patch.pgn != meta.pgn {
                continue;
            }
            let start = patch.offset as usize;
            if start > size || patch.bytes.len() > size - start {
                continue;
            }
            if let Some(dst) = out.get_mut(start..start + patch.bytes.len()) {
                if let Some(src) = patch.bytes.get(..) {
                    dst.copy_from_slice(src);
                }
            }
        }
    }
    true
}

impl Default for Config {
    /// C: src/main/pg/pg.c:105
    fn default() -> Self {
        Self::new()
    }
}

/// `osdConfig` ohne `osd_use_quick_menu` und `osd_show_spec_prearm` (C: src/main/osd/osd.h:415-420): So speichert das
/// Original auf dem F411. Die Felder dahinter liegen dort zwei Bytes weiter vorn.
const OSD_PGN: u16 = 501;
const OSD_SHORT_LEN: usize = 120;
const OSD_GAP: core::ops::Range<usize> = 115..117;
/// Letztes Byte der kurzen Fassung ist Füllung.
const OSD_SHORT_USED: usize = 119;

/// Übernimmt die kurze Fassung; die zwei fehlenden Felder behalten ihre Vorgabe.
fn load_short_osd(dst: &mut [u8], src: &[u8]) {
    let head = (dst.get_mut(..OSD_GAP.start), src.get(..OSD_GAP.start));
    if let (Some(dst), Some(src)) = head {
        dst.copy_from_slice(src);
    }
    let tail = (
        dst.get_mut(OSD_GAP.end..OSD_SHORT_USED + OSD_GAP.len()),
        src.get(OSD_GAP.start..OSD_SHORT_USED),
    );
    if let (Some(dst), Some(src)) = tail {
        dst.copy_from_slice(src);
    }
}

impl Config {
    /// C: src/main/pg/pg.c:105
    /// Neue Konfiguration im zurückgesetzten Zustand: Vorlagen kopiert,
    /// Zero-Gruppen und Function-Gruppen null. Die Basis-Hashes
    /// entsprechen diesen Anfangswerten.
    pub const fn new() -> Self {
        let mut ram = PgRam {
            bytes: [0u8; PG_RAM_SIZE],
        };
        let mut states = [PgState::Reset; 98];
        let mut hashes = [0u32; 98];
        let mut idx = 0usize;
        while idx < PG_META.len() {
            let meta = &PG_META[idx];
            let start = meta.offset as usize;
            let size = group_size(meta);
            // fnv über die (noch) Nullen der Gruppe, danach Template einfügen.
            let mut hash = FNV_OFFSET_BASIS;
            let mut j = 0usize;
            while j < size {
                hash = hash.wrapping_mul(16777619);
                hash ^= 0u32;
                j += 1;
            }
            match meta.reset {
                ResetKind::Template(template) => {
                    let mut j = 0usize;
                    while j < template.len() && j < size {
                        ram.bytes[start + j] = template[j];
                        j += 1;
                    }
                    // Hash über die tatsächlichen Anfangswerte neu berechnen.
                    hash = FNV_OFFSET_BASIS;
                    j = 0;
                    while j < size {
                        hash = hash.wrapping_mul(16777619);
                        hash ^= ram.bytes[start + j] as u32;
                        j += 1;
                    }
                    states[idx] = PgState::Reset;
                }
                ResetKind::Zero => {
                    states[idx] = PgState::Reset;
                }
                ResetKind::Function => {
                    states[idx] = PgState::Unported;
                }
            }
            hashes[idx] = hash;
            idx += 1;
        }
        Config {
            ram,
            states,
            hashes,
            board: None,
        }
    }

    /// Übernimmt Werte und Zustände einer anderen Konfiguration, ohne Kopie auf dem Stapel.
    pub fn copy_from(&mut self, other: &Self) {
        self.ram.bytes.copy_from_slice(&other.ram.bytes);
        self.states = other.states;
        self.hashes = other.hashes;
        self.board = other.board;
    }

    /// C: src/main/pg/pg.c:105 (`pgResetAll`)
    /// Konfiguration für ein Board: alle Gruppen zurückgesetzt mit
    /// den Board-Standardwerten (Vorlage bzw. Grundtabelle, danach
    /// die Patches des Boards). Die Basis-Hashes entsprechen den
    /// Anfangswerten, also ist die Konfiguration nicht `dirty`.
    pub fn with_board(board: &'static BoardDefaults) -> Self {
        let mut cfg = Self::new();
        cfg.board = Some(board);
        cfg.reset_all();
        cfg.mark_clean();
        cfg
    }

    /// C: src/main/pg/pg.c:47 (`pgReset` / `pgResetFn_*`)
    /// Standardwerte der Gruppe nach `out` schreiben. `false` bei
    /// ungültigem Index, fehlendem Standardwert (kein Board und
    /// `Function` bzw. kein Eintrag in `BASE_DEFAULTS`) oder
    /// `out` kürzer als die Gruppe; `out` bleibt dann unverändert.
    pub fn default_bytes(&self, idx: usize, out: &mut [u8]) -> bool {
        let Some(meta) = PG_META.get(idx) else {
            return false;
        };
        let size = group_size(meta);
        if out.len() < size {
            return false;
        }
        let Some(head) = out.get_mut(..size) else {
            return false;
        };
        fill_default(self.board, idx, head)
    }

    /// C: src/main/pg/pg.c:47
    /// Gruppe zurücksetzen: Standardwerte einsetzen (mit Board auch
    /// `Function`-Gruppen aus `BASE_DEFAULTS`, danach die Patches).
    /// Fehlt der Standardwert, bleiben Nullen und Zustand
    /// `Unported`; sonst `Reset`. Der Basis-Hash bleibt unverändert.
    pub fn reset(&mut self, idx: usize) {
        let Some(meta) = PG_META.get(idx) else {
            return;
        };
        let Some(range) = group_range(meta) else {
            return;
        };
        let board = self.board;
        let mut defaulted = false;
        if let Some(bytes) = self.ram.bytes.get_mut(range) {
            bytes.fill(0);
            defaulted = fill_default(board, idx, bytes);
        }
        if let Some(state) = self.states.get_mut(idx) {
            *state = if defaulted {
                PgState::Reset
            } else {
                PgState::Unported
            };
        }
    }

    /// C: src/main/pg/pg.c:105
    /// Alle Gruppen zurücksetzen.
    pub fn reset_all(&mut self) {
        for idx in 0..PG_META.len() {
            self.reset(idx);
        }
    }

    /// C: src/main/pg/pg.c:76
    /// Gruppe laden. Zuerst zurücksetzen. Falsche Version oder
    /// Array mit anderer Grösse: `false`, Standardwerte bleiben.
    /// Einzelgruppe kürzer: Anfang übernehmen, Rest Standard, `true`.
    /// Länger: abschneiden, `true`. Erfolgreicher Load setzt den
    /// Basis-Hash über alle Bytes der Gruppe.
    pub fn load(&mut self, idx: usize, data: &[u8], version: u8) -> bool {
        let Some(meta) = PG_META.get(idx) else {
            return false;
        };
        self.reset(idx);
        if version != meta.version {
            return false;
        }
        let size = group_size(meta);
        if meta.count > 1 && data.len() != size {
            return false;
        }
        let take = data.len().min(size);
        if let Some(range) = group_range(meta) {
            if let Some(bytes) = self.ram.bytes.get_mut(range) {
                if meta.pgn == OSD_PGN && data.len() == OSD_SHORT_LEN {
                    load_short_osd(bytes, data);
                } else if let (Some(dst), Some(src)) = (bytes.get_mut(..take), data.get(..take)) {
                    dst.copy_from_slice(src);
                }
            }
        }
        if let Some(state) = self.states.get_mut(idx) {
            *state = PgState::Loaded;
        }
        let hash = fnv_update(FNV_OFFSET_BASIS, self.bytes(idx));
        if let Some(slot) = self.hashes.get_mut(idx) {
            *slot = hash;
        }
        true
    }

    /// C: src/main/pg/pg.c:42
    /// Bytes der Gruppe. Ungültiger Index: leeres Slice.
    pub fn bytes(&self, idx: usize) -> &[u8] {
        let Some(meta) = PG_META.get(idx) else {
            return &[];
        };
        let Some(range) = group_range(meta) else {
            return &[];
        };
        self.ram.bytes.get(range).unwrap_or(&[])
    }

    /// C: src/main/pg/pg.c:42
    /// Bytes der Gruppe zum Schreiben. Der Zustand bleibt unverändert
    /// (insbesondere bleibt `Unported` erhalten).
    pub fn bytes_mut(&mut self, idx: usize) -> &mut [u8] {
        let Some(meta) = PG_META.get(idx) else {
            return &mut [];
        };
        let Some(range) = group_range(meta) else {
            return &mut [];
        };
        self.ram.bytes.get_mut(range).unwrap_or(&mut [])
    }

    /// C: src/main/pg/pg.c:47
    /// Zustand der Gruppe. Ungültiger Index: `Unported`.
    pub fn state(&self, idx: usize) -> PgState {
        self.states.get(idx).copied().unwrap_or(PgState::Unported)
    }

    /// C: src/main/config/config_eeprom.c:501
    /// `true`, wenn der Hash der aktuellen Bytes einer Gruppe vom
    /// Basis-Hash (zuletzt geladen bzw. markiert) abweicht.
    pub fn is_dirty(&self) -> bool {
        for idx in 0..PG_META.len() {
            let Some(baseline) = self.hashes.get(idx) else {
                continue;
            };
            if fnv_update(FNV_OFFSET_BASIS, self.bytes(idx)) != *baseline {
                return true;
            }
        }
        false
    }

    /// C: src/main/config/config_eeprom.c:445
    /// Basis-Hashes auf die aktuellen Bytes setzen.
    pub fn mark_clean(&mut self) {
        for idx in 0..PG_META.len() {
            let hash = fnv_update(FNV_OFFSET_BASIS, self.bytes(idx));
            if let Some(slot) = self.hashes.get_mut(idx) {
                *slot = hash;
            }
        }
    }

    /// C: src/main/pg/pg.c:42
    /// `u8` an Offset `off` in der Gruppe. Ausserhalb: `0`.
    pub fn u8_at(&self, idx: usize, off: usize) -> u8 {
        self.bytes(idx).get(off).copied().unwrap_or(0)
    }

    /// C: src/main/pg/pg.c:42
    /// `u16` little-endian an Offset `off` in der Gruppe.
    /// Ausserhalb: `0`.
    pub fn u16_at(&self, idx: usize, off: usize) -> u16 {
        let Some(bytes) = self.bytes(idx).get(off..off.saturating_add(2)) else {
            return 0;
        };
        if bytes.len() == 2 {
            u16::from_le_bytes([bytes[0], bytes[1]])
        } else {
            0
        }
    }

    /// C: src/main/pg/pg.c:42
    /// `u32` little-endian an Offset `off` in der Gruppe.
    /// Ausserhalb: `0`.
    pub fn u32_at(&self, idx: usize, off: usize) -> u32 {
        let Some(bytes) = self.bytes(idx).get(off..off.saturating_add(4)) else {
            return 0;
        };
        if bytes.len() == 4 {
            u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
        } else {
            0
        }
    }

    /// C: src/main/pg/pg.c:42
    /// `u8` an Offset `off` in der Gruppe schreiben. Ausserhalb: nichts.
    pub fn set_u8(&mut self, idx: usize, off: usize, value: u8) {
        if let Some(byte) = self.bytes_mut(idx).get_mut(off) {
            *byte = value;
        }
    }

    /// C: src/main/pg/pg.c:42
    /// `u16` little-endian an Offset `off` in der Gruppe schreiben.
    /// Ausserhalb: nichts.
    pub fn set_u16(&mut self, idx: usize, off: usize, value: u16) {
        if let Some(dst) = self.bytes_mut(idx).get_mut(off..off.saturating_add(2)) {
            if dst.len() == 2 {
                dst.copy_from_slice(&value.to_le_bytes());
            }
        }
    }

    /// C: src/main/pg/pg.c:42
    /// `u32` little-endian an Offset `off` in der Gruppe schreiben.
    /// Ausserhalb: nichts.
    pub fn set_u32(&mut self, idx: usize, off: usize, value: u32) {
        if let Some(dst) = self.bytes_mut(idx).get_mut(off..off.saturating_add(4)) {
            if dst.len() == 4 {
                dst.copy_from_slice(&value.to_le_bytes());
            }
        }
    }

    /// C: src/main/pg/pg.c:42
    /// Alias für `set_u8`.
    pub fn set_u8_at(&mut self, idx: usize, off: usize, value: u8) {
        self.set_u8(idx, off, value);
    }

    /// C: src/main/pg/pg.c:42
    /// Alias für `set_u16`.
    pub fn set_u16_at(&mut self, idx: usize, off: usize, value: u16) {
        self.set_u16(idx, off, value);
    }

    /// C: src/main/pg/pg.c:42
    /// Alias für `set_u32`.
    pub fn set_u32_at(&mut self, idx: usize, off: usize, value: u32) {
        self.set_u32(idx, off, value);
    }
}

const _: Config = Config::new();
