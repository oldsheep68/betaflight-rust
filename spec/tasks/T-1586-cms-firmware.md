+++
id = "T-1586"
title = "OSD-Menü: FC&FIRMWARE und CALIBRATE"
status = "done"
layer = "core"
depends = ["T-1572"]
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/menus/firmware.rs", "crates/bf-cms/tests/menu_firmware.rs"]
context = [
  "ref/betaflight/src/main/cms/cms_menu_firmware.c:58-223",
  "crates/bf-cms/src/menu.rs:232-274",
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
id = "T-1586-1"
level = "host"
command = 'cargo test -p bf-cms --test menu_firmware'
measure = 'Bildschirm nach jedem Schritt, alle Einstellungen nach jeder Taste, Aufträge gegen C'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: FC&FIRMWARE und CALIBRATE

## Ziel
Angaben zur Firmware und die Kalibrierung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
```rust
/// Kopien der Einstellungen, solange das Menü offen ist
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies { … }
/// C: cmsx_menuFirmware, cmsx_menuCalibration, cmsx_menuCalibrateAcc
pub static MENU: Menu;
pub static CALIBRATE_ACC: Menu;
/// C: cmsCalibrateAccMenu
pub fn calibrate_acc(ctx: &mut Ctx, screen: &mut dyn MenuScreen) -> Flow;
```

## Vorgaben
- Tabellen als `pub static X: Menu = Menu { on_enter: Some(enter), …, entries: &[…] }`, eine Zeile je Zeile in C und in derselben Reihenfolge, Texte Zeichen für Zeichen gleich. `OME_END` entfällt.
- Der Wert einer Zeile ist eine Funktion ohne eingefangene Variablen: `Entry::u8("ROLL  P", |c| &mut c.state.pids.p[0], 0, 200, 1)`.
- Kopien heissen wie die Felder der Konfiguration und liegen in `Copies`; `on_enter` liest, `on_exit` schreibt. Feldnamen der Konfiguration: `rg -A200 "pub struct Name" crates/bf-config/src/gen_pg.rs`, Grenzwerte aus C als Zahl mit Kommentar.
- `active_pid_mut(ctx.config)` ist `currentPidProfile`, `ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into())` ist `pidProfiles(pidProfileIndex)`. Beide unterscheiden wie in C.
- Auswahlnamen aus `bf_config::gen_cli::LOOKUP[n]` (`&[&str]`), wo es sie gibt; die Nummer mit `rg -n "<erster Name>" crates/bf-config/src/gen_cli.rs` suchen und die Zählung im Test prüfen.
- Zustand der Kalibrierung aus `Info`; `Kind::Call(…, Some(text))` liefert ihn je Zeichnung, `on_update` ist nicht nötig.
- Texte aus `Info::firmware`, `manufacturer`, `board` als `Kind::Str`.
- `CALIBRATE ACC` startet die Messung und geht mit `Flow::Back` zurück. `sensors`: Gyro Bit 0, ACC Bit 1, BARO Bit 2; mit `bf_io::data::sensors` prüfen.

## Tests
`mod common; use common::*;`. `Bench::walk` läuft mit zufälligen Tasten durch ein Menü und vergleicht nach jedem Schritt.
- `Info::firmware` im Test auf `["BTFL", "2026.12.2", "NOREVISION", "SITL"]` setzen (`Bench::info`, `read_info` lässt das Feld stehen)
- 3000 Tasten auf 30 x 16, 1500 auf 21 x 8. Rechts auf GYRO, ACC und BARO startet in C eine echte Messung: `ask.calibrate_…` gegen `gyroIsCalibrationComplete`, `accIsCalibrationComplete`, `baroIsCalibrated` vor und nach dem Schritt; danach mit `load_config` abgleichen
- alle Zustände der drei Sensoren mit festen `Info`-Werten ohne C

## Nicht im Umfang
- Ablauf der Kalibrierung

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
