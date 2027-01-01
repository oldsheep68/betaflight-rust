+++
id = "T-1290"
title = "Barometer: Höhe und Abgleich"
status = "done"
layer = "core"
depends = ["T-520"]
requirements = ["REQ-BARO-003"]
targets = []
paths = ["crates/bf-sensors/src/barometer.rs", "crates/bf-sensors/tests/barometer.rs"]
context = [
  "ref/betaflight/src/main/sensors/barometer.c:172-180",
  "ref/betaflight/src/main/sensors/barometer.c:396-423",
  "ref/betaflight/src/main/sensors/barometer.c:438-441",
  "ref/betaflight/src/main/sensors/barometer.c:511-546",
  "ref/betaflight/src/main/sensors/barometer.c:584-613",
  "crates/bf-config/src/gen_pg.rs:2207-2217",
  "crates/bf-oracle-fc/tests/modules.rs:8-20",
  "crates/bf-oracle-fc/tests/modules.rs:50-79",
]

[[test]]
id = "T-1290-1"
level = "host"
command = 'cargo test -p bf-sensors --test barometer'
measure = 'Höhe, Abgleich und Messabstand gegen C'
expect = 'Höhe auf 1,5 cm, alles andere gleich'
verifies = ["REQ-BARO-003"]
+++

# Barometer: Höhe und Abgleich

## Ziel
Rechnet Druck und Temperatur in die Höhe über dem Startpunkt um.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct BaroAltitude { … }
impl BaroAltitude {
    pub const fn new() -> Self;                    // nicht abgeglichen, 0 Durchgänge wie die C-Variablen
    pub fn start_calibration(&mut self);           // C: baroStartCalibration, 100 Messungen
    pub fn set_ground_level(&mut self);            // C: baroSetGroundLevel, 10 Messungen
    pub fn is_calibrated(&self) -> bool;
    /// Neue Messung: Druck in Pa, Temperatur in 0,01 °C. C: Zustand BARO_STATE_PRESSURE_SAMPLE
    pub fn sample(&mut self, pressure: i32, temperature: i32, cfg: &BarometerConfig, now_us: u32);
    pub fn altitude_cm(&self) -> f32;              // C: getBaroAltitude
    pub fn last_sample_us(&self) -> u32;           // C: getBaroLatestSampleTimeUs
    pub fn interval_us(&self) -> i32;              // C: getBaroSampleIntervalUs
}
```

## Vorgaben
- Der Zweig für `BARO_VIRTUAL` entfällt, es gibt nur echte Bausteine.
- `powf` aus `libm`. Reihenfolge der Rechnung wie in C.
- Temperatur: Summe und Mittel in `i32`, `wrapping_add`, Division schneidet ab. `(Temperatur - Mittel) * Drift` ist eine Ganzzahl, erst die Division durch 1000 ist `f32`.
- Druck ≤ 0: Höhe bleibt stehen, während des Abgleichs ist sie 0; Zeitstempel und Abstand bleiben unverändert.
- Der Abstand ändert sich nur, wenn er positiv ist. Zeitstempel 0 heisst „noch keine Messung".
- Kein `unwrap`, keine Panic: `cycle_count` ist beim Teilen nie 0, trotzdem `checked_div` benutzen.

## Tests
`crates/bf-oracle-fc/tests/modules.rs` zeigt, wie der C-Code läuft, auch das Umstellen von `detectedSensors[2]`, ohne das C weder abgleicht noch korrigiert.
- Eine Messung sind drei Aufrufe von `baroUpdate`; danach `sample` mit denselben Werten und der Zeit des dritten Aufrufs
- 100 Abläufe mit je 600 Messungen: Druck 30000 bis 110000 Pa mit Sprüngen und Rauschen, manchmal 0 oder negativ; Temperatur -2000 bis 8500; Drift -500 bis 500
- zufällig dazwischen `baroStartCalibration` und `baroSetGroundLevel`, auch mitten im Abgleich
- nach jeder Messung: `baro.altitude` auf 1,5 cm; `baroCalibrated`, `getBaroLatestSampleTimeUs`, `getBaroSampleIntervalUs` gleich
- Zähler `barometer.c:calibrationCycleCount` nach dem Abgleich 0
- Zeit über den Überlauf von `u32` hinweg

## Nicht im Umfang
- Ablauf am Bus (`BaroTask` in `bf-fw-stm32`), Schätzer für Höhe und Steigen (`position.c`)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-sensors --all-targets -- -D warnings` ohne Meldung
