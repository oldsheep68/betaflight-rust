// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/sensor_alignment.c und src/main/sensors/boardalignment.c
#![allow(clippy::excessive_precision, clippy::approx_constant)]

use bf_common::vector::{Matrix33, Vector3};
use bf_oracle::gyro::{self, Angles, Lock, Matrix33 as OracleMatrix33, Vector3 as OracleVector3};
use bf_sensors::alignment::{
    matrix_from_decidegrees, standard_angles, BoardAlignment, SensorAlign, SensorOrientation,
};

fn bits_eq_vec(a: Vector3, b: Vector3) {
    assert_eq!(a.x.to_bits(), b.x.to_bits(), "x bits differ");
    assert_eq!(a.y.to_bits(), b.y.to_bits(), "y bits differ");
    assert_eq!(a.z.to_bits(), b.z.to_bits(), "z bits differ");
}

fn bits_eq_matrix(a: Matrix33, b: Matrix33) {
    for row in 0..3 {
        for col in 0..3 {
            assert_eq!(
                a.m[row][col].to_bits(),
                b.m[row][col].to_bits(),
                "matrix[{row}][{col}] bits differ"
            );
        }
    }
}

fn to_c_vec(v: Vector3) -> OracleVector3 {
    OracleVector3 {
        x: v.x,
        y: v.y,
        z: v.z,
    }
}

fn from_c_vec(v: OracleVector3) -> Vector3 {
    Vector3 {
        x: v.x,
        y: v.y,
        z: v.z,
    }
}

fn from_c_matrix(m: OracleMatrix33) -> Matrix33 {
    Matrix33 { m: m.m }
}

fn random_vec(rng: &mut bf_oracle::Rng) -> Vector3 {
    Vector3 {
        x: rng.f32_range(-2000.0, 2000.0),
        y: rng.f32_range(-2000.0, 2000.0),
        z: rng.f32_range(-2000.0, 2000.0),
    }
}

fn random_decidegrees(rng: &mut bf_oracle::Rng) -> i16 {
    ((rng.next_u32() % 7201) as i16) - 3600
}

fn random_board_degrees(rng: &mut bf_oracle::Rng) -> i32 {
    ((rng.next_u32() % 361) as i32) - 180
}

const ALL_ALIGNS: [SensorAlign; 10] = [
    SensorAlign::Default,
    SensorAlign::Cw0,
    SensorAlign::Cw90,
    SensorAlign::Cw180,
    SensorAlign::Cw270,
    SensorAlign::Cw0Flip,
    SensorAlign::Cw90Flip,
    SensorAlign::Cw180Flip,
    SensorAlign::Cw270Flip,
    SensorAlign::Custom,
];

#[test]
fn from_u8_known_and_unknown() {
    let _lock = Lock::new();
    for (value, expected) in [
        (0u8, SensorAlign::Default),
        (1, SensorAlign::Cw0),
        (2, SensorAlign::Cw90),
        (3, SensorAlign::Cw180),
        (4, SensorAlign::Cw270),
        (5, SensorAlign::Cw0Flip),
        (6, SensorAlign::Cw90Flip),
        (7, SensorAlign::Cw180Flip),
        (8, SensorAlign::Cw270Flip),
        (9, SensorAlign::Custom),
    ] {
        assert_eq!(SensorAlign::from_u8(value), expected);
        assert_eq!(expected as u8, value);
    }
    // Unbekannt: `Cw0`, wie der `default`-Zweig in C.
    assert_eq!(SensorAlign::from_u8(10), SensorAlign::Cw0);
    assert_eq!(SensorAlign::from_u8(42), SensorAlign::Cw0);
    assert_eq!(SensorAlign::from_u8(255), SensorAlign::Cw0);
    assert_eq!(SensorAlign::from_u8(255) as u8, 1);
}

#[test]
fn standard_angles_matches_c() {
    let _lock = Lock::new();
    for align in ALL_ALIGNS {
        // C gibt bei `Default`/`Custom` den Ausgangswert unverändert
        // zurück; der Rust-Port definiert ihn als `[0; 3]`.
        let mut c_rpy = [0i16; 3];
        unsafe { gyro::buildAlignmentFromStandardAlignment(&mut c_rpy, align as u8) };
        assert_eq!(standard_angles(align), c_rpy, "align {align:?}");
    }
    // Unbekannte Werte verhalten sich in C wie `Cw0` (identity).
    assert_eq!(standard_angles(SensorAlign::from_u8(255)), [0; 3]);
}

#[test]
fn matrix_from_decidegrees_matches_c() {
    let _lock = Lock::new();
    let mut rng = bf_oracle::Rng::new(1234);
    let mut cases: Vec<[i16; 3]> = vec![
        [0, 0, 0],
        [900, 0, 0],
        [0, 1800, 0],
        [0, 0, 2700],
        [-3600, 3600, 900],
        [3600, -3600, -3600],
        [-1, 1, -1],
    ];
    for _ in 0..2000 {
        cases.push([
            random_decidegrees(&mut rng),
            random_decidegrees(&mut rng),
            random_decidegrees(&mut rng),
        ]);
    }
    for rpy in cases {
        let mut c_matrix = OracleMatrix33 { m: [[0.0; 3]; 3] };
        unsafe { gyro::buildRotationMatrixFromAngles(&mut c_matrix, &rpy) };
        bits_eq_matrix(matrix_from_decidegrees(rpy), from_c_matrix(c_matrix));
        // Zusätzlich: dieselbe Matrix über `Angles` prüfen, falls
        // `buildRotationMatrix` direkt benutzt wird.
        let mut direct = OracleMatrix33 { m: [[0.0; 3]; 3] };
        let angles = Angles {
            roll: (rpy[0] as f32 / 10.0) * 0.0174532925,
            pitch: (rpy[1] as f32 / 10.0) * 0.0174532925,
            yaw: (rpy[2] as f32 / 10.0) * 0.0174532925,
        };
        unsafe { gyro::buildRotationMatrix(&mut direct, &angles) };
        bits_eq_matrix(matrix_from_decidegrees(rpy), from_c_matrix(direct));
    }
}

#[test]
fn cw90_fixed_expectation_without_oracle() {
    let _lock = Lock::new();
    let orientation = SensorOrientation {
        align: SensorAlign::Cw90,
        custom: Matrix33::default(),
        board: BoardAlignment::new([0, 0, 0]),
    };
    assert_eq!(
        orientation.apply(Vector3 {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        }),
        Vector3 {
            x: 2.0,
            y: -1.0,
            z: 3.0,
        }
    );
    // `-0.0` bleibt erhalten.
    let result = orientation.apply(Vector3 {
        x: 0.0,
        y: -0.0,
        z: 0.0,
    });
    assert_eq!(result.x.to_bits(), (-0.0f32).to_bits());
    assert_eq!(result.y.to_bits(), (-0.0f32).to_bits());
    assert_eq!(result.z.to_bits(), 0.0f32.to_bits());
}

#[test]
fn standard_alignments_match_c_with_and_without_board() {
    let _lock = Lock::new();
    let mut rng = bf_oracle::Rng::new(7);
    // Alle 9 Nicht-Custom-Ausrichtungen, je mit und ohne Board.
    let aligns = &ALL_ALIGNS[..9];
    let boards: [[i32; 3]; 3] = [[37, -42, 15], [0, 0, 0], [-90, 45, 180]];
    for align in aligns {
        for board_deg in boards {
            // `bf_board_align` setzt `standardBoardAlignment` zurück.
            unsafe { gyro::bf_board_align(&board_deg) };
            let orientation = SensorOrientation {
                align: *align,
                custom: Matrix33::default(),
                board: BoardAlignment::new(board_deg),
            };
            for _ in 0..100 {
                let v = random_vec(&mut rng);
                let mut c_dest = to_c_vec(v);
                unsafe { gyro::alignSensorViaRotation(&mut c_dest, *align as u8) };
                bits_eq_vec(orientation.apply(v), from_c_vec(c_dest));
            }
        }
    }
}

#[test]
fn custom_matches_c_with_and_without_board() {
    let _lock = Lock::new();
    let mut rng = bf_oracle::Rng::new(99);
    let boards: [[i32; 3]; 2] = [[0, 0, 0], [37, -42, 15]];
    for _ in 0..2000 {
        let rpy = [
            random_decidegrees(&mut rng),
            random_decidegrees(&mut rng),
            random_decidegrees(&mut rng),
        ];
        let rust_custom = matrix_from_decidegrees(rpy);
        let mut c_custom = OracleMatrix33 { m: [[0.0; 3]; 3] };
        unsafe { gyro::buildRotationMatrixFromAngles(&mut c_custom, &rpy) };
        bits_eq_matrix(rust_custom, from_c_matrix(c_custom));
        let v = random_vec(&mut rng);
        for board_deg in boards {
            unsafe { gyro::bf_board_align(&board_deg) };
            let orientation = SensorOrientation {
                align: SensorAlign::Custom,
                custom: rust_custom,
                board: BoardAlignment::new(board_deg),
            };
            let mut c_dest = to_c_vec(v);
            unsafe { gyro::alignSensorViaMatrix(&mut c_dest, &mut c_custom) };
            bits_eq_vec(orientation.apply(v), from_c_vec(c_dest));
        }
    }
}

#[test]
fn board_alignment_free_angles_match_c() {
    let _lock = Lock::new();
    let mut rng = bf_oracle::Rng::new(55);
    for _ in 0..2000 {
        let board_deg = [
            random_board_degrees(&mut rng),
            random_board_degrees(&mut rng),
            random_board_degrees(&mut rng),
        ];
        unsafe { gyro::bf_board_align(&board_deg) };
        let orientation = SensorOrientation {
            align: SensorAlign::Cw0,
            custom: Matrix33::default(),
            board: BoardAlignment::new(board_deg),
        };
        let v = random_vec(&mut rng);
        let mut c_dest = to_c_vec(v);
        unsafe { gyro::alignSensorViaRotation(&mut c_dest, SensorAlign::Cw0 as u8) };
        bits_eq_vec(orientation.apply(v), from_c_vec(c_dest));
    }
    // Rücksetzen auf 0 nach einer nichttrivialen Boardausrichtung.
    unsafe { gyro::bf_board_align(&[90, 0, 0]) };
    unsafe { gyro::bf_board_align(&[0, 0, 0]) };
    let orientation = SensorOrientation {
        align: SensorAlign::Cw0,
        custom: Matrix33::default(),
        board: BoardAlignment::new([0, 0, 0]),
    };
    let v = Vector3 {
        x: -1.5,
        y: 0.0,
        z: -0.0,
    };
    let mut c_dest = to_c_vec(v);
    unsafe { gyro::alignSensorViaRotation(&mut c_dest, SensorAlign::Cw0 as u8) };
    bits_eq_vec(orientation.apply(v), from_c_vec(c_dest));
}

#[test]
fn board_alignment_truncates_i32_to_i16() {
    let _lock = Lock::new();
    let mut rng = bf_oracle::Rng::new(31415);
    let boards: [[i32; 3]; 5] = [
        [40000, -40000, 32767],
        [65536 + 10, -65536 - 20, 70000],
        [131072, 0, -131072],
        [i32::MAX, i32::MIN, 12345],
        [-32768, 32767, -32768],
    ];
    for board_deg in boards {
        unsafe { gyro::bf_board_align(&board_deg) };
        let orientation = SensorOrientation {
            align: SensorAlign::Cw0,
            custom: Matrix33::default(),
            board: BoardAlignment::new(board_deg),
        };
        for _ in 0..100 {
            let v = random_vec(&mut rng);
            let mut c_dest = to_c_vec(v);
            unsafe { gyro::alignSensorViaRotation(&mut c_dest, SensorAlign::Cw0 as u8) };
            bits_eq_vec(orientation.apply(v), from_c_vec(c_dest));
        }
    }
}
