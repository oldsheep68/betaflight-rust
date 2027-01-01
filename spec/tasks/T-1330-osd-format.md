+++
id = "T-1330"
title = "OSD: Zahlen, Einheiten und Zeiten als Text"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/format.rs", "crates/bf-io/tests/osd_format.rs"]
context = [
  "ref/betaflight/src/main/osd/osd.c:240-273",
  "ref/betaflight/src/main/osd/osd_elements.c:345-353",
  "ref/betaflight/src/main/osd/osd_elements.c:355-377",
  "ref/betaflight/src/main/osd/osd_elements.c:380-411",
  "ref/betaflight/src/main/osd/osd_elements.c:465-502",
  "ref/betaflight/src/main/osd/osd_elements.c:544-568",
  "ref/betaflight/src/main/osd/osd_elements.c:570-585",
  "ref/betaflight/src/main/osd/osd_elements.c:587-605",
  "ref/betaflight/src/main/osd/osd_elements.c:607-617",
  "ref/betaflight/src/main/osd/osd_elements.c:619-628",
  "ref/betaflight/src/main/osd/osd_elements.c:630-642",
  "ref/betaflight/src/main/osd/osd_elements.c:644-655",
  "ref/betaflight/src/main/osd/osd_elements.c:661-733",
  "ref/betaflight/src/main/common/maths.h:47-48",
  "crates/bf-io/src/osd/mod.rs:28-131",
  "crates/bf-io/src/osd/mod.rs:310-363",
  "crates/bf-io/src/osd/mod.rs:649-716",
  "crates/bf-io/tests/common/osd.rs:23-54",
  "crates/bf-io/tests/common/osd.rs:237-245",
  "crates/bf-io/tests/common/osd.rs:328-334",
]

[[test]]
id = "T-1330-1"
level = "host"
command = 'cargo test -p bf-io --test osd_format'
measure = 'alle Formate gegen C für zufällige Werte und Grenzen'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Zahlen, Einheiten und Zeiten als Text

## Ziel
Formt Messwerte in den Text um, den die OSD-Elemente anzeigen. Alle anderen OSD-Aufgaben bauen darauf auf.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.

## Schnittstelle
```rust
/// C: osdPrintFloat. `lead` und `trail`: Zeichen davor und danach, 0 = keines. `fmt` leer: "%01u".
pub fn float(t: &mut Text, lead: u8, value: f32, fmt: &str, decimals: u32, round: bool, trail: u8);
/// C: osdConvertTemperatureToSelectedUnit, osdGetTemperatureSymbolForSelectedUnit
pub fn temperature(input: &Input, celsius: i32) -> i32;
pub fn temperature_symbol(input: &Input) -> u8;
/// C: osdFormatAltitudeString. `kind` 2 und 3 zeigen die GPS-Höhe statt `altitude_cm`.
pub fn altitude(t: &mut Text, input: &Input, altitude_cm: i32, kind: u8);
/// C: osdFormatCoordinate, ohne OLC (`kind` 3), siehe unten
pub fn coordinate(t: &mut Text, input: &Input, longitude: bool, kind: u8);
/// C: osdFormatDistanceString
pub fn distance(t: &mut Text, input: &Input, meters: i32, lead: u8);
/// `precision`: 0 Sekunden, 1 Hundertstel, 2 Zehntel. C: osdFormatTime
pub fn time(t: &mut Text, precision: u8, time_us: u32);
/// C: osdGetTimerValue
pub fn timer_value(input: &Input, source: u8) -> u32;
/// `index` 0 oder 1. C: osdFormatTimer
pub fn timer(t: &mut Text, input: &Input, show_symbol: bool, use_precision: bool, index: usize);
/// C: osdGetBatterySymbol
pub fn battery_symbol(input: &Input, cell_voltage: i32) -> u8;
/// C: osdGetHeadingIntoDiscreteDirections
pub fn direction(heading: i32, directions: u32) -> u8;
/// C: osdGetDirectionSymbolFromHeading
pub fn direction_symbol(heading: i32) -> u8;
/// C: osdGetMetersToSelectedUnit, …Symbol
pub fn meters(input: &Input, meters: i32) -> f32;
pub fn meters_symbol(input: &Input) -> u8;
/// cm/s. C: osdGetSpeedToSelectedUnit, …Symbol
pub fn speed(input: &Input, cm_s: i32) -> i32;
pub fn speed_symbol(input: &Input) -> u8;
/// C: osdGetVarioToSelectedUnitSymbol
pub fn vario_symbol(input: &Input) -> u8;
```

## Vorgaben
- `value *= multiplier` rechnet in `f32`. `lrintf` rundet zur nächsten geraden Zahl: `libm::rintf(x) as i32`. Das Vorzeichen hängt an `value < 0` und daran, dass nach dem Runden etwas übrig bleibt.
- `heading * directions` rechnet in C ohne Vorzeichen (`unsigned`); für negative Richtungen unter -360 kommt deshalb ein anderer Wert heraus als mit `i32`. Genau so nachbilden, mit `wrapping_mul`.
- `osdGetBatterySymbol`: `scaleRange` ist `bf_common::maths::scale_range`, die Grenzen stehen in `input.data.battery.vbat_min_cell` und `vbat_max_cell`.
- `getAltitudeAsl()` ist `input.data.gps.alt_cm as f32`; die Umrechnung läuft über `int32_t`.
- Koordinaten: `kind` 0 sieben Stellen, 1 vier Stellen, 2 Grad, Minuten, Sekunden. `kind` 3 (Open Location Code) folgt später; bis dahin wie `kind` 0. Rechnung in `i32` wie in C.
- Zeiten über `i32` hinaus: `time / 1000000` wird erst danach `int`, es läuft nichts über.
- Kein `Text` wird vorher geleert, die Funktionen hängen an.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. C-Funktionen, die nach `char *` schreiben, ruft `c_text(|p| f(p, …))` auf. Modulinterne heissen `"osd_elements.c:osdFormatCoordinate"`.
- `float`: 20000 zufällige Aufrufe, `value` von -100000 bis 100000 und knapp um 0, 0 bis 3 Stellen, beide Rundungen, `fmt` leer, `"%3u"`, `" -%u"`, `"-%2u"`, `" %02u"`. C: `osdPrintFloat(char *, char, float, char *, unsigned, bool, char)`, `fmt` als `c"…"` übergeben
- Einheiten, Symbole, Temperaturen: alle drei Einheitensysteme, 2000 Werte, auch negative
- `distance`: 0, 999, 1000, 1609, 1610, 9999, 10000, 65535 und 2000 zufällige, in allen Einheiten
- `altitude`, `coordinate`: 2000 Zustände aus `random_scene`, `kind` 0 bis 3 beziehungsweise 0 bis 2
- `time`: 5000 Werte bis `u32::MAX`, alle Genauigkeiten; `timer`: Quellen 0 bis 5, beide Zähler
- `direction`: -720 bis 720 mit 16 Richtungen; `direction_symbol` ebenso
- `battery_symbol`: Zellspannung 0 bis 500 in allen Akkuzuständen

## Nicht im Umfang
- Uhrzeit und PID-Zeilen (T-1340)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
