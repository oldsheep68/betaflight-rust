+++
id = "T-920"
title = "Scharfschalten, Entschärfen, Startkontrolle, Durchgehschutz"
status = "done"
layer = "core"
depends = ["T-915"]
requirements = ["REQ-ARM-001"]
targets = []
paths = ["crates/bf-core/src/arm.rs", "crates/bf-core/tests/arm.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:216-300",
  "crates/bf-flight/src/shared.rs:330-430",
  "crates/bf-config/src/gen_pg.rs:2055-2061",
  "crates/bf-config/src/gen_pg.rs:2443-2447",
  "ref/betaflight/src/main/fc/core.c:113-133",
  "ref/betaflight/src/main/fc/core.c:150-168",
  "ref/betaflight/src/main/fc/core.c:273-293",
  "ref/betaflight/src/main/fc/core.c:574-668",
  "ref/betaflight/src/main/fc/core.c:818-826",
  "ref/betaflight/src/main/fc/core.c:930-1022",
  "ref/betaflight/src/main/fc/core.c:1414-1465",
]

[[test]]
id = "T-920-1"
level = "host"
command = 'cargo test -p bf-core --test arm'
measure = '3000 Startlagen gegen C, Grenzwerte des Durchgehschutzes'
expect = 'gleiche Übergänge'
verifies = ["REQ-ARM-001"]
+++

# Scharfschalten, Entschärfen, Startkontrolle, Durchgehschutz

## Ziel
Der Übergang zwischen entschärft und scharf mit allem, was dazu gehört.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq)] pub enum ArmEvent { SpinDirection { reversed: bool }, EnableEdt, CleanTelemetry, ResetRpmLimiter, StartGyroCalibration, HeadfreeOffset, Beep(u8), WarningBeeps(u8) }
pub struct ArmInputs { pub now_us: u32, pub dshot: bool, pub dshot_telemetry: bool, pub edt: bool, pub last_beacon_us: u32, pub gyro_cal_on_first_arm: bool,
    pub auto_disarm_delay_s: u8, pub using_sticks: bool, pub prearm_present: bool, pub first_arm_cal_running: bool }
pub struct ArmControl { pub launch: LaunchState, pub disarm_at_us: u32, pub last_disarm_us: u32, … }
#[derive(Clone, Copy, PartialEq)] pub enum LaunchState { Disabled, Active, Triggered }
impl ArmControl {
    pub fn new() -> Self;
    /// Vorher hat der Aufrufer `ArmingStatus::update` laufen lassen. `emit` erhält die Folgen in der Reihenfolge von C.
    pub fn try_arm(&mut self, sh: &mut Shared, i: &ArmInputs, emit: &mut dyn FnMut(ArmEvent));
    /// nach sh.disarm(): holt sh.disarm_event ab und meldet Drehrichtung und Ton. Bei jedem Durchlauf aufrufen.
    pub fn after_disarm(&mut self, sh: &mut Shared, now_us: u32, dshot: bool, emit: &mut dyn FnMut(ArmEvent));
    pub fn trying_to_arm(&self) -> bool;  pub fn reset_trying(&mut self);  pub fn reset_reason(&mut self);
    /// Teil von processRx: Freigabe nach stabilem Flug
    pub fn runaway_deactivate(&mut self, sh: &Shared, cfg: &PidConfig, now_us: u32, throttle_percent: u8, throttle_active: bool);
    /// Teil von subTaskPidController: Durchgehen erkennen
    pub fn runaway_check(&mut self, sh: &mut Shared, cfg: &PidConfig, now_us: u32, throttle_low: bool);
    pub fn set_runaway_disabled(&mut self, off: bool);
    /// Teil von processRx: Startkontrolle auslösen und zurücksetzen; schreibt sh.launch_control
    pub fn launch_update(&mut self, sh: &mut Shared, throttle_percent: u8, trigger_percent: u8, allow_reset: bool);
}
```

## Vorgaben
- `gyroStartCalibration(true)` steht in `tryArm` **vor** der Statusprüfung: Der Aufrufer (T-925) meldet das selbst; `StartGyroCalibration` hier nicht senden.
- `DSHOT_BEACON_GUARD_DELAY_US` ist 1200000 µs. In dieser Zeit wird nicht scharf geschaltet, nur gemerkt.
- Crashflip gibt es nur mit DShot: `sh.crash_flip` folgt dem Schalter im Moment des Scharfschaltens.
- `ffs(x)`: Nummer des niedrigsten gesetzten Bits ab 1, 0 bei 0.
- `after_disarm`: Ton nur ohne `RUNAWAY_TAKEOFF` und `CRASH_DETECTED`; Drehrichtung normal nur mit DShot und ohne 3D.
- Durchgehschutz: PID-Summe ab 600 und Drehrate über 15 °/s (Roll, Nick) oder 50 °/s (Gier) für mehr als 75 ms entschärft mit Sperre. `gyroAbsRateDps` ist `fabsf(sh.gyro[..])`. `currentTimeUs > runawayTakeoffTriggerUs` ohne Überlaufschutz wie C.
- `deactivateDelay * 1000`: `uint16_t` mal `int`.
- Flächenmodelle, GPS, Blackbox, OSD-Statistik, Betriebsstunden: entfallen.
- Tests gegen C: `tryArm()` und `disarm(u8)` aus 3000 Startlagen mit `armingFlags`, `armingDisableFlags`, `launchControlState`, `crashFlipModeActive`; Durchgehschutz über `processRx`-Folgen ist aufwendig, darum hier als Zeitfolgen mit Grenzwerten: 599/600, 15/15,1 °/s, 75,0/75,1 ms, Freigabe nach `runaway_takeoff_deactivate_delay`, halbe Zeit ab 75 % Gas.

## Nicht im Umfang
- Auswertung der Knüppel und Schalter

## Fertig wenn
- Alle Tests bestanden
