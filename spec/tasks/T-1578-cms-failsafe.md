+++
id = "T-1578"
title = "OSD-Menü: FAILSAFE und RPM LIMIT"
status = "done"
layer = "core"
depends = ["T-1572"]
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/menus/failsafe.rs", "crates/bf-cms/tests/menu_failsafe.rs", "crates/bf-cms/src/menus/rpm_limit.rs"]
context = [
  "ref/betaflight/src/main/cms/cms_menu_failsafe.c:46-91",
  "ref/betaflight/src/main/cms/cms_menu_rpm_limit.c:40-79",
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
id = "T-1578-1"
level = "host"
command = 'cargo test -p bf-cms --test menu_failsafe'
measure = 'Bildschirm nach jedem Schritt, alle Einstellungen nach jeder Taste, Aufträge gegen C'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: FAILSAFE und RPM LIMIT

## Ziel
FAILSAFE und die Drehzahlgrenze.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
```rust
/// Kopien der Einstellungen, solange das Menü offen ist
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies { … }
/// C: cmsx_menuFailsafe; in rpm_limit.rs: cmsx_menuRpmLimit
pub static MENU: Menu;
```

## Vorgaben
- Tabellen als `pub static X: Menu = Menu { on_enter: Some(enter), …, entries: &[…] }`, eine Zeile je Zeile in C und in derselben Reihenfolge, Texte Zeichen für Zeichen gleich. `OME_END` entfällt.
- Der Wert einer Zeile ist eine Funktion ohne eingefangene Variablen: `Entry::u8("ROLL  P", |c| &mut c.state.pids.p[0], 0, 200, 1)`.
- Kopien heissen wie die Felder der Konfiguration und liegen in `Copies`; `on_enter` liest, `on_exit` schreibt. Feldnamen der Konfiguration: `rg -A200 "pub struct Name" crates/bf-config/src/gen_pg.rs`, Grenzwerte aus C als Zahl mit Kommentar.
- `active_pid_mut(ctx.config)` ist `currentPidProfile`, `ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into())` ist `pidProfiles(pidProfileIndex)`. Beide unterscheiden wie in C.
- Auswahlnamen aus `bf_config::gen_cli::LOOKUP[n]` (`&[&str]`), wo es sie gibt; die Nummer mit `rg -n "<erster Name>" crates/bf-config/src/gen_cli.rs` suchen und die Zählung im Test prüfen.
- `rpm_limit.rs` gehört ebenfalls dazu: `menus/rpm_limit.rs` mit `Copies` und `MENU`, gleiche Bauart.
- `GUARD TIME` hat Faktor 100, Grenzen nachrechnen: `PERIOD_RXDATA_RECOVERY / MILLIS_PER_TENTH_SECOND`.
- `SAVE&REBOOT` im Menü RPM LIMIT ist `Kind::Exit(Exit::PopupSaveReboot)`.

## Tests
`mod common; use common::*;`. `Bench::walk` läuft mit zufälligen Tasten durch ein Menü und vergleicht nach jedem Schritt.
- beide Menüs je 4000 Tasten, Startwerte zufällig, Verfahren innerhalb der Tabelle
- MAX RPM ab 65400 zwölfmal Rechts: bleibt bei 65535
- in GPS RESCUE nicht hineingehen: eigene Schleife statt `walk`, die auf dieser Zeile (`b.c_row()`) kein Rechts drückt

## Nicht im Umfang
- GPS RESCUE selbst (T-1590); der Eintrag dorthin steht aber schon da

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
