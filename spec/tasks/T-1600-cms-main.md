+++
id = "T-1600"
title = "OSD-Menü: Hauptmenü, Schnellmenü, Speichern, ganzer Baum"
status = "done"
layer = "core"
depends = ["T-1574", "T-1576", "T-1578", "T-1580", "T-1582", "T-1584", "T-1586", "T-1588", "T-1590", "T-1592", "T-1598"]
requirements = ["REQ-CMS-001"]
targets = []
paths = ["crates/bf-cms/src/menus/main.rs", "crates/bf-cms/tests/menu_main.rs", "crates/bf-cms/src/menus/quick.rs", "crates/bf-cms/src/menus/save_exit.rs", "crates/bf-cms/src/menus/vtx.rs"]
context = [
  "ref/betaflight/src/main/cms/cms_menu_main.c:62-245",
  "ref/betaflight/src/main/cms/cms_menu_quick.c:44-126",
  "ref/betaflight/src/main/cms/cms_menu_saveexit.c:30-86",
  "ref/betaflight/src/main/cms/cms_menu_vtx_common.c:42-93",
  "crates/bf-cms/src/menu.rs:232-255",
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
id = "T-1600-1"
level = "host"
command = 'cargo test -p bf-cms --test menu_main'
measure = 'Bildschirm nach jedem Schritt, alle Einstellungen nach jeder Taste, Aufträge gegen C; ganzer Baum über die Knüppel'
expect = 'gleich'
verifies = ["REQ-CMS-001"]
+++

# OSD-Menü: Hauptmenü, Schnellmenü, Speichern, ganzer Baum

## Ziel
Hauptmenü, FEATURES, Hinweis beim Öffnen, Schnellmenü, SAVE/EXIT. Danach ist das Menü vollständig bis auf die Videosender.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `Text`, `Display` und `Screen` stehen auch in `bf_cms`. Das Vergleichsprogramm enthält die Berichtigungen F-097 bis F-103 aus `spec/c-findings.md` schon.

## Schnittstelle
```rust
// menus/main.rs
pub static MENU: Menu; pub static FEATURES: Menu; pub static POPUP: Menu;
// menus/quick.rs, menus/save_exit.rs, menus/vtx.rs
pub static quick::MENU: Menu; pub static save_exit::NORMAL: Menu; pub static save_exit::REBOOT: Menu; pub static vtx::ERROR: Menu;
/// C: getSaveExitMenu
pub fn save_exit::choose(ctx: &Ctx) -> &'static Menu;
/// C: cmsSelectVtx
pub fn vtx::select(ctx: &mut Ctx, screen: &mut dyn MenuScreen) -> Flow;
```

## Vorgaben
- `quick.rs`, `save_exit.rs` und `vtx.rs` gehören ebenfalls dazu.
- POPUP: C baut die Zeilen beim Öffnen. Hier feste Zeilen mit `only_if` auf zwei Merker in `Copies`, die `on_enter` von `MENU` setzt (`acc_needed` mit ACC-Sensor, `used_mah`); öffnen, wenn einer gesetzt ist. Die Zeilen bleiben stehen, auch wenn die Kalibrierung fertig ist.
- `RESTORE %5d MAH`: Zeile mit `label`; Wert aus `StatsConfig::stats_mah_used`. Rechts: `ask.restore_mah = Some(wert)`, Wert auf 0, `Flow::Exit(Exit::Leave)`.
- Zustand der Kalibrierung: `REQUIRED`, `  ACTIVE`, `COMPLETE`.
- Schnellmenü: ganze Kopien von Raten- und Akkuprofil, beim Verlassen zurück, dann `ask.pid_init`.
- `choose`: `Info::reboot_required || ask.reboot_required`.
- `vtx::select` öffnet hier immer `ERROR` mit `VTX NOT RESPONDING` und `OR NOT CONFIGURED`. Die Menüs der Sender folgen in einer eigenen Gruppe; dort steht auch, wie `Info` den Sender nennt.
- VTX im Schnellmenü und in FEATURES ist `Entry::call`.

## Tests
`Bench::new` mit `osd_use_quick_menu` 0 und 1. Damit C keinen Sender findet: `VtxSettingsConfig::vtx_type` und `vtx_uart` auf 0, sonst `fc.write("vtxDevice", core::ptr::null_mut::<c_void>())` (Name in `ref/betaflight/src/main/drivers/vtx_common.c` prüfen).
- 30 000 Tasten ab `cmsx_menuMain` durch den ganzen Baum, 15 000 ab `cmsx_menuQuick`, auf 30 x 16; je 5000 auf 53 x 20 und 21 x 8. CALIBRATE auslassen: auf GYRO, BARO und START CALIBRATION kein Rechts
- 4000 Durchläufe nur mit Knüppeln (`sticks`, `step`): öffnen, Wert ändern, speichern, wieder öffnen; Zähler für Speichern und Neustart gleich C
- POPUP: `accHasBeenCalibrated` falsch (`accZero_values_calibrationCompleted` 0) und `stats_mah_used` 850 ; `hasUsedMAh` verlangt dazu `isBatteryContinueEnabled`, `getBatteryState() == BATTERY_OK` und eine Zellenspannung unter `vbatfullcellvoltage` (Statiken in `sensors/battery.c` mit `fc.write` setzen); der Test beginnt mit `assert!(info.used_mah)`

## Nicht im Umfang
- Menüs der Videosender; Aufträge ausführen

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-cms --all-targets -- -D warnings` ohne Meldung
