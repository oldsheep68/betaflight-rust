+++
id = "T-775"
title = "Lageschätzung im Takt: Verstärkung, Gültigkeit, Gaskorrektur"
status = "done"
layer = "core"
depends = ["T-770"]
requirements = ["REQ-ATT-001"]
targets = []
paths = ["crates/bf-flight/src/imu_update.rs", "crates/bf-flight/tests/imu_update.rs", "crates/bf-flight/src/lib.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "crates/bf-flight/src/imu.rs:1-60~",
  "ref/betaflight/src/main/flight/imu.c:72-84",
  "ref/betaflight/src/main/flight/imu.c:352-356",
  "ref/betaflight/src/main/flight/imu.c:464-526",
  "ref/betaflight/src/main/flight/imu.c:872-903",
  "ref/betaflight/src/main/flight/imu.c:910-940",
  "ref/betaflight/src/main/flight/imu.c:1056-1063",
]

[[test]]
id = "T-775-1"
level = "host"
command = 'cargo test -p bf-flight --test imu_update'
measure = 'Verstärkung, Lage, Gaskorrektur und Gültigkeit gleich C'
expect = 'alle bestanden'
verifies = ["REQ-ATT-001"]
+++

# Lageschätzung im Takt: Verstärkung, Gültigkeit, Gaskorrektur

## Ziel
Die Lage wird im 100-Hz-Takt fortgeschrieben, nach dem Einschalten und nach einer Landung schnell, im Flug langsam.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// imu_update.rs
pub struct AccInput { pub adc: [f32; 3], pub magnitude: f32, pub updated_once: bool }
pub struct Attitude { pub imu: Imu, … }          // stateTimeout, arState, previousIMUUpdateTime
impl Attitude {
    pub fn new(cfg: &ImuConfig, throttle: &ThrottleCorrectionConfig) -> Self;
    pub fn kp_gain(&mut self, now_us: u32, armed: bool, use_acc: bool, gyro_dps: [f32; 3]) -> f32;
    /// `gyro_avg` = gyroGetFilteredDownsampled in °/s. `false`: keine Beschleunigung, nichts gerechnet.
    pub fn update(&mut self, now_us: u32, sh: &mut Shared, gyro_avg: [f32; 3], acc: &AccInput) -> bool;
    pub fn is_upright(&self, sh: &Shared) -> bool;
}
```

## Vorgaben
- `update` rechnet nur mit `sensor::ACC` und `updated_once`; sonst setzt es `sh.jerk_magnitude = 0` und liefert `false`.
- `dt` ist die Zeit seit dem letzten Aufruf; beim ersten Aufruf zählt sie ab 0, wie in C.
- Kursfehler sind 0, bis GPS und Kompass portiert sind. Die Reihenfolge ist `mahony`, `update_euler`, dann `sh.throttle_angle_correction`.
- Gaskorrektur nur, wenn `throttle_correction_value` ungleich 0, `ANGLE` oder `HORIZON` aktiv und scharf; sonst 0. `M_PIf` ist `core::f32::consts::PI`.
- Zustände der Verstärkung genau übernehmen, auch das Durchfallen von `stRestart` nach `stQuiet` im selben Aufruf und `cmpTimeUs` mit Überlauf der Uhr.
- `gyro_dps` und `gyro_avg` sind in °/s; `mahony` erwartet rad/s (`DEGREES_TO_RADIANS`: `x * RAD`, `RAD` aus `bf_common::maths`).
- Tests gegen C: `imuCalcKpGain(u32, bool, *mut f32) -> f32` über die Folge ruhig, bewegt, 250 ms ruhig, 500 ms schnell, normal, scharf, entschärft, samt Uhrüberlauf. `imuUpdateAttitude(u32)` über 5 s mit `acc.accADC.v[i]`, `acc.accMagnitude`, `acc.isAccelUpdatedAtLeastOnce` und der Variable `gyroFilteredDownsampled` (`[f32; 3]`). `isUpright` bei `small_angle` 25 und 180. Gaskorrektur (`throttleAngleCorrection`, `i32`) für 0..180° Neigung.

## Nicht im Umfang
- GPS-Kurs, Kompass

## Fertig wenn
- Alle Tests bestanden
