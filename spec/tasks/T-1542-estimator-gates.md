+++
id = "T-1542"
title = "Position: Haltezeiten, Sprungsperre, Vertrauen je Sensor"
status = "done"
layer = "core"
depends = ["T-1540"]
requirements = ["REQ-NAV-001"]
targets = []
paths = ["crates/bf-nav/src/gates.rs", "crates/bf-nav/tests/gates.rs"]
context = [
  "ref/betaflight/src/main/flight/position_estimator.c:107-114",
  "ref/betaflight/src/main/flight/position_estimator.c:138-139",
  "ref/betaflight/src/main/flight/position_estimator.c:155-157",
  "ref/betaflight/src/main/flight/position_estimator.c:184-185",
  "ref/betaflight/src/main/flight/position_estimator.c:199-210",
  "ref/betaflight/src/main/flight/position_estimator.c:407-422",
  "ref/betaflight/src/main/flight/position_estimator.c:645-649",
  "ref/betaflight/src/main/flight/position_estimator.c:651-672",
  "ref/betaflight/src/main/flight/position_estimator.c:679-698",
  "ref/betaflight/src/main/flight/position_estimator.c:705-723",
  "ref/betaflight/src/main/flight/position_estimator.c:729-742",
  "ref/betaflight/src/main/flight/position_estimator.c:748-772",
  "ref/betaflight/src/main/flight/position_estimator.c:860-876",
  "ref/betaflight/src/main/flight/position_estimator.c:914-954",
  "ref/betaflight/src/main/drivers/opticalflow/opticalflow.h:25-30",
  "crates/bf-nav/src/input.rs",
  "crates/bf-nav/tests/common/mod.rs:23-60",
  "crates/bf-nav/tests/common/mod.rs:64-71",
  "crates/bf-nav/tests/common/mod.rs:75-108",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:375-388",
]

[[test]]
id = "T-1542-1"
level = "host"
command = 'cargo test -p bf-nav --test gates'
measure = 'alle sieben Hilfsfunktionen gegen position_estimator.c mit je mindestens 20 000 Eingaben'
expect = 'bitgleich'
verifies = ["REQ-NAV-001"]
+++

# Position: Haltezeiten, Sprungsperre, Vertrauen je Sensor

## Ziel
Die Bausteine, die entscheiden, ob und wie stark eine Messung zählt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

## Schnittstelle
```rust
/// Barometer und Abstandssensor: C baroMeasurementReadyForFusion, rangefinderMeasurementReadyForFusion
#[derive(Clone, Copy, Debug, Default)] pub struct SampleHold { … }
impl SampleHold {
    pub fn ready(&mut self, now_us: u32, sample: &Sample) -> bool;
    /// C: baroDataAvailable = false
    pub fn lost(&mut self);
}
/// C: gpsMeasurementReadyForFusion
#[derive(Clone, Copy, Debug, Default)] pub struct GpsHold { … }
impl GpsHold { pub fn ready(&mut self, now_us: u32, gps: &GpsInput) -> bool;  pub fn lost(&mut self); }
/// C: opticalFlowMeasurementReadyForFusion
#[derive(Clone, Copy, Debug, Default)] pub struct FlowHold { … }
impl FlowHold { pub fn ready(&mut self, now_us: u32, flow: &FlowInput) -> bool;  pub fn lost(&mut self); }
/// C: gpsAccuracyR
pub fn gps_accuracy_r(accuracy_mm: u32, denom: f32, base_r: f32, max_r: f32) -> f32;
/// `None`: nicht benutzen (C −1). `min_quality`: PosHoldConfig::opticalflowQualityMin. C: opticalFlowR
pub fn optical_flow_r(quality: i16, min_quality: u8) -> Option<f32>;
/// C: zUpdateAction_e
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum ZAction { Full, PositionOnly, Reject }
/// C: zStepGate_t, gateZPositionStep
#[derive(Clone, Copy, Debug, Default)] pub struct StepGate { pub last_accepted_cm: f32, … }
impl StepGate { pub fn check(&mut self, measured_cm: f32, interval_us: i32) -> ZAction; }
/// C: baroGroundEffectRScale mit groundEffectAgl*
#[derive(Clone, Copy, Debug, Default)] pub struct GroundEffect { … }
impl GroundEffect {
    /// `agl_cm`: Ergebnis von `range_altitude` mit Mindestabstand 0. `feeds_z`: Abstandssensor zählt für die Höhe.
    pub fn baro_r_scale(&mut self, now_us: u32, agl_cm: Option<f32>, feeds_z: bool) -> f32;
    pub fn forget(&mut self);
}
/// C: rangefinderSampleAltitudeCm; `range` ist nur bei gesundem Sensor `Some`
pub fn range_altitude(range: Option<&RangeInput>, max_cm: f32, min_cm: f32) -> Option<f32>;
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- `GpsHold`: Die Haltezeit ist `lrintf(1000000/f)`, also `libm::rintf` und dann umwandeln; Frequenz 0 oder kleiner ergibt 0.
- `baro_r_scale` kehrt ohne `feeds_z` sofort mit 1 zurück und lässt den Merker unverändert.
- Die Sprungsperre zählt mit `u8`; beim zehnten verworfenen Wert `PositionOnly`.

## Tests
`common::boot`, dann `Scene::write_c` und die C-Funktion mit `fc.func` rufen; die statischen Variablen von C behalten ihren Zustand wie die Rust-Strukturen. `gateZPositionStep` nimmt einen Zeiger auf `#[repr(C)] struct { f32, bool, u8 }`.
- Je Haltefunktion 200 Folgen zu 100 Schritten von 0 bis 60 ms mit neuen und alten Werten, Abständen 0, −1, 20 000, 100 000 µs, dazu Zeitstempel in der Zukunft und Überlauf der Uhr
- Genauigkeit 0 bis 20 000 mm; Güte −3 bis 100 mit Mindestgüte 0, 30, 99, 100
- Sprungsperre: genau an der Grenze, 9 und 10 Verwerfungen, danach normal
- Bodeneffekt: Höhen 0 bis 60 cm, Ausfall 0 bis 2,1 s in Schritten von 10 ms, Quellen 0 bis 4 aus `PositionConfig::altitude_source` (in C mit `fc.set_config`)

## Nicht im Umfang
- Reihenfolge der Messungen (T-1544, T-1546)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
