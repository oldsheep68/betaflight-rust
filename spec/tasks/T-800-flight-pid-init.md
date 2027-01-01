+++
id = "T-800"
title = "Regler: Laufzeitwerte aus dem Profil"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-PID-001"]
targets = []
paths = ["crates/bf-flight/src/pid_init.rs", "crates/bf-flight/tests/pid_init.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "ref/betaflight/src/main/flight/pid.h:52-70",
  "ref/betaflight/src/main/flight/pid_init.c:42-60",
  "ref/betaflight/src/main/flight/pid_init.c:136-321",
  "ref/betaflight/src/main/flight/pid_init.c:404-581",
  "crates/bf-config/src/gen_pg.rs:840-1008",
]

[[test]]
id = "T-800-1"
level = "host"
command = 'cargo test -p bf-flight --test pid_init'
measure = 'alle Laufzeitwerte für 60 Profile gleich C, vier Filterarten'
expect = 'alle bestanden'
verifies = ["REQ-PID-001"]
+++

# Regler: Laufzeitwerte aus dem Profil

## Ziel
Aus dem PID-Profil entstehen die umgerechneten Verstärkungen, Grenzen und eingerichteten Filter des Reglers.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub enum AxisFilter { None, Pt1(Pt1Filter), Svf(SvfLowpass), Pt2(Pt2Filter), Pt3(Pt3Filter) }
impl AxisFilter { pub fn new(kind: u8, hz: u16, dt: f32, nyquist: u32) -> Self; pub fn apply(&mut self, x: f32) -> f32; }
#[derive(Clone, Copy)] pub struct Gains { pub kp: f32, pub ki: f32, pub kd: f32, pub kf: f32 }
#[derive(Clone, Copy)] pub struct FfParams {                       // braucht rc_feedforward.rs
    pub averaging: u8, pub smooth_factor: f32, pub jitter_factor_inv: f32, pub boost_factor: f32, pub transition: f32,
    pub transition_inv: f32, pub max_rate_limit: u8, pub yaw_hold_gain: f32, pub yaw_hold_time: f32, pub interpolate: bool }
/// Felder wie `pidRuntime_t`, in snake_case, alle `pub`.
pub struct PidRuntime { pub dt: f32, pub pid_frequency: f32, pub gains: [Gains; 3], pub ff: FfParams, … }
impl PidRuntime {
    /// `looptime_us` = Zykluszeit des Reglers; 0 gilt als 1 (siehe Fund F-005)
    pub fn new(p: &PidProfiles, looptime_us: u32, has_acc: bool, serialrx_provider: u8) -> Self;
    /// Verstellung im Flug: nur `pidInitConfig`, Filterzustände bleiben
    pub fn set_config(&mut self, p: &PidProfiles, has_acc: bool, serialrx_provider: u8);
}
```

## Vorgaben
- Weglassen, weil auf dem F405 nicht eingebaut: `USE_ACRO_TRAINER`, `USE_CHIRP`, `USE_WING`, `USE_ADVANCED_TPA`.
- `throttleBoost`, `throttleLpf` sind in C eigene Variablen; hier Felder `throttle_boost`, `throttle_lpf`.
- Die `pid_0_P`-Felder heissen je Achse anders: 0 Roll, 1 Nick, 2 Gier, 3 Level, 4 Mag. Ein kleiner Helfer `coef(p, axis) -> (P, I, D, F)` vermeidet drei Kopien.
- `pidInitFilters` liest `itermRelax` und `itermRelaxCutoff`, die in C erst danach gesetzt werden. Beim Start läuft `pidInit` zweimal, am Ende stimmen sie. `new` nimmt darum gleich die Werte aus dem Profil.
- `new` ist auch der Weg bei einem Profilwechsel; `set_config` gehört zur Verstellung im Flug.
- Filterarten: 0 PT1, 1 SVF, 2 PT2, 3 PT3 (`LowpassFilterType`); andere und SVF ab 0,95 × Nyquist: kein Filter. Notch-Regel für zu hohe Frequenz übernehmen.
- `ANTIGRAVITY_KP` und `_KI` enden im C-Makro mit Semikolon; der Wert ist einfach 0,0034 und 0,34.
- `u8`- und `u16`-Produkte (`rateAccelLimit * 100 * dT`, `crash_time * 1000`) werden in C als `int` gerechnet: vorher nach `i32` oder `f32` umwandeln, kein Überlauf.
- Tests gegen C: 60 zufällige Profile innerhalb der Grenzen aus `PidProfiles`-Standardwerten ± Änderungen, je `fc.boot` und Vergleich aller Felder aus `fc.field_names()`, die mit `pidRuntime.` beginnen, ausser `crashDetectedAtUs`, `antiGravityThrottleD`, `itermAccelerator`, `tpaFactor`, `horizonSmoothingPt1.k` bei `horizon_delay_ms` 0. Weil `boot` die Werte prüft und ändert, das Profil danach aus C zurücklesen: `fc.pg(14)` liefert vier Profile hintereinander.
- Filterausgabe: je Filterart 1000 Werte durch D-Term-Filter 1 und 2.

## Nicht im Umfang
- Dynamische Filter, Regelung

## Fertig wenn
- Alle Tests bestanden
