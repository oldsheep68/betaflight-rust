+++
id = "T-1340"
title = "OSD: Namen, Betriebsart und einfache Texte"
status = "done"
layer = "core"
depends = ["T-1330"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/labels.rs", "crates/bf-io/tests/osd_labels.rs"]
context = [
  "ref/betaflight/src/main/osd/osd_elements.c:925-934",
  "ref/betaflight/src/main/osd/osd_elements.c:783-789",
  "ref/betaflight/src/main/osd/osd_elements.c:772-779",
  "ref/betaflight/src/main/osd/osd_elements.c:994-1001",
  "ref/betaflight/src/main/osd/osd_elements.c:1083-1090",
  "ref/betaflight/src/main/osd/osd_elements.c:1093-1097",
  "ref/betaflight/src/main/osd/osd_elements.c:1101-1108",
  "ref/betaflight/src/main/osd/osd_elements.c:1110-1117",
  "ref/betaflight/src/main/osd/osd_elements.c:1121-1130",
  "ref/betaflight/src/main/osd/osd_elements.c:1066-1069",
  "ref/betaflight/src/main/osd/osd_elements.c:1071-1074",
  "ref/betaflight/src/main/osd/osd_elements.c:1076-1081",
  "ref/betaflight/src/main/osd/osd_elements.c:1173-1227",
  "ref/betaflight/src/main/osd/osd_elements.c:1229-1234",
  "ref/betaflight/src/main/osd/osd_elements.c:1237-1242",
  "ref/betaflight/src/main/osd/osd_elements.c:1581-1597",
  "ref/betaflight/src/main/osd/osd_elements.c:1796-1799",
  "ref/betaflight/src/main/osd/osd_elements.c:1801-1804",
  "ref/betaflight/src/main/osd/osd_elements.c:1806-1809",
  "ref/betaflight/src/main/osd/osd_elements.c:1811-1814",
  "ref/betaflight/src/main/osd/osd_elements.c:1976-1979",
  "ref/betaflight/src/main/osd/osd_elements.c:2043-2046",
  "ref/betaflight/src/main/osd/osd_elements.c:937-940",
  "ref/betaflight/src/main/osd/osd_elements.c:504-512",
  "ref/betaflight/src/main/osd/osd_elements.c:515-541",
  "crates/bf-io/src/osd/mod.rs:28-131",
  "crates/bf-io/src/osd/mod.rs:377-470",
  "crates/bf-io/src/osd/mod.rs:489-505",
  "crates/bf-io/src/osd/mod.rs:649-716",
  "crates/bf-io/src/osd/format.rs",
  "crates/bf-io/src/data.rs:14-27",
  "ref/betaflight/src/main/fc/rc_modes.h:31-88",
  "crates/bf-io/tests/common/osd.rs:23-54",
  "crates/bf-io/tests/common/osd.rs:237-290",
]

[[test]]
id = "T-1340-1"
level = "host"
command = 'cargo test -p bf-io --test osd_labels'
measure = 'alle Elemente der Gruppe gegen C für 2000 Zustände'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Namen, Betriebsart und einfache Texte

## Ziel
Zeichnet Texte, die nur einen Zustand oder Namen zeigen: Betriebsart, Profile, Meldungen, Uhr, Testwerte.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.

## Schnittstelle
```rust
/// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
pub fn draw(e: &mut Element, input: &Input);
```
```rust
/// Hintergrund: `CRAFT_NAME`, `PILOT_NAME`
pub fn background(e: &mut Element, input: &Input);
/// Uhrzeit in der Darstellung `kind`; `false` und kein Text, wenn die Uhr nicht steht. C: osdFormatRtcDateTime
pub fn clock(t: &mut Text, clock: &Clock, kind: u8) -> bool;
```
Elemente: `CUSTOM_MSG0`…`CUSTOM_MSG3`, `ADJUSTMENT_RANGE`, `BATTERY_PROFILE_NAME`, `TOTAL_FLIGHTS`, `RATE_PROFILE_NAME`, `PID_PROFILE_NAME`, `PROFILE_NAME`, `DEBUG`, `DEBUG2`, `DISARMED`, `FLYMODE`, `READY_MODE`, `POS_HOLD_READY`, `LOG_STATUS`, `PIDRATE_PROFILE`, `ROLL_PIDS`, `PITCH_PIDS`, `YAW_PIDS`, `THROTTLE_POS`, `AUX_VALUE`, `CORE_TEMPERATURE`, `RTC_DATETIME`.

## Vorgaben
- `element->buff` ist `e.text`, zu Beginn leer. `tfp_sprintf` ist `e.text.print(fmt, &[Arg::I(…)])`, `strcpy` ist `push_bytes`, ein einzelnes Zeichen `push`.
- `elemOffsetX/Y` sind `e.dx`, `e.dy`; `drawElement` ist `e.draw`; `DISPLAYPORT_SEVERITY_…` steht in `severity`.
- Wahrheitswerte in `Values` sind 0 oder 1. Alle `#ifdef` im gezeigten Code gelten als eingeschaltet, wenn nichts anderes steht.
- Meldungen und OSD-Profilnamen liegen als ein Feld hintereinander: `pilot.message` in vier Stücken zu 17 Bytes, `cfg.profile` in drei Stücken zu 17. Namen in `Values` enden mit 0.
- `toUpperCase` ist `Text::push_upper`.
- `getAdjustmentsRangeName() == NULL` entspricht einem leeren `adjustment_name`.
- `input.pid[0..3]` sind Roll, Pitch, Yaw in der Reihenfolge P, I, D, D-Maximum, F.
- Schalter: `IS_RC_MODE_ACTIVE(BOX…)` ist `input.data.active(nummer)`; die Nummern aus `boxId_e` als Konstanten in dieser Datei. `isAirmodeEnabled` ist `data.airmode`.
- `ENABLE_RESCUE_PLAN` ist aus. Der Chirp-Zweig bleibt drin, der C-Vergleichsbau hat ihn nicht; ebenso `CORE_TEMPERATURE`.
- Uhr: `kind` 2 nur Zeit, 1 Monat, Tag und Zeit, sonst `"%04u-%02u-%02u %02u:%02u:%02u"`. Die Werte in `Clock` sind schon Ortszeit.
- `AUX_VALUE`: `%c` mit dem eingestellten Zeichen.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. Ablauf: `boot_osd`, dann je Runde neue Einstellungen mit `set_osd` und `random_osd_config`, `random_scene` setzt den Zustand in C und liefert ihn für Rust, `osd_input` baut die Eingabe. `c_element(&fc, item, false, kind, x, y)` zeichnet in C und liefert ein `Element` zum Vergleich mit `assert_eq!`. `osd_elements` in `c_side.rs` zeigt das Zusammenspiel. Das Feld `blink` füllt `c_element` nicht.
- 2000 Zustände, jedes Element der Gruppe mit `kind` 0 bis 3; Hintergrund mit `c_element(&fc, item, true, …)`
- vor je 20 Runden neue Namen und Meldungen mit `set_pilot` und `random_name`, neue Profilnamen in `cfg.profile`
- `FLYMODE`: jede Betriebsart einzeln, alle zugleich und keine; mit und ohne Airmode; Acro-Trainer
- ohne C, feste Texte: Chirp mit einer Wiederholung (`CHIR`, `RFIN`), mit dreien (`P1/3`, `YFIN`); Kerntemperatur 45 °C und 113 °F

## Nicht im Umfang
- Blinken bei Alarm, Reihenfolge und Ausgabe auf den Bildschirm (T-1346)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
