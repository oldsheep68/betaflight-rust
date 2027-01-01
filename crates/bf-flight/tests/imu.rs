// SPDX-License-Identifier: GPL-3.0-or-later

use bf_config::gen_pg::{ImuConfig, ThrottleCorrectionConfig};
use bf_flight::imu::Imu;
use bf_flight::shared::{mode, Shared};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

const STEPS: usize = 20_000;

type MahonyFn = extern "C" fn(f32, f32, f32, f32, bool, f32, f32, f32, f32, f32, f32);

fn assert_bits(actual: f32, expected: f32, what: &str, step: usize) {
    assert_eq!(
        actual.to_bits(),
        expected.to_bits(),
        "{what} an Schritt {step}: {actual:?} != {expected:?}"
    );
}

fn check_state(fc: &Fc, rust: &Imu, sh: &Shared, step: usize) {
    let c_q: [f32; 4] = fc.read("q");
    assert_bits(rust.q.w, c_q[0], "q.w", step);
    assert_bits(rust.q.x, c_q[1], "q.x", step);
    assert_bits(rust.q.y, c_q[2], "q.y", step);
    assert_bits(rust.q.z, c_q[3], "q.z", step);

    let c_r: [[f32; 3]; 3] = fc.read("rMat");
    for (i, row) in c_r.iter().enumerate() {
        for (j, c_val) in row.iter().enumerate() {
            assert_bits(rust.r_mat.m[i][j], *c_val, "rMat", step);
        }
    }

    assert_eq!(
        sh.attitude,
        fc.read::<[i16; 3]>("attitude"),
        "attitude an Schritt {step}"
    );
    assert_eq!(
        rust.established,
        fc.read::<bool>("attitudeIsEstablished"),
        "attitudeIsEstablished an Schritt {step}"
    );
}

/// Mahony- und Euler-Aufrufe gegen C, `imu_dcm_ki` aus der Konfiguration.
fn run_mahony(ki: u16, seed: u32) {
    let mut cfg = test_config();
    cfg.get_mut::<ImuConfig>().imu_dcm_ki = ki;
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Imu::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let mut sh = Shared::new();

    // `imuConfigure` + `imuInit`: Startzustand.
    check_state(&fc, &rust, &sh, 0);
    assert!(!rust.established);

    let mahony = unsafe { fc.func::<MahonyFn>("imuMahonyAHRSupdate") };
    let euler = unsafe { fc.func::<extern "C" fn()>("imuUpdateEulerAngles") };

    let mut rng = Rng::new(seed);
    let mut acc_used = 0u32;
    let mut acc_rejected = 0u32;
    let mut spin_below = 0u32;
    let mut spin_above = 0u32;

    for step in 0..STEPS {
        let dt = ((rng.next_u32() % 20) + 1) as f32 * 1e-3; // 1..20 ms
        let gyro = if step % 100 == 0 {
            // Langsame Drehung, unter der Integral-Schwelle (20 Grad/s).
            [0.1, -0.05, 0.02]
        } else {
            [
                rng.f32_range(-35.0, 35.0),
                rng.f32_range(-35.0, 35.0),
                rng.f32_range(-35.0, 35.0),
            ]
        };
        let use_acc = rng.next_u32() & 1 == 0;
        let acc = if step == 0 {
            [0.0, 0.0, 0.0] // Schritt mit Beschleunigung 0
        } else {
            [
                rng.f32_range(-2.0, 2.0),
                rng.f32_range(-2.0, 2.0),
                rng.f32_range(-2.0, 2.0),
            ]
        };
        let mag = rng.f32_range(-1.0, 1.0);
        let cog = rng.f32_range(-1.0, 1.0);
        let kp = if step % 2 == 0 { 0.25 } else { 25.0 };

        let spin_rate = libm::sqrtf(gyro[0] * gyro[0] + gyro[1] * gyro[1] + gyro[2] * gyro[2]);
        if use_acc {
            if acc[0] * acc[0] + acc[1] * acc[1] + acc[2] * acc[2] > 0.01 {
                acc_used += 1;
            } else {
                acc_rejected += 1;
            }
        }
        if spin_rate < 20.0 * bf_common::maths::RAD {
            spin_below += 1;
        } else {
            spin_above += 1;
        }

        mahony(
            dt, gyro[0], gyro[1], gyro[2], use_acc, acc[0], acc[1], acc[2], mag, cog, kp,
        );
        // Rust nimmt die Summe in C-Reihenfolge `headingErrCog + headingErrMag`.
        rust.mahony(dt, gyro, use_acc, acc, cog + mag, kp);
        euler();
        rust.update_euler(&mut sh);
        check_state(&fc, &rust, &sh, step);
    }

    assert!(acc_used > 0, "Beschleunigung wurde nie benutzt");
    assert!(acc_rejected > 0, "Beschleunigung wurde nie verworfen");
    assert!(spin_below > 0, "Integral-Schwelle wurde nie unterschritten");
    assert!(spin_above > 0, "Integral-Schwelle wurde nie überschritten");
}

#[test]
fn mahony_matches_c_ki_zero() {
    run_mahony(0, 1);
}

#[test]
fn mahony_matches_c_ki_300() {
    run_mahony(300, 2);
}

/// Headfree-Offset und -Transformierung gegen C, Neigung unter und über 45 Grad.
#[test]
fn headfree_matches_c() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Imu::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let mut sh = Shared::new();

    let mahony = unsafe { fc.func::<MahonyFn>("imuMahonyAHRSupdate") };
    let euler = unsafe { fc.func::<extern "C" fn()>("imuUpdateEulerAngles") };
    let offset_set =
        unsafe { fc.func::<extern "C" fn() -> bool>("imuQuaternionHeadfreeOffsetSet") };
    let transform = unsafe {
        fc.func::<extern "C" fn(*mut [f32; 3])>("imuQuaternionHeadfreeTransformVectorEarthToBody")
    };

    // Neigung unter 45 Grad: 0,1 s bei 3 rad/s um die X-Achse.
    for _ in 0..10 {
        // SAFETY: Signatur wie in imu.c.
        mahony(0.01, 3.0, 0.0, 0.0, false, 0.0, 0.0, 0.0, 0.0, 0.0, 0.25);
        rust.mahony(0.01, [3.0, 0.0, 0.0], false, [0.0, 0.0, 0.0], 0.0, 0.25);
        euler();
        rust.update_euler(&mut sh);
        check_state(&fc, &rust, &sh, 0);
    }
    assert!(
        sh.attitude[0].unsigned_abs() < 450 && sh.attitude[1].unsigned_abs() < 450,
        "Neigung soll unter 45 Grad liegen: {0:?}",
        sh.attitude
    );

    // Offset setzen: beide Seiten müssen `true` liefern.
    assert_eq!(
        rust.headfree_offset_set(&sh),
        // SAFETY: Signatur wie in imu.c.
        offset_set(),
        "headfree_offset_set unter 45 Grad"
    );
    let c_offset: [f32; 4] = fc.read("offset");
    assert_bits(rust.offset.w, c_offset[0], "offset.w", 0);
    assert_bits(rust.offset.x, c_offset[1], "offset.x", 0);
    assert_bits(rust.offset.y, c_offset[2], "offset.y", 0);
    assert_bits(rust.offset.z, c_offset[3], "offset.z", 0);

    // Vektoren transformieren, inkl. `headfree`.
    for v in [[1.0, 0.0, 0.0], [0.3, -0.5, 0.8]] {
        let mut c_v = v;
        // SAFETY: `c_v` ist ein gültiger, lesbarer Puffer.
        transform(&mut c_v as *mut [f32; 3]);
        let mut rust_v = v;
        rust.headfree_transform(&mut rust_v);
        for (i, (a, b)) in rust_v.iter().zip(c_v.iter()).enumerate() {
            assert_bits(*a, *b, &format!("headfree_transform[{i}]"), 0);
        }
        let c_headfree: [f32; 4] = fc.read("headfree");
        assert_bits(rust.headfree.w, c_headfree[0], "headfree.w", 0);
        assert_bits(rust.headfree.x, c_headfree[1], "headfree.x", 0);
        assert_bits(rust.headfree.y, c_headfree[2], "headfree.y", 0);
        assert_bits(rust.headfree.z, c_headfree[3], "headfree.z", 0);
    }

    // Euler-Winkel im HEADFREE-Modus (nutzt die `headfree`-Quaternion).
    fc.write::<u16>("flightModeFlags", mode::HEADFREE);
    sh.flight_mode |= mode::HEADFREE;
    euler();
    rust.update_euler(&mut sh);
    assert_eq!(
        sh.attitude,
        fc.read::<[i16; 3]>("attitude"),
        "attitude im HEADFREE-Modus"
    );

    // Neigung über 45 Grad: weitere 0,3 s bei 3 rad/s.
    fc.write::<u16>("flightModeFlags", 0);
    sh.flight_mode = 0;
    for _ in 0..30 {
        // SAFETY: Signatur wie in imu.c.
        mahony(0.01, 3.0, 0.0, 0.0, false, 0.0, 0.0, 0.0, 0.0, 0.0, 0.25);
        rust.mahony(0.01, [3.0, 0.0, 0.0], false, [0.0, 0.0, 0.0], 0.0, 0.25);
        euler();
        rust.update_euler(&mut sh);
        check_state(&fc, &rust, &sh, 1);
    }
    assert!(
        sh.attitude[0].unsigned_abs() >= 450 || sh.attitude[1].unsigned_abs() >= 450,
        "Neigung soll über 45 Grad liegen: {0:?}",
        sh.attitude
    );

    // Offset setzen schlägt fehl und lässt `offset` unverändert.
    let offset_before = rust.offset;
    assert_eq!(
        rust.headfree_offset_set(&sh),
        // SAFETY: Signatur wie in imu.c.
        offset_set(),
        "headfree_offset_set über 45 Grad"
    );
    assert_eq!(
        rust.offset, offset_before,
        "offset muss unverändert bleiben"
    );
    let c_offset: [f32; 4] = fc.read("offset");
    assert_bits(rust.offset.w, c_offset[0], "offset.w nach Ablehnung", 1);
    assert_bits(rust.offset.z, c_offset[3], "offset.z nach Ablehnung", 1);
}

/// Headfree über einen Zufallslauf mit allgemeiner Lage: Offset, Transformation
/// und Euler im HEADFREE-Modus gegen C. Der bestehende Test prüft nur eine
/// entartete Lage (reine X-Drehung, Offset nahe Identität), in der fast alle
/// Quaternionprodukte 0 sind und Fehler in ihren Termen unsichtbar blieben.
#[test]
fn headfree_general_attitude_matches_c() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Imu::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let mut sh = Shared::new();

    let mahony = unsafe { fc.func::<MahonyFn>("imuMahonyAHRSupdate") };
    let euler = unsafe { fc.func::<extern "C" fn()>("imuUpdateEulerAngles") };
    let offset_set =
        unsafe { fc.func::<extern "C" fn() -> bool>("imuQuaternionHeadfreeOffsetSet") };
    let transform = unsafe {
        fc.func::<extern "C" fn(*mut [f32; 3])>("imuQuaternionHeadfreeTransformVectorEarthToBody")
    };

    let mut rng = Rng::new(7);
    let mut accepted = 0u32;
    let mut rejected = 0u32;

    for step in 0..2000usize {
        let dt = ((rng.next_u32() % 20) + 1) as f32 * 1e-3;
        let gyro = [
            rng.f32_range(-6.0, 6.0),
            rng.f32_range(-6.0, 6.0),
            rng.f32_range(-6.0, 6.0),
        ];
        let use_acc = rng.next_u32() & 1 == 0;
        let acc = [
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
        ];
        let mag = rng.f32_range(-1.0, 1.0);
        let cog = rng.f32_range(-1.0, 1.0);
        let kp = if step % 2 == 0 { 0.25 } else { 25.0 };

        // SAFETY: Signatur wie in imu.c.
        mahony(
            dt, gyro[0], gyro[1], gyro[2], use_acc, acc[0], acc[1], acc[2], mag, cog, kp,
        );
        rust.mahony(dt, gyro, use_acc, acc, cog + mag, kp);
        // SAFETY: Signatur wie in imu.c.
        euler();
        rust.update_euler(&mut sh);
        check_state(&fc, &rust, &sh, step);

        // Offset setzen; beide Zweige (angenommen/abgelehnt) müssen vorkommen.
        // SAFETY: Signatur wie in imu.c.
        let c_ok = offset_set();
        let r_ok = rust.headfree_offset_set(&sh);
        assert_eq!(r_ok, c_ok, "headfree_offset_set an Schritt {step}");
        if r_ok {
            accepted += 1;
        } else {
            rejected += 1;
        }
        let c_offset: [f32; 4] = fc.read("offset");
        assert_bits(rust.offset.w, c_offset[0], "offset.w", step);
        assert_bits(rust.offset.x, c_offset[1], "offset.x", step);
        assert_bits(rust.offset.y, c_offset[2], "offset.y", step);
        assert_bits(rust.offset.z, c_offset[3], "offset.z", step);

        // Transformation mit allgemeiner headfree-Quaternion.
        for _ in 0..2 {
            let v = [
                rng.f32_range(-1.0, 1.0),
                rng.f32_range(-1.0, 1.0),
                rng.f32_range(-1.0, 1.0),
            ];
            let mut c_v = v;
            // SAFETY: `c_v` ist ein gültiger, lesbarer Puffer.
            transform(&mut c_v as *mut [f32; 3]);
            let mut r_v = v;
            rust.headfree_transform(&mut r_v);
            for (i, (a, b)) in r_v.iter().zip(c_v.iter()).enumerate() {
                assert_bits(*a, *b, &format!("headfree_transform[{i}]"), step);
            }
            let c_headfree: [f32; 4] = fc.read("headfree");
            assert_bits(rust.headfree.w, c_headfree[0], "headfree.w", step);
            assert_bits(rust.headfree.x, c_headfree[1], "headfree.x", step);
            assert_bits(rust.headfree.y, c_headfree[2], "headfree.y", step);
            assert_bits(rust.headfree.z, c_headfree[3], "headfree.z", step);
        }

        // Euler im HEADFREE-Modus mit der allgemeinen headfree-Quaternion.
        fc.write::<u16>("flightModeFlags", mode::HEADFREE);
        sh.flight_mode |= mode::HEADFREE;
        // SAFETY: Signatur wie in imu.c.
        euler();
        rust.update_euler(&mut sh);
        assert_eq!(
            sh.attitude,
            fc.read::<[i16; 3]>("attitude"),
            "attitude im HEADFREE-Modus an Schritt {step}"
        );
        fc.write::<u16>("flightModeFlags", 0);
        sh.flight_mode = 0;
    }

    assert!(accepted > 0, "Offset wurde nie angenommen");
    assert!(rejected > 0, "Offset wurde nie abgelehnt");
}

/// Grenze 45 Grad beim Offset: striktes `<` für Roll und Nick, beide Vorzeichen.
/// Stellt die Lage direkt ein, statt sie über den Mahony-Filter zu erreichen.
#[test]
fn headfree_offset_boundary_450() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Imu::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let mut sh = Shared::new();

    let offset_set =
        unsafe { fc.func::<extern "C" fn() -> bool>("imuQuaternionHeadfreeOffsetSet") };

    // (Roll, Nick, erwartet): strikt < 450 auf beiden Achsen.
    let cases: [([i16; 3], bool); 11] = [
        ([450, 0, 0], false),
        ([-450, 0, 0], false),
        ([449, 0, 0], true),
        ([-449, 0, 0], true),
        ([0, 450, 0], false),
        ([0, -450, 0], false),
        ([0, 449, 0], true),
        ([0, -449, 0], true),
        ([450, 450, 0], false),
        ([449, -449, 0], true),
        ([-450, 449, 0], false),
    ];
    for (attitude, expected) in cases {
        fc.write::<[i16; 3]>("attitude", attitude);
        sh.attitude = attitude;
        // SAFETY: Signatur wie in imu.c.
        let c_ok = offset_set();
        let r_ok = rust.headfree_offset_set(&sh);
        assert_eq!(r_ok, c_ok, "headfree_offset_set bei {attitude:?} gegen C");
        assert_eq!(
            r_ok, expected,
            "headfree_offset_set bei {attitude:?} erwartet"
        );
        let c_offset: [f32; 4] = fc.read("offset");
        assert_bits(rust.offset.w, c_offset[0], "offset.w", 0);
        assert_bits(rust.offset.x, c_offset[1], "offset.x", 0);
        assert_bits(rust.offset.y, c_offset[2], "offset.y", 0);
        assert_bits(rust.offset.z, c_offset[3], "offset.z", 0);
    }
}

/// `cos_tilt`/`sin_pitch` gegen `getCosTiltAngle`/`getSinPitchAngle` über einen
/// Zufallslauf; die bisherigen Tests rufen die Getter nie auf.
#[test]
fn tilt_angles_match_c() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Imu::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );

    let mahony = unsafe { fc.func::<MahonyFn>("imuMahonyAHRSupdate") };
    let cos_tilt = unsafe { fc.func::<extern "C" fn() -> f32>("getCosTiltAngle") };
    let sin_pitch = unsafe { fc.func::<extern "C" fn() -> f32>("getSinPitchAngle") };

    let mut rng = Rng::new(11);
    for step in 0..2000usize {
        let dt = ((rng.next_u32() % 20) + 1) as f32 * 1e-3;
        let gyro = [
            rng.f32_range(-35.0, 35.0),
            rng.f32_range(-35.0, 35.0),
            rng.f32_range(-35.0, 35.0),
        ];
        let use_acc = rng.next_u32() & 1 == 0;
        let acc = [
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
        ];
        let mag = rng.f32_range(-1.0, 1.0);
        let cog = rng.f32_range(-1.0, 1.0);

        // SAFETY: Signatur wie in imu.c.
        mahony(
            dt, gyro[0], gyro[1], gyro[2], use_acc, acc[0], acc[1], acc[2], mag, cog, 0.25,
        );
        rust.mahony(dt, gyro, use_acc, acc, cog + mag, 0.25);
        // SAFETY: Signatur wie in imu.c.
        let c_cos = cos_tilt();
        // SAFETY: Signatur wie in imu.c.
        let c_sin = sin_pitch();
        assert_bits(rust.cos_tilt(), c_cos, "cos_tilt", step);
        assert_bits(rust.sin_pitch(), c_sin, "sin_pitch", step);
    }
}

/// Sondierung der Rundungs-/Cast-Semantik: `libm::rintf(...) as i16` (Rust,
/// sättigend, NaN → 0) gegen C `lrintf(...)`, das in `int16_t` übergeht.
/// Injiziert einen NaN-Zustand in rMat, der über `mahony` mit endlichen
/// Eingaben nicht entsteht; prüft, ob beide Seiten dort gleich antworten.
#[test]
fn euler_nan_probe() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Imu::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let mut sh = Shared::new();

    let euler = unsafe { fc.func::<extern "C" fn()>("imuUpdateEulerAngles") };

    let nan = f32::NAN;
    fc.write::<[[f32; 3]; 3]>("rMat", [[nan; 3]; 3]);
    rust.r_mat.m = [[nan; 3]; 3];
    // SAFETY: Signatur wie in imu.c.
    euler();
    rust.update_euler(&mut sh);
    assert_eq!(
        sh.attitude,
        fc.read::<[i16; 3]>("attitude"),
        "attitude bei NaN-rMat"
    );
}
