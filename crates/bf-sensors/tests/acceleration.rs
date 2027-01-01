// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/acceleration.c und src/main/sensors/acceleration_init.c

use bf_oracle::gyro::{
    accIsCalibrationComplete, accStartCalibration, bf_acc_config, bf_acc_inflight, bf_acc_init,
    bf_acc_update, Lock,
};
use bf_oracle::Rng;
use bf_sensors::acceleration::{AccEvent, Acceleration};
use bf_sensors::alignment::{
    matrix_from_decidegrees, BoardAlignment, SensorAlign, SensorOrientation,
};
use bf_sensors::gyro_config::AccelerometerConfig;

const REL_TOL: f32 = 1e-4;

fn rust_config(lpf_hz: u16, zero: [i16; 3], trims: [i16; 2]) -> AccelerometerConfig {
    AccelerometerConfig {
        lpf_hz,
        hardware: 0,
        high_fsr: false,
        zero,
        calibration_completed: 0,
        trims,
    }
}

fn orientation(align: u8, custom: [i16; 3], board: [i32; 3]) -> SensorOrientation {
    SensorOrientation {
        align: SensorAlign::from_u8(align),
        custom: matrix_from_decidegrees(custom),
        board: BoardAlignment::new(board),
    }
}

fn assert_close(rust: f32, c: f32, what: &str, index: usize) {
    assert!(
        (rust - c).abs() <= REL_TOL * c.abs().max(1.0),
        "{what}[{index}]: rust={rust} c={c}"
    );
}

fn check_config(config: &AccelerometerConfig, prev_saves: &mut i32) -> AccEvent {
    let mut c_zero = [0i16; 3];
    let mut c_trims = [0i16; 2];
    let mut c_calibrated = 0i16;
    // SAFETY: `Lock` wird vom Aufrufer gehalten; Zeiger zeigen auf lebende Werte.
    let saves = unsafe { bf_acc_config(&mut c_zero, &mut c_trims, &mut c_calibrated) };
    assert_eq!(config.zero, c_zero);
    assert_eq!(config.trims, c_trims);
    assert_eq!(config.calibration_completed, c_calibrated);
    let event = if saves != *prev_saves {
        AccEvent::Save
    } else {
        AccEvent::None
    };
    *prev_saves = saves;
    event
}

fn step(
    acc: &mut Acceleration,
    config: &mut AccelerometerConfig,
    raw: [i16; 3],
    prev_saves: &mut i32,
) {
    let mut c_adc = [0.0f32; 3];
    let mut c_jerk = [0.0f32; 3];
    let mut c_magnitude = 0.0f32;
    let mut c_jerk_magnitude = 0.0f32;
    // SAFETY: `Lock` wird vom Aufrufer gehalten; Zeiger zeigen auf lebende Werte.
    unsafe {
        bf_acc_update(
            raw[0],
            raw[1],
            raw[2],
            &mut c_adc,
            &mut c_jerk,
            &mut c_magnitude,
            &mut c_jerk_magnitude,
        )
    };
    let event = acc.update(raw, config);
    assert_eq!(event, check_config(config, prev_saves));
    // SAFETY: `Lock` wird vom Aufrufer gehalten.
    assert_eq!(acc.is_calibrated_now(), unsafe {
        accIsCalibrationComplete()
    });
    assert!(acc.updated_once);
    assert_close(acc.adc.x, c_adc[0], "adc", 0);
    assert_close(acc.adc.y, c_adc[1], "adc", 1);
    assert_close(acc.adc.z, c_adc[2], "adc", 2);
    assert_close(acc.jerk.x, c_jerk[0], "jerk", 0);
    assert_close(acc.jerk.y, c_jerk[1], "jerk", 1);
    assert_close(acc.jerk.z, c_jerk[2], "jerk", 2);
    assert_close(acc.magnitude, c_magnitude, "magnitude", 0);
    assert_close(acc.jerk_magnitude, c_jerk_magnitude, "jerk_magnitude", 0);
}

#[allow(clippy::too_many_arguments)]
fn init_pair(
    lpf_hz: u16,
    sample_rate_hz: u16,
    acc_1g: u16,
    align: u8,
    custom: [i16; 3],
    board: [i32; 3],
    zero: [i16; 3],
    trims: [i16; 2],
) -> (Acceleration, AccelerometerConfig) {
    // SAFETY: `Lock` wird vom Aufrufer gehalten; Zeiger zeigen auf lebende Werte.
    unsafe {
        bf_acc_init(
            lpf_hz,
            sample_rate_hz,
            acc_1g,
            align,
            &custom,
            &board,
            &zero,
            &trims,
        )
    };
    let mut config = rust_config(lpf_hz, zero, trims);
    let acc = Acceleration::new(
        &config,
        orientation(align, custom, board),
        acc_1g,
        sample_rate_hz,
    );
    config = rust_config(lpf_hz, zero, trims);
    (acc, config)
}

fn random_raw(rng: &mut Rng, index: usize) -> [i16; 3] {
    if index.is_multiple_of(37) {
        return [32767, -32768, 32767];
    }
    if index.is_multiple_of(53) {
        return [-32768, 32767, -32768];
    }
    [
        rng.f32_range(-32768.0, 32767.0) as i16,
        rng.f32_range(-32768.0, 32767.0) as i16,
        rng.f32_range(-32768.0, 32767.0) as i16,
    ]
}

fn jittered(rng: &mut Rng, base: [i16; 3]) -> [i16; 3] {
    [
        (base[0] as f32 + rng.f32_range(-20.0, 20.0)).clamp(-32768.0, 32767.0) as i16,
        (base[1] as f32 + rng.f32_range(-20.0, 20.0)).clamp(-32768.0, 32767.0) as i16,
        (base[2] as f32 + rng.f32_range(-20.0, 20.0)).clamp(-32768.0, 32767.0) as i16,
    ]
}

#[test]
fn sequences_match_c() {
    let _lock = Lock::new();
    type Case = (u16, u16, u16, u8, [i16; 3], [i32; 3]);
    let cases: [Case; _] = [
        (0, 1000, 2048, 1, [0; 3], [0; 3]),
        (10, 1000, 2048, 1, [0; 3], [0; 3]),
        (25, 1000, 2048, 1, [0; 3], [0; 3]),
        (0, 800, 4096, 7, [0; 3], [0; 3]),
        (10, 800, 4096, 7, [0; 3], [0; 3]),
        (25, 800, 4096, 7, [0; 3], [0; 3]),
        (0, 1000, 2048, 9, [100, -200, 450], [5, -3, 90]),
        (10, 1000, 2048, 9, [100, -200, 450], [5, -3, 90]),
        (25, 1000, 2048, 9, [100, -200, 450], [5, -3, 90]),
        (0, 800, 4096, 9, [100, -200, 450], [5, -3, 90]),
        (10, 800, 4096, 9, [100, -200, 450], [5, -3, 90]),
        (25, 800, 4096, 9, [100, -200, 450], [5, -3, 90]),
        (25, 0, 2048, 1, [0; 3], [0; 3]),
    ];
    for (case_index, &(lpf, rate, acc_1g, align, custom, board)) in cases.iter().enumerate() {
        let (mut acc, mut config) = init_pair(
            lpf,
            rate,
            acc_1g,
            align,
            custom,
            board,
            [10, -20, 30],
            [5, -3],
        );
        let mut prev_saves = 0i32;
        let mut rng = Rng::new(1000 + case_index as u32 * 97);
        for index in 0..200 {
            step(
                &mut acc,
                &mut config,
                random_raw(&mut rng, index),
                &mut prev_saves,
            );
        }
    }
}

#[test]
fn ground_calibration_positive_mean() {
    let _lock = Lock::new();
    let (mut acc, mut config) =
        init_pair(10, 1000, 2048, 1, [0; 3], [0; 3], [999, -999, 999], [7, -9]);
    // SAFETY: `Lock` gehalten.
    unsafe { accStartCalibration() };
    acc.start_calibration();
    let mut prev_saves = 0i32;
    let mut rng = Rng::new(42);
    for _ in 0..400 {
        step(
            &mut acc,
            &mut config,
            jittered(&mut rng, [1000, -500, 3000]),
            &mut prev_saves,
        );
    }
    assert!(acc.is_calibrated_now());
    assert_eq!(prev_saves, 1);
    for index in 0..100 {
        step(
            &mut acc,
            &mut config,
            random_raw(&mut rng, index),
            &mut prev_saves,
        );
    }
    assert_eq!(prev_saves, 1);
}

#[test]
fn ground_calibration_negative_mean() {
    let _lock = Lock::new();
    let (mut acc, mut config) =
        init_pair(25, 800, 4096, 7, [0; 3], [0; 3], [-999, 999, -999], [-7, 9]);
    // SAFETY: `Lock` gehalten.
    unsafe { accStartCalibration() };
    acc.start_calibration();
    let mut prev_saves = 0i32;
    let mut rng = Rng::new(77);
    for _ in 0..400 {
        step(
            &mut acc,
            &mut config,
            jittered(&mut rng, [-1000, 500, -3000]),
            &mut prev_saves,
        );
    }
    assert!(acc.is_calibrated_now());
    assert_eq!(prev_saves, 1);
    for index in 0..100 {
        step(
            &mut acc,
            &mut config,
            random_raw(&mut rng, index),
            &mut prev_saves,
        );
    }
    assert_eq!(prev_saves, 1);
}

#[test]
fn inflight_without_takeover() {
    let _lock = Lock::new();
    let (mut acc, mut config) =
        init_pair(10, 1000, 2048, 1, [0; 3], [0; 3], [10, -20, 30], [5, -3]);
    // SAFETY: `Lock` gehalten.
    unsafe { bf_acc_inflight(true, 0, false) };
    acc.set_inflight_enabled(true);
    // SAFETY: `Lock` gehalten.
    unsafe { bf_acc_inflight(true, 50, false) };
    acc.inflight_start();
    let mut prev_saves = 0i32;
    let mut rng = Rng::new(123);
    for _ in 0..50 {
        step(
            &mut acc,
            &mut config,
            jittered(&mut rng, [2000, -1000, 2048]),
            &mut prev_saves,
        );
    }
    assert!(acc.inflight_done());
    assert_eq!(config.zero, [10, -20, 30]);
    assert_eq!(config.trims, [5, -3]);
    assert_eq!(prev_saves, 0);
    for index in 0..100 {
        step(
            &mut acc,
            &mut config,
            random_raw(&mut rng, index),
            &mut prev_saves,
        );
    }
    assert_eq!(prev_saves, 0);
}

#[test]
fn inflight_with_takeover() {
    let _lock = Lock::new();
    let (mut acc, mut config) = init_pair(25, 800, 4096, 7, [0; 3], [0; 3], [10, -20, 30], [5, -3]);
    // SAFETY: `Lock` gehalten.
    unsafe { bf_acc_inflight(true, 0, false) };
    acc.set_inflight_enabled(true);
    // SAFETY: `Lock` gehalten.
    unsafe { bf_acc_inflight(true, 50, false) };
    acc.inflight_start();
    let mut prev_saves = 0i32;
    let mut rng = Rng::new(456);
    for _ in 0..50 {
        step(
            &mut acc,
            &mut config,
            jittered(&mut rng, [500, -700, 1500]),
            &mut prev_saves,
        );
    }
    assert!(acc.inflight_done());
    assert_eq!(prev_saves, 0);
    // SAFETY: `Lock` gehalten.
    unsafe { bf_acc_inflight(true, 0, true) };
    acc.inflight_save();
    step(&mut acc, &mut config, [500, -700, 1500], &mut prev_saves);
    assert_eq!(prev_saves, 1);
    assert_eq!(config.calibration_completed, 1);
    assert_eq!(config.trims, [0; 2]);
    for index in 0..100 {
        step(
            &mut acc,
            &mut config,
            random_raw(&mut rng, index),
            &mut prev_saves,
        );
    }
    assert_eq!(prev_saves, 1);
}

#[test]
fn acc_1g_zero_reciprocal_is_zero() {
    let config = rust_config(0, [0; 3], [0; 2]);
    let mut acc = Acceleration::new(&config, orientation(1, [0; 3], [0; 3]), 0, 1000);
    let mut mutable = config;
    let event = acc.update([1000, 0, 0], &mut mutable);
    assert_eq!(event, AccEvent::None);
    assert_eq!(acc.adc.x, 1000.0);
    assert_eq!(acc.magnitude, 0.0);
    assert_eq!(acc.jerk_magnitude, 0.0);
}
