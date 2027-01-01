// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/sensor_alignment.c und src/main/sensors/boardalignment.c
#![allow(clippy::excessive_precision, clippy::approx_constant)]

use bf_common::maths::degrees_to_radians;
use bf_common::vector::{Matrix33, Vector3};

/// C: src/main/common/sensor_alignment.h:27
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum SensorAlign {
    Default = 0,
    #[default]
    Cw0,
    Cw90,
    Cw180,
    Cw270,
    Cw0Flip,
    Cw90Flip,
    Cw180Flip,
    Cw270Flip,
    Custom = 9,
}

impl SensorAlign {
    /// C: src/main/sensors/boardalignment.c:94
    /// Unbekannte Werte fallen in C in den `default`-Zweig, der wie
    /// `CW0_DEG` ist; daher wird hier `Cw0` zurückgegeben.
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Default,
            1 => Self::Cw0,
            2 => Self::Cw90,
            3 => Self::Cw180,
            4 => Self::Cw270,
            5 => Self::Cw0Flip,
            6 => Self::Cw90Flip,
            7 => Self::Cw180Flip,
            8 => Self::Cw270Flip,
            9 => Self::Custom,
            _ => Self::Cw0,
        }
    }
}

/// C: src/main/common/sensor_alignment.c:42
/// Winkel in Zehntelgrad, Reihenfolge `[roll, pitch, yaw]`.
/// `Default` und `Custom` geben in C den Ausgangswert unverändert zurück;
/// hier wird das Nullinitialisierungs-Ergebnis `[0; 3]` zurückgegeben.
pub fn standard_angles(align: SensorAlign) -> [i16; 3] {
    if matches!(align, SensorAlign::Default | SensorAlign::Custom) {
        return [0; 3];
    }
    // C: sensor_alignment_impl.h, `ALIGNMENT_TO_BITMASK`
    let d = align as u8 - 1; // `CW0_DEG` ist 1
    let bits = (d & 0x3) | ((d & 0x4) << 1);
    // C: `ALIGNMENT_ROLL_ROTATIONS`, `ALIGNMENT_PITCH_ROTATIONS`,
    // `ALIGNMENT_YAW_ROTATIONS`: zwei Bits je Achse, roll oben.
    let roll_rot = ((bits >> 4) & 0x3) as i16;
    let pitch_rot = ((bits >> 2) & 0x3) as i16;
    let yaw_rot = (bits & 0x3) as i16;
    // `DEGREES_TO_DECIDEGREES(90)` ist `90 * 10`.
    [900 * roll_rot, 900 * pitch_rot, 900 * yaw_rot]
}

/// C: src/main/common/sensor_alignment.c:32
/// Winkel in Zehntelgrad, Reihenfolge `[roll, pitch, yaw]`.
pub fn matrix_from_decidegrees(rpy: [i16; 3]) -> Matrix33 {
    let [roll, pitch, yaw] = rpy;
    // C: `DECIDEGREES_TO_RADIANS(angle)` ist
    // `((angle) / 10.0f * 0.0174532925f)`; die Reihenfolge und
    // die Konstante werden exakt übernommen.
    let to_radians = |angle: i16| -> f32 { angle as f32 / 10.0 * 0.0174532925 };
    Matrix33::from_angles(to_radians(roll), to_radians(pitch), to_radians(yaw))
}

/// C: src/main/sensors/boardalignment.c:64
#[derive(Clone, Copy, Debug)]
pub struct BoardAlignment {
    rotation: Option<Matrix33>,
}

impl BoardAlignment {
    /// C: src/main/sensors/boardalignment.c:64
    /// In C behält `initBoardAlignment` eine einmal gesetzte
    /// Boardausrichtung, wenn später alle Winkel 0 sind, weil der
    /// frühe Rücksprung den Zustand unverändert lässt. In Rust entsteht
    /// `BoardAlignment` neu, der Fall entfällt: alle 0 ergibt `None`.
    pub fn new(deg: [i32; 3]) -> Self {
        let [roll_deg, pitch_deg, yaw_deg] = deg;
        if roll_deg == 0 && pitch_deg == 0 && yaw_deg == 0 {
            Self { rotation: None }
        } else {
            // `degreesToRadians(int16_t)` schneidet `i32` auf `i16` ab.
            Self {
                rotation: Some(Matrix33::from_angles(
                    degrees_to_radians(roll_deg as i16),
                    degrees_to_radians(pitch_deg as i16),
                    degrees_to_radians(yaw_deg as i16),
                )),
            }
        }
    }
}

/// C: src/main/sensors/boardalignment.c:85
#[derive(Clone, Copy, Debug)]
pub struct SensorOrientation {
    pub align: SensorAlign,
    pub custom: Matrix33,
    pub board: BoardAlignment,
}

impl SensorOrientation {
    /// C: src/main/sensors/boardalignment.c:85
    /// Bei `Custom` wird `alignSensorViaMatrix` benutzt, sonst
    /// `alignSensorViaRotation`; danach folgt bei gesetzter
    /// Boardausrichtung `alignBoard`. `applyRotationMatrix` ist die
    /// transponierte Matrixtransformation.
    pub fn apply(&self, v: Vector3) -> Vector3 {
        let rotated = if self.align == SensorAlign::Custom {
            self.custom.trn_mul_vec(&v)
        } else {
            // C: src/main/sensors/boardalignment.c:94
            // Vorzeichen und Achsentausch, auch `-0.0`, exakt übernommen.
            match self.align {
                SensorAlign::Default | SensorAlign::Cw0 => v,
                SensorAlign::Cw90 => Vector3 {
                    x: v.y,
                    y: -v.x,
                    z: v.z,
                },
                SensorAlign::Cw180 => Vector3 {
                    x: -v.x,
                    y: -v.y,
                    z: v.z,
                },
                SensorAlign::Cw270 => Vector3 {
                    x: -v.y,
                    y: v.x,
                    z: v.z,
                },
                SensorAlign::Cw0Flip => Vector3 {
                    x: -v.x,
                    y: v.y,
                    z: -v.z,
                },
                SensorAlign::Cw90Flip => Vector3 {
                    x: v.y,
                    y: v.x,
                    z: -v.z,
                },
                SensorAlign::Cw180Flip => Vector3 {
                    x: v.x,
                    y: -v.y,
                    z: -v.z,
                },
                SensorAlign::Cw270Flip => Vector3 {
                    x: -v.y,
                    y: -v.x,
                    z: -v.z,
                },
                SensorAlign::Custom => v,
            }
        };
        match self.board.rotation {
            Some(rotation) => rotation.trn_mul_vec(&rotated),
            None => rotated,
        }
    }
}
