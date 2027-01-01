+++
id = "T-1598"
title = "OSD-Menü: PROFILE"
status = "done"
layer = "core"
depends = ["T-1594", "T-1595", "T-1596", "T-1597"]
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/menus/imu.rs", "crates/bf-cms/tests/menu_imu.rs"]
context = [
  "ref/betaflight/src/main/cms/cms_menu_imu.c:82-134",
  "ref/betaflight/src/main/cms/cms_menu_imu.c:1043-1084",
  "crates/bf-cms/src/menus/imu.rs:6-15",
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
id = "T-1598-1"
level = "host"
command = 'cargo test -p bf-cms --test menu_imu'
measure = 'Bildschirm nach jedem Schritt, alle Einstellungen nach jeder Taste, Aufträge gegen C'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: PROFILE

## Ziel
Wahl von PID- und Ratenprofil und der Weg in alle Menüs darunter.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
```rust
/// Kopien der Einstellungen, solange das Menü offen ist
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies { … }
/// C: cmsx_menuImu
pub static MENU: Menu;
```

## Vorgaben
- Tabellen als `pub static X: Menu = Menu { on_enter: Some(enter), …, entries: &[…] }`, eine Zeile je Zeile in C und in derselben Reihenfolge, Texte Zeichen für Zeichen gleich. `OME_END` entfällt.
- Der Wert einer Zeile ist eine Funktion ohne eingefangene Variablen: `Entry::u8("ROLL  P", |c| &mut c.state.pids.p[0], 0, 200, 1)`.
- Kopien heissen wie die Felder der Konfiguration und liegen in `Copies`; `on_enter` liest, `on_exit` schreibt. Feldnamen der Konfiguration: `rg -A200 "pub struct Name" crates/bf-config/src/gen_pg.rs`, Grenzwerte aus C als Zahl mit Kommentar.
- `active_pid_mut(ctx.config)` ist `currentPidProfile`, `ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into())` ist `pidProfiles(pidProfileIndex)`. Beide unterscheiden wie in C.
- Auswahlnamen aus `bf_config::gen_cli::LOOKUP[n]` (`&[&str]`), wo es sie gibt; die Nummer mit `rg -n "<erster Name>" crates/bf-config/src/gen_cli.rs` suchen und die Zählung im Test prüfen.
- `Copies` bleibt, wie es ist. Die Namen der Profile mit `Names::Run` und `profile_name`.
- Profil wechseln: `SystemConfig::pidProfileIndex` (nur unter 4) schreiben und `ask.pid_profile = Some(n)`; Raten `activeRateProfile` und `ask.rate_profile`. Bei Änderung und beim Verlassen, wie in C.

## Tests
`mod common; use common::*;`. `Bench::walk` läuft mit zufälligen Tasten durch ein Menü und vergleicht nach jedem Schritt.
- vor jedem Lauf `random_profiles`, zufällige Profilnamen (0 bis 8 Zeichen)
- 20 000 Tasten ab `cmsx_menuImu` durch alle Untermenüs auf 30 x 16, 5000 auf 53 x 20

## Nicht im Umfang
- Neu einrichten nach dem Wechsel

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
