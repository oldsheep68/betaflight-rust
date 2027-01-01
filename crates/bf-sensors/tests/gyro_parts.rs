// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro.c

use bf_oracle::gyro::{
    bf_gyro_defaults, bf_gyro_init, bf_gyro_sample, bf_gyro_zero, DynNotchConfig, GyroConfig, Lock,
    RpmFilterConfig,
};
use bf_oracle::Rng;
use bf_sensors::gyro_cal::{CalEvent, GyroCalibration};
use bf_sensors::gyro_config::GyroConfig as RustGyroConfig;
use bf_sensors::gyro_guard::{SlewLimiter, SpinGuard};

const SCALE_2000DPS: f32 = 2000.0 / 32768.0;

fn rust_guard(check_overflow: u8, protection: bool, recovery: u8, threshold: i16) -> SpinGuard {
    let cfg = RustGyroConfig {
        check_overflow,
        yaw_spin_recovery: recovery,
        yaw_spin_threshold: threshold,
        ..Default::default()
    };
    SpinGuard::new(&cfg, protection, 1998, SCALE_2000DPS)
}

#[test]
fn cycles_table() {
    assert_eq!(GyroCalibration::cycles_for(125, 125), 10000);
    assert_eq!(GyroCalibration::cycles_for(125, 312), 4006);
    assert_eq!(GyroCalibration::cycles_for(0, 125), 0);
    assert_eq!(GyroCalibration::cycles_for(125, 0), 0);
    let mut cal = GyroCalibration::new();
    assert!(cal.is_complete());
    assert_eq!(cal.zero, [0.0; 3]);
    cal.start(false, 0);
    assert!(cal.is_complete());
}

fn noise_sequence(seed: u32, cycles: i32, base: [i16; 3]) -> Vec<[i16; 3]> {
    let mut rng = Rng::new(seed);
    (0..cycles)
        .map(|_| {
            [
                base[0] + rng.f32_range(-4.0, 4.0) as i16,
                base[1] + rng.f32_range(-4.0, 4.0) as i16,
                base[2] + rng.f32_range(-4.0, 4.0) as i16,
            ]
        })
        .collect()
}

#[test]
fn calibration_matches_c() {
    for offset_yaw in [0i16, 250] {
        for seed in [1u32, 2, 3] {
            let cycles = GyroCalibration::cycles_for(2, 125);
            assert_eq!(cycles, 160);
            let seq = noise_sequence(seed, cycles, [7, -11, 3]);
            let _lock = Lock::new();
            let (mut gc, mut dn, mut rc) = (
                GyroConfig::default(),
                DynNotchConfig::default(),
                RpmFilterConfig::default(),
            );
            // SAFETY: alle Zeiger zeigen auf lebende Werte; `Lock` verhindert gleichzeitige Nutzung.
            unsafe {
                bf_gyro_defaults(&mut gc, &mut dn, &mut rc);
                gc.calibration_duration = 2;
                gc.offset_yaw = offset_yaw;
                assert!(bf_gyro_init(
                    &gc, &dn, &rc, 0, &[0; 3], &[0; 3], 125, 2, true, 1998
                ));
            }
            let mut c_count = 0;
            // SAFETY: `Lock` gehalten; `bf_gyro_sample` liest den globalen C-Zustand.
            unsafe {
                for raw in &seq {
                    c_count += 1;
                    if bf_gyro_sample(raw[0], raw[1], raw[2]) {
                        break;
                    }
                }
                let mut c_zero = [0.0; 3];
                bf_gyro_zero(&mut c_zero);
                let mut cal = GyroCalibration::new();
                cal.start(false, cycles);
                let mut rust_count = 0;
                for raw in &seq {
                    rust_count += 1;
                    let event = cal.push(*raw, cycles, 48, offset_yaw);
                    if event == CalEvent::Finished {
                        break;
                    }
                    assert_eq!(event, CalEvent::Running);
                }
                assert_eq!(rust_count, c_count);
                assert_eq!(cal.zero, c_zero);
                for (rust_zero, c_zero_value) in cal.zero.iter().zip(c_zero.iter()) {
                    assert_eq!(rust_zero.to_bits(), c_zero_value.to_bits());
                }
            }
        }
    }
}

#[test]
fn movement_restarts_and_threshold_zero_never_restarts() {
    // Zyklen 10: erste 10 Proben abwechselnd 0/200 (Streuung >> 48),
    // danach 10 ruhige Proben.
    let cycles = GyroCalibration::cycles_for(1, 1000);
    assert_eq!(cycles, 10);
    let mut seq: Vec<[i16; 3]> = Vec::new();
    for i in 0..10 {
        seq.push(if i % 2 == 0 {
            [0, 0, 0]
        } else {
            [200, 200, 200]
        });
    }
    for _ in 0..10 {
        seq.push([10, 10, 10]);
    }

    // Gegen C: gleiche Folge, gleiche Anzahl Proben bis zur Fertigstellung.
    let _lock = Lock::new();
    let (mut gc, mut dn, mut rc) = (
        GyroConfig::default(),
        DynNotchConfig::default(),
        RpmFilterConfig::default(),
    );
    // SAFETY: alle Zeiger zeigen auf lebende Werte; `Lock` verhindert gleichzeitige Nutzung.
    unsafe {
        bf_gyro_defaults(&mut gc, &mut dn, &mut rc);
        gc.calibration_duration = 1;
        assert!(bf_gyro_init(
            &gc, &dn, &rc, 0, &[0; 3], &[0; 3], 1000, 2, true, 1998
        ));
        let mut c_count = 0;
        for raw in &seq {
            c_count += 1;
            if bf_gyro_sample(raw[0], raw[1], raw[2]) {
                break;
            }
        }
        assert_eq!(c_count, 20);
    }

    let mut cal = GyroCalibration::new();
    cal.start(false, cycles);
    let mut count = 0;
    for raw in &seq {
        count += 1;
        let event = cal.push(*raw, cycles, 48, 0);
        if count == 10 {
            assert_eq!(event, CalEvent::Restarted);
        } else if count == 20 {
            assert_eq!(event, CalEvent::Finished);
        } else {
            assert_eq!(event, CalEvent::Running);
        }
    }
    assert_eq!(count, 20);
    assert_eq!(cal.zero, [10.0, 10.0, 10.0]);

    // Schwelle 0: keine Neustart, auch bei Streuung über 48.
    let mut cal = GyroCalibration::new();
    cal.start(false, cycles);
    let mut last = CalEvent::Running;
    for i in 0..10 {
        last = cal.push(
            if i % 2 == 0 {
                [0, 0, 0]
            } else {
                [200, 200, 200]
            },
            cycles,
            0,
            0,
        );
    }
    assert_eq!(last, CalEvent::Finished);
    assert_eq!(cal.zero, [100.0, 100.0, 100.0]);
}

#[test]
fn first_arming_start_twice_changes_nothing() {
    let mut cal = GyroCalibration::new();
    cal.start(true, 10);
    assert!(cal.is_first_arming_running());
    cal.start(true, 20);
    // Die Zyklenzahl bleibt 10: nach 10 Proben ist die Kalibrierung fertig.
    let mut last = CalEvent::Running;
    for _ in 0..10 {
        last = cal.push([5, 5, 5], 10, 48, 0);
    }
    assert_eq!(last, CalEvent::Finished);
    assert!(!cal.is_first_arming_running());
    assert_eq!(cal.zero, [5.0, 5.0, 5.0]);
}

#[test]
fn slew_limiter_bounds() {
    let mut limiter = SlewLimiter::new();
    assert_eq!(limiter.apply(0, 16384, true), 16384);
    assert_eq!(limiter.apply(0, -1, true), 16384); // Sprung 16385: alter Wert
                                                   // Danach zählt weiter der alte Wert (16384): Sprung unter 16385 wird durchgelassen.
    assert_eq!(limiter.apply(0, 32767, true), 32767);
    // Inaktiv: Rohwert zurück, `previous` unverändert.
    assert_eq!(limiter.apply(0, 9999, false), 9999);
    assert_eq!(limiter.apply(0, 16383, true), 16383); // Sprung 16384 von 32767
}

#[test]
fn overflow_per_axis_and_mask() {
    let trigger = 31980.0 * SCALE_2000DPS;
    let reset = 30340.0 * SCALE_2000DPS;

    // Maske 1 (nur Z): X und Y lösen nichts aus, Z löst aus.
    let mut guard = rust_guard(1, false, 0, 1950);
    guard.update(1000, &[trigger + 1.0, 0.0, 0.0]);
    assert!(!guard.overflow_detected());
    guard.update(2000, &[0.0, trigger + 1.0, 0.0]);
    assert!(!guard.overflow_detected());
    guard.update(3000, &[0.0, 0.0, trigger + 1.0]);
    assert!(guard.overflow_detected());

    // Knapp unter der Auslöse-Schwelle: kein Auslösen.
    let mut guard = rust_guard(2, false, 0, 1950);
    guard.update(1000, &[trigger - 1.0, 0.0, 0.0]);
    assert!(!guard.overflow_detected());
    guard.update(2000, &[trigger + 1.0, 0.0, 0.0]);
    assert!(guard.overflow_detected());

    // Maske 0 und eingebauter Schutz: nie.
    let mut guard = rust_guard(0, false, 0, 1950);
    guard.update(1000, &[trigger + 1.0, 0.0, trigger + 1.0]);
    assert!(!guard.overflow_detected());
    let mut guard = rust_guard(2, true, 0, 1950);
    guard.update(1000, &[trigger + 1.0, 0.0, 0.0]);
    assert!(!guard.overflow_detected());

    // Ende erst nach mehr als 50000 µs unter der Reset-Schwelle.
    let mut guard = rust_guard(2, false, 0, 1950);
    guard.update(1000, &[trigger + 1.0, 0.0, 0.0]);
    guard.update(1000 + 50000, &[reset - 1.0, 0.0, 0.0]);
    assert!(guard.overflow_detected());
    guard.update(1000 + 50001, &[reset - 1.0, 0.0, 0.0]);
    assert!(!guard.overflow_detected());

    // Ausreisser startet die Frist neu.
    let mut guard = rust_guard(2, false, 0, 1950);
    guard.update(1000, &[trigger + 1.0, 0.0, 0.0]);
    guard.update(2000, &[reset - 1.0, 0.0, 0.0]);
    guard.update(6000, &[reset + 1.0, 0.0, 0.0]);
    guard.update(6000 + 50000, &[reset - 1.0, 0.0, 0.0]);
    assert!(guard.overflow_detected());
    guard.update(6000 + 50001, &[reset - 1.0, 0.0, 0.0]);
    assert!(!guard.overflow_detected());
}

#[test]
fn yaw_spin_thresholds_and_end() {
    // ON: Schwelle aus der Konfiguration.
    let mut guard = rust_guard(0, false, 1, 1000);
    guard.update(1000, &[0.0, 0.0, 1000.0]);
    assert!(!guard.yaw_spin_detected());
    guard.update(2000, &[0.0, 0.0, 1001.0]);
    assert!(guard.yaw_spin_detected());

    // Ende erst nach mehr als 20000 µs unter Schwelle − 100.
    let mut guard = rust_guard(0, false, 1, 1000);
    guard.update(1000, &[0.0, 0.0, 1001.0]);
    guard.update(1000 + 20000, &[0.0, 0.0, 899.0]);
    assert!(guard.yaw_spin_detected());
    guard.update(1000 + 20001, &[0.0, 0.0, 899.0]);
    assert!(!guard.yaw_spin_detected());

    // Ausreisser startet die Frist neu.
    let mut guard = rust_guard(0, false, 1, 1000);
    guard.update(1000, &[0.0, 0.0, 1001.0]);
    guard.update(5000, &[0.0, 0.0, 901.0]);
    guard.update(5000 + 20000, &[0.0, 0.0, 899.0]);
    assert!(guard.yaw_spin_detected());
    guard.update(5000 + 20001, &[0.0, 0.0, 899.0]);
    assert!(!guard.yaw_spin_detected());

    // AUTO: 500 → 700, 1000 → 1250, 1998 → 1950.
    for (max_yaw, threshold) in [(500, 700), (1000, 1250), (1998, 1950)] {
        let cfg = RustGyroConfig {
            yaw_spin_recovery: 2,
            ..Default::default()
        };
        let mut guard = SpinGuard::new(&cfg, false, max_yaw, SCALE_2000DPS);
        guard.update(1000, &[0.0, 0.0, threshold as f32]);
        assert!(!guard.yaw_spin_detected());
        guard.update(2000, &[0.0, 0.0, (threshold + 1) as f32]);
        assert!(guard.yaw_spin_detected());
    }

    // OFF: nie.
    let mut guard = rust_guard(0, false, 0, 1950);
    guard.update(1000, &[0.0, 0.0, 5000.0]);
    assert!(!guard.yaw_spin_detected());

    // Überlauf löscht den Gierspin.
    let trigger = 31980.0 * SCALE_2000DPS;
    let mut guard = rust_guard(2, false, 1, 1000);
    guard.update(1000, &[0.0, 0.0, 1500.0]);
    assert!(guard.yaw_spin_detected());
    assert!(!guard.overflow_detected());
    guard.update(2000, &[0.0, 0.0, trigger + 1.0]);
    assert!(guard.overflow_detected());
    assert!(!guard.yaw_spin_detected());
}

#[test]
fn time_wraparound() {
    let start = u32::MAX - 10000;
    let trigger = 31980.0 * SCALE_2000DPS;
    let reset = 30340.0 * SCALE_2000DPS;
    let mut guard = rust_guard(2, false, 0, 1950);
    guard.update(start, &[trigger + 1.0, 0.0, 0.0]);
    assert!(guard.overflow_detected());
    guard.update(start.wrapping_add(50000), &[reset - 1.0, 0.0, 0.0]);
    assert!(guard.overflow_detected());
    guard.update(start.wrapping_add(50001), &[reset - 1.0, 0.0, 0.0]);
    assert!(!guard.overflow_detected());

    let mut guard = rust_guard(0, false, 1, 1000);
    guard.update(start, &[0.0, 0.0, 1500.0]);
    assert!(guard.yaw_spin_detected());
    guard.update(start.wrapping_add(20000), &[0.0, 0.0, 899.0]);
    assert!(guard.yaw_spin_detected());
    guard.update(start.wrapping_add(20001), &[0.0, 0.0, 899.0]);
    assert!(!guard.yaw_spin_detected());
}
