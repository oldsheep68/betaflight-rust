+++
id = "T-1616"
title = "Abstand filtern und Neigung ausgleichen"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RANGE-001"]
targets = []
paths = ["crates/bf-io/src/range/filter.rs", "crates/bf-io/tests/range_filter.rs"]
context = [
  "ref/betaflight/src/main/sensors/rangefinder.c:73-76",
  "ref/betaflight/src/main/sensors/rangefinder.c:191-195",
  "ref/betaflight/src/main/sensors/rangefinder.c:204-212",
  "ref/betaflight/src/main/sensors/rangefinder.c:223-239",
  "ref/betaflight/src/main/sensors/rangefinder.c:241-270",
  "ref/betaflight/src/main/sensors/rangefinder.c:314-391",
  "ref/betaflight/src/main/sensors/rangefinder.c:417-420",
  "ref/betaflight/src/main/common/maths.c:287-296",
  "crates/bf-io/src/range/mod.rs",
  "crates/bf-common/src/maths.rs:114-117",
  "crates/bf-io/tests/common/range.rs:18-42",
  "crates/bf-io/tests/common/range.rs:111-140",
  "crates/bf-io/tests/common/range.rs:221-245",
]

[[test]]
id = "T-1616-1"
level = "host"
command = 'cargo test -p bf-io --test range_filter'
measure = 'alle Werte aus rangefinder_t über 1000 zufällige Abläufe'
expect = 'gleich'
verifies = ["REQ-RANGE-001"]
+++

# Abstand filtern und Neigung ausgleichen

## Ziel
Median über fünf Messwerte, Güte aus der Streuung, Korrektur der Neigung, Ausfall nach 500 ms.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Abstand zum Boden. C: `rangefinder_t`
pub struct Rangefinder { /* Felder von CRange unter denselben Namen, `pub`, dazu die Puffer von Median und Güte */ }
impl Rangefinder {
    /// C: rangefinderInit
    pub fn new(info: &DeviceInfo, now_ms: u32) -> Self;
    /// `distance`: Ergebnis von `take_distance`. `false`: nichts Neues. C: rangefinderProcess
    pub fn process(&mut self, distance: i32, now: Now, cos_tilt: f32) -> bool;
    /// C: rangefinderIsHealthy
    pub fn is_healthy(&self, now_ms: u32) -> bool;
}
```

## Vorgaben
- `pub`: `max_tilt_cos`, `raw_cm`, `altitude_cm`, `last_valid_ms`, `sample_time_us`, `interval_us`, `snr_reached`, `threshold_cm`, `snr`.
- `DEBUG_SET`, `isSurfaceAltitudeValid`, `rangefinderMaxRangeCm`, `rangefinderMaxAltWithTiltCm` und `rangefinderCfAltCm` entfallen; ausser zur Anzeige braucht sie niemand.
- Die Puffer aus den `static` in den Funktionen gehören in die Struktur und beginnen mit den Werten aus C.
- `delta * delta` in `i32` mit `wrapping_mul`, Summe der Güte in `i16` mit `wrapping_add`, Grenzen mit `clamp`.
- Neigung: Vergleich und Rechnung in `f32`, Ergebnis nach `i32` abschneiden (`as i32`).
- `take_distance` meldet nichts Neues mit `NO_NEW_DATA`: dann ändert sich gar nichts, auch die Zeit nicht.

## Tests
`CSensor::new(hardware::PB04, 0, |_| {})`, dann je Schritt `feed(zeit, &[])` und `process_range(wert, neigung)`; danach alle Felder gegen `range_state()` (Fliesskomma als Bitmuster) und `range_healthy()`.
- `max_tilt_cos` für alle Sensoren aus `range::hardware` ausser HC-SR04 (`range_info` gibt die Winkel)
- gleiche Zeit zweimal, Zeit über `u32::MAX` µs hinweg, erster Messwert bei µs 0 der Uhr
- jede Reihenfolge von fünf verschiedenen Messwerten (120 Fälle) als Median
- Ausfall: letzter gültiger Wert, dann 499, 500, 501 ms
- 1000 zufällige Abläufe zu 100 Schritten: Werte −3, −2, −1, 0, 1 und bis 3300, meist stetig (±5 cm), manchmal Sprünge; Neigung −1 bis 1 und genau `max_tilt_cos`; Schrittweite 0 bis 600 ms. Zählen, dass `snr_reached` in mindestens 200 Abläufen eintritt und in 200 nicht

## Nicht im Umfang
- Wahl des Treibers, HC-SR04

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
