+++
id = "T-785"
title = "Knüppelwerte aus den Empfängerkanälen"
status = "done"
layer = "core"
depends = ["T-770", "T-780"]
requirements = ["REQ-RC-001"]
targets = []
paths = ["crates/bf-flight/src/rc.rs", "crates/bf-flight/tests/rc.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "ref/betaflight/src/main/fc/rc.c:706-776",
  "crates/bf-config/src/gen_pg.rs:2301-2305",
  "crates/bf-config/src/gen_pg.rs:2153-2162",
  "crates/bf-flight/src/rates.rs:1-40~",
  "crates/bf-common/src/maths.rs:203-216",
]

[[test]]
id = "T-785-1"
level = "host"
command = 'cargo test -p bf-flight --test rc'
measure = 'Steuerwerte für alle Zweige bitgleich C'
expect = 'alle bestanden'
verifies = ["REQ-RC-001"]
+++

# Knüppelwerte aus den Empfängerkanälen

## Ziel
Aus den normierten Kanälen entstehen die Steuerwerte `rc_command` für Roll, Nick, Gier und Gas.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct RcParams<'a> { pub rx: &'a RxConfig, pub controls: &'a RcControlsConfig, pub flight3d: &'a Flight3DConfig, pub curve: &'a ThrottleCurve }
/// Schreibt sh.rc_command und sh.motors_reversed.
pub fn update_rc_commands(sh: &mut Shared, imu: &mut Imu, p: &RcParams);
/// Setzt Gier in rc_command und setpoint auf 0.
pub fn reset_yaw_axis(sh: &mut Shared);
```

## Vorgaben
- `RxConfig`-Felder hier: `midrc`, `mincheck` (`u16`, µs). Einheiten über die Funktionen in `shared.rs`.
- `GET_DIRECTION(x)` ist `x ? -1 : 1`, davor steht ein Minus: Normal wird Gier negiert.
- `getLowVoltageCutoff()`: `sh.low_voltage_cutoff` ist `Some(Prozent)`, wenn aktiv.
- `sh.motors_reversed` ändert sich nur mit `switched_mode3d`; sonst bleibt der alte Wert.
- Headfree benutzt `imu.headfree_transform`.
- Tests gegen C: `rcData` (`[f32; 18]`) setzen, `updateRcCommands` aufrufen, `rcCommand` (`[f32; 4]`) und `reverseMotors` vergleichen. 20000 Zufallsfälle mit Kanälen −1,2..1,2 über Konfigurationen mit `deadband` 0, 10, 32, `yaw_control_reversed`, 3D ein und aus, `switched_mode3d`, Box 3D (`rcModeActivationMask`, `u64`), Headfree mit und ohne ANGLE, Unterspannungsgrenze (`lowVoltageCutoff` ist `{ bool enabled; u8 percentage; u32 startTime }`), aktivem Failsafe (`failsafeState`: erstes Byte prüfen).
- 3D ist `feature::F3D`; C liest `runtimeFeatureMask` (`u32`).

## Nicht im Umfang
- Filterung und Sollraten

## Fertig wenn
- Alle Tests bestanden
