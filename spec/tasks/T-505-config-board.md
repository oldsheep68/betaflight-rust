+++
id = "T-505"
title = "Konfiguration mit Boardvorgaben"
status = "done"
layer = "core"
depends = ["T-500"]
requirements = ["REQ-CFG-005"]
targets = []
paths = ["crates/bf-config/src/board.rs", "crates/bf-config/src/pg.rs", "crates/bf-config/tests/board.rs"]
context = [
  "crates/bf-config/src/pg.rs:1-215",
  "crates/bf-config/src/gen_pg.rs:1-20",
  "crates/bf-config/tests/eeprom.rs:1-62",
  "crates/bf-config/src/eeprom.rs",
]

[[test]]
id = "T-505-T1"
level = "host"
command = 'cargo test -p bf-config'
measure = 'Fälle nach der Liste unter Vorgaben; alle vorhandenen Tests unverändert'
expect = 'alle bestanden'
verifies = ["REQ-CFG-005"]
+++

# Konfiguration mit Boardvorgaben

## Ziel
Eine Konfiguration kennt ihr Board. Zurücksetzen liefert dann für alle 98 Gruppen die richtigen Standardwerte: Vorlage oder Grundtabelle, danach die Änderungen des Boards.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// board.rs
/// Schreibt `bytes` ab `offset` in die Gruppe `pgn`.
pub struct Patch { pub pgn: u16, pub offset: u16, pub bytes: &'static [u8] }
pub struct BoardDefaults { pub name: &'static str, pub patches: &'static [Patch] }

// pg.rs
impl Config {
    pub fn with_board(board: &'static BoardDefaults) -> Self;   // alles zurückgesetzt, is_dirty() == false
    /// Standardwerte der Gruppe nach `out`. false: unbekannt (kein Board und Reset-Funktion), Index ungültig
    /// oder `out` kürzer als die Gruppe; `out` bleibt dann unverändert.
    pub fn default_bytes(&self, idx: usize, out: &mut [u8]) -> bool;
}
```

## Vorgaben
- `Config` bekommt ein Feld `board: Option<&'static BoardDefaults>`. `Config::new()` bleibt `const` und verhält sich genau wie bisher (`board: None`, 49 Gruppen `Unported`). Vorhandene Tests nicht ändern.
- Quelle der Standardwerte mit Board: `ResetKind::Template` → Vorlage; `Zero` → Nullen; `Function` → Eintrag aus `gen_defaults::BASE_DEFAULTS`. Danach alle `patches` dieser PGN in der Reihenfolge der Liste. **Patches gelten auch für Vorlagen- und Nullgruppen.**
- `reset(idx)` benutzt dieselbe Quelle; der Zustand ist mit Board immer `Reset`, nie `Unported`. Fehlt wider Erwarten ein Eintrag in `BASE_DEFAULTS`, bleibt es bei Nullen und `Unported`.
- `load` bleibt gleich: erst `reset`, dann Daten darüber. Dadurch behalten zu kurze Datensätze die Boardwerte im Rest.
- Patches, die über das Ende der Gruppe reichen, werden ganz übersprungen.
- Keine zweite Kopie der Logik: `reset` und `default_bytes` benutzen eine gemeinsame private Funktion.
- Tests mit einem kleinen eigenen `static BOARD` (Patches: Gruppe 18 Offset 7 `F405`; Gruppe 6 Offset 8 vier Pins; zwei überlappende Patches in Gruppe 5; ein zu langer Patch):
  1. `with_board`: keine Gruppe `Unported`, `is_dirty()` false, Inhalt der gepatchten Gruppen, Gruppe 10 gleich `BASE_DEFAULTS`
  2. spätere Patches überschreiben frühere; der zu lange Patch ändert kein Byte
  3. Wert ändern → `is_dirty()`; `reset(idx)` stellt den Boardwert wieder her
  4. `default_bytes` bei geändertem Wert liefert weiter den Standardwert; mit `Config::new()` für Gruppe 10 `false`, für Gruppe 5 die Vorlage; zu kurzer Puffer `false` und unverändert
  5. leeres Abbild: `eeprom::save` schreibt 98 Gruppen; `eeprom::load` in eine neue Konfiguration liest sie gleich zurück, Ergebnis `Ok(true)`
  6. Abbild mit nur einer Gruppe: `load` liefert `Ok(false)`, die übrigen 97 haben die Boardwerte

## Nicht im Umfang
- Boardtabellen erzeugen (T-512)
- CLI (T-515)

## Fertig wenn
- Alle Tests bestanden
