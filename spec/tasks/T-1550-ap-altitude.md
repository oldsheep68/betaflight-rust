+++
id = "T-1550"
title = "Autopilot: Gas für eine Zielhöhe, Landung"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-NAV-002"]
targets = []
paths = ["crates/bf-nav/src/ap_altitude.rs", "crates/bf-nav/tests/ap_altitude.rs"]
context = [
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:112-118",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:170-180",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:289-297",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:349-361",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:387-392",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:394-404",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:406-413",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:415-418",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:420-473",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:490-494",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1535-1538",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1540-1549",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1551-1558",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1565-1576",
  "ref/betaflight/src/main/flight/autopilot_multirotor.h:30-30",
  "crates/bf-config/src/gen_pg.rs:1749-1812",
  "crates/bf-common/src/maths.rs:284-288",
  "crates/bf-nav/src/input.rs:84-93",
  "crates/bf-nav/tests/common/mod.rs:321-343",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:353-371",
  "crates/bf-nav/tests/common/mod.rs:375-388",
  "crates/bf-nav/tests/common/mod.rs:397-411",
  "crates/bf-nav/tests/common/mod.rs:416-431",
  "crates/bf-nav/tests/common/mod.rs:444-447",
  "crates/bf-nav/tests/common/mod.rs:391-394",
]

[[test]]
id = "T-1550-1"
level = "host"
command = 'cargo test -p bf-nav --test ap_altitude'
measure = 'Gas gegen autopilot_multirotor.c über 300 zufällige Folgen zu 200 Schritten'
expect = 'bitgleich'
verifies = ["REQ-NAV-002"]
+++

# Autopilot: Gas für eine Zielhöhe, Landung

## Ziel
Der Regler, der eine Höhe hält, und die Landung mit fallender Sinkrate.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

## Schnittstelle
```rust
/// Gemessener Abstand der Aufrufe, begrenzt auf ein Viertel bis das Vierfache. C: autopilotTaskIntervalUs
pub fn task_interval_us(measured_us: i32, nominal_us: u32) -> u32;
/// C: landingProfile_t
#[derive(Clone, Copy, Debug, PartialEq)] pub struct LandingProfile { pub touchdown_cm_s: f32, pub max_cm_s: f32 }
/// Eingaben eines Durchlaufs
#[derive(Clone, Copy)] pub struct AltInputs<'a> {
    pub now_us: u32,
    /// Höhe, Steigrate und Beschleunigung: Achse `UP`
    pub est: &'a Estimate,
    /// C: getCosTiltAngle()
    pub cos_tilt: f32,
    pub cfg: &'a AutopilotConfig,
    /// C: rxConfig()->mincheck
    pub mincheck: u16,
}
#[derive(Clone, Debug)] pub struct AltitudeControl { … }
impl AltitudeControl {
    /// C: der Teil für die Höhe in autopilotInit
    pub fn new(cfg: &AutopilotConfig) -> Self;
    /// C: resetAltitudeControl
    pub fn reset(&mut self);
    /// C: autopilotGetEffectiveHoverThrottlePwm
    pub fn hover_pwm(&self, cfg: &AutopilotConfig) -> u16;
    /// C: autopilotCaptureHoverThrottleForAltHold, `throttle` = rcCommand[THROTTLE]
    pub fn capture_hover(&mut self, cfg: &AutopilotConfig, throttle: f32);
    pub fn clear_hover(&mut self);
    /// C: altitudeControl
    pub fn control(&mut self, inp: &AltInputs, target_cm: f32, interval_us: u32, target_velocity: f32, velocity_limit: f32);
    /// C: autopilotLand
    pub fn land(&mut self, inp: &AltInputs, profile: &LandingProfile, start_cm: f32, interval_us: u32);
    /// C: autopilotIsLanding
    pub fn is_landing(&mut self, now_us: u32) -> bool;
    pub fn landing_target_cm(&self) -> f32;
    /// 0 bis 1. C: getAutopilotThrottle
    pub fn throttle(&self) -> f32;
}
/// C: isBelowLandingAltitude
pub fn below_landing_altitude(est: &Estimate, cfg: &AutopilotConfig) -> bool;
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- `new` rechnet die Verstärkungen aus und merkt sie sich, wie `autopilotInit`; spätere Änderungen der Einstellung wirken erst nach dem Neustart. `hoverThrottle`, `throttleMin`, `throttleMax` und `landingAltitudeM` liest C dagegen bei jedem Aufruf.
- `US_TO_INTERVAL(us)`: `us as f32 * 1e-6`. `rcThrottleToUs(t)`: `1000.0 + t * 1000.0`.
- `constrainf(x, lo, hi)`: erst `lo`, dann `hi` prüfen wie in C. `f32::clamp` gerät in Panik, wenn `lo > hi` ist; bei Werten aus der Einstellung ausschreiben.
- `scaleRangef` mit `max(mincheck, 1000)` als unterer Grenze.
- `task_interval_us`: 0 oder negativ ergibt die Nennzeit.

## Tests
`common::boot(&cfg)` mit zufälligen `AutopilotConfig`-Werten (auch `altitudeD` 0 und `hoverThrottle` 0), `set_c_estimate`, `rMat.m[2][2]` über `Scene`. C: `altitudeControl(f32, u32, f32, f32)`, `autopilotLand(*const [f32; 2], f32, u32)`.
- 300 Folgen zu 200 Schritten: Höhe −500 bis 15 000 cm, Steigrate bis ±2000, Ziel ±1000 daneben, Grenze 0, 1, 500; Gas (`throttleOut`) und `altitudeI` nach jedem Schritt
- Landung über mehrere Aufrufe, Unterbruch von 99 999 und 100 000 µs, `altitudeControl` dazwischen
- Schwebegas: gemerkt mit Gas 0 bis 1, gelöscht, fest eingestellt
- `task_interval_us` für −1, 0, 1, 2499, 2500, 40 000, 40 001

## Nicht im Umfang
- Wahl der Zielhöhe

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
