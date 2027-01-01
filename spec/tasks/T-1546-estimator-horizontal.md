+++
id = "T-1546"
title = "Position: Ost und Nord aus GPS und optischem Fluss"
status = "done"
layer = "core"
depends = ["T-1540", "T-1542"]
requirements = ["REQ-NAV-001"]
targets = []
paths = ["crates/bf-nav/src/horizontal.rs", "crates/bf-nav/tests/horizontal.rs"]
context = [
  "ref/betaflight/src/main/flight/position_estimator.c:102-107",
  "ref/betaflight/src/main/flight/position_estimator.c:115-121",
  "ref/betaflight/src/main/flight/position_estimator.c:129-131",
  "ref/betaflight/src/main/flight/position_estimator.c:269-313",
  "ref/betaflight/src/main/flight/position_estimator.c:573-584",
  "ref/betaflight/src/main/flight/position_estimator.c:588-592",
  "ref/betaflight/src/main/flight/position_estimator.c:594-620",
  "ref/betaflight/src/main/flight/position_estimator.c:775-826",
  "ref/betaflight/src/main/flight/position_estimator.c:1165-1276",
  "ref/betaflight/src/main/flight/position_estimator.c:1308-1311",
  "ref/betaflight/src/main/flight/position_estimator.c:1330-1358",
  "ref/betaflight/src/main/flight/position_estimator.c:1389-1402",
  "ref/betaflight/src/main/flight/position_estimator.c:1516-1527",
  "crates/bf-nav/src/kalman.rs:1-400~",
  "crates/bf-nav/src/gates.rs:1-400~",
  "crates/bf-io/src/gps/home.rs:34-40",
  "crates/bf-io/src/gps/home.rs:263-281",
  "crates/bf-nav/tests/common/mod.rs:237-243",
  "crates/bf-nav/tests/common/mod.rs:321-343",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:353-371",
  "crates/bf-nav/tests/common/mod.rs:375-388",
]

[[test]]
id = "T-1546-1"
level = "host"
command = 'cargo test -p bf-nav --test horizontal'
measure = 'Filter, Ursprung und Gültigkeit gegen position_estimator.c über 40 simulierte Flüge zu 3000 Schritten'
expect = 'bitgleich nach jedem Schritt'
verifies = ["REQ-NAV-001"]
+++

# Position: Ost und Nord aus GPS und optischem Fluss

## Ziel
Der waagrechte Teil der Schätzung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

`NavInputs`, `GpsInput`, `FlowInput` und die Achsen `EAST`, `NORTH` stehen in `crates/bf-nav/src/input.rs`.

## Schnittstelle
```rust
#[derive(Clone, Debug)] pub struct Horizontal { pub east: Kalman, pub north: Kalman, … }
impl Horizontal {
    /// C: der Teil für Ost und Nord in positionEstimatorInit
    pub fn new() -> Self;
    /// C: positionEstimatorEnableXY
    pub fn enable(&mut self, on: bool, gps: Option<&GpsInput>);
    /// C: positionEstimatorResetXY
    pub fn reset(&mut self, gps: Option<&GpsInput>);
    /// Ein Durchlauf in der Reihenfolge von positionEstimatorUpdate: Bedarf prüfen (WantXYFusion), Beschleunigung,
    /// Vorhersage oder Verwerfen, GPS, optischer Fluss, Gültigkeit. `gps_ready` wie bei `Vertical::step`.
    pub fn step(&mut self, inp: &NavInputs, gps_ready: bool, sh: &Shared, pos: &PositionConfig, hold: &PosHoldConfig);
    pub fn valid(&self) -> bool;
    /// C: estimate.trustXY
    pub fn trust(&self) -> f32;
    /// Ort des Nullpunkts. C: positionEstimatorGetGpsOrigin
    pub fn origin(&self) -> Option<Location>;
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- `positionSource` 0 = beide, 1 = nur GPS, 2 = nur optischer Fluss.
- `resetXYFilterState` (Messung seit 2 s ausgefallen) behält den Ursprung, `reset` setzt ihn neu.
- `lastXYMeasurementUs` 0 heisst „noch nie" (`// C-COMPAT`).
- Optischer Fluss: erst Güte prüfen, dann `FlowHold::ready`, dann `valid`. Bei gesperrter Quelle, zu kleiner Güte oder ohne Abstand bleibt `FlowHold` unverändert; nur ein fehlender Sensor (`flow: None`) ruft `lost`. Ohne aktive Schätzung kehrt C schon vorher zurück.
- Mindestabstand hier `RANGEFINDER_MIN_ALT_CM` (10), höchstens das Kleinere aus `rangefinder_max_range_cm` und `opticalflowMaxRange`.
- `sin_approx`, `cos_approx` aus `bf_common::maths`. `DECIDEGREES_TO_RADIANS(a)` ist `a as f32 / 10.0 * 0.0174532925`.
- `distance_2d` aus `bf_io::gps::home`: `x` Ost, `y` Nord, mit `GpsInput::cos_lat`.

## Tests
Wie bei der Höhe mit `common::Flight`: `f.step`, `write_c`, C `positionEstimatorUpdate`, Rust `GpsHold` und `step`. Nach jedem Schritt gleich: `position_estimator.c:kfEast`, `kfNorth` (als `Kalman`), `xyEnabled`, `gpsArmLocationSet`, `armLocationGps`, `lastXYMeasurementUs`, `isValidXY`, `trustXY`.
- 40 Flüge zu 3000 Schritten, zufällige Zielgeschwindigkeit bis ±800 cm/s, Höhe 0 bis 600 cm, Lage über `scene.set_attitude` mit Gier 0 bis 359,9° und Neigung bis 30°, `positionSource` 0 bis 2, `hAcc` und `sAcc` bis 20 000
- Ausfälle von GPS, Fluss und Abstandssensor für 0,1 bis 5 s, auch alle zugleich
- `flow_valid` je Achse aus, Güte an der Mindestgrenze
- Scharfschalten ohne Fix, Fix kommt später; Entschärfen und erneutes Scharfschalten an anderem Ort
- `reset` und `enable` direkt gerufen

## Nicht im Umfang
- Höhe (T-1544)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
