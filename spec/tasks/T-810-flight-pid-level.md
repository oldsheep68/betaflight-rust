+++
id = "T-810"
title = "Regler: ANGLE und HORIZON"
status = "done"
layer = "core"
depends = ["T-800"]
requirements = ["REQ-PID-001"]
targets = []
paths = ["crates/bf-flight/src/pid_level.rs", "crates/bf-flight/tests/pid_level.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "crates/bf-flight/src/pid_init.rs:1-110~",
  "ref/betaflight/src/main/flight/pid.c:582-602",
  "ref/betaflight/src/main/flight/pid.c:627-752",
]

[[test]]
id = "T-810-1"
level = "host"
command = 'cargo test -p bf-flight --test pid_level'
measure = 'Lageregelung beider Achsen über 20000 Schritte bitgleich C'
expect = 'alle bestanden'
verifies = ["REQ-PID-001"]
+++

# Regler: ANGLE und HORIZON

## Ziel
In ANGLE und HORIZON wird aus dem Knüppel ein Sollwinkel und daraus eine Solldrehrate.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// 0 = keine, 1 = volle Lageregelung
pub fn horizon_strength(rt: &mut PidRuntime, sh: &Shared) -> f32;
/// `trim` = accelerometerTrims [Roll, Nick] in 0,1°; liefert den neuen Sollwert in °/s
pub fn level(rt: &mut PidRuntime, sh: &Shared, angle_limit: u8, axis: usize, trim: [i16; 2], setpoint: f32, horizon_strength: f32) -> f32;
```

## Vorgaben
- Weglassen: `USE_WING`, `GPS_RESCUE_MODE`, `POS_HOLD_MODE`, `ALT_HOLD_MODE`, `LAUNCH_MODE` samt Autopilot. Vor jede solche Stelle ein kurzer Kommentar `// M3: GPS Rescue`.
- Zustand im `PidRuntime`: `angle_target[2]`, `angle_yaw_setpoint`, `attitude_filter[2]`, `angle_feedforward_pt3[2]`, `horizon_smoothing`.
- Die Kopplung liest `angle_target` der anderen Achse, bevor die eigene geschrieben wird. Für Roll ist das Vorzeichen negativ.
- `abs(attitude)` ist eine Ganzzahl-Rechnung, erst danach `* 0.1`.
- `horizonDelayMs == 0`: kein Filter. Sonst gilt der kleinere Wert aus gefiltert und ungefiltert.
- `1.0 / sh.max_rc_rate[axis]` ohne Schutz gegen 0, wie C.
- Tests gegen C: `calcHorizonLevelStrength() -> f32`; `pidLevel(i32, *const u8, *const i16, f32, f32) -> f32`. 20000 Schritte mit wechselnder Lage (`attitude`), Knüppeln (`rcDeflection`, `rcDeflectionSmoothed`), Vorsteuerung (`feedforwardSmoothed`), ANGLE und HORIZON (`flightModeFlags`), beide Achsen abwechselnd; Profile mit `angle_earth_ref` 0/100, `horizon_ignore_sticks` 0/1, `horizon_delay_ms` 0/500.

## Nicht im Umfang
- GPS Rescue, Positions- und Höhenhaltung

## Fertig wenn
- Alle Tests bestanden
