+++
id = "T-1592"
title = "OSD-Menü: OSD, Elemente, Timer, Alarme"
status = "done"
layer = "core"
depends = ["T-1572"]
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/menus/osd.rs", "crates/bf-cms/tests/menu_osd.rs"]
context = [
  "ref/betaflight/src/main/cms/cms_menu_osd.c:60-76",
  "ref/betaflight/src/main/cms/cms_menu_osd.c:77-200",
  "ref/betaflight/src/main/cms/cms_menu_osd.c:206-438",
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
id = "T-1592-1"
level = "host"
command = 'cargo test -p bf-cms --test menu_osd'
measure = 'Bildschirm nach jedem Schritt, alle Einstellungen nach jeder Taste, Aufträge gegen C'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: OSD, Elemente, Timer, Alarme

## Ziel
Welche Elemente das OSD zeigt, Timer und Alarme.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
```rust
/// Kopien der Einstellungen, solange das Menü offen ist
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies { … }
/// C: cmsx_menuOsd, menuOsdActiveElems, menuTimers, menuAlarms
pub static MENU: Menu;
pub static ACTIVE: Menu;
pub static TIMERS: Menu;
pub static ALARMS: Menu;
```

## Vorgaben
- Tabellen als `pub static X: Menu = Menu { on_enter: Some(enter), …, entries: &[…] }`, eine Zeile je Zeile in C und in derselben Reihenfolge, Texte Zeichen für Zeichen gleich. `OME_END` entfällt.
- Der Wert einer Zeile ist eine Funktion ohne eingefangene Variablen: `Entry::u8("ROLL  P", |c| &mut c.state.pids.p[0], 0, 200, 1)`.
- Kopien heissen wie die Felder der Konfiguration und liegen in `Copies`; `on_enter` liest, `on_exit` schreibt. Feldnamen der Konfiguration: `rg -A200 "pub struct Name" crates/bf-config/src/gen_pg.rs`, Grenzwerte aus C als Zahl mit Kommentar.
- `active_pid_mut(ctx.config)` ist `currentPidProfile`, `ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into())` ist `pidProfiles(pidProfileIndex)`. Beide unterscheiden wie in C.
- Auswahlnamen aus `bf_config::gen_cli::LOOKUP[n]` (`&[&str]`), wo es sie gibt; die Nummer mit `rg -n "<erster Name>" crates/bf-config/src/gen_cli.rs` suchen und die Zählung im Test prüfen.
- `Entry::new("RSSI", Kind::Visible(|c| &mut c.state.osd.item_pos[item::RSSI as usize]))`; Nummern aus `bf_io::osd::item`. Alle Zeilen ausser `USE_GPS_LAP_TIMER` und `ENABLE_FLIGHT_PLAN`; die Kerntemperatur nur mit `has_core_sensor`. `ENABLE_OSD_CUSTOM_TEXT`: prüfe mit `b.c_row()`, ob C die Zeile hat.
- `Copies` hat ein Feld von `item::COUNT` Zahlen; dafür `Default` von Hand, wenn die Ableitung nicht geht.
- Beim Verlassen der Elemente `ask.osd_elements = true`.
- Timer: `OSD_TIMER_SRC`, `OSD_TIMER_PRECISION`, `OSD_TIMER_ALARM` sind je 4, 4 und 8 Bit.
- Profil: beim Verlassen `OsdConfig::osdProfileIndex` schreiben, wenn es höchstens 3 ist, und `ask.osd_profile`.
- `INVERT`, `BRT BLACK`, `BRT WHITE` nur mit `has_max7456`; bei Änderung alle drei Werte in `DisplayPortProfileMax7456` schreiben und `ctx.clear(screen)`.
- Hintergrund immer laden: `C-FIX(F-102)`; bei Änderung sofort schreiben und `screen.background(…)`.

## Tests
`mod common; use common::*;`. `Bench::walk` läuft mit zufälligen Tasten durch ein Menü und vergleicht nach jedem Schritt.
- alle vier Menüs je 4000 Tasten auf 30 x 16; Elemente zusätzlich 3000 auf 53 x 20; Startlagen zufällig, Timerquelle 0..=4, Genauigkeit 0..=2
- Zahl der Zeilen im Elementemenü gegen C: mit Ab bis zur letzten Seite

## Nicht im Umfang
- Zeichnen der Elemente

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
