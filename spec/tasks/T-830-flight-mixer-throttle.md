+++
id = "T-830"
title = "Mischer: Gas und Motorgrenzen je Takt"
status = "done"
layer = "core"
depends = ["T-825"]
requirements = ["REQ-MIX-001"]
targets = []
paths = ["crates/bf-flight/src/mixer_throttle.rs", "crates/bf-flight/tests/mixer_throttle.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "crates/bf-flight/src/mixer_init.rs:1-70~",
  "ref/betaflight/src/main/flight/mixer.c:112-288",
  "crates/bf-config/src/gen_pg.rs:2153-2162",
]

[[test]]
id = "T-830-1"
level = "host"
command = 'cargo test -p bf-flight --test mixer_throttle'
measure = 'Gas und Bereich je Zweig über 20000 Takte bitgleich C'
expect = 'alle bestanden'
verifies = ["REQ-MIX-001"]
+++

# Mischer: Gas und Motorgrenzen je Takt

## Ziel
Je Takt werden Gas und nutzbarer Motorbereich bestimmt: Normalbetrieb, dynamischer Leerlauf, Ausgleich der Akkuspannung, 3D.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// die modulweiten Variablen aus mixer.c
pub struct Throttle { pub throttle: f32, pub rc_throttle: f32, pub output_min: f32, pub range_min: f32, pub range_max: f32,
    pub output_range: f32, pub mix_sign: i8, … }
impl Throttle {
    pub fn new() -> Self;
    pub fn update(&mut self, rt: &mut MixerRuntime, sh: &mut Shared, f3d: &Flight3DConfig, midrc: u16, mincheck: u16, dshot: bool, now_us: u32);
}
```

## Vorgaben
- Schreibt auch `sh.rc_throttle`. `pidResetIterm()` ist `sh.pid[i].i = 0` für alle Achsen.
- `(mincheck - 1000) / 2` ist eine Ganzzahl-Division.
- `getMinMotorFrequencyHz()` = `sh.min_motor_hz`, `getBatterySagCellVoltage()` = `sh.sag_cell_voltage`, `wasThrottleRaised()` = `sh.throttle_raised`, `isCrashFlipModeActive()` = `sh.crash_flip`.
- `throttleAngleCorrection` = `sh.throttle_angle_correction` (`i32`, µs).
- `vbatFull - currentCellVoltage` ist in C `float - uint16_t`.
- `motorRangeMinIncrease` und `rcThrottlePrevious` bleiben zwischen den Takten bestehen.
- Tests gegen C: `calculateThrottleAndCurrentMotorEndpoints(u32)`. C-Variablen: `throttle`, `rcThrottle`, `motorOutputMin`, `motorRangeMin`, `motorRangeMax`, `motorOutputRange` (`f32`), `motorOutputMixSign` (`i8`), `minMotorFrequencyHz` (`f32`). Folgen mit 20000 Takten: normal, dynamischer Leerlauf vor und nach dem Abheben, Spannungsausgleich (`getBatterySagCellVoltage` liest `voltageMeter.sagFiltered / batteryCellCount`: `batteryCellCount` als `u8` auf 1 setzen und `sagFiltered` in `voltageMeter` schreiben; `voltageMeter_t` steht in `sensors/voltage.h`), 3D mit beiden Totbandarten, Umkehr mit 250 ms I-Haltung, Uhrüberlauf.

## Nicht im Umfang
- Verteilung auf die Motoren

## Fertig wenn
- Alle Tests bestanden
