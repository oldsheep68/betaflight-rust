+++
id = "T-1548"
title = "Position: Schätzer als Ganzes"
status = "done"
layer = "core"
depends = ["T-1544", "T-1546"]
requirements = ["REQ-NAV-001"]
targets = []
paths = ["crates/bf-nav/src/estimator.rs", "crates/bf-nav/tests/estimator.rs"]
context = [
  "ref/betaflight/src/main/flight/position_estimator.c:1303-1407",
  "ref/betaflight/src/main/flight/position_estimator.c:1409-1417",
  "ref/betaflight/src/main/flight/position_estimator.c:1459-1479",
  "ref/betaflight/src/main/flight/position_estimator.c:573-584",
  "ref/betaflight/src/main/flight/position.c:52-97",
  "ref/betaflight/src/main/flight/position.c:118-156",
  "ref/betaflight/src/main/flight/position.c:162-174",
  "ref/betaflight/src/main/flight/position.c:178-181",
  "ref/betaflight/src/main/flight/position.c:208-211",
  "crates/bf-nav/src/input.rs",
  "crates/bf-nav/src/gates.rs:1-400~",
  "crates/bf-nav/src/vertical.rs:1-400~",
  "crates/bf-nav/src/horizontal.rs:1-400~",
  "crates/bf-nav/tests/common/mod.rs:237-243",
  "crates/bf-nav/tests/common/mod.rs:321-343",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:353-371",
  "crates/bf-nav/tests/common/mod.rs:375-388",
]

[[test]]
id = "T-1548-1"
level = "host"
command = 'cargo test -p bf-nav --test estimator'
measure = 'Schätzung, Höhe, Steigrate gegen position.c über 40 simulierte Flüge zu 3000 Schritten'
expect = 'bitgleich nach jedem Schritt'
verifies = ["REQ-NAV-001"]
+++

# Position: Schätzer als Ganzes

## Ziel
Höhe und Ebene zusammensetzen, dazu geglättete Höhe und Steigrate für Anzeige und Regler (`position.c`).

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Consumer { AltHold = 0, PosHold = 1 }
#[derive(Clone, Debug)] pub struct Position { … }
impl Position {
    /// C: positionInit
    pub fn new(cfg: &PositionConfig, armed: bool) -> Self;
    /// Alle 10 ms. C: positionUpdate
    pub fn update(&mut self, inp: &NavInputs, sh: &Shared, cfg: &PositionConfig, hold: &PosHoldConfig);
    /// C: positionEstimatorGetEstimate, dazu getAltitudeCmControl, …DerivativeControl, …AccelerationControl (Achse `UP`)
    pub fn estimate(&self) -> &Estimate;
    /// Einmal `true` je Durchlauf und Abnehmer. C: positionEstimatorTakeUpdate
    pub fn take_update(&mut self, consumer: Consumer) -> bool;
    /// C: positionEstimatorEnableXY(true), für den Beginn von Position halten
    pub fn enable_xy(&mut self, gps: Option<&GpsInput>);
    /// `flow_present`: sensors(SENSOR_OPTICALFLOW), `gps_fix`: sensors(SENSOR_GPS) && STATE(GPS_FIX).
    /// C: positionEstimatorIsHeadingRequired
    pub fn heading_required(&self, hold: &PosHoldConfig, flow_present: bool, gps_fix: bool) -> bool;
    /// Geglättet. C: getAltitudeCm, getAltitudeDerivative, getEstimatedAltitudeCm, getEstimatedVario
    pub fn altitude_cm(&self) -> f32;
    pub fn altitude_rate(&self) -> f32;
    pub fn display_altitude_cm(&self) -> i32;
    pub fn vario(&self) -> i16;
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- `getAltitude…Control` liefern die Werte vom letzten `update`; nach einem Reset der Höhe sind sie 0.
- `estimate` wird nur am Ende des Durchlaufs gefüllt. `reset` und `enable` setzen die betroffenen Felder sofort auf 0 und ungültig, das muss auch zwischen zwei Durchläufen stimmen. Solange die Ebene aus ist, bleiben Ost und Nord aus den Filtern stehen, wie in C.
- Wechsel scharf/entschärft: Höhe zurücksetzen **vor** dem Durchlauf.
- `lrintf` ist `libm::rintf(x) as i32`; `applyDeadband` aus `bf_common::maths`.
- `HZ_TO_INTERVAL(100)` als `1.0f32 / 100.0`, nicht als fertige Zahl.

## Tests
`common::Flight` wie bei der Höhe, C `positionUpdate`. Nach jedem Schritt `common::assert_estimate`, dazu `getAltitudeCm`, `getAltitudeDerivative`, `getEstimatedAltitudeCm`, `getEstimatedVario`, `isAltitudeAvailable`.
- 40 Flüge zu 3000 Schritten mit Scharfschalten, Entschärfen, Ausfällen einzelner Sensoren und allen Werten von `altitude_source` und `positionSource`; `altitude_lpf` und `altitude_d_lpf` 10, 300, 1000
- `take_update` für beide Abnehmer in zufälliger Folge
- `heading_required` für alle Kombinationen
- Überlauf der Uhr bei 2^32 µs mitten im Flug

## Nicht im Umfang
- Regler

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
