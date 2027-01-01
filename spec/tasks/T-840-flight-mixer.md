+++
id = "T-840"
title = "Mischer: Hauptfunktion"
status = "done"
layer = "core"
depends = ["T-820", "T-835", "T-838"]
requirements = ["REQ-MIX-001", "REQ-MOT-002"]
targets = []
paths = ["crates/bf-flight/src/mixer.rs", "crates/bf-flight/tests/mixer.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "crates/bf-flight/src/mixer_init.rs:1-70~",
  "crates/bf-flight/src/mixer_throttle.rs:1-30~",
  "crates/bf-flight/src/mixer_adjust.rs:1-40~",
  "crates/bf-flight/src/mixer_crashflip.rs:1-20~",
  "crates/bf-flight/src/pid.rs:1-30~",
  "crates/bf-flight/src/pid_parts.rs:1-30~",
  "ref/betaflight/src/main/flight/mixer.c:535-568",
  "ref/betaflight/src/main/flight/mixer.c:693-880",
]

[[test]]
id = "T-840-1"
level = "host"
command = 'cargo test -p bf-flight --test mixer'
measure = '40000 Takte je Konfiguration bitgleich C; entschärft immer Ruhewert'
expect = 'alle bestanden'
verifies = ["REQ-MIX-001", "REQ-MOT-002"]
+++

# Mischer: Hauptfunktion

## Ziel
Aus Reglerausgang und Gas entstehen die Motorwerte eines Takts.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Mixer { pub rt: MixerRuntime, pub thr: Throttle, pub motor: [f32; 8], pub motor_disarmed: [f32; 8], pub throttle_out: f32, … }
pub struct MixInput<'a> { pub mixer: &'a MixerConfig, pub flight3d: &'a Flight3DConfig, pub rates: &'a ControlRateProfiles, pub profile: &'a PidProfiles,
    pub rx: &'a RxConfig, pub kv: u16, pub dshot: bool, pub dshot_telemetry: bool, pub battery_voltage: u16, pub cos_tilt: f32 }
impl Mixer {
    pub fn new(rt: MixerRuntime) -> Self;                      // motor und motor_disarmed = disarm-Wert
    /// `mixTable`. `Some(gas)`: Der Aufrufer stellt damit die dynamischen Gyrofilter nach (`dynLpfGyroUpdate`).
    pub fn run(&mut self, sh: &mut Shared, pid: &mut Pid, inp: &MixInput, now_us: u32) -> Option<f32>;
    pub fn motors_running(&self, sh: &Shared) -> bool;
    pub fn motors_saturated(&self, maxthrottle: u16) -> bool;
    pub fn stop(&mut self);                                    // alle auf disarm
}
```

## Vorgaben
- Reihenfolge genau wie `mixTable`. `throttle_out` ist `mixerThrottle` (`mixerGetThrottle`).
- Im Crashflip endet die Funktion sofort; Anti-Gravity bekommt dann bewusst kein Gas (Kommentar in C).
- `dynLpfDTermUpdate` hier über `dyn_lpf_dterm_update(&mut pid.rt, …)`; beide Filter werden höchstens alle 5 ms und nur bei neuer Hundertstelstufe nachgestellt. Vorwert startet bei −1.
- `throttle_boost` und `throttle_lpf` stehen in `pid.rt`.
- `autopilotStopsMotor`, Höhenhaltung, GPS Rescue: entfallen, Kommentar `// M3`.
- `MOTOR_STOP` prüft den Rohkanal `sh.rc_data[THROTTLE]` gegen `rc_us_to_norm(mincheck)`.
- `i16`-Grenzen `pidSumLimit` nach `f32` wandeln, erst dann negieren.
- Tests gegen C: `mixTable(u32)` über 40000 Takte mit gesetzten `pidData[i].Sum`, `rcCommand`, `rcData`, `armingFlags`, `flightModeFlags`, `rcModeActivationMask`, `airmodeEnabled`-Zustand. Verglichen werden `motor`, `motorMixRange`, `mixerThrottle`, `pidRuntime.tpaFactor`, `pidRuntime.antiGravityThrottleD`. Konfigurationen: vier Verteilungen, Airmode ein/aus, MOTOR_STOP, Gaslimit SCALE und CLIP, Gas-Boost, Schublinearisierung, dynamischer Leerlauf, Drehzahlgrenze, Startkontrolle PITCHONLY, Yaw-Spin, Hexa.
- Sicherheit: In allen Folgen gilt bei `!armed()` ohne Crashflip `motor == motor_disarmed`; eigener Test.

## Nicht im Umfang
- Servos, Ausgabe an die Regler

## Fertig wenn
- Alle Tests bestanden
