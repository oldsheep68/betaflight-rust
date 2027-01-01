+++
id = "T-1576"
title = "OSD-Menü: MISC und Kanalanzeige"
status = "done"
layer = "core"
depends = ["T-1572"]
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/menus/misc.rs", "crates/bf-cms/tests/menu_misc.rs"]
context = [
  "ref/betaflight/src/main/cms/cms_menu_misc.c:64-173",
  "crates/bf-cms/src/menu.rs:232-236",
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
id = "T-1576-1"
level = "host"
command = 'cargo test -p bf-cms --test menu_misc'
measure = 'Bildschirm nach jedem Schritt, alle Einstellungen nach jeder Taste, Aufträge gegen C'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: MISC und Kanalanzeige

## Ziel
MISC mit Leerlauf, Kamerawinkel, Crashflip und der Anzeige der Kanäle.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
```rust
/// Kopien der Einstellungen, solange das Menü offen ist
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies { … }
/// C: cmsx_menuMisc, cmsx_menuRcPreview
pub static MENU: Menu;
pub static RC: Menu;
```

## Vorgaben
- Tabellen als `pub static X: Menu = Menu { on_enter: Some(enter), …, entries: &[…] }`, eine Zeile je Zeile in C und in derselben Reihenfolge, Texte Zeichen für Zeichen gleich. `OME_END` entfällt.
- Der Wert einer Zeile ist eine Funktion ohne eingefangene Variablen: `Entry::u8("ROLL  P", |c| &mut c.state.pids.p[0], 0, 200, 1)`.
- Kopien heissen wie die Felder der Konfiguration und liegen in `Copies`; `on_enter` liest, `on_exit` schreibt. Feldnamen der Konfiguration: `rg -A200 "pub struct Name" crates/bf-config/src/gen_pg.rs`, Grenzwerte aus C als Zahl mit Kommentar.
- `active_pid_mut(ctx.config)` ist `currentPidProfile`, `ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into())` ist `pidProfiles(pidProfileIndex)`. Beide unterscheiden wie in C.
- Auswahlnamen aus `bf_config::gen_cli::LOOKUP[n]` (`&[&str]`), wo es sie gibt; die Nummer mit `rg -n "<erster Name>" crates/bf-config/src/gen_cli.rs` suchen und die Zählung im Test prüfen.
- `inhibitSaveMenu()` ist `ctx.no_save = true` in `on_enter`. `on_exit` von `RC` liefert `Flow::Back`, solange BACK nicht gewählt ist; damit bleibt das Menü offen.
- Anzeige in µs: `libm::rintf(500.0 * rc + 1500.0) as i16`; C `lrintf(rcNormToUs(x))`, rundet also zur geraden Zahl.
- `GPS LAP TIMER` entfällt (`USE_GPS_LAP_TIMER` ist auf keinem Board an).

## Tests
`mod common; use common::*;`. `Bench::walk` läuft mit zufälligen Tasten durch ein Menü und vergleicht nach jedem Schritt.
- MISC: 4000 Tasten auf 30 x 16 und 1500 auf 53 x 20, Startwerte zufällig
- RC: `cmsx_menuRcPreview`, 300 Schritte mit neuen Kanälen je Schritt (`Bench::sticks`, dann `paint`), Zeiger bis BACK, `Key::Esc` und `Key::SaveMenu` auf jeder Zeile, Verlassen nur auf BACK

## Nicht im Umfang
- Untermenü GPS LAP TIMER

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
