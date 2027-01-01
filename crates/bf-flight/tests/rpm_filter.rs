// SPDX-License-Identifier: GPL-3.0-or-later

use bf_flight::rpm_filter::{MotorRpm, RpmFilter, RpmFilterConfig};
use bf_oracle::gyro::{
    bf_motors_set, rpmFilterInit, rpmFilterRun, Lock, RpmFilterConfig as CRpmFilterConfig,
};
use bf_oracle::Rng;

const STEPS: usize = 20_000;
const TOLERANCE: f32 = 0.01;

fn set_motors(telemetry: bool, hz: &[f32], cycle_time_multiplier: f32) {
    // SAFETY: `hz` zeigt auf `hz.len()` lebende Werte; `Lock` verhindert
    // gleichzeitige Nutzung des globalen C-Zustands.
    unsafe {
        bf_motors_set(
            telemetry,
            hz.len() as i32,
            hz.as_ptr(),
            cycle_time_multiplier,
        )
    };
}

fn motor_hz(step: usize, motor: usize, min_hz: u8, fade_range_hz: u16) -> f32 {
    if step < 10_000 {
        // Langsam wandernde Drehzahlen zwischen 10 und 590 Hz.
        300.0 + 290.0 * libm::sinf(step as f32 * 0.0009 + motor as f32 * 1.3)
    } else if step < 14_000 {
        // Sonderwerte: 0, genau `min_hz`, `min_hz + fade`, 600 Hz und
        // oberhalb der halben Abtastrate (2000 Hz bei 250 us, 4000 Hz bei 125 us).
        let specials = [
            0.0,
            min_hz as f32,
            min_hz as f32 + fade_range_hz as f32,
            600.0,
            4100.0,
            2000.0,
        ];
        specials[(step / 250 + motor) % specials.len()]
    } else {
        // Sprünge zwischen 0 und 600 Hz, alle 50 Schritte.
        ((step / 50 + motor * 37 + 11) % 601) as f32
    }
}

fn make_samples(step: usize, looptime_us: u32, rng: &mut Rng, phases: &mut [f32; 3]) -> [f32; 3] {
    let dt = looptime_us as f32 * 1e-6;
    let mut samples = [0.0f32; 3];
    for axis in 0..3 {
        // Langsam wandernde Frequenzen zwischen 80 und 500 Hz.
        let freq1 = 290.0 + 210.0 * libm::sinf(step as f32 * 0.001 + axis as f32 * 2.1);
        phases[axis] += 2.0 * std::f32::consts::PI * freq1 * dt;
        let noise = rng.f32_range(-5.0, 5.0);
        samples[axis] = 50.0 * libm::sinf(phases[axis] + axis as f32 * 1.3)
            + 50.0 * libm::sinf(phases[axis] * 0.7 + axis as f32 * 2.9)
            + noise;
    }
    samples
}

struct Setting {
    harmonics: u8,
    weights: [u8; 3],
    min_hz: u8,
    fade_range_hz: u16,
    q: u16,
    lpf_hz: u16,
    looptime_us: u32,
    telemetry: bool,
    motor_count: usize,
    cycle_time_multiplier: f32,
}

#[test]
fn rpm_filter_matches_c() {
    let settings = [
        // Standard, 125 us, 4 Motoren.
        Setting {
            harmonics: 3,
            weights: [100, 100, 100],
            min_hz: 100,
            fade_range_hz: 50,
            q: 500,
            lpf_hz: 150,
            looptime_us: 125,
            telemetry: true,
            motor_count: 4,
            cycle_time_multiplier: 1.0,
        },
        // Standard, 250 us, 4 Motoren.
        Setting {
            harmonics: 3,
            weights: [100, 100, 100],
            min_hz: 100,
            fade_range_hz: 50,
            q: 500,
            lpf_hz: 150,
            looptime_us: 250,
            telemetry: true,
            motor_count: 4,
            cycle_time_multiplier: 1.0,
        },
        // Harmonics 1.
        Setting {
            harmonics: 1,
            weights: [100, 100, 100],
            min_hz: 100,
            fade_range_hz: 50,
            q: 500,
            lpf_hz: 150,
            looptime_us: 125,
            telemetry: true,
            motor_count: 4,
            cycle_time_multiplier: 1.0,
        },
        // Harmonics 3 mit Gewicht 0 für die zweite Harmonische.
        Setting {
            harmonics: 3,
            weights: [100, 0, 80],
            min_hz: 100,
            fade_range_hz: 50,
            q: 500,
            lpf_hz: 150,
            looptime_us: 125,
            telemetry: true,
            motor_count: 4,
            cycle_time_multiplier: 1.0,
        },
        // Harmonics 0: Filter aus.
        Setting {
            harmonics: 0,
            weights: [100, 100, 100],
            min_hz: 100,
            fade_range_hz: 50,
            q: 500,
            lpf_hz: 150,
            looptime_us: 125,
            telemetry: true,
            motor_count: 4,
            cycle_time_multiplier: 1.0,
        },
        // 8 Motoren.
        Setting {
            harmonics: 3,
            weights: [100, 100, 100],
            min_hz: 100,
            fade_range_hz: 50,
            q: 500,
            lpf_hz: 150,
            looptime_us: 125,
            telemetry: true,
            motor_count: 8,
            cycle_time_multiplier: 1.0,
        },
        // Telemetrie aus.
        Setting {
            harmonics: 3,
            weights: [100, 100, 100],
            min_hz: 100,
            fade_range_hz: 50,
            q: 500,
            lpf_hz: 150,
            looptime_us: 125,
            telemetry: false,
            motor_count: 4,
            cycle_time_multiplier: 1.0,
        },
        // Standard mit Zykluszeit-Multiplikator 1.05.
        Setting {
            harmonics: 3,
            weights: [100, 100, 100],
            min_hz: 100,
            fade_range_hz: 50,
            q: 500,
            lpf_hz: 150,
            looptime_us: 250,
            telemetry: true,
            motor_count: 4,
            cycle_time_multiplier: 1.05,
        },
    ];
    for (index, setting) in settings.iter().enumerate() {
        let harmonics = setting.harmonics;
        let weights = setting.weights;
        let min_hz = setting.min_hz;
        let fade_range_hz = setting.fade_range_hz;
        let q = setting.q;
        let lpf_hz = setting.lpf_hz;
        let looptime_us = setting.looptime_us;
        let telemetry = setting.telemetry;
        let motor_count = setting.motor_count;
        let cycle_time_multiplier = setting.cycle_time_multiplier;
        let _lock = Lock::new();
        let c_config = CRpmFilterConfig {
            harmonics,
            weights,
            min_hz,
            fade_range_hz,
            q,
            lpf_hz,
        };
        let mut initial_hz = [0.0f32; 8];
        for (motor, slot) in initial_hz.iter_mut().enumerate().take(motor_count) {
            *slot = 200.0 + 10.0 * motor as f32;
        }
        // Dieselben Motorwerte vor `rpmFilterInit` und vor jedem `rpmFilterRun`.
        set_motors(telemetry, &initial_hz[..motor_count], cycle_time_multiplier);
        // SAFETY: `c_config` ist ein gültiges, lesbares Objekt.
        unsafe { rpmFilterInit(&c_config, looptime_us) };
        let rust_config = RpmFilterConfig {
            harmonics,
            weights,
            min_hz,
            fade_range_hz,
            q,
            lpf_hz,
        };
        let mut rust = RpmFilter::new(&rust_config, looptime_us);
        let mut rng = Rng::new(1000 + index as u32 * 17);
        let mut phases = [0.0f32; 3];
        for step in 0..STEPS {
            let mut hz = [0.0f32; 8];
            for (motor, slot) in hz.iter_mut().enumerate().take(motor_count) {
                *slot = motor_hz(step, motor, min_hz, fade_range_hz);
            }
            set_motors(telemetry, &hz[..motor_count], cycle_time_multiplier);
            let samples = make_samples(step, looptime_us, &mut rng, &mut phases);
            let mut c_input = samples;
            let mut rust_input = samples;
            // SAFETY: `c_input` ist ein gültiges, beschreibbares Objekt.
            unsafe { rpmFilterRun(&mut c_input) };
            rust.run(
                &mut rust_input,
                &MotorRpm {
                    telemetry,
                    hz: &hz[..motor_count],
                    cycle_time_multiplier,
                },
            );
            for axis in 0..3 {
                assert!(
                    (rust_input[axis] - c_input[axis]).abs() <= TOLERANCE,
                    "setting {index} step {step} axis {axis}: rust={} c={} in={}",
                    rust_input[axis],
                    c_input[axis],
                    samples[axis]
                );
            }
        }
    }
}

#[test]
fn config_from_bytes() {
    // PGN 544 Reset-Bytes: harmonics 3, Gewichte 100/100/100, min 100,
    // fade 50, q 500, lpf 150.
    let config = RpmFilterConfig::from_bytes(&[
        0x03, 0x64, 0x64, 0x64, 0x64, 0x00, 0x32, 0x00, 0xf4, 0x01, 0x96, 0x00,
    ])
    .expect("12 bytes are enough");
    assert_eq!(config.harmonics, 3);
    assert_eq!(config.weights, [100, 100, 100]);
    assert_eq!(config.min_hz, 100);
    assert_eq!(config.fade_range_hz, 50);
    assert_eq!(config.q, 500);
    assert_eq!(config.lpf_hz, 150);

    let custom = RpmFilterConfig::from_bytes(&[1, 0, 80, 100, 30, 0, 0x34, 0x12, 0xfa, 0x00, 0, 0])
        .expect("12 bytes are enough");
    assert_eq!(custom.harmonics, 1);
    assert_eq!(custom.weights, [0, 80, 100]);
    assert_eq!(custom.min_hz, 30);
    assert_eq!(custom.fade_range_hz, 0x1234);
    assert_eq!(custom.q, 250);
    assert_eq!(custom.lpf_hz, 0);

    assert_eq!(RpmFilterConfig::from_bytes(&[1, 2, 3]), None);
    assert_eq!(RpmFilterConfig::from_bytes(&[]), None);
    assert_eq!(RpmFilterConfig::from_bytes(&[0; 11]), None);
}

#[test]
fn harmonics_over_max_do_not_panic() {
    let config = RpmFilterConfig {
        harmonics: 200,
        weights: [100, 100, 100],
        min_hz: 100,
        fade_range_hz: 50,
        q: 500,
        lpf_hz: 150,
    };
    let mut filter = RpmFilter::new(&config, 125);
    let hz = [200.0, 210.0, 220.0, 230.0];
    for _ in 0..100 {
        let mut input = [10.0, -20.0, 30.0];
        filter.run(
            &mut input,
            &MotorRpm {
                telemetry: true,
                hz: &hz,
                cycle_time_multiplier: 1.0,
            },
        );
        assert!(input.iter().all(|value| value.is_finite()));
    }
}

#[test]
fn zero_divisors_do_not_panic() {
    let hz = [200.0, 210.0, 220.0, 230.0];

    // fade_range_hz 0 und lpf_hz 0.
    let fade_zero = RpmFilterConfig {
        harmonics: 3,
        weights: [100, 100, 100],
        min_hz: 100,
        fade_range_hz: 0,
        q: 500,
        lpf_hz: 0,
    };
    let mut filter = RpmFilter::new(&fade_zero, 125);
    for _ in 0..100 {
        let mut input = [10.0, -20.0, 30.0];
        filter.run(
            &mut input,
            &MotorRpm {
                telemetry: true,
                hz: &hz,
                cycle_time_multiplier: 1.0,
            },
        );
        assert!(input.iter().all(|value| value.is_finite()));
    }

    // q 0: nur Panikfreiheit, der C-Originalwert ist ebenfalls nicht endlich.
    let q_zero = RpmFilterConfig {
        harmonics: 3,
        weights: [100, 100, 100],
        min_hz: 100,
        fade_range_hz: 50,
        q: 0,
        lpf_hz: 150,
    };
    let mut filter = RpmFilter::new(&q_zero, 125);
    for _ in 0..10 {
        let mut input = [10.0, -20.0, 30.0];
        filter.run(
            &mut input,
            &MotorRpm {
                telemetry: true,
                hz: &hz,
                cycle_time_multiplier: 1.0,
            },
        );
    }

    // looptime_us 0: kein Panic, Eingabe bleibt unverändert.
    let config = RpmFilterConfig {
        harmonics: 3,
        weights: [100, 100, 100],
        min_hz: 100,
        fade_range_hz: 50,
        q: 500,
        lpf_hz: 150,
    };
    let mut filter = RpmFilter::new(&config, 0);
    let mut input = [10.0, -20.0, 30.0];
    filter.run(
        &mut input,
        &MotorRpm {
            telemetry: true,
            hz: &hz,
            cycle_time_multiplier: 1.0,
        },
    );
    assert_eq!(input, [10.0, -20.0, 30.0]);
}

#[test]
fn disabled_filter_returns_input() {
    let config = RpmFilterConfig {
        harmonics: 3,
        weights: [100, 100, 100],
        min_hz: 100,
        fade_range_hz: 50,
        q: 500,
        lpf_hz: 150,
    };
    let hz = [200.0, 210.0, 220.0, 230.0];
    let mut no_telemetry = RpmFilter::new(&config, 125);
    let mut input = [10.0, -20.0, 30.0];
    no_telemetry.run(
        &mut input,
        &MotorRpm {
            telemetry: false,
            hz: &hz,
            cycle_time_multiplier: 1.0,
        },
    );
    assert_eq!(input, [10.0, -20.0, 30.0]);

    let off = RpmFilterConfig {
        harmonics: 0,
        weights: [100, 100, 100],
        min_hz: 100,
        fade_range_hz: 50,
        q: 500,
        lpf_hz: 150,
    };
    let mut off_filter = RpmFilter::new(&off, 125);
    let mut input = [10.0, -20.0, 30.0];
    off_filter.run(
        &mut input,
        &MotorRpm {
            telemetry: true,
            hz: &hz,
            cycle_time_multiplier: 1.0,
        },
    );
    assert_eq!(input, [10.0, -20.0, 30.0]);
}

#[test]
fn more_than_eight_motors_do_not_panic() {
    let config = RpmFilterConfig {
        harmonics: 3,
        weights: [100, 100, 100],
        min_hz: 100,
        fade_range_hz: 50,
        q: 500,
        lpf_hz: 150,
    };
    let mut filter = RpmFilter::new(&config, 125);
    let hz = [200.0; 12];
    for _ in 0..100 {
        let mut input = [10.0, -20.0, 30.0];
        filter.run(
            &mut input,
            &MotorRpm {
                telemetry: true,
                hz: &hz,
                cycle_time_multiplier: 1.0,
            },
        );
        assert!(input.iter().all(|value| value.is_finite()));
    }
}

#[test]
fn motor_count_growth_matches_c() {
    // Motorzahl waechst waehrend des Betriebs (4 -> 8 -> 4). C richtet in
    // `rpmFilterInit` nur `getMotorCount()` Notches ein, der Rest bleibt
    // null; Rust muss das beim ersten Lauf ebenso nachziehen, sonst
    // filtert er auf den spaeter hinzukommenden Motoren anders als C.
    let _lock = Lock::new();
    let c_config = CRpmFilterConfig {
        harmonics: 3,
        weights: [100, 100, 100],
        min_hz: 100,
        fade_range_hz: 50,
        q: 500,
        lpf_hz: 150,
    };
    let hz4 = [200.0, 210.0, 220.0, 230.0];
    let hz8 = [200.0, 210.0, 220.0, 230.0, 240.0, 250.0, 260.0, 270.0];
    // Das C-Singleton ueberlebt andere Tests; deren Reste in den Notches
    // 4..8 wuerden das Ergebnis verfaelschen. Ein Init mit min_hz 0 und
    // 8 Motoren setzt alle 24 Notches auf Verhaltensnull (f = 0, a2 = 0,
    // wq = 0, ic = 0; a1 = 1 bleibt wegen ic1 = 0 wirkungslos), danach
    // richtet das echte Init mit 4 Motoren wie beim Frischstart nur die
    // ersten vier ein.
    let reset_config = CRpmFilterConfig {
        harmonics: 3,
        weights: [100, 100, 100],
        min_hz: 0,
        fade_range_hz: 50,
        q: 500,
        lpf_hz: 150,
    };
    set_motors(true, &hz8, 1.0);
    // SAFETY: `reset_config` ist ein gueltiges, lesbares Objekt.
    unsafe { rpmFilterInit(&reset_config, 125) };
    set_motors(true, &hz4, 1.0);
    // SAFETY: `c_config` ist ein gueltiges, lesbares Objekt.
    unsafe { rpmFilterInit(&c_config, 125) };
    let rust_config = RpmFilterConfig {
        harmonics: 3,
        weights: [100, 100, 100],
        min_hz: 100,
        fade_range_hz: 50,
        q: 500,
        lpf_hz: 150,
    };
    let mut rust = RpmFilter::new(&rust_config, 125);
    let mut rng = Rng::new(42);
    let mut phases = [0.0f32; 3];
    let mut filter_active = false;
    for step in 0..450usize {
        let hz: &[f32] = match step {
            0..150 => &hz4,
            150..300 => &hz8,
            _ => &hz4,
        };
        set_motors(true, hz, 1.0);
        let samples = make_samples(step, 125, &mut rng, &mut phases);
        let mut c_input = samples;
        let mut rust_input = samples;
        // SAFETY: `c_input` ist ein gueltiges, beschreibbares Objekt.
        unsafe { rpmFilterRun(&mut c_input) };
        rust.run(
            &mut rust_input,
            &MotorRpm {
                telemetry: true,
                hz,
                cycle_time_multiplier: 1.0,
            },
        );
        for axis in 0..3 {
            assert!(
                (rust_input[axis] - c_input[axis]).abs() <= TOLERANCE,
                "step {step} axis {axis}: rust={} c={} in={}",
                rust_input[axis],
                c_input[axis],
                samples[axis]
            );
            if (c_input[axis] - samples[axis]).abs() > 0.1 {
                filter_active = true;
            }
        }
    }
    assert!(filter_active, "Filter muss waehrend des Tests wirksam sein");
}

#[test]
fn rpm_filter_matches_c_extended() {
    // Parameterbereiche, die `rpm_filter_matches_c` nicht abdeckt:
    // harmonics 2, Gewichte ueber 100 (Begrenzung auf 1,0), q/min_hz/
    // fade_range_hz an den Einstellgrenzen, fade 0 gegen C, Multiplikator
    // 1,05 bei 125 us.
    let settings = [
        // Harmonics 2: Motorwechsel alle zwei Updates.
        Setting {
            harmonics: 2,
            weights: [100, 100, 100],
            min_hz: 100,
            fade_range_hz: 50,
            q: 500,
            lpf_hz: 150,
            looptime_us: 125,
            telemetry: true,
            motor_count: 4,
            cycle_time_multiplier: 1.0,
        },
        // Gewichte ueber 100 (auf 1,0 begrenzt), q/min an der Untergrenze,
        // fade 0, 8 Motoren, Multiplikator 1,05.
        Setting {
            harmonics: 3,
            weights: [200, 50, 255],
            min_hz: 30,
            fade_range_hz: 0,
            q: 250,
            lpf_hz: 150,
            looptime_us: 250,
            telemetry: true,
            motor_count: 8,
            cycle_time_multiplier: 1.05,
        },
        // min_hz/fade/q an der Obergrenze, Multiplikator 1,05 bei 125 us.
        Setting {
            harmonics: 3,
            weights: [100, 100, 100],
            min_hz: 200,
            fade_range_hz: 1000,
            q: 3000,
            lpf_hz: 150,
            looptime_us: 125,
            telemetry: true,
            motor_count: 4,
            cycle_time_multiplier: 1.05,
        },
    ];
    for (index, setting) in settings.iter().enumerate() {
        let _lock = Lock::new();
        let c_config = CRpmFilterConfig {
            harmonics: setting.harmonics,
            weights: setting.weights,
            min_hz: setting.min_hz,
            fade_range_hz: setting.fade_range_hz,
            q: setting.q,
            lpf_hz: setting.lpf_hz,
        };
        let mut initial_hz = [0.0f32; 8];
        for (motor, slot) in initial_hz.iter_mut().enumerate().take(setting.motor_count) {
            *slot = 200.0 + 10.0 * motor as f32;
        }
        set_motors(
            setting.telemetry,
            &initial_hz[..setting.motor_count],
            setting.cycle_time_multiplier,
        );
        // SAFETY: `c_config` ist ein gueltiges, lesbares Objekt.
        unsafe { rpmFilterInit(&c_config, setting.looptime_us) };
        let rust_config = RpmFilterConfig {
            harmonics: setting.harmonics,
            weights: setting.weights,
            min_hz: setting.min_hz,
            fade_range_hz: setting.fade_range_hz,
            q: setting.q,
            lpf_hz: setting.lpf_hz,
        };
        let mut rust = RpmFilter::new(&rust_config, setting.looptime_us);
        let mut rng = Rng::new(2000 + index as u32 * 17);
        let mut phases = [0.0f32; 3];
        for step in 0..4000usize {
            let mut hz = [0.0f32; 8];
            for (motor, slot) in hz.iter_mut().enumerate().take(setting.motor_count) {
                *slot = motor_hz(step, motor, setting.min_hz, setting.fade_range_hz);
            }
            set_motors(
                setting.telemetry,
                &hz[..setting.motor_count],
                setting.cycle_time_multiplier,
            );
            let samples = make_samples(step, setting.looptime_us, &mut rng, &mut phases);
            let mut c_input = samples;
            let mut rust_input = samples;
            // SAFETY: `c_input` ist ein gueltiges, beschreibbares Objekt.
            unsafe { rpmFilterRun(&mut c_input) };
            rust.run(
                &mut rust_input,
                &MotorRpm {
                    telemetry: setting.telemetry,
                    hz: &hz[..setting.motor_count],
                    cycle_time_multiplier: setting.cycle_time_multiplier,
                },
            );
            for axis in 0..3 {
                assert!(
                    (rust_input[axis] - c_input[axis]).abs() <= TOLERANCE,
                    "setting {index} step {step} axis {axis}: rust={} c={} in={}",
                    rust_input[axis],
                    c_input[axis],
                    samples[axis]
                );
            }
        }
    }
}
