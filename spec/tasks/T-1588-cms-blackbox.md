+++
id = "T-1588"
title = "OSD-Menü: BLACKBOX"
status = "done"
layer = "core"
depends = ["T-1572"]
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/menus/blackbox.rs", "crates/bf-cms/tests/menu_blackbox.rs"]
context = [
  "ref/betaflight/src/main/cms/cms_menu_blackbox.c:66-320",
  "crates/bf-cms/src/menu.rs:232-289",
  "crates/bf-cms/src/menu.rs:24-38",
  "crates/bf-cms/src/menu.rs:51-59",
  "crates/bf-cms/src/menu.rs:68-79",
  "crates/bf-cms/src/menu.rs:90-126",
  "crates/bf-cms/src/menu.rs:129-209",
  "crates/bf-cms/src/menu.rs:212-222",
  "crates/bf-cms/src/menus/mod.rs:52-64",
  "crates/bf-cms/tests/common/mod.rs:149-165",
  "crates/bf-cms/tests/common/mod.rs:169-169",
  "crates/bf-cms/tests/common/mod.rs:208-215",
  "crates/bf-cms/tests/common/mod.rs:261-269",
  "crates/bf-cms/tests/common/mod.rs:309-316",
  "crates/bf-cms/tests/common/mod.rs:475-478",
]

[[test]]
id = "T-1588-1"
level = "host"
command = 'cargo test -p bf-cms --test menu_blackbox'
measure = 'Bildschirm nach jedem Schritt, alle Einstellungen nach jeder Taste, Aufträge gegen C'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: BLACKBOX

## Ziel
Gerät, Rate, Speicher und Löschen des Flash.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
```rust
/// Kopien der Einstellungen, solange das Menü offen ist
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies { … }
/// C: cmsx_menuBlackbox mit den beiden Rückfragen
pub static MENU: Menu;
```

## Vorgaben
- Tabellen als `pub static X: Menu = Menu { on_enter: Some(enter), …, entries: &[…] }`, eine Zeile je Zeile in C und in derselben Reihenfolge, Texte Zeichen für Zeichen gleich. `OME_END` entfällt.
- Der Wert einer Zeile ist eine Funktion ohne eingefangene Variablen: `Entry::u8("ROLL  P", |c| &mut c.state.pids.p[0], 0, 200, 1)`.
- Kopien heissen wie die Felder der Konfiguration und liegen in `Copies`; `on_enter` liest, `on_exit` schreibt. Feldnamen der Konfiguration: `rg -A200 "pub struct Name" crates/bf-config/src/gen_pg.rs`, Grenzwerte aus C als Zahl mit Kommentar.
- `active_pid_mut(ctx.config)` ist `currentPidProfile`, `ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into())` ist `pidProfiles(pidProfileIndex)`. Beide unterscheiden wie in C.
- Auswahlnamen aus `bf_config::gen_cli::LOOKUP[n]` (`&[&str]`), wo es sie gibt; die Nummer mit `rg -n "<erster Name>" crates/bf-config/src/gen_cli.rs` suchen und die Zählung im Test prüfen.
- Zustand, belegt und frei einmal in `on_enter` aus `Info::storage` als `Text` in `Copies` ablegen, nach dem Löschen neu.
- `blackboxValidateConfig`: Gerät 1 nur mit `has_flash`, 2 nur mit `has_sdcard`, 3 immer, sonst 0. Gerät nur schreiben, wenn `blackbox_may_edit`.
- `ERASE FLASH` nur mit `has_flash`, `USB MASS STORAGE` nur mit `has_msc` (`only_if`). C wartet beim Löschen; hier Bildschirm löschen, `ERASING FLASH...` in Spalte 5, Zeile 3, `redraw`, `ask.erase_flash = true`, `Flow::Back`. Ohne Flash (`Storage` nicht `Flash`) nur `Flow::Stay`.
- `USB MASS STORAGE`: `msc_ready` → Texte wie in C und `ask.mass_storage = true`, sonst Fehlertext und `Flow::Back`.
- `debugModeNames`: `gen_cli::LOOKUP[24]`.

## Tests
`mod common; use common::*;`. `Bench::walk` läuft mit zufälligen Tasten durch ein Menü und vergleicht nach jedem Schritt.
- 5000 Tasten auf 30 x 16; Startwerte: Gerät 0..=3, Rate 0..=4, `debug_mode` über die ganze Tabelle (lange Namen laufen)
- PID-Frequenz: C liest `pidGetPidFrequency`, in `Info` schon gleich; Text zusätzlich fest für 500, 999, 1000, 1001, 3200, 8000 Hz
- Flash, Karte, Massenspeicher: feste Erwartung ohne C

## Nicht im Umfang
- Flash löschen, Massenspeicher

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
