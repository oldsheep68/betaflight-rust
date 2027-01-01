// SPDX-License-Identifier: GPL-3.0-or-later
// Tests für die Portierung von src/main/common/vector.c (T-535).

use bf_common::vector::{Matrix33, Vector2, Vector3};
use bf_oracle::gyro::{
    Angles as CAngles, Matrix33 as CMatrix33, Vector2 as CVector2, Vector3 as CVector3,
};
use bf_oracle::Rng;

fn bits_eq(rust: f32, c: f32) {
    assert_eq!(rust.to_bits(), c.to_bits(), "rust={rust} c={c}");
}

fn assert_vec2_bits(rust: Vector2, c: CVector2) {
    bits_eq(rust.x, c.x);
    bits_eq(rust.y, c.y);
}

fn assert_vec3_bits(rust: Vector3, c: CVector3) {
    bits_eq(rust.x, c.x);
    bits_eq(rust.y, c.y);
    bits_eq(rust.z, c.z);
}

fn assert_matrix_bits(rust: Matrix33, c: CMatrix33) {
    for row in 0..3 {
        for col in 0..3 {
            bits_eq(rust.m[row][col], c.m[row][col]);
        }
    }
}

fn to_c2(v: Vector2) -> CVector2 {
    CVector2 { x: v.x, y: v.y }
}

fn to_c3(v: Vector3) -> CVector3 {
    CVector3 {
        x: v.x,
        y: v.y,
        z: v.z,
    }
}

fn to_cm(m: Matrix33) -> CMatrix33 {
    CMatrix33 { m: m.m }
}

fn rand_vec2(rng: &mut Rng) -> Vector2 {
    Vector2 {
        x: rng.f32_range(-1000.0, 1000.0),
        y: rng.f32_range(-1000.0, 1000.0),
    }
}

fn rand_vec3(rng: &mut Rng) -> Vector3 {
    Vector3 {
        x: rng.f32_range(-1000.0, 1000.0),
        y: rng.f32_range(-1000.0, 1000.0),
        z: rng.f32_range(-1000.0, 1000.0),
    }
}

fn rand_matrix(rng: &mut Rng) -> Matrix33 {
    Matrix33 {
        m: [
            [
                rng.f32_range(-1000.0, 1000.0),
                rng.f32_range(-1000.0, 1000.0),
                rng.f32_range(-1000.0, 1000.0),
            ],
            [
                rng.f32_range(-1000.0, 1000.0),
                rng.f32_range(-1000.0, 1000.0),
                rng.f32_range(-1000.0, 1000.0),
            ],
            [
                rng.f32_range(-1000.0, 1000.0),
                rng.f32_range(-1000.0, 1000.0),
                rng.f32_range(-1000.0, 1000.0),
            ],
        ],
    }
}

const TWO_PI: f32 = 2.0 * std::f32::consts::PI;

#[test]
fn vector2_add_sub_scale_dot_cross_norm_sq_norm() {
    let mut rng = Rng::new(5351);
    for _ in 0..20_000 {
        let a = rand_vec2(&mut rng);
        let b = rand_vec2(&mut rng);
        let k = rng.f32_range(-1000.0, 1000.0);

        let r = a.add(&b);
        assert!(r.x.to_bits() == (a.x + b.x).to_bits() && r.y.to_bits() == (a.y + b.y).to_bits());

        let r = a.sub(&b);
        assert!(r.x.to_bits() == (a.x - b.x).to_bits() && r.y.to_bits() == (a.y - b.y).to_bits());

        let r = a.scale(k);
        assert!(r.x.to_bits() == (a.x * k).to_bits() && r.y.to_bits() == (a.y * k).to_bits());

        bits_eq(a.dot(&b), a.x * b.x + a.y * b.y);
        bits_eq(a.cross(&b), a.x * b.y - a.y * b.x);
        bits_eq(a.norm_sq(), a.x * a.x + a.y * a.y);
        bits_eq(a.norm(), libm::sqrtf(a.norm_sq()));
    }
}

#[test]
fn vector2_normalize_matches_c() {
    let mut rng = Rng::new(5352);
    for _ in 0..20_000 {
        let v = rand_vec2(&mut rng);
        let cv = to_c2(v);
        let mut c_result = CVector2::default();
        // SAFETY: `c_result` und `cv` sind gültige, veränderbare Objekte.
        unsafe { bf_oracle::gyro::vector2Normalize(&mut c_result, &cv) };
        assert_vec2_bits(v.normalize(), c_result);
    }
    // Nullvektor und sehr kleine Länge.
    for v in [
        Vector2 { x: 0.0, y: 0.0 },
        Vector2 { x: 1e-20, y: 0.0 },
        Vector2 { x: 1e-20, y: 1e-20 },
        Vector2 {
            x: 1e-20,
            y: -1e-20,
        },
        Vector2 { x: 1e-25, y: 0.0 },
    ] {
        let cv = to_c2(v);
        let mut c_result = CVector2::default();
        // SAFETY: `c_result` und `cv` sind gültige, veränderbare Objekte.
        unsafe { bf_oracle::gyro::vector2Normalize(&mut c_result, &cv) };
        assert_vec2_bits(v.normalize(), c_result);
    }
    assert_eq!(
        Vector2 { x: 0.0, y: 0.0 }.normalize(),
        Vector2 { x: 0.0, y: 0.0 }
    );
}

#[test]
fn vector2_rotate_matches_c() {
    let mut rng = Rng::new(5353);
    for _ in 0..20_000 {
        let v = rand_vec2(&mut rng);
        let angle = rng.f32_range(-TWO_PI, TWO_PI);
        let cv = to_c2(v);
        let mut c_result = CVector2::default();
        // SAFETY: `c_result` und `cv` sind gültige, veränderbare Objekte.
        unsafe { bf_oracle::gyro::vector2Rotate(&mut c_result, &cv, angle) };
        assert_vec2_bits(v.rotate(angle), c_result);
    }
    for angle in [
        0.0,
        -0.0,
        std::f32::consts::PI / 2.0,
        -std::f32::consts::PI / 2.0,
        std::f32::consts::PI,
        -std::f32::consts::PI,
        TWO_PI,
        -TWO_PI,
    ] {
        let v = Vector2 { x: 1.0, y: 2.0 };
        let cv = to_c2(v);
        let mut c_result = CVector2::default();
        // SAFETY: `c_result` und `cv` sind gültige, veränderbare Objekte.
        unsafe { bf_oracle::gyro::vector2Rotate(&mut c_result, &cv, angle) };
        assert_vec2_bits(v.rotate(angle), c_result);
    }
}

#[test]
fn vector2_angle_matches_c() {
    let mut rng = Rng::new(5354);
    for _ in 0..20_000 {
        let a = rand_vec2(&mut rng);
        let b = rand_vec2(&mut rng);
        // SAFETY: `ca` und `cb` sind gültige, lesbare Objekte.
        let c = unsafe { bf_oracle::gyro::vector2Angle(&to_c2(a), &to_c2(b)) };
        bits_eq(a.angle(&b), c);
    }
    // Parallele, entgegengesetzte, senkrechte und Nullvektoren.
    let pairs = [
        (Vector2 { x: 1.0, y: 2.0 }, Vector2 { x: 2.0, y: 4.0 }),
        (Vector2 { x: 1.0, y: 2.0 }, Vector2 { x: -2.0, y: -4.0 }),
        (Vector2 { x: 1.0, y: 0.0 }, Vector2 { x: 0.0, y: 1.0 }),
        (Vector2 { x: 0.0, y: 0.0 }, Vector2 { x: 1.0, y: 2.0 }),
        (Vector2 { x: 1.0, y: 2.0 }, Vector2 { x: 0.0, y: 0.0 }),
        (Vector2 { x: 0.0, y: 0.0 }, Vector2 { x: 0.0, y: 0.0 }),
    ];
    for (a, b) in pairs {
        // SAFETY: `ca` und `cb` sind gültige, lesbare Objekte.
        let c = unsafe { bf_oracle::gyro::vector2Angle(&to_c2(a), &to_c2(b)) };
        bits_eq(a.angle(&b), c);
    }
}

#[test]
fn vector3_add_sub_scale_dot_cross_norm_sq_norm() {
    let mut rng = Rng::new(5355);
    for _ in 0..20_000 {
        let a = rand_vec3(&mut rng);
        let b = rand_vec3(&mut rng);
        let k = rng.f32_range(-1000.0, 1000.0);

        let r = a.add(&b);
        assert!(
            r.x.to_bits() == (a.x + b.x).to_bits()
                && r.y.to_bits() == (a.y + b.y).to_bits()
                && r.z.to_bits() == (a.z + b.z).to_bits()
        );

        let r = a.sub(&b);
        assert!(
            r.x.to_bits() == (a.x - b.x).to_bits()
                && r.y.to_bits() == (a.y - b.y).to_bits()
                && r.z.to_bits() == (a.z - b.z).to_bits()
        );

        let r = a.scale(k);
        assert!(
            r.x.to_bits() == (a.x * k).to_bits()
                && r.y.to_bits() == (a.y * k).to_bits()
                && r.z.to_bits() == (a.z * k).to_bits()
        );

        // SAFETY: `ca` und `cb` sind gültige, lesbare Objekte.
        let c_dot = unsafe { bf_oracle::gyro::vector3Dot(&to_c3(a), &to_c3(b)) };
        bits_eq(a.dot(&b), c_dot);
        bits_eq(a.norm_sq(), a.x * a.x + a.y * a.y + a.z * a.z);

        let mut c_cross = CVector3::default();
        // SAFETY: `c_cross`, `ca` und `cb` sind gültige Objekte.
        unsafe { bf_oracle::gyro::vector3Cross(&mut c_cross, &to_c3(a), &to_c3(b)) };
        assert_vec3_bits(a.cross(&b), c_cross);

        // SAFETY: `ca` ist ein gültiges, lesbares Objekt.
        let c_norm = unsafe { bf_oracle::gyro::vector3Norm(&to_c3(a)) };
        bits_eq(a.norm(), c_norm);
        bits_eq(a.norm(), libm::sqrtf(a.norm_sq()));
    }
}

#[test]
fn vector3_normalize_matches_c() {
    let mut rng = Rng::new(5356);
    for _ in 0..20_000 {
        let v = rand_vec3(&mut rng);
        let cv = to_c3(v);
        let mut c_result = CVector3::default();
        // SAFETY: `c_result` und `cv` sind gültige, veränderbare Objekte.
        unsafe { bf_oracle::gyro::vector3Normalize(&mut c_result, &cv) };
        assert_vec3_bits(v.normalize(), c_result);
    }
    // Nullvektor und sehr kleine Länge.
    for v in [
        Vector3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        Vector3 {
            x: 1e-20,
            y: 0.0,
            z: 0.0,
        },
        Vector3 {
            x: 1e-20,
            y: 1e-20,
            z: 1e-20,
        },
        Vector3 {
            x: 1e-20,
            y: -1e-20,
            z: 1e-20,
        },
        Vector3 {
            x: 1e-25,
            y: 0.0,
            z: 0.0,
        },
    ] {
        let cv = to_c3(v);
        let mut c_result = CVector3::default();
        // SAFETY: `c_result` und `cv` sind gültige, veränderbare Objekte.
        unsafe { bf_oracle::gyro::vector3Normalize(&mut c_result, &cv) };
        assert_vec3_bits(v.normalize(), c_result);
    }
    assert_eq!(
        Vector3 {
            x: 0.0,
            y: 0.0,
            z: 0.0
        }
        .normalize(),
        Vector3 {
            x: 0.0,
            y: 0.0,
            z: 0.0
        }
    );
}

#[test]
fn matrix_mul_vec_matches_c() {
    let mut rng = Rng::new(5357);
    for _ in 0..20_000 {
        let m = rand_matrix(&mut rng);
        let v = rand_vec3(&mut rng);
        let mut c_result = CVector3::default();
        // SAFETY: `c_result`, `cm` und `cv` sind gültige Objekte.
        unsafe { bf_oracle::gyro::matrixVectorMul(&mut c_result, &to_cm(m), &to_c3(v)) };
        assert_vec3_bits(m.mul_vec(&v), c_result);
    }
}

#[test]
fn matrix_trn_mul_vec_matches_c() {
    let mut rng = Rng::new(5358);
    for _ in 0..20_000 {
        let m = rand_matrix(&mut rng);
        let v = rand_vec3(&mut rng);
        let mut c_result = CVector3::default();
        // SAFETY: `c_result`, `cm` und `cv` sind gültige Objekte.
        unsafe { bf_oracle::gyro::matrixTrnVectorMul(&mut c_result, &to_cm(m), &to_c3(v)) };
        assert_vec3_bits(m.trn_mul_vec(&v), c_result);
    }
}

#[test]
fn matrix_from_angles_matches_c() {
    let mut rng = Rng::new(5359);
    for _ in 0..20_000 {
        let roll = rng.f32_range(-TWO_PI, TWO_PI);
        let pitch = rng.f32_range(-TWO_PI, TWO_PI);
        let yaw = rng.f32_range(-TWO_PI, TWO_PI);
        let mut c_result = CMatrix33::default();
        let angles = CAngles { roll, pitch, yaw };
        // SAFETY: `c_result` und `angles` sind gültige Objekte.
        unsafe { bf_oracle::gyro::buildRotationMatrix(&mut c_result, &angles) };
        assert_matrix_bits(Matrix33::from_angles(roll, pitch, yaw), c_result);
    }
    for (roll, pitch, yaw) in [
        (0.0, 0.0, 0.0),
        (std::f32::consts::PI / 2.0, 0.0, 0.0),
        (0.0, std::f32::consts::PI / 2.0, 0.0),
        (0.0, 0.0, std::f32::consts::PI / 2.0),
        (
            std::f32::consts::PI,
            std::f32::consts::PI,
            std::f32::consts::PI,
        ),
    ] {
        let mut c_result = CMatrix33::default();
        let angles = CAngles { roll, pitch, yaw };
        // SAFETY: `c_result` und `angles` sind gültige Objekte.
        unsafe { bf_oracle::gyro::buildRotationMatrix(&mut c_result, &angles) };
        assert_matrix_bits(Matrix33::from_angles(roll, pitch, yaw), c_result);
    }
}

#[test]
fn apply_rotation_matrix_is_trn_mul_vec() {
    let mut rng = Rng::new(5360);
    for _ in 0..20_000 {
        let m = rand_matrix(&mut rng);
        let v = rand_vec3(&mut rng);
        let mut c_v = to_c3(v);
        // SAFETY: `c_v` und `cm` sind gültige Objekte.
        unsafe { bf_oracle::gyro::applyRotationMatrix(&mut c_v, &to_cm(m)) };
        assert_vec3_bits(m.trn_mul_vec(&v), c_v);
    }
}

#[test]
fn matrix_yaw_z_matches_c() {
    let mut rng = Rng::new(5361);
    for _ in 0..20_000 {
        let yaw = rng.f32_range(-TWO_PI, TWO_PI);
        let mut c_result = CMatrix33::default();
        // SAFETY: `c_result` ist ein gültiges, veränderbares Objekt.
        unsafe { bf_oracle::gyro::yawToRotationMatrixZ(&mut c_result, yaw) };
        assert_matrix_bits(Matrix33::yaw_z(yaw), c_result);
    }
    for yaw in [
        0.0,
        -0.0,
        std::f32::consts::PI / 2.0,
        -std::f32::consts::PI / 2.0,
        std::f32::consts::PI,
        -std::f32::consts::PI,
        TWO_PI,
        -TWO_PI,
    ] {
        let mut c_result = CMatrix33::default();
        // SAFETY: `c_result` ist ein gültiges, veränderbares Objekt.
        unsafe { bf_oracle::gyro::yawToRotationMatrixZ(&mut c_result, yaw) };
        assert_matrix_bits(Matrix33::yaw_z(yaw), c_result);
    }
}
