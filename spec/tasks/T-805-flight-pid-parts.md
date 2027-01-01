+++
id = "T-805"
title = "Regler: TPA, Anti-Gravity, I-Term-Behandlung, dynamisches D-Filter"
status = "done"
layer = "core"
depends = ["T-800"]
requirements = ["REQ-PID-001"]
targets = []
paths = ["crates/bf-flight/src/pid_parts.rs", "crates/bf-flight/tests/pid_parts.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "crates/bf-flight/src/pid_init.rs:1-110~",
  "ref/betaflight/src/main/flight/pid.c:442-457",
  "ref/betaflight/src/main/flight/pid.c:512-531",
  "ref/betaflight/src/main/flight/pid.c:556-562",
  "ref/betaflight/src/main/flight/pid.c:570-577",
  "ref/betaflight/src/main/flight/pid.c:903-983",
  "ref/betaflight/src/main/flight/pid.c:1065-1090",
  "ref/betaflight/src/main/flight/pid.c:1691-1733",
  "ref/betaflight/src/main/flight/pid.h:160-215",
]

[[test]]
id = "T-805-1"
level = "host"
command = 'cargo test -p bf-flight --test pid_parts'
measure = 'jeder Baustein über 10000 Schritte bitgleich C'
expect = 'alle bestanden'
verifies = ["REQ-PID-001"]
+++

# Regler: TPA, Anti-Gravity, I-Term-Behandlung, dynamisches D-Filter

## Ziel
Die einzeln prüfbaren Bausteine des Reglers.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct PidParts { pub tpa_factor: f32, pub anti_gravity_throttle_d: f32, … }   // isTpaLowFaded, previousThrottle, previousSetpoint[3]
impl PidParts {
    pub fn new() -> Self;
    pub fn update_tpa(&mut self, rt: &PidRuntime, throttle: f32);
    pub fn update_anti_gravity(&mut self, rt: &mut PidRuntime, throttle: f32);
    pub fn acceleration_limit(&mut self, rt: &PidRuntime, axis: usize, setpoint: f32) -> f32;
}
pub fn apply_thrust_linearization(rt: &PidRuntime, motor: f32) -> f32;
pub fn compensate_thrust_linearization(rt: &PidRuntime, throttle: f32) -> f32;
pub fn rotate_iterm(rt: &PidRuntime, sh: &mut Shared);
/// liefert den neuen `itermErrorRate`
pub fn iterm_relax(rt: &mut PidRuntime, sh: &Shared, axis: usize, iterm: f32, gyro_rate: f32, error_rate: f32, setpoint: f32) -> f32;
#[derive(Clone, Copy, PartialEq)] pub enum Term { P, D }
pub fn tpa_for(tpa_mode: u8, factor: f32, term: Term) -> f32;
pub fn dyn_lpf_cutoff(throttle: f32, min: u16, max: u16, expo: u8) -> f32;
pub fn dyn_lpf_dterm_update(rt: &mut PidRuntime, throttle: f32);
```

## Vorgaben
- Wie `isTpaActive` und `tpa_mode` wirken, steht in `pid.h`. Ohne `USE_ADVANCED_TPA` und `USE_WING` bleibt nur der klassische Zweig.
- `isTpaLowFaded` wird beim ersten Überschreiten der unteren Schwelle gesetzt und nie zurückgesetzt, ausser bei `tpaLowAlways`.
- `rotateVector` überschreibt `v` während der Schleife: gleiche Reihenfolge `newV`, `v[i_2]`, `v[i_1]`.
- `pt1FilterApply(windupLpf)` läuft auch, wenn `itermRelax` aus ist.
- `dynThrottle(x)` ist `x * (1 - (x * x) / 3) * 1.5` (`gyro.c`). `dynLpfFilter` richtet sich nach der Art des ersten D-Filters, aber nur bei `dterm_lpf1_dyn_min_hz > 0`.
- `dyn_lpf_cutoff`: `dynLpfMax - dynLpfMin` ist in C `int` und kann negativ sein.
- Tests gegen C: jede Funktion mit 10000 Zufallswerten nacheinander, Zustand läuft auf beiden Seiten mit. C-Namen und Typen: `pidUpdateTpaFactor(f32)`, `pidUpdateAntiGravityThrottleFilter(f32)`, `accelerationLimit(i32, f32) -> f32`, `applyItermRelax(i32, f32, f32, *mut f32, *mut f32)`, `getTpaFactor(*const u8, i32, u8) -> f32` (Term P = 0, I = 1, D = 2; Profilzeiger aus `currentPidProfile`), `dynLpfDTermUpdate(f32)`. Mindestens drei Profile: Standard, TPA unten aktiv mit und ohne `tpa_low_always`, `iterm_relax` 0..4 mit beiden Arten.

## Nicht im Umfang
- Lageregelung, Hauptschleife

## Fertig wenn
- Alle Tests bestanden
