+++
id = "T-823"
title = "Motorwerte: Grenzen und Umrechnung"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-MIX-001"]
targets = []
paths = ["crates/bf-flight/src/motor_range.rs", "crates/bf-flight/tests/motor_range.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:200-430",
  "ref/betaflight/src/main/drivers/dshot.c:59-73",
  "ref/betaflight/src/main/drivers/dshot.c:81-121",
  "ref/betaflight/src/main/drivers/motor.c:156-193",
  "ref/betaflight/src/main/drivers/motor.c:237-263",
  "ref/betaflight/src/main/drivers/motor.c:368-376",
  "ref/betaflight/src/main/drivers/pwm_output.c:34-49",
  "ref/betaflight/src/main/drivers/dshot.h:28-60",
  "ref/betaflight/src/main/drivers/motor_types.h:25-60",
  "ref/betaflight/src/main/common/maths.h:60-90",
  "crates/bf-config/src/gen_pg.rs:86-106",
  "crates/bf-config/src/gen_pg.rs:2153-2162",
]

[[test]]
id = "T-823-1"
level = "host"
command = 'cargo test -p bf-flight --test motor_range'
measure = 'Grenzen für alle Protokolle, 65536 Umrechnungen in beide Richtungen gleich C'
expect = 'alle bestanden'
verifies = ["REQ-MIX-001"]
+++

# Motorwerte: Grenzen und Umrechnung

## Ziel
Bereich der Motorausgabe je Protokoll und Umrechnung zwischen 1000..2000 und Ausgabewert.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotorEndpoints { pub low: f32, pub high: f32, pub disarm: f32, pub deadband3d_high: f32, pub deadband3d_low: f32 }
pub fn is_dshot(protocol: u8) -> bool;
/// `limit` 0..1 aus motor_output_limit
pub fn endpoints(m: &MotorConfig, f3d: Option<&Flight3DConfig>, limit: f32) -> MotorEndpoints;
pub fn dshot_from_external(us: u16, f3d: bool) -> f32;
pub fn dshot_to_external(value: f32, f3d: bool) -> u16;
/// geschätzte Höchstdrehzahl
pub fn estimate_max_rpm(kv: u16, battery_voltage: u16) -> f32;
```

## Vorgaben
- `f3d` ist `Some`, wenn `feature::F3D` aktiv ist. Ohne 3D bleiben die beiden 3D-Werte in C unverändert; hier 0.
- `DEFINE_SCALE_FN` in `maths.h` nachlesen: Reihenfolge von Multiplikation und Division genau übernehmen, sonst weichen letzte Stellen ab.
- `CONVERT_PARAMETER_TO_PERCENT(x)` ist `0.01 * x`; der Aufruf teilt vorher schon durch 100.
- Welche Protokolle DShot sind und welche analog, aus `motor_types.h` und `checkMotorProtocolEnabled`. ProShot zählt als DShot. Unbekannte und abgeschaltete: `low = high = disarm` wie C sie lässt; im Test festhalten.
- DShot-Werte 1..47 sind Befehle und dürfen nie als Gas herauskommen: Test über alle 65536 Eingaben von `dshot_from_external`: Ergebnis 0 oder 48..=2047.
- Tests gegen C: `dshotInitEndpoints`/`analogInitEndpoints(*const u8, f32, *mut f32 × 5)`, `dshotConvertFromExternal(u16) -> f32`, `dshotConvertToExternal(f32) -> u16`, `motorEstimateMaxRpm() -> f32`, mit und ohne 3D.

## Nicht im Umfang
- Ausgabe an die Hardware

## Fertig wenn
- Alle Tests bestanden
