+++
id = "T-1594"
title = "OSD-Menü: PID und SIMPLIFIED TUNING"
status = "done"
layer = "core"
depends = ["T-1572"]
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/menus/pids.rs", "crates/bf-cms/tests/menu_pids.rs", "crates/bf-cms/src/menus/simplified.rs"]
context = [
  "ref/betaflight/src/main/cms/cms_menu_imu.c:136-232",
  "ref/betaflight/src/main/cms/cms_menu_imu.c:234-372",
  "crates/bf-config/src/simplified.rs:222-227",
  "crates/bf-cms/src/menus/imu.rs:6-15",
  "crates/bf-cms/src/menus/mod.rs:64-71",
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
id = "T-1594-1"
level = "host"
command = 'cargo test -p bf-cms --test menu_pids'
measure = 'Bildschirm nach jedem Schritt, alle Einstellungen nach jeder Taste, Aufträge gegen C'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: PID und SIMPLIFIED TUNING

## Ziel
PID-Werte und die vereinfachten Regler.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
```rust
/// Kopien der Einstellungen, solange das Menü offen ist
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies { … }
/// C: cmsx_menuPid; in simplified.rs: cmsx_menuSimplifiedTuning
pub static MENU: Menu;
```

## Vorgaben
- Tabellen als `pub static X: Menu = Menu { on_enter: Some(enter), …, entries: &[…] }`, eine Zeile je Zeile in C und in derselben Reihenfolge, Texte Zeichen für Zeichen gleich. `OME_END` entfällt.
- Der Wert einer Zeile ist eine Funktion ohne eingefangene Variablen: `Entry::u8("ROLL  P", |c| &mut c.state.pids.p[0], 0, 200, 1)`.
- Kopien heissen wie die Felder der Konfiguration und liegen in `Copies`; `on_enter` liest, `on_exit` schreibt. Feldnamen der Konfiguration: `rg -A200 "pub struct Name" crates/bf-config/src/gen_pg.rs`, Grenzwerte aus C als Zahl mit Kommentar.
- `active_pid_mut(ctx.config)` ist `currentPidProfile`, `ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into())` ist `pidProfiles(pidProfileIndex)`. Beide unterscheiden wie in C.
- Auswahlnamen aus `bf_config::gen_cli::LOOKUP[n]` (`&[&str]`), wo es sie gibt; die Nummer mit `rg -n "<erster Name>" crates/bf-config/src/gen_cli.rs` suchen und die Zählung im Test prüfen.
- `simplified.rs` gehört ebenfalls dazu: `menus/simplified.rs` mit `Copies` und `MENU`.
- PID: Überschrift mit `Kind::Label(Some(…))` und `profile_name`; der Name kommt aus `active_pid`, die Nummer aus `state.imu.pid`. Beim Verlassen `ask.pid_init = true`.
- SIMPLIFIED TUNING: nur bei einer Änderung schreiben, dann `bf_config::simplified::apply` für das aktive Profil und `GyroConfig`. Beide liegen in `config`: Profil kopieren, rechnen, zurückschreiben.
- `lookupTableSimplifiedTuningPidsMode` ist `LOOKUP[44]`.

## Tests
`mod common; use common::*;`. `Bench::walk` läuft mit zufälligen Tasten durch ein Menü und vergleicht nach jedem Schritt.
- beide Menüs je 5000 Tasten auf 30 x 16, `simplified_pids_mode` 0, 1, 2, Startwerte der PID zufällig, Regler 0..=200
- aktives Profil bleibt 0, weil `state.imu.pid` von aussen nicht zu setzen ist; andere Profile prüft T-1598


## Nicht im Umfang
- Rechnung der vereinfachten Regler

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
