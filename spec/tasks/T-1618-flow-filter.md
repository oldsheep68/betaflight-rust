+++
id = "T-1618"
title = "Optischen Fluss drehen und Drehraten abziehen"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-RANGE-001"]
targets = []
paths = ["crates/bf-io/src/range/flow.rs", "crates/bf-io/tests/range_flow.rs"]
context = [
  "ref/betaflight/src/main/sensors/opticalflow.c:68-71",
  "ref/betaflight/src/main/sensors/opticalflow.c:150-160",
  "ref/betaflight/src/main/sensors/opticalflow.c:170-259",
  "ref/betaflight/src/main/sensors/opticalflow.c:261-264",
  "ref/betaflight/src/main/sensors/opticalflow.c:270-272",
  "ref/betaflight/src/main/drivers/opticalflow/opticalflow.h:27-31",
  "ref/betaflight/src/main/drivers/opticalflow/opticalflow.h:47-49",
  "crates/bf-io/src/range/mod.rs",
  "crates/bf-config/src/gen_pg.rs:2269-2275",
  "crates/bf-io/tests/common/range.rs:59-75",
  "crates/bf-io/tests/common/range.rs:111-140",
  "crates/bf-io/tests/common/range.rs:245-262",
]

[[test]]
id = "T-1618-1"
level = "host"
command = 'cargo test -p bf-io --test range_flow'
measure = 'Raten, Gültigkeit, Güte und Zeit bitgleich mit opticalflow.c über 500 zufällige Abläufe'
expect = 'gleich'
verifies = ["REQ-RANGE-001"]
+++

# Optischen Fluss drehen und Drehraten abziehen

## Ziel
Messung des Flusssensors in die Achsen des Copters drehen und die Eigendrehung abziehen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// C: `opticalflow_t`
pub struct OpticalFlow {
    pub quality: i16,
    /// rad/s, wie gemessen. C: `rawFlowRates`
    pub raw: [f32; 2],
    /// rad/s, gedreht und ohne Eigendrehung. C: `processedFlowRates`
    pub rates: [f32; 2],
    /// C: `flowRateValid`
    pub valid: [bool; 2],
    pub time_us: u32,
    // dazu Drehung, Spiegelung und die letzten 16 Drehraten
}
impl OpticalFlow {
    /// C: opticalflowInit
    pub fn new(cfg: &OpticalflowConfig, info: &FlowInfo, now_us: u32) -> Self;
    /// `gyro_dps`: gefilterte Drehraten, X und Y. `false`: keine neue Messung (die Güte gilt trotzdem). C: opticalflowProcess
    pub fn process(&mut self, data: &FlowData, gyro_dps: [f32; 2]) -> bool;
    /// C: isOpticalflowHealthy
    pub fn is_healthy(&self, now_us: u32) -> bool;
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich. Darum Reihenfolge und Klammern genau wie in C, `f32` überall, `libm::cosf` und `libm::sinf`. `DEGREES_TO_RADIANS(x)` ist `x * RAD` mit `RAD = M_PIf / 180.0` als `f32`, `M_PIf = 3.14159265358979323846_f32`.
- Der Faktor der Spiegelung wird auch ohne Spiegelung multipliziert.
- Speicherplatz mit Zeit 0 gilt wie in C als leer (`// C-COMPAT`), kein `Option` daraus machen.
- `ABS` auf dem Zeitabstand mit `wrapping_abs`. Bei gleichem Abstand gewinnt der kleinere Platz im Ringpuffer.
- Eine Achse über 200 °/s behält ihren letzten Wert. `DEBUG_SET` entfällt.

## Tests
`CSensor::new(hardware::PB04, flow_hardware::PB04, |f| …)` mit `rotation` und `flip_x`; Rust mit demselben `OpticalflowConfig` und `c.flow_info()`, `time_us` nach dem Start aus `c.flow_state().time_us` übernehmen. Je Schritt `feed(zeit, &[])`, `process_flow(data, gyro)`, dann alle Felder gegen `flow_state()` und `flow_healthy()`.
- `rotation` 0 bis 359 in Schritten von 1, mit und ohne Spiegelung, je eine Messung
- Verzögerung: 40 Messungen im Abstand von 5, 10, 20 und 100 ms mit Drehraten, die mit jeder Messung wachsen
- Drehraten genau ±200, knapp darüber, 0, −0
- gleiche Zeit zweimal mit anderer Güte; Zeit über `u32::MAX` hinweg; `time_us` 0
- Ausfall nach 99 999, 100 000 und 100 001 µs
- 500 zufällige Abläufe zu 100 Messungen: Abstand 1 bis 60 ms, Raten ±10, Drehraten ±400

## Nicht im Umfang
- Die Treiber (T-1610 bis T-1614), Auswertung in der Positionsschätzung

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
