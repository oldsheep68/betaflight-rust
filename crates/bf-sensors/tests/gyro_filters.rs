// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro_init.c

use bf_oracle::gyro::{
    bf_gyro_defaults, bf_gyro_filter, bf_gyro_init, bf_gyro_sample, bf_gyro_zero, dynLpfCutoffFreq,
    dynLpfGyroUpdate, DynNotchConfig, GyroConfig, Lock, RpmFilterConfig,
};
use bf_oracle::Rng;
use bf_sensors::gyro_config::GyroConfig as RustGyroConfig;
use bf_sensors::gyro_filters::{dyn_lpf_cutoff_freq, dyn_throttle, GyroFilters, Lowpass};

const SAMPLES: usize = 5000;
const SAMPLE_LOOPTIME_US: u32 = 125;
const TOLERANCE: f32 = 0.01;
const SCALE_2000DPS: f32 = 2000.0 / 32768.0;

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

fn calibrate() -> bool {
    for _ in 0..20000 {
        // SAFETY: `Lock` gehalten.
        if unsafe { bf_gyro_sample(0, 0, 0) } {
            return true;
        }
    }
    false
}

fn init_oracle(gc: &GyroConfig, dn: &DynNotchConfig, rc: &RpmFilterConfig, denom: u32) -> bool {
    // SAFETY: `Lock` gehalten; Zeiger zeigen auf lebende Werte.
    unsafe {
        bf_gyro_init(
            gc,
            dn,
            rc,
            0,
            &[0; 3],
            &[0; 3],
            SAMPLE_LOOPTIME_US,
            denom,
            true,
            1998,
        )
    }
}

/// Priming nach der Kalibrierung: `bf_gyro_filter` ohne Probe. In C ist
/// `sampleSum` 0 (die Kalibrierung hat nur Nullwerte gesammelt), der Durchschnitt
/// ist also 0; Rust bekommt ebenfalls 0. Dadurch wird der während der Kalibrierung
/// hochgezählte `sampleCount` (uint8_t) zurückgesetzt und beide Zustände
/// synchronisiert.
fn prime(rust: &mut GyroFilters) {
    let mut adc = [0.0; 3];
    let mut filtered = [0.0; 3];
    let mut downsampled = [0.0; 3];
    let mut overflow = false;
    let mut spin = false;
    // SAFETY: `Lock` gehalten.
    unsafe {
        bf_gyro_filter(
            0,
            &mut adc,
            &mut filtered,
            &mut downsampled,
            &mut overflow,
            &mut spin,
        )
    }
    for axis in 0..3 {
        let d = rust.downsample(axis, 0.0);
        rust.apply_static(axis, d);
    }
}

fn check_cycle(
    rust: &mut GyroFilters,
    rng: &mut Rng,
    cycle: usize,
    denom: u32,
    zero: &[f32; 3],
) -> f32 {
    let mut max_diff = 0.0;
    let mut last_downsample = [0.0; 3];
    for _ in 0..denom {
        let raw = [
            rng.f32_range(-32000.0, 32000.0) as i16,
            rng.f32_range(-32000.0, 32000.0) as i16,
            rng.f32_range(-32000.0, 32000.0) as i16,
        ];
        // SAFETY: `Lock` gehalten.
        unsafe { bf_gyro_sample(raw[0], raw[1], raw[2]) };
        if denom == 2 {
            // Per-Probe-`adc` wie in `gyroUpdate`: (roh - Nullpunkt) * Skala.
            for axis in 0..3 {
                let adc = (raw[axis] as f32 - zero[axis]) * SCALE_2000DPS;
                last_downsample[axis] = rust.downsample(axis, adc);
            }
        }
    }
    let mut adc = [0.0; 3];
    let mut filtered = [0.0; 3];
    let mut downsampled = [0.0; 3];
    let mut overflow = false;
    let mut spin = false;
    // SAFETY: `Lock` gehalten.
    unsafe {
        bf_gyro_filter(
            (cycle + 1) as u32 * SAMPLE_LOOPTIME_US * denom,
            &mut adc,
            &mut filtered,
            &mut downsampled,
            &mut overflow,
            &mut spin,
        )
    };
    for axis in 0..3 {
        let input = if denom == 2 {
            last_downsample[axis]
        } else {
            // Per-Probe-`downsample`, dann `apply_static`.
            rust.downsample(axis, adc[axis])
        };
        let out = rust.apply_static(axis, input);
        let diff = (out - filtered[axis]).abs();
        if diff > max_diff {
            max_diff = diff;
        }
    }
    max_diff
}

fn run_static(configure: impl FnOnce(&mut GyroConfig), denom: u32) -> f32 {
    let _lock = Lock::new();
    let (mut gc, mut dn, mut rc) = (
        GyroConfig::default(),
        DynNotchConfig::default(),
        RpmFilterConfig::default(),
    );
    // SAFETY: `Lock` gehalten.
    unsafe { bf_gyro_defaults(&mut gc, &mut dn, &mut rc) };
    configure(&mut gc);
    dn.count = 0;
    rc.harmonics = 0;
    let mut rust = GyroFilters::new(
        &rust_cfg(&gc),
        SAMPLE_LOOPTIME_US,
        SAMPLE_LOOPTIME_US * denom,
    );
    assert!(init_oracle(&gc, &dn, &rc, denom));
    assert!(calibrate());
    prime(&mut rust);
    let mut zero = [0.0; 3];
    // SAFETY: `Lock` gehalten.
    unsafe { bf_gyro_zero(&mut zero) };
    let mut rng = Rng::new(12345);
    let mut max_diff = 0.0;
    for cycle in 0..SAMPLES {
        let diff = check_cycle(&mut rust, &mut rng, cycle, denom, &zero);
        if diff > max_diff {
            max_diff = diff;
        }
    }
    max_diff
}

fn run_dynamic(expo: u8, lpf1_type: u8) -> f32 {
    let _lock = Lock::new();
    let (mut gc, mut dn, mut rc) = (
        GyroConfig::default(),
        DynNotchConfig::default(),
        RpmFilterConfig::default(),
    );
    // SAFETY: `Lock` gehalten.
    unsafe { bf_gyro_defaults(&mut gc, &mut dn, &mut rc) };
    gc.lpf1_dyn_expo = expo;
    gc.lpf1_type = lpf1_type;
    dn.count = 0;
    rc.harmonics = 0;
    let mut rust = GyroFilters::new(&rust_cfg(&gc), SAMPLE_LOOPTIME_US, SAMPLE_LOOPTIME_US);
    assert!(init_oracle(&gc, &dn, &rc, 1));
    assert!(calibrate());
    prime(&mut rust);
    let mut zero = [0.0; 3];
    // SAFETY: `Lock` gehalten.
    unsafe { bf_gyro_zero(&mut zero) };
    let mut rng = Rng::new(12345);
    let mut max_diff = 0.0;
    for cycle in 0..SAMPLES {
        if cycle % 100 == 0 {
            let throttle = ((cycle / 100) % 11) as f32 * 0.1;
            // SAFETY: `Lock` gehalten.
            unsafe { dynLpfGyroUpdate(throttle) };
            rust.update_dyn_lpf(throttle);
        }
        let diff = check_cycle(&mut rust, &mut rng, cycle, 1, &zero);
        if diff > max_diff {
            max_diff = diff;
        }
    }
    max_diff
}

#[test]
fn standard_and_lpf_types() {
    assert!(run_static(|_| {}, 1) <= TOLERANCE);
    for lpf1_type in [0u8, 1, 2, 3] {
        assert!(
            run_static(
                |gc| {
                    gc.lpf1_type = lpf1_type;
                    gc.lpf1_dyn_min_hz = 0;
                    gc.lpf1_static_hz = 250;
                },
                1,
            ) <= TOLERANCE
        );
    }
    for lpf2_type in [0u8, 1, 2, 3] {
        assert!(
            run_static(
                |gc| {
                    gc.lpf2_type = lpf2_type;
                    gc.lpf2_static_hz = 500;
                },
                1,
            ) <= TOLERANCE
        );
    }
    // Dynamisches Minimum 0: statischer LPF 1.
    assert!(
        run_static(|gc| gc.lpf1_dyn_min_hz = 0, 1) <= TOLERANCE,
        "dyn_min 0"
    );
}

#[test]
fn notches() {
    assert!(
        run_static(
            |gc| {
                gc.soft_notch_hz_1 = 200;
                gc.soft_notch_cutoff_1 = 150;
                gc.soft_notch_hz_2 = 400;
                gc.soft_notch_cutoff_2 = 300;
            },
            1,
        ) <= TOLERANCE
    );
    // Notch über der Nyquistgrenze (3800 Hz), Eckfrequenz darunter: wird auf 3800 geklemmt.
    assert!(
        run_static(
            |gc| {
                gc.soft_notch_hz_1 = 5000;
                gc.soft_notch_cutoff_1 = 150;
            },
            1,
        ) <= TOLERANCE
    );
    // Notch über der Nyquistgrenze, Eckfrequenz darüber: kein Notch.
    assert!(
        run_static(
            |gc| {
                gc.soft_notch_hz_1 = 5000;
                gc.soft_notch_cutoff_1 = 5000;
            },
            1,
        ) <= TOLERANCE
    );
}

#[test]
fn lowpasses_off_and_unknown_type() {
    // LPF 1 aus.
    assert!(
        run_static(
            |gc| {
                gc.lpf1_dyn_min_hz = 0;
                gc.lpf1_static_hz = 0;
            },
            1,
        ) <= TOLERANCE
    );
    // LPF 2 aus.
    assert!(run_static(|gc| gc.lpf2_static_hz = 0, 1) <= TOLERANCE);
    // Beide aus.
    assert!(
        run_static(
            |gc| {
                gc.lpf1_dyn_min_hz = 0;
                gc.lpf1_static_hz = 0;
                gc.lpf2_static_hz = 0;
            },
            1,
        ) <= TOLERANCE
    );
    // Unbekannte Filtertypen: kein Filter.
    assert!(
        run_static(
            |gc| {
                gc.lpf1_type = 99;
                gc.lpf1_dyn_min_hz = 0;
                gc.lpf2_type = 99;
            },
            1,
        ) <= TOLERANCE
    );
    // SVF über der Nyquistgrenze: kein Filter.
    assert!(
        run_static(
            |gc| {
                gc.lpf1_type = 1;
                gc.lpf1_dyn_min_hz = 0;
                gc.lpf1_static_hz = 5000;
                gc.lpf2_type = 1;
                gc.lpf2_static_hz = 5000;
            },
            1,
        ) <= TOLERANCE
    );
}

#[test]
fn downsample_denom_2() {
    assert!(run_static(|_| {}, 2) <= TOLERANCE);
}

#[test]
fn dynamic_lowpass() {
    for expo in [5u8, 0] {
        for lpf1_type in [0u8, 1, 2, 3] {
            assert!(
                run_dynamic(expo, lpf1_type) <= TOLERANCE,
                "expo {expo} type {lpf1_type}"
            );
        }
    }
}

#[test]
fn dyn_helpers_match_c() {
    // `dyn_throttle` hat keinen C-Export; handberechnete Werte:
    // 0 -> 0, 1 -> 1 * (1 - 1/3) * 1.5 = 1, 0.5 -> 0.5 * (1 - 0.25/3) * 1.5 = 0.6875.
    assert_eq!(dyn_throttle(0.0), 0.0);
    assert!((dyn_throttle(1.0) - 1.0).abs() < 1e-6);
    assert!((dyn_throttle(0.5) - 0.6875).abs() < 1e-6);
    for (throttle, min, max, expo) in [
        (0.0, 250u16, 500u16, 5u8),
        (0.5, 250, 500, 5),
        (1.0, 250, 500, 5),
        (0.5, 250, 500, 0),
        (0.25, 100, 600, 3),
    ] {
        assert_eq!(
            dyn_lpf_cutoff_freq(throttle, min, max, expo).to_bits(),
            unsafe { dynLpfCutoffFreq(throttle, min, max, expo) }.to_bits(),
        );
    }
}

#[test]
fn lowpass_new_edge_cases() {
    assert!(matches!(Lowpass::new(0, 0, 125), Lowpass::None));
    assert!(matches!(Lowpass::new(0, 250, 0), Lowpass::None));
    assert!(matches!(Lowpass::new(99, 250, 125), Lowpass::None));
    assert!(matches!(Lowpass::new(1, 5000, 125), Lowpass::None));
    let mut pt1 = Lowpass::new(0, 250, 125);
    assert_eq!(pt1.apply(0.0), 0.0);
    let mut none = Lowpass::new(99, 250, 125);
    assert_eq!(none.apply(42.0), 42.0);
}

// SVF-Grenze: Nyquist für 125 µs ist (1000000 / 2 / 125) * 0.95 = 3800.
// hz == Nyquist ist noch SVF, hz == Nyquist + 1 ist kein Filter; die
// übrigen Typen haben keine Nyquist-Prüfung in C.
#[test]
fn lowpass_svf_nyquist_boundary() {
    assert!(matches!(Lowpass::new(1, 3799, 125), Lowpass::Svf(_)));
    assert!(matches!(Lowpass::new(1, 3800, 125), Lowpass::Svf(_)));
    assert!(matches!(Lowpass::new(1, 3801, 125), Lowpass::None));
    assert!(matches!(Lowpass::new(0, 5000, 125), Lowpass::Pt1(_)));
    assert!(matches!(Lowpass::new(2, 5000, 125), Lowpass::Pt2(_)));
    assert!(matches!(Lowpass::new(3, 5000, 125), Lowpass::Pt3(_)));
    // looptime 1 µs: Nyquist ist 475000, 400 Hz ist also SVF, nicht None.
    assert!(matches!(Lowpass::new(1, 400, 1), Lowpass::Svf(_)));
    let mut svf = Lowpass::new(1, 400, 1);
    assert!(svf.apply(100.0) < 1.0);
}

// nyquist(0) darf nicht durch Division durch null abstürzen und looptime 1
// darf nicht als 0 behandelt werden.
#[test]
fn nyquist_looptime_zero_and_one() {
    let mut f = GyroFilters::new(&RustGyroConfig::default(), 125, 0);
    assert_eq!(f.downsample(0, 42.0), 42.0);
    assert_eq!(f.apply_static(0, 42.0), 42.0);
    let cfg = RustGyroConfig {
        soft_notch_hz_1: 10000,
        soft_notch_cutoff_1: 100,
        ..Default::default()
    };
    let mut g = GyroFilters::new(&cfg, 1, 1);
    assert!(g.apply_static(0, 100.0) < 50.0);
}

// Notch mit hz == Nyquist und Eckfrequenz über Nyquist bleibt aktiv:
// C prüft `notchHz > nyquist`, nicht `>=`. Eine `>=`-Variante würde
// den Notch bei Eckfrequenz >= Nyquist abschalten.
#[test]
fn notch_nyquist_boundary() {
    let cfg = RustGyroConfig {
        soft_notch_hz_1: 3800,
        soft_notch_cutoff_1: 4000,
        ..Default::default()
    };
    let mut g = GyroFilters::new(&cfg, 125, 125);
    assert_ne!(g.apply_static(0, 100.0), 100.0);
    assert!(
        run_static(
            |gc| {
                gc.soft_notch_hz_1 = 3800;
                gc.soft_notch_cutoff_1 = 4000;
            },
            1,
        ) <= TOLERANCE
    );
}

// Grenzwerte 0 und 1 für Notch-Frequenzen: `hz != 0 && cutoff != 0`
// in C. Eine `!= 1`-Variante würde Notch mit Frequenz oder Eckfrequenz 1
// abschalten und Notch mit 0 (inkl. NaN durch Q) einschalten.
#[test]
fn notch_zero_and_one_boundaries() {
    let cfg = RustGyroConfig {
        soft_notch_hz_1: 200,
        soft_notch_cutoff_1: 1,
        ..Default::default()
    };
    let mut g = GyroFilters::new(&cfg, 125, 125);
    assert_ne!(g.apply_static(0, 100.0), 100.0);
    let cfg = RustGyroConfig {
        soft_notch_hz_1: 1,
        soft_notch_cutoff_1: 150,
        ..Default::default()
    };
    let mut g = GyroFilters::new(&cfg, 125, 125);
    assert_ne!(g.apply_static(0, 100.0), 100.0);
    let cfg = RustGyroConfig {
        soft_notch_hz_1: 200,
        soft_notch_cutoff_1: 0,
        ..Default::default()
    };
    let mut g = GyroFilters::new(&cfg, 125, 125);
    assert_eq!(g.apply_static(0, 100.0), 100.0);
    let cfg = RustGyroConfig {
        soft_notch_hz_1: 0,
        soft_notch_cutoff_1: 150,
        ..Default::default()
    };
    let mut g = GyroFilters::new(&cfg, 125, 125);
    assert_eq!(g.apply_static(0, 100.0), 100.0);
}

// dyn_min == 1 ist aktiv (`> 0`, nicht `> 1`): Initialisierung und
// dynamische Anpassung nutzen 1 Hz, dann 500 Hz bei Gas 1. dyn_min == 0
// ist inaktiv: update_dyn_lpf darf den statischen Filter nicht ändern.
#[test]
fn dyn_min_one_and_zero() {
    let cfg = RustGyroConfig {
        lpf1_type: 0,
        lpf1_static_hz: 500,
        lpf1_dyn_min_hz: 1,
        lpf1_dyn_max_hz: 500,
        lpf1_dyn_expo: 5,
        ..Default::default()
    };
    let mut g = GyroFilters::new(&cfg, 125, 125);
    assert!(g.apply_static(0, 100.0) < 1.0);
    g.update_dyn_lpf(1.0);
    assert!(g.apply_static(0, 100.0) > 10.0);
    // expo 0 mit dyn_min 1: ebenfalls aktiv.
    let cfg = RustGyroConfig {
        lpf1_type: 0,
        lpf1_static_hz: 500,
        lpf1_dyn_min_hz: 1,
        lpf1_dyn_max_hz: 500,
        lpf1_dyn_expo: 0,
        ..Default::default()
    };
    let mut g = GyroFilters::new(&cfg, 125, 125);
    g.update_dyn_lpf(1.0);
    assert!(g.apply_static(0, 100.0) > 10.0);
    // dyn_min 0: statischer 250-Hz-Filter bleibt unverändert.
    let cfg = RustGyroConfig {
        lpf1_type: 0,
        lpf1_static_hz: 250,
        lpf1_dyn_min_hz: 0,
        lpf1_dyn_max_hz: 500,
        lpf1_dyn_expo: 5,
        ..Default::default()
    };
    let mut g = GyroFilters::new(&cfg, 125, 125);
    g.update_dyn_lpf(1.0);
    assert!((g.apply_static(0, 100.0) - 16.4).abs() < 1.0);
}

// Ohne Downsample-Filter ist downsample der Durchschnitt aller Proben
// seit dem letzten apply_static (Initialzählung 0, Mittelwert sum/count).
// Achsen außerhalb 0..3 liefern den Eingabewert unverändert.
#[test]
fn downsample_averaging_and_out_of_range() {
    let mut g = GyroFilters::new(&RustGyroConfig::default(), 125, 125);
    assert_eq!(g.downsample(0, 10.0), 10.0);
    assert_eq!(g.downsample(0, 20.0), 15.0);
    assert_eq!(g.downsample(0, 30.0), 20.0);
    assert_eq!(g.downsample(1, 10.0), 10.0);
    assert_eq!(g.downsample(1, 20.0), 15.0);
    assert_eq!(g.apply_static(0, 999.0), 999.0);
    assert_eq!(g.downsample(0, 40.0), 40.0);
    assert_eq!(g.downsample(3, 42.0), 42.0);
    assert_eq!(g.downsample(99, -7.5), -7.5);
    assert_eq!(g.apply_static(3, 42.0), 42.0);
}
