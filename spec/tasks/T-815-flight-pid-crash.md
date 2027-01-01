+++
id = "T-815"
title = "Regler: Absturzerkennung, Startkontrolle, Landeerkennung"
status = "done"
layer = "core"
depends = ["T-800"]
requirements = ["REQ-PID-001"]
targets = []
paths = ["crates/bf-flight/src/pid_crash.rs", "crates/bf-flight/tests/pid_crash.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "crates/bf-flight/src/pid_init.rs:1-110~",
  "ref/betaflight/src/main/flight/pid.c:754-826",
  "ref/betaflight/src/main/flight/pid.c:994-1020",
  "ref/betaflight/src/main/flight/pid.c:1026-1062",
]

[[test]]
id = "T-815-1"
level = "host"
command = 'cargo test -p bf-flight --test pid_crash'
measure = 'Folgen für Absturz, Landung und Startkontrolle gleich C'
expect = 'alle bestanden'
verifies = ["REQ-PID-001"]
+++

# Regler: Absturzerkennung, Startkontrolle, Landeerkennung

## Ziel
Die Schutzfunktionen des Reglers: Absturz erkennen und abfangen, Aufsetzen erkennen, Startkontrolle.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// pidCrashRecovery_e: 0 OFF, 1 ON, 2 BEEP, 3 DISARM
#[derive(Default)] pub struct CrashState { pub active: bool, pub detected_at_us: u32, pub beep: bool }
impl CrashState {
    pub fn handle(&mut self, rt: &PidRuntime, sh: &mut Shared, mode: u8, trim: [i16; 2], axis: usize, now_us: u32, setpoint: &mut f32, error_rate: &mut f32);
    pub fn detect(&mut self, rt: &PidRuntime, sh: &mut Shared, mode: u8, axis: usize, now_us: u32, delta: f32, error_rate: f32);
}
pub fn disarm_on_impact(sh: &mut Shared, threshold: f32);
pub fn launch_control_rate(rt: &PidRuntime, sh: &Shared, axis: usize, trim_pitch: i16) -> f32;
```

## Vorgaben
- `disarm(reason)` ist `sh.disarm(DisarmReason::…)`, `setArmingDisabled(x)` ist `sh.set_arming_disabled(disable::X, true)`.
- `BEEP_ON`/`BEEP_OFF` setzen `self.beep`. `inCrashRecoveryMode` und `crashDetectedAtUs` liegen hier, nicht in `PidRuntime`.
- Achtung: Beim Absturz wird mit ausgelöstem `DISARM` sofort im selben Takt entschärft; danach sieht der Mischer `!armed()`.
- `disarm_on_impact` ohne Autopilot: nur der Zweig mit zentrierten Knüppeln und Gas unter 5 %, Empfindlichkeit 1,0. Bei GPS Rescue und Höhenhaltung steht der Zweig für M3 als Kommentar.
- Die Zahl der `launchControlMode`: 0 NORMAL, 1 PITCHONLY, 2 FULL.
- Tests gegen C über Folgen: `detectAndSetCrashRecovery(u8, i32, u32, f32, f32)` und `handleCrashRecovery(u8, *const i16, i32, u32, f32, *mut f32, *mut f32)` mit Absturz, Verzögerung, Rückkehr zur Waagerechten, Zeitablauf, ohne Beschleunigungssensor (`enabledSensors`). Verglichen werden `pidRuntime.inCrashRecoveryMode`, Sollwert, Fehler, I-Anteil, `armingFlags`, `armingDisableFlags`.
- `disarmOnImpact(f32, bool)` mit `acc.jerkMagnitude`, `rcThrottle` (`f32`), `maxRcDeflectionAbs` und `wasThrottleRaised` (Variable `throttleRaised`, `bool`). `applyLaunchControl(i32, *const i16) -> f32` für alle Achsen, Arten und Winkel um die Grenze.

## Nicht im Umfang
- Autopilot-Landung

## Fertig wenn
- Alle Tests bestanden
