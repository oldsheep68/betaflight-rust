+++
id = "T-1334"
title = "OSD: GPS, Höhe und Richtung"
status = "done"
layer = "core"
depends = ["T-1330"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/navigation.rs", "crates/bf-io/tests/osd_navigation.rs"]
context = [
  "ref/betaflight/src/main/osd/osd_elements.c:792-815",
  "ref/betaflight/src/main/osd/osd_elements.c:1253-1261",
  "ref/betaflight/src/main/osd/osd_elements.c:1263-1285",
  "ref/betaflight/src/main/osd/osd_elements.c:1287-1304",
  "ref/betaflight/src/main/osd/osd_elements.c:1306-1315",
  "ref/betaflight/src/main/osd/osd_elements.c:1317-1340",
  "ref/betaflight/src/main/osd/osd_elements.c:1342-1349",
  "ref/betaflight/src/main/osd/osd_elements.c:1767-1771",
  "ref/betaflight/src/main/osd/osd_elements.c:1774-1793",
  "ref/betaflight/src/main/osd/osd_elements.c:918-922",
  "ref/betaflight/src/main/osd/osd_elements.c:1981-1993",
  "ref/betaflight/src/main/osd/osd_elements.c:1475-1501",
  "ref/betaflight/src/main/osd/osd_elements.c:237-250",
  "crates/bf-io/src/osd/mod.rs:28-131",
  "crates/bf-io/src/osd/mod.rs:377-470",
  "crates/bf-io/src/osd/mod.rs:649-716",
  "crates/bf-io/src/osd/format.rs",
  "crates/bf-io/src/data.rs:62-104",
  "crates/bf-io/tests/common/osd.rs:23-54",
  "crates/bf-io/tests/common/osd.rs:237-290",
]

[[test]]
id = "T-1334-1"
level = "host"
command = 'cargo test -p bf-io --test osd_navigation'
measure = 'alle Elemente der Gruppe gegen C für 3000 Zustände'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: GPS, Höhe und Richtung

## Ziel
Zeichnet Position, Entfernung und Richtung zum Startpunkt, Geschwindigkeit, Höhe, Kompass, Rundenzeiten und die beiden Zeitzähler.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.

## Schnittstelle
```rust
/// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
pub fn draw(e: &mut Element, input: &Input);
```
Elemente: `ALTITUDE`, `FLIGHT_DIST`, `HOME_DIR`, `HOME_DIST`, `GPS_LON`, `GPS_LAT`, `GPS_SATS`, `GPS_SPEED`, `NUMERICAL_HEADING`, `NUMERICAL_VARIO`, `COMPASS_BAR`, `GPS_LAP_TIME_CURRENT`, `GPS_LAP_TIME_PREVIOUS`, `GPS_LAP_TIME_BEST3`, `ITEM_TIMER_1`, `ITEM_TIMER_2`.

## Vorgaben
- `element->buff` ist `e.text`, zu Beginn leer. `tfp_sprintf` ist `e.text.print(fmt, &[Arg::I(…)])`, `strcpy` ist `push_bytes`, ein einzelnes Zeichen `push`.
- `elemOffsetX/Y` sind `e.dx`, `e.dy`; `drawElement` ist `e.draw`; `DISPLAYPORT_SEVERITY_…` steht in `severity`.
- Wahrheitswerte in `Values` sind 0 oder 1. Alle `#ifdef` im gezeigten Code gelten als eingeschaltet, wenn nichts anderes steht.
- `STATE(…)` ist `input.data.state(state_flag::…)`, `sensors(…)` ist `input.data.has(sensors::…)`. Höhe: `input.data.altitude_cm`; `alt` ist in C eine Ganzzahl, die Umrechnung davor `float`.
- `SET_BLINK` und `CLR_BLINK` setzen `e.blink` auf `Some(true)` und `Some(false)`.
- `DECIDEGREES_TO_DEGREES(x)` ist `x / 10` in `i32`.
- Fünf Zeichen Pdop: Der Text von `osdPrintFloat` hängt hinter Satellitenzahl und Leerzeichen.
- Zeitalarm (F-077): Alarmminuten mal 60 Millionen in `u64` rechnen. Wie in C löst der Alarm eines der beiden Zähler die Warnfarbe bei beiden aus.
- `GPS_MIN_SAT_COUNT` ist 4.
- Rundenzeiten kommen aus `input.lap`; der C-Vergleichsbau hat sie nicht.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. Ablauf: `boot_osd`, dann je Runde neue Einstellungen mit `set_osd` und `random_osd_config`, `random_scene` setzt den Zustand in C und liefert ihn für Rust, `osd_input` baut die Eingabe. `c_element(&fc, item, false, kind, x, y)` zeichnet in C und liefert ein `Element` zum Vergleich mit `assert_eq!`. `osd_elements` in `c_side.rs` zeigt das Zusammenspiel. Das Feld `blink` füllt `c_element` nicht.
- 3000 Zustände, jedes Element der Gruppe ausser den Rundenzeiten mit `kind` 0 bis 3 (`GPS_LON` und `GPS_LAT` ohne 3)
- `e.blink` bei Koordinaten gegen `c_blinks`
- gezielt: Entfernung 0 mit Fix und Startpunkt; Satelliten 3, 4 und um `min_sats`; Höhe genau am Alarm, bewaffnet und nicht; Alarm nach 1 und 71 Minuten eine Mikrosekunde davor und genau dann; 72 und 255 Minuten lösen nie aus (ohne C)
- Rundenzeiten mit festen Texten: 0 ms ergibt `SYM_TOTAL_DISTANCE` und `"  0.00"`; 12345 ms ergibt `" 12.35"`; 12344 ms ergibt `" 12.34"`; laufende Runde aus `gps.time - time_of_last_lap`; Richtung und Entfernung zum Ziel bei laufender Uhr statt zum Startpunkt

## Nicht im Umfang
- Blinken bei Alarm, Reihenfolge und Ausgabe auf den Bildschirm (T-1346)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
