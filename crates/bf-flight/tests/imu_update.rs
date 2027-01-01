// SPDX-License-Identifier: GPL-3.0-or-later
//! `imuUpdateAttitude`, `imuCalcKpGain`, `isUpright` und die Gaskorrektur gegen C.

use bf_config::gen_pg::{ImuConfig, ThrottleCorrectionConfig};
use bf_flight::imu_update::{AccInput, Attitude};
use bf_flight::shared::{arming, mode, sensor, Shared};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

type KpFn = extern "C" fn(u32, bool, *mut f32) -> f32;
type UpdateFn = extern "C" fn(u32);

fn assert_bits(actual: f32, expected: f32, what: &str, step: usize) {
    assert_eq!(
        actual.to_bits(),
        expected.to_bits(),
        "{what} an Schritt {step}: {actual:?} != {expected:?}"
    );
}

fn check_state(fc: &Fc, att: &Attitude, sh: &Shared, step: u32) {
    let c_q: [f32; 4] = fc.read("q");
    assert_bits(att.imu.q.w, c_q[0], "q.w", step as usize);
    assert_bits(att.imu.q.x, c_q[1], "q.x", step as usize);
    assert_bits(att.imu.q.y, c_q[2], "q.y", step as usize);
    assert_bits(att.imu.q.z, c_q[3], "q.z", step as usize);

    let c_r: [[f32; 3]; 3] = fc.read("rMat");
    for (i, row) in c_r.iter().enumerate() {
        for (j, c_val) in row.iter().enumerate() {
            assert_bits(att.imu.r_mat.m[i][j], *c_val, "rMat", step as usize);
        }
    }

    assert_eq!(
        sh.attitude,
        fc.read::<[i16; 3]>("attitude"),
        "attitude an Schritt {step}"
    );
    assert_eq!(
        att.imu.established,
        fc.read::<bool>("attitudeIsEstablished"),
        "attitudeIsEstablished an Schritt {step}"
    );
    assert_eq!(
        sh.throttle_angle_correction,
        fc.read::<i32>("throttleAngleCorrection"),
        "throttleAngleCorrection an Schritt {step}"
    );
}

fn sync_flags(fc: &Fc, sh: &Shared) {
    fc.write::<u8>("armingFlags", sh.arming_flags);
    fc.write::<u16>("flightModeFlags", sh.flight_mode);
    fc.write::<u32>("enabledSensors", sh.sensors);
}

fn set_acc(fc: &Fc, adc: [f32; 3], magnitude: f32, updated_once: bool) {
    fc.set_field("acc.accADC.v[0]", adc[0] as f64);
    fc.set_field("acc.accADC.v[1]", adc[1] as f64);
    fc.set_field("acc.accADC.v[2]", adc[2] as f64);
    fc.set_field("acc.accMagnitude", magnitude as f64);
    fc.set_field(
        "acc.isAccelUpdatedAtLeastOnce",
        if updated_once { 1.0 } else { 0.0 },
    );
}

fn kp_both(
    fc: &Fc,
    rust: &mut Attitude,
    kp_fn: KpFn,
    now_us: u32,
    armed: bool,
    use_acc: bool,
    gyro: [f32; 3],
) -> f32 {
    fc.write::<u8>("armingFlags", if armed { arming::ARMED } else { 0 });
    let mut c_gyro = gyro;
    // SAFETY: Signatur wie in imu.c; `c_gyro` ist gültig.
    let c_kp = kp_fn(now_us, use_acc, &mut c_gyro as *mut [f32; 3] as *mut f32);
    let rust_kp = rust.kp_gain(now_us, armed, use_acc, gyro);
    assert_bits(rust_kp, c_kp, "imuCalcKpGain", now_us as usize);
    rust_kp
}

/// `imuCalcKpGain`: ruhig, bewegt, 250 ms ruhig, 500 ms schnell, normal, scharf, entschärft.
#[test]
fn kp_gain_matches_c_sequence() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Attitude::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let kp_fn = unsafe { fc.func::<KpFn>("imuCalcKpGain") };
    let mut counts = [0u32; 3]; // 0: 0.25, 1: 25.0, 2: 2.5
    fn tag(v: f32) -> u8 {
        if v == 0.25 {
            0
        } else if v == 25.0 {
            1
        } else if v == 2.5 {
            2
        } else {
            panic!("unerwartete Verstärkung {v}")
        }
    }
    macro_rules! count {
        ($v:expr) => {
            counts[tag($v) as usize] += 1;
        };
    }

    let mut t = 1_000_000u32;
    // Ruhig entschärft: `stDisarmed` (10x), Grenze 15 Grad/s löst keinen Neustart aus.
    count!(kp_both(
        &fc,
        &mut rust,
        kp_fn,
        t,
        false,
        true,
        [0.0, 0.0, 0.0]
    ));
    count!(kp_both(
        &fc,
        &mut rust,
        kp_fn,
        t,
        false,
        true,
        [15.0, 0.0, 0.0]
    ));
    assert_eq!(counts[0], 0);
    assert_eq!(counts[2], 2);

    // Bewegung: `stRestart` fällt im selben Aufruf nach `stQuiet` durch (0.25).
    let trigger = t;
    count!(kp_both(
        &fc,
        &mut rust,
        kp_fn,
        t,
        false,
        true,
        [16.0, 0.0, 0.0]
    ));
    assert_eq!(counts[0], 1);
    // 250 ms ruhig: bis zur Ablaufzeit bleibt die Verstärkung niedrig.
    for _ in 0..25 {
        t += 10_000;
        count!(kp_both(
            &fc,
            &mut rust,
            kp_fn,
            t,
            false,
            true,
            [0.0, 0.0, 0.0]
        ));
    }
    assert_eq!(t, trigger + 250_000);
    assert_eq!(counts[0], 26);
    assert_eq!(counts[1], 0);

    // 500 ms schnell: `stReset` liefert 100x, auch im Ablaufschritt selbst.
    let reset_start = t;
    for _ in 0..50 {
        t += 10_000;
        count!(kp_both(
            &fc,
            &mut rust,
            kp_fn,
            t,
            false,
            true,
            [0.0, 0.0, 0.0]
        ));
    }
    assert_eq!(t, reset_start + 500_000);
    assert_eq!(counts[1], 50);

    // Danach normal entschärft: `stDisarmed` (10x).
    t += 10_000;
    count!(kp_both(
        &fc,
        &mut rust,
        kp_fn,
        t,
        false,
        true,
        [0.0, 0.0, 0.0]
    ));
    assert_eq!(counts[2], 3);

    // `!useAcc` startet ebenfalls einen Neustart.
    count!(kp_both(
        &fc,
        &mut rust,
        kp_fn,
        t,
        false,
        false,
        [0.0, 0.0, 0.0]
    ));
    assert_eq!(counts[0], 27);

    // Scharf: `stArmed`, immer die Grundverstärkung.
    count!(kp_both(
        &fc,
        &mut rust,
        kp_fn,
        t,
        true,
        true,
        [0.0, 0.0, 0.0]
    ));
    count!(kp_both(
        &fc,
        &mut rust,
        kp_fn,
        t,
        true,
        true,
        [0.0, 0.0, 0.0]
    ));
    assert_eq!(counts[0], 29);

    // Entschärft nach scharf: `stArmed` fällt nach `stQuiet` durch (0.25),
    // nicht sofort `stDisarmed`.
    t += 10_000;
    count!(kp_both(
        &fc,
        &mut rust,
        kp_fn,
        t,
        false,
        true,
        [0.0, 0.0, 0.0]
    ));
    assert_eq!(counts[0], 30);
    t += 10_000;
    count!(kp_both(
        &fc,
        &mut rust,
        kp_fn,
        t,
        false,
        true,
        [0.0, 0.0, 0.0]
    ));
    assert_eq!(counts[0], 31);
}

/// `imuCalcKpGain` mit Uhrüberlauf: Zeitdifferenzen und Zeitüberschreibung wrappen.
#[test]
fn kp_gain_matches_c_clock_overflow() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Attitude::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let kp_fn = unsafe { fc.func::<KpFn>("imuCalcKpGain") };

    // 100 ms vor dem Überlauf starten; die Ruhezeit 250 ms endet nach dem Wrap.
    let mut t = u32::MAX - 100_000;
    let first = kp_both(&fc, &mut rust, kp_fn, t, false, true, [20.0, 0.0, 0.0]);
    assert_eq!(first, 0.25);
    let (mut low, mut high, mut disarmed) = (1u32, 0u32, 0u32);
    for i in 0..100 {
        t = t.wrapping_add(10_000);
        let v = kp_both(&fc, &mut rust, kp_fn, t, false, true, [0.0, 0.0, 0.0]);
        if i < 25 {
            assert_eq!(v, 0.25, "Schritt {i} vor Ablauf der Ruhezeit");
            low += 1;
        } else if i < 75 {
            assert_eq!(v, 25.0, "Schritt {i} in der schnellen Phase");
            high += 1;
        } else {
            assert_eq!(v, 2.5, "Schritt {i} nach der schnellen Phase");
            disarmed += 1;
        }
    }
    assert_eq!((low, high, disarmed), (26, 50, 25));
}

/// `imuUpdateAttitude` über 5 s (100 Hz): gesunde und ungesunde Beschleunigung.
#[test]
fn update_matches_c_five_seconds() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Attitude::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let mut sh = Shared::new();
    sh.sensors = sensor::ACC;
    sync_flags(&fc, &sh);
    let update_fn = unsafe { fc.func::<UpdateFn>("imuUpdateAttitude") };

    let mut rng = Rng::new(1);
    let (mut healthy, mut unhealthy) = (0u32, 0u32);
    for step in 0..500 {
        let now_us = (step + 1) * 10_000;
        let gyro = [
            rng.f32_range(-30.0, 30.0),
            rng.f32_range(-30.0, 30.0),
            rng.f32_range(-30.0, 30.0),
        ];
        let adc = [
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
        ];
        let magnitude = if step % 10 < 8 { 1.0 } else { 0.5 };
        if magnitude == 1.0 {
            healthy += 1;
        } else {
            unhealthy += 1;
        }

        fc.write::<[f32; 3]>("gyroFilteredDownsampled", gyro);
        set_acc(&fc, adc, magnitude, true);
        update_fn(now_us);
        let ran = rust.update(
            now_us,
            &mut sh,
            gyro,
            &AccInput {
                adc,
                magnitude,
                updated_once: true,
            },
        );
        assert!(ran, "update soll laufen an Schritt {step}");
        check_state(&fc, &rust, &sh, step);
    }
    assert!(
        healthy > 0 && unhealthy > 0,
        "beide Beschleunigungsfälle nötig"
    );
    assert!(rust.imu.established);
}

/// Ohne `SENSOR_ACC` oder ohne Beschleunigungsaktualisierung: `jerkMagnitude` 0, `false`.
#[test]
fn update_skips_without_acc() {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Attitude::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let mut sh = Shared::new();
    let update_fn = unsafe { fc.func::<UpdateFn>("imuUpdateAttitude") };

    // Kein ACC-Sensor.
    fc.write::<u32>("enabledSensors", 0);
    fc.set_field("acc.jerkMagnitude", 7.0);
    set_acc(&fc, [0.0, 0.0, 1.0], 1.0, true);
    fc.write::<[f32; 3]>("gyroFilteredDownsampled", [0.0, 0.0, 0.0]);
    update_fn(10_000);
    sh.jerk_magnitude = 7.0;
    assert!(!rust.update(
        10_000,
        &mut sh,
        [0.0, 0.0, 0.0],
        &AccInput {
            adc: [0.0, 0.0, 1.0],
            magnitude: 1.0,
            updated_once: true,
        },
    ));
    assert_eq!(sh.jerk_magnitude, 0.0);
    assert_eq!(fc.field("acc.jerkMagnitude"), 0.0);

    // Sensor da, aber noch nie aktualisiert.
    sh.sensors = sensor::ACC;
    sync_flags(&fc, &sh);
    fc.set_field("acc.jerkMagnitude", 7.0);
    set_acc(&fc, [0.0, 0.0, 1.0], 1.0, false);
    update_fn(20_000);
    sh.jerk_magnitude = 7.0;
    assert!(!rust.update(
        20_000,
        &mut sh,
        [0.0, 0.0, 0.0],
        &AccInput {
            adc: [0.0, 0.0, 1.0],
            magnitude: 1.0,
            updated_once: false,
        },
    ));
    assert_eq!(sh.jerk_magnitude, 0.0);
    assert_eq!(fc.field("acc.jerkMagnitude"), 0.0);

    // Gültiger Aufruf danach: `dt` zählt weiterhin ab 0 (übersprungene Aufrufe
    // haben `previousIMUUpdateTime` nicht bewegt).
    fc.write::<[f32; 3]>("gyroFilteredDownsampled", [0.0, 0.0, 0.0]);
    set_acc(&fc, [0.0, 0.0, 1.0], 1.0, true);
    update_fn(30_000);
    assert!(rust.update(
        30_000,
        &mut sh,
        [0.0, 0.0, 0.0],
        &AccInput {
            adc: [0.0, 0.0, 1.0],
            magnitude: 1.0,
            updated_once: true,
        },
    ));
    check_state(&fc, &rust, &sh, 0);
}

/// `isUpright` bei `small_angle` 25 und 180 Grad.
#[test]
fn is_upright_matches_c() {
    for small_angle in [25u8, 180u8] {
        let mut cfg = test_config();
        cfg.get_mut::<ImuConfig>().small_angle = small_angle;
        let fc = Fc::new();
        fc.boot(&cfg);
        let rust = Attitude::new(
            cfg.get::<ImuConfig>(),
            cfg.get::<ThrottleCorrectionConfig>(),
        );
        let mut sh = Shared::new();
        sh.sensors = sensor::ACC;
        sync_flags(&fc, &sh);
        let upright_fn = unsafe { fc.func::<extern "C" fn() -> bool>("isUpright") };
        let update_fn = unsafe { fc.func::<UpdateFn>("imuUpdateAttitude") };

        // Ohne ACC-Sensor: immer aufrecht, unabhängig vom Zustand.
        sh.sensors = 0;
        sync_flags(&fc, &sh);
        assert_eq!(rust.is_upright(&sh), upright_fn());
        assert!(rust.is_upright(&sh));

        let mut rust = rust;
        sh.sensors = sensor::ACC;
        sync_flags(&fc, &sh);
        let (mut upright, mut tilted) = (0u32, 0u32);
        for step in 0..60 {
            let now_us = (step + 1) * 10_000;
            // Ungesunde Beschleunigung (0,5 g): reine Gyro-Integration,
            // Neigung wächst um 0,6 Grad je Schritt.
            fc.write::<[f32; 3]>("gyroFilteredDownsampled", [60.0, 0.0, 0.0]);
            set_acc(&fc, [0.0, 0.0, 1.0], 0.5, true);
            update_fn(now_us);
            assert!(rust.update(
                now_us,
                &mut sh,
                [60.0, 0.0, 0.0],
                &AccInput {
                    adc: [0.0, 0.0, 1.0],
                    magnitude: 0.5,
                    updated_once: true,
                },
            ));
            assert_eq!(
                rust.is_upright(&sh),
                upright_fn(),
                "isUpright an Schritt {step} bei small_angle {small_angle}"
            );
            if rust.is_upright(&sh) {
                upright += 1;
            } else {
                tilted += 1;
            }
        }
        if small_angle == 25 {
            assert!(tilted > 0, "Neigung soll 25 Grad überschreiten");
        } else {
            assert_eq!(tilted, 0, "bei 180 Grad bleibt es aufrecht");
        }
        assert!(upright > 0);
    }
}

/// Gaskorrektur für Neigung 0..180 Grad, plus Sperrung ohne Modus/Scharf.
#[test]
fn throttle_correction_matches_c_tilt_sweep() {
    let mut cfg = test_config();
    cfg.get_mut::<ThrottleCorrectionConfig>()
        .throttle_correction_value = 40;
    cfg.get_mut::<ThrottleCorrectionConfig>()
        .throttle_correction_angle = 800;
    let fc = Fc::new();
    fc.boot(&cfg);
    let mut rust = Attitude::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let mut sh = Shared::new();
    sh.sensors = sensor::ACC;
    sh.arming_flags = arming::ARMED;
    sh.flight_mode = mode::ANGLE;
    sync_flags(&fc, &sh);
    let update_fn = unsafe { fc.func::<UpdateFn>("imuUpdateAttitude") };

    let (mut nonzero, mut gated_zero) = (0u32, 0u32);
    for step in 0..600 {
        // Sperrung in der Mitte: 5 Schritte ohne Modus, 5 Schritte entschärft.
        if step == 150 || step == 155 {
            if step == 150 {
                sh.flight_mode = 0;
            } else {
                sh.flight_mode = mode::ANGLE;
                sh.arming_flags = 0;
            }
            sync_flags(&fc, &sh);
        }
        if step == 160 {
            sh.arming_flags = arming::ARMED;
            sync_flags(&fc, &sh);
        }
        let now_us = (step + 1) * 10_000;
        // Ungesunde Beschleunigung: reine Gyro-Integration um die X-Achse,
        // 0,3 Grad je Schritt, bis zu 180 Grad.
        fc.write::<[f32; 3]>("gyroFilteredDownsampled", [30.0, 0.0, 0.0]);
        set_acc(&fc, [0.0, 0.0, 1.0], 0.5, true);
        update_fn(now_us);
        assert!(rust.update(
            now_us,
            &mut sh,
            [30.0, 0.0, 0.0],
            &AccInput {
                adc: [0.0, 0.0, 1.0],
                magnitude: 0.5,
                updated_once: true,
            },
        ));
        check_state(&fc, &rust, &sh, step);
        if (150..160).contains(&step) {
            assert_eq!(
                sh.throttle_angle_correction, 0,
                "Gaskorrektur soll gesperrt sein an Schritt {step}"
            );
            gated_zero += 1;
        } else if sh.throttle_angle_correction != 0 {
            nonzero += 1;
        }
    }
    assert!(nonzero > 0, "Gaskorrektur soll ungesperrt Werte liefern");
    assert_eq!(gated_zero, 10);
}
