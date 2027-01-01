+++
id = "T-820"
title = "Regler: Hauptfunktion"
status = "done"
layer = "core"
depends = ["T-805", "T-810", "T-815"]
requirements = ["REQ-PID-001"]
targets = []
paths = ["crates/bf-flight/src/pid.rs", "crates/bf-flight/tests/pid.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "crates/bf-flight/src/pid_init.rs:1-110~",
  "crates/bf-flight/src/pid_parts.rs:1-30~",
  "crates/bf-flight/src/pid_level.rs:1-20~",
  "crates/bf-flight/src/pid_crash.rs:1-25~",
  "ref/betaflight/src/main/flight/pid.c:1160-1266",
  "ref/betaflight/src/main/flight/pid.c:1355-1660",
  "ref/betaflight/src/main/flight/pid.c:80-100",
]

[[test]]
id = "T-820-1"
level = "host"
command = 'cargo test -p bf-flight --test pid'
measure = '40000 Takte je Betriebsart bitgleich C, alle Anteile'
expect = 'alle bestanden'
verifies = ["REQ-PID-001"]
+++

# Regler: Hauptfunktion

## Ziel
Der Regler fügt die Bausteine zusammen und schreibt je Achse P, I, D, F und die Summe.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Pid { pub rt: PidRuntime, pub parts: PidParts, pub crash: CrashState, … }
impl Pid {
    pub fn new(p: &PidProfiles, looptime_us: u32, has_acc: bool, serialrx_provider: u8) -> Self;
    /// `pidController`: liest sh.gyro, sh.setpoint, sh.feedforward …, schreibt sh.pid
    pub fn run(&mut self, sh: &mut Shared, p: &PidProfiles, trim: [i16; 2], now_us: u32);
    pub fn set_stabilisation(&mut self, on: bool);
    pub fn set_anti_gravity(&mut self, on: bool);
    pub fn set_iterm_reset(&mut self, on: bool);
}
```

## Vorgaben
- Reihenfolge der Schritte genau wie C. `calculateSpaValues`, `applySpa`, `getSterm`, `wingAdjustSetpoint`, Chirp und Acro-Trainer entfallen; `s` ist immer 0.
- `itermAccelerator` wird bei Gier auf 0 gesetzt und bleibt es bis zum nächsten Aufruf, der es neu rechnet.
- `Anti-Gravity` aus: `antiGravityThrottleD` ebenfalls auf 0.
- D-Anteil: `previousGyroRateDterm` wird auch bei abgeschaltetem D fortgeschrieben.
- `LAUNCH_CONTROL_YAW_ITERM_LIMIT` und `CRASH_RECOVERY_DETECTION_DELAY_US` stehen am Dateianfang. Launch Control ist `sh.launch_control`.
- `set_anti_gravity`: beim Wechsel den Beschleuniger auf 0 setzen.
- Die Funktion wird lang. In Teilfunktionen `level_mode`, `axis_setpoint`, `d_term`, `launch_limits` schneiden, je höchstens 80 Zeilen.
- Tests gegen C: `pidController(*const u8, u32)` über 40000 Takte zu 125 µs mit denselben Eingaben auf beiden Seiten: `gyro.gyroADCf[i]`, `setpointRate`, `feedforwardSmoothed`, `rcDeflection…`, `attitude`, `motorMixRange`, `flightModeFlags` (Acro, ANGLE, HORIZON), `armingFlags`. Vergleich aller `pidData[i].P/I/D/F/Sum` in jedem Takt.
- Dazu je 2000 Takte: Yaw-Spin (`yawSpinDetected`), Gyroüberlauf (`overflowDetected`), Stabilisierung aus, I-Reset, Startkontrolle in drei Arten (`launchControlState`, `u8`: 0 aus, 1 aktiv, 2 ausgelöst), D-Max ein, `level_race_mode`, Beschleunigungsgrenze.

## Nicht im Umfang
- Mischer

## Fertig wenn
- Alle Tests bestanden
