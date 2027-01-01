+++
id = "T-540"
title = "Sensor- und Boardausrichtung"
status = "done"
layer = "core"
depends = ["T-535"]
requirements = ["REQ-GYRO-002"]
targets = []
paths = ["crates/bf-sensors/src/alignment.rs", "crates/bf-sensors/tests/alignment.rs"]
context = [
  "ref/betaflight/src/main/common/sensor_alignment.c:28-55",
  "ref/betaflight/src/main/common/sensor_alignment.h:25-81",
  "ref/betaflight/src/main/common/sensor_alignment_impl.h",
  "ref/betaflight/src/main/sensors/boardalignment.c:56-145",
  "crates/bf-oracle/src/gyro.rs:1-37",
  "crates/bf-oracle/src/gyro.rs:105-136",
  "crates/bf-oracle/src/gyro.rs:225-242",
  "spec/contracts/pg/0002-boardAlignment.toml",
]

[[test]]
id = "T-540-T1"
level = "host"
command = 'cargo test -p bf-sensors --test alignment'
measure = 'alle 9 Ausrichtungen und 2000 zufällige freie Winkel, je mit und ohne Boardausrichtung, 100 Zufallsvektoren'
expect = 'bitgleich zu bf-oracle'
verifies = ["REQ-GYRO-002"]
+++

# Sensor- und Boardausrichtung

## Ziel
Messwerte des Sensors werden so gedreht, wie der Sensor auf dem Board und das Board im Rahmen sitzt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)] #[repr(u8)]
pub enum SensorAlign { Default = 0, #[default] Cw0, Cw90, Cw180, Cw270, Cw0Flip, Cw90Flip, Cw180Flip, Cw270Flip, Custom = 9 }
impl SensorAlign { pub fn from_u8(v: u8) -> Self }        // unbekannt: Cw0, wie der default-Zweig in C
pub fn standard_angles(align: SensorAlign) -> [i16; 3];    // buildAlignmentFromStandardAlignment, Zehntelgrad
pub fn matrix_from_decidegrees(rpy: [i16; 3]) -> Matrix33; // buildRotationMatrixFromAngles
#[derive(Clone, Copy, Debug)] pub struct BoardAlignment { rotation: Option<Matrix33> }
impl BoardAlignment { pub fn new(deg: [i32; 3]) -> Self }  // alle 0: None
#[derive(Clone, Copy, Debug)] pub struct SensorOrientation { pub align: SensorAlign, pub custom: Matrix33, pub board: BoardAlignment }
impl SensorOrientation { pub fn apply(&self, v: Vector3) -> Vector3 }
```

## Vorgaben
- `apply` = `alignSensorViaMatrix` bei `Custom`, sonst `alignSensorViaRotation`.
- Vorzeichen und Achsentausch genau übernehmen, auch `-0.0`.
- Winkel des Boards: `degreesToRadians(int16_t)` schneidet `i32` auf `i16` ab, also `deg as i16`.
- C behält eine einmal gesetzte Boardausrichtung, wenn später alle Winkel 0 sind. In Rust entsteht `BoardAlignment` neu, der Fall entfällt. Im Kommentar festhalten.
- Test: `bf_board_align` setzt den C-Zustand, auch zurück auf 0. Jeder Test hält `bf_oracle::gyro::Lock`. Zusätzlich feste Erwartung ohne Orakel für `Cw90`: (1, 2, 3) → (2, −1, 3).

## Nicht im Umfang
- Lesen der Konfiguration (T-560)

## Fertig wenn
- Alle Tests bestanden
