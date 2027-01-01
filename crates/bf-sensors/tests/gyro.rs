// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro.c und gyro_filter_impl.c

use bf_flight::dyn_notch::DynNotchConfig as RustDynNotchConfig;
use bf_flight::rpm_filter::{MotorRpm, RpmFilterConfig as RustRpmFilterConfig};
use bf_oracle::gyro::{
    bf_gyro_defaults, bf_gyro_filter, bf_gyro_init, bf_gyro_sample, bf_motors_set, bf_throttle_set,
    dynLpfGyroUpdate, DynNotchConfig, GyroConfig, Lock, RpmFilterConfig,
};
use bf_oracle::Rng;
use bf_sensors::alignment::{
    matrix_from_decidegrees, BoardAlignment, SensorAlign, SensorOrientation,
};
use bf_sensors::gyro::{Gyro, GyroSetup};
use bf_sensors::gyro_cal::CalEvent;
use bf_sensors::gyro_config::GyroConfig as RustGyroConfig;

const TOLERANCE: f32 = 0.01;
const SCALE_2000DPS: f32 = 2000.0 / 32768.0;
const BASE: [i16; 3] = [100, -50, 25];
const MOTOR_HZ: [f32; 4] = [200.0, 210.0, 220.0, 230.0];

#[derive(Clone, Copy)]
enum Mode {
    Tones,
    Saturation,
    YawSpin,
}

fn rust_cfg(oracle: &GyroConfig) -> RustGyroConfig {
    RustGyroConfig {
        movement_calibration_threshold: oracle.movement_calibration_threshold,
        hardware_lpf: oracle.hardware_lpf,
        high_fsr: oracle.high_fsr,
        lpf1_static_hz: oracle.lpf1_static_hz,
        lpf2_static_hz: oracle.lpf2_static_hz,
        soft_notch_hz_1: oracle.soft_notch_hz_1,
        soft_notch_cutoff_1: oracle.soft_notch_cutoff_1,
        soft_notch_hz_2: oracle.soft_notch_hz_2,
        soft_notch_cutoff_2: oracle.soft_notch_cutoff_2,
        offset_yaw: oracle.offset_yaw,
        check_overflow: oracle.check_overflow,
        lpf1_type: oracle.lpf1_type,
        lpf2_type: oracle.lpf2_type,
        yaw_spin_recovery: oracle.yaw_spin_recovery,
        yaw_spin_threshold: oracle.yaw_spin_threshold,
        calibration_duration: oracle.calibration_duration,
        lpf1_dyn_min_hz: oracle.lpf1_dyn_min_hz,
        lpf1_dyn_max_hz: oracle.lpf1_dyn_max_hz,
        filter_debug_axis: oracle.filter_debug_axis,
        gyros_detected: oracle.gyros_detected,
        lpf1_dyn_expo: oracle.lpf1_dyn_expo,
        simplified_gyro_filter: oracle.simplified_gyro_filter,
        simplified_gyro_filter_multiplier: oracle.simplified_gyro_filter_multiplier,
        enabled_bitmask: oracle.enabled_bitmask,
    }
}

fn rust_dn(oracle: &DynNotchConfig) -> RustDynNotchConfig {
    RustDynNotchConfig {
        min_hz: oracle.min_hz,
        max_hz: oracle.max_hz,
        q: oracle.q,
        count: oracle.count,
    }
}

fn rust_rc(oracle: &RpmFilterConfig) -> RustRpmFilterConfig {
    RustRpmFilterConfig {
        harmonics: oracle.harmonics,
        weights: oracle.weights,
        min_hz: oracle.min_hz,
        fade_range_hz: oracle.fade_range_hz,
        q: oracle.q,
        lpf_hz: oracle.lpf_hz,
    }
}

fn raw_calibration(rng: &mut Rng) -> [i16; 3] {
    [
        BASE[0] + rng.f32_range(-20.0, 20.0) as i16,
        BASE[1] + rng.f32_range(-20.0, 20.0) as i16,
        BASE[2] + rng.f32_range(-20.0, 20.0) as i16,
    ]
}

fn raw_main(main_index: usize, sample_looptime_us: u32, mode: Mode, rng: &mut Rng) -> [i16; 3] {
    let t = main_index as f32 * sample_looptime_us as f32 * 1e-6;
    let freq = 80.0 + ((main_index / 5000) % 9) as f32 * 40.0;
    let mut raw = [0i16; 3];
    for axis in 0..3 {
        let phase = [0.0, 1.3, 2.6][axis];
        let value = BASE[axis] as f32
            + 3000.0 * (std::f32::consts::TAU * freq * t + phase).sin()
            + rng.f32_range(-20.0, 20.0);
        raw[axis] = value.clamp(-32768.0, 32767.0) as i16;
    }
    match mode {
        Mode::Saturation => {
            if main_index % 4000 < 1000 {
                raw = [32767, 32767, 32767];
            }
        }
        Mode::YawSpin => {
            if main_index % 4000 < 800 {
                raw[2] = 32767;
            }
        }
        Mode::Tones => {}
    }
    raw
}

#[allow(clippy::too_many_arguments)]
fn run_case(
    gc_mutate: impl FnOnce(&mut GyroConfig),
    align: u8,
    custom: [i16; 3],
    board: [i32; 3],
    sample_looptime_us: u32,
    denom: u32,
    has_overflow_protection: bool,
    max_yaw_rate: i32,
    seed: u32,
    mode: Mode,
) {
    let _lock = Lock::new();
    let (mut gc, mut dn, mut rc) = (
        GyroConfig::default(),
        DynNotchConfig::default(),
        RpmFilterConfig::default(),
    );
    // SAFETY: `Lock` gehalten.
    unsafe { bf_gyro_defaults(&mut gc, &mut dn, &mut rc) };
    gc_mutate(&mut gc);
    // SAFETY: `Lock` gehalten; `hz` zeigt auf lebende Werte.
    unsafe { bf_motors_set(true, 4, MOTOR_HZ.as_ptr(), 1.0) };
    // SAFETY: `Lock` gehalten; Zeiger zeigen auf lebende Werte.
    let init_ok = unsafe {
        bf_gyro_init(
            &gc,
            &dn,
            &rc,
            align,
            &custom,
            &board,
            sample_looptime_us,
            denom,
            has_overflow_protection,
            max_yaw_rate,
        )
    };
    assert!(init_ok);
    let setup = GyroSetup {
        config: rust_cfg(&gc),
        dyn_notch: rust_dn(&dn),
        rpm: rust_rc(&rc),
        orientation: SensorOrientation {
            align: SensorAlign::from_u8(align),
            custom: matrix_from_decidegrees(custom),
            board: BoardAlignment::new(board),
        },
        scale: SCALE_2000DPS,
        has_overflow_protection,
        sample_looptime_us,
        target_looptime_us: sample_looptime_us * denom,
        max_yaw_rate,
    };
    let mut gyro = Gyro::new(&setup);
    gyro.start_calibration(false);
    let mut rng = Rng::new(seed);
    let mut samples = 0usize;
    loop {
        let raw = raw_calibration(&mut rng);
        // SAFETY: `Lock` gehalten.
        let c_complete = unsafe { bf_gyro_sample(raw[0], raw[1], raw[2]) };
        let event = gyro.update(raw);
        samples += 1;
        assert_eq!(event == CalEvent::Finished, c_complete);
        assert_eq!(gyro.is_calibrated(), c_complete);
        assert_eq!(gyro.adc, [0.0; 3]);
        if c_complete {
            break;
        }
        assert!(samples < 20000);
    }
    let cycles = 60000 / denom as usize;
    let motors = MotorRpm {
        telemetry: true,
        hz: &MOTOR_HZ,
        cycle_time_multiplier: 1.0,
    };
    let mut saw_overflow = false;
    let mut saw_spin = false;
    let mut main_index = 0usize;
    for cycle in 0..cycles {
        let throttle = ((cycle / 100) % 11) as f32 * 0.1;
        if cycle % 100 == 0 {
            // SAFETY: `Lock` gehalten.
            unsafe { dynLpfGyroUpdate(throttle) };
            gyro.update_dyn_lpf(throttle);
        }
        for _ in 0..denom {
            let raw = raw_main(main_index, sample_looptime_us, mode, &mut rng);
            main_index += 1;
            samples += 1;
            // SAFETY: `Lock` gehalten.
            let c_complete = unsafe { bf_gyro_sample(raw[0], raw[1], raw[2]) };
            assert!(c_complete);
            let event = gyro.update(raw);
            assert_eq!(event, CalEvent::Finished);
        }
        let percent = (throttle * 100.0) as u8;
        // SAFETY: `Lock` gehalten.
        unsafe { bf_throttle_set(percent) };
        let now_us = (cycle as u32 + 1) * sample_looptime_us * denom;
        let mut adc = [0.0; 3];
        let mut filtered = [0.0; 3];
        let mut downsampled = [0.0; 3];
        let mut overflow = false;
        let mut spin = false;
        // SAFETY: `Lock` gehalten; Zeiger zeigen auf lebende Werte.
        unsafe {
            bf_gyro_filter(
                now_us,
                &mut adc,
                &mut filtered,
                &mut downsampled,
                &mut overflow,
                &mut spin,
            )
        };
        gyro.filter(now_us, &motors, percent);
        for axis in 0..3 {
            assert_eq!(gyro.adc[axis].to_bits(), adc[axis].to_bits());
            assert!(
                (gyro.filtered[axis] - filtered[axis]).abs() <= TOLERANCE,
                "cycle={cycle} axis={axis} rust={} c={} adc_rust={} adc_c={} imu_rust={} imu_c={} overflow={} spin={}",
                gyro.filtered[axis], filtered[axis], gyro.adc[axis], adc[axis], gyro.imu[axis], downsampled[axis], overflow, spin
            );
            assert!((gyro.imu[axis] - downsampled[axis]).abs() <= TOLERANCE);
        }
        assert_eq!(gyro.overflow_detected(), overflow);
        assert_eq!(gyro.yaw_spin_detected(), spin);
        saw_overflow |= overflow;
        saw_spin |= spin;
    }
    assert!(samples >= 60000);
    match mode {
        Mode::Saturation => assert!(saw_overflow),
        Mode::YawSpin => assert!(saw_spin),
        Mode::Tones => assert!(!saw_overflow && !saw_spin),
    }
}

#[test]
fn standard_125us_divisor_2_cw90_telemetry() {
    run_case(
        |_| {},
        2,
        [0, 0, 0],
        [0, 0, 0],
        125,
        2,
        true,
        1998,
        12345,
        Mode::Tones,
    );
}

#[test]
fn lpf2_off_divisor_4_free_orientation_and_board() {
    run_case(
        |gc| gc.lpf2_static_hz = 0,
        9,
        [100, -200, 450],
        [5, -3, 90],
        125,
        4,
        true,
        1998,
        6789,
        Mode::Tones,
    );
}

#[test]
fn overflow_312us_no_protection() {
    run_case(
        |gc| gc.check_overflow = 2,
        1,
        [0, 0, 0],
        [0, 0, 0],
        312,
        1,
        false,
        1998,
        42,
        Mode::Saturation,
    );
}

#[test]
fn yaw_spin_recovery_threshold_1950() {
    run_case(
        |gc| {
            gc.yaw_spin_recovery = 1;
            gc.yaw_spin_threshold = 1950;
        },
        1,
        [0, 0, 0],
        [0, 0, 0],
        125,
        2,
        true,
        1998,
        987,
        Mode::YawSpin,
    );
}
