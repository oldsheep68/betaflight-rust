+++
id = "T-1544"
title = "Position: Höhe aus GPS, Barometer und Abstandssensor"
status = "done"
layer = "core"
depends = ["T-1540", "T-1542"]
requirements = ["REQ-NAV-001"]
targets = []
paths = ["crates/bf-nav/src/vertical.rs", "crates/bf-nav/tests/vertical.rs"]
context = [
  "ref/betaflight/src/main/flight/position_estimator.c:109-121",
  "ref/betaflight/src/main/flight/position_estimator.c:129-131",
  "ref/betaflight/src/main/flight/position_estimator.c:138-139",
  "ref/betaflight/src/main/flight/position_estimator.c:192-192",
  "ref/betaflight/src/main/flight/position_estimator.c:213-219",
  "ref/betaflight/src/main/flight/position_estimator.c:223-230",
  "ref/betaflight/src/main/flight/position_estimator.c:254-265",
  "ref/betaflight/src/main/flight/position_estimator.c:341-352",
  "ref/betaflight/src/main/flight/position_estimator.c:488-507",
  "ref/betaflight/src/main/flight/position_estimator.c:826-854",
  "ref/betaflight/src/main/flight/position_estimator.c:957-1019",
  "ref/betaflight/src/main/flight/position_estimator.c:1028-1031",
  "ref/betaflight/src/main/flight/position_estimator.c:1035-1053",
  "ref/betaflight/src/main/flight/position_estimator.c:1056-1163",
  "ref/betaflight/src/main/flight/position_estimator.c:1278-1301",
  "ref/betaflight/src/main/flight/position_estimator.c:1323-1328",
  "ref/betaflight/src/main/flight/position_estimator.c:1358-1365",
  "ref/betaflight/src/main/flight/position_estimator.c:1396-1403",
  "ref/betaflight/src/main/flight/position_estimator.c:1481-1514",
  "crates/bf-nav/src/kalman.rs:1-400~",
  "crates/bf-nav/src/gates.rs:1-400~",
  "crates/bf-nav/tests/common/mod.rs:321-343",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:353-371",
  "crates/bf-nav/tests/common/mod.rs:375-388",
  "crates/bf-nav/tests/common/mod.rs:237-243",
]

[[test]]
id = "T-1544-1"
level = "host"
command = 'cargo test -p bf-nav --test vertical'
measure = 'Filter und Nullpunkte gegen position_estimator.c über 40 simulierte Flüge zu 3000 Schritten'
expect = 'bitgleich nach jedem Schritt'
verifies = ["REQ-NAV-001"]
+++

# Position: Höhe aus GPS, Barometer und Abstandssensor

## Ziel
Der senkrechte Teil der Schätzung mit allen Nullpunkten und ihrem gegenseitigen Abgleich.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

`NavInputs`, `GpsInput`, `BaroInput`, `RangeInput` und `Estimate` stehen in `crates/bf-nav/src/input.rs`.

## Schnittstelle
```rust
#[derive(Clone, Debug)] pub struct Vertical { pub kf: Kalman, … }
impl Vertical {
    /// C: der Teil für die Höhe in positionEstimatorInit
    pub fn new() -> Self;
    /// C: positionEstimatorResetZ
    pub fn reset(&mut self);
    /// Ein Durchlauf in der Reihenfolge von positionEstimatorUpdate: Beschleunigung, Vorhersage, GPS, Barometer,
    /// Abstandssensor, Abgleich, Gültigkeit. `gps_ready`: Antwort von `GpsHold::ready`, `false` ohne GPS.
    pub fn step(&mut self, inp: &NavInputs, gps_ready: bool, sh: &Shared, cfg: &PositionConfig);
    /// C: estimate.isValidZ, estimate.trustZ
    pub fn valid(&self) -> bool;
    pub fn trust(&self) -> f32;
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- `NavInputs::gps` ist genau dann `Some`, wenn C `sensors(SENSOR_GPS) && STATE(GPS_FIX)` sieht.
- `altitude_source` 0 bis 4: ohne Wahl, nur Barometer, nur GPS, Abstandssensor bevorzugt, nur Abstandssensor.
- `reset` lässt `SampleHold` von Barometer und Abstandssensor stehen, wie C; `new` löscht alles.
- `sensorCalEntry_t` braucht in Rust keinen Zeiger: Nur das Barometer wandert, GPS (`CROSS_CAL_TAU_GPS_S`) und Abstandssensor (`CROSS_CAL_TAU_RANGEFINDER_S`) sind Anker. Die kürzere Zeitkonstante der aktiven Anker gilt.
- Der Zeitstempel `lastZMeasurementUs` 0 heisst „noch nie" (`// C-COMPAT`), kein `Option`.
- Nullpunkt des Abstandssensors: drei Fälle, siehe C. `estimate.isValidZ` ist dabei der Wert vom **vorherigen** Durchlauf.
- `gpsAltOffsetCm` ist `f32`, die GPS-Höhe `i32`: erst umwandeln, dann abziehen.

## Tests
`common::Flight` liefert je Schritt neue Messwerte: `f.step(&mut rng)`, `f.scene.write_c(&fc)`, C `positionEstimatorUpdate`, Rust `step` mit `f.scene.inputs()` und `f.scene.shared()`. Nach jedem Schritt gleich: `position_estimator.c:kfUp` (als `Kalman`), `baroAltOffsetCm`, `gpsAltOffsetCm`, `rangefinderAltOffsetCm`, `lastZMeasurementUs`, `estimate.isValidZ`, `trustZ`.
- 40 Flüge zu 3000 Schritten mit zufälliger Zielgeschwindigkeit (−300 bis 800 cm/s nach oben), Scharfschalten und Entschärfen (danach auf beiden Seiten Reset), `altitude_source` 0 bis 4, `altitude_prefer_baro` 0, 10, 49, 50, 100
- Zufällige Ausfälle von GPS, Barometer und Abstandssensor für 0,1 bis 5 s (`raw.sensors`, `raw.state_flags`, `range_cm = -1`)
- Sprünge: Barometer +500 cm für 1 bis 20 Messungen, Abstandssensor springt über ein Hindernis
- Erster Wert des Abstandssensors in der Luft, einmal mit und einmal ohne aktives Höhehalten (`raw.flight_mode`)

## Nicht im Umfang
- Ost und Nord (T-1546)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
