// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der Haltezeiten, Sprungsperre und Vertrauenswerte mit `position_estimator.c`.
//! Die statischen Variablen von C behalten ihren Zustand wie die Rust-Strukturen;
//! `positionEstimatorInit` setzt sie zurück.
mod common;

use bf_config::gen_pg::{PosHoldConfig, PositionConfig};
use bf_nav::gates::{
    gps_accuracy_r, optical_flow_r, range_altitude, FlowHold, GpsHold, GroundEffect, SampleHold,
    StepGate, ZAction,
};
use bf_nav::input::{FlowInput, GpsInput, RangeInput, Sample};
use bf_oracle::Rng;
use common::{boot, pick, Scene};
use core::ffi::c_void;

/// C: `zStepGate_t`, Aufbau wie in `position_estimator.c:417`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CStepGate {
    last_accepted_cm: f32,
    has_reference: bool,
    consecutive_rejects: u8,
}

/// Intervalle, die die Aufgabe verlangt: 0, −1, 20 000, 100 000 µs.
const INTERVALS: [i32; 4] = [0, -1, 20_000, 100_000];

/// 200 Folgen zu 100 Schritten: Barometer und Abstandssensor gegen
/// `baroMeasurementReadyForFusion` und `rangefinderMeasurementReadyForFusion`.
#[test]
fn sample_hold_matches_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    // SAFETY: Signaturen aus position_estimator.c.
    let (c_baro, c_range) = unsafe {
        (
            fc.func::<extern "C" fn(u32) -> bool>("baroMeasurementReadyForFusion"),
            fc.func::<extern "C" fn(u32) -> bool>("rangefinderMeasurementReadyForFusion"),
        )
    };
    let mut rng = Rng::new(1542);
    for seq in 0..200 {
        fc.call("positionEstimatorInit");
        let mut rust_baro = SampleHold::default();
        let mut rust_range = SampleHold::default();
        let mut scene = Scene::new(0);
        let mut now_us = 0u32;
        for step in 0..100 {
            let what = format!("Folge {seq}, Schritt {step}");
            // 0 bis 60 ms weiter, gelegentlich Überlauf der Uhr
            let advance = if pick(&mut rng, 0, 19) == 0 {
                u32::MAX - now_us.wrapping_add(pick(&mut rng, 0, 1000) as u32)
            } else {
                pick(&mut rng, 0, 60_000) as u32
            };
            now_us = now_us.wrapping_add(advance);
            // Neue oder alte Werte; Zeitstempel auch in der Zukunft
            if pick(&mut rng, 0, 1) == 0 {
                scene.raw.baro_time = now_us.wrapping_add(pick(&mut rng, -1000, 1000) as u32);
            }
            if pick(&mut rng, 0, 1) == 0 {
                scene.raw.range_time = now_us.wrapping_add(pick(&mut rng, -1000, 1000) as u32);
            }
            scene.raw.baro_interval = INTERVALS[pick(&mut rng, 0, 3) as usize];
            scene.raw.range_interval = INTERVALS[pick(&mut rng, 0, 3) as usize];
            // Gelegentlich Sensor verloren
            if pick(&mut rng, 0, 9) == 0 {
                fc.write("position_estimator.c:baroDataAvailable", false);
                rust_baro.lost();
            }
            if pick(&mut rng, 0, 9) == 0 {
                fc.write("position_estimator.c:rangefinderDataAvailable", false);
                rust_range.lost();
            }
            scene.now_us = now_us;
            scene.write_c(&fc);
            let c_b = c_baro(now_us);
            let c_r = c_range(now_us);
            let r_b = rust_baro.ready(
                now_us,
                &Sample {
                    time_us: scene.raw.baro_time,
                    interval_us: scene.raw.baro_interval,
                },
            );
            let r_r = rust_range.ready(
                now_us,
                &Sample {
                    time_us: scene.raw.range_time,
                    interval_us: scene.raw.range_interval,
                },
            );
            assert_eq!(c_b, r_b, "Baro: {what}");
            assert_eq!(c_r, r_r, "Range: {what}");
        }
    }
}

/// 200 Folgen zu 100 Schritten: GPS gegen `gpsMeasurementReadyForFusion`.
#[test]
fn gps_hold_matches_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    // SAFETY: Signatur aus position_estimator.c.
    let c_ready = unsafe { fc.func::<extern "C" fn(u32) -> bool>("gpsMeasurementReadyForFusion") };
    let mut rng = Rng::new(1543);
    for seq in 0..200 {
        fc.call("positionEstimatorInit");
        let mut rust = GpsHold::default();
        let mut scene = Scene::new(0);
        let mut now_us = 0u32;
        for step in 0..100 {
            let what = format!("Folge {seq}, Schritt {step}");
            let advance = if pick(&mut rng, 0, 19) == 0 {
                u32::MAX - now_us.wrapping_add(pick(&mut rng, 0, 1000) as u32)
            } else {
                pick(&mut rng, 0, 60_000) as u32
            };
            now_us = now_us.wrapping_add(advance);
            // Neue Lösung oder alte; Frequenz auch 0 oder negativ
            if pick(&mut rng, 0, 1) == 0 {
                scene.new_gps();
            }
            scene.gps_hz = match pick(&mut rng, 0, 5) {
                0 => 0.0,
                1 => -1.0,
                2 => rng.f32_range(0.1, 100.0),
                _ => rng.f32_range(1.0, 50.0),
            };
            if pick(&mut rng, 0, 9) == 0 {
                fc.write("position_estimator.c:gpsDataAvailable", false);
                rust.lost();
            }
            scene.now_us = now_us;
            scene.write_c(&fc);
            let c = c_ready(now_us);
            let input = GpsInput {
                data: &scene.gps,
                stamp: scene.gps_stamp,
                frequency_hz: scene.gps_hz,
                cos_lat: scene.cos_lat,
            };
            let r = rust.ready(now_us, &input);
            assert_eq!(c, r, "{what}");
        }
    }
}

/// 200 Folgen zu 100 Schritten: Optischer Fluss gegen
/// `opticalFlowMeasurementReadyForFusion`.
#[test]
fn flow_hold_matches_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    // SAFETY: Signaturen aus position_estimator.c und sensors/opticalflow.c.
    let (c_ready, c_flow_ptr) = unsafe {
        (
            fc.func::<extern "C" fn(u32, *const c_void) -> bool>(
                "opticalFlowMeasurementReadyForFusion",
            ),
            fc.func::<extern "C" fn() -> *const c_void>("getOpticalFlowData"),
        )
    };
    let mut rng = Rng::new(1544);
    for seq in 0..200 {
        fc.call("positionEstimatorInit");
        let mut rust = FlowHold::default();
        let mut scene = Scene::new(0);
        let mut now_us = 0u32;
        for step in 0..100 {
            let what = format!("Folge {seq}, Schritt {step}");
            let advance = if pick(&mut rng, 0, 19) == 0 {
                u32::MAX - now_us.wrapping_add(pick(&mut rng, 0, 1000) as u32)
            } else {
                pick(&mut rng, 0, 60_000) as u32
            };
            now_us = now_us.wrapping_add(advance);
            if pick(&mut rng, 0, 1) == 0 {
                scene.raw.flow_time = now_us.wrapping_add(pick(&mut rng, -1000, 1000) as u32);
            }
            scene.raw.flow_delay_ms = pick(&mut rng, 0, 200) as u32;
            if pick(&mut rng, 0, 9) == 0 {
                fc.write("position_estimator.c:opticalFlowDataAvailable", false);
                rust.lost();
            }
            scene.now_us = now_us;
            scene.write_c(&fc);
            let flow_ptr = c_flow_ptr();
            let c = c_ready(now_us, flow_ptr);
            let input = FlowInput {
                quality: scene.raw.flow_quality,
                rates: scene.raw.flow_rates,
                valid: scene.raw.flow_valid.map(|v| v != 0),
                time_us: scene.raw.flow_time,
                delay_ms: scene.raw.flow_delay_ms,
                gyro_delay_us: scene.raw.flow_gyro_delay,
            };
            let r = rust.ready(now_us, &input);
            assert_eq!(c, r, "{what}");
        }
    }
}

/// Genauigkeit 0 bis 20 000 mm gegen `gpsAccuracyR`.
#[test]
fn gps_accuracy_r_matches_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    // SAFETY: Signatur aus position_estimator.c.
    let c_fn = unsafe { fc.func::<extern "C" fn(u32, f32, f32, f32) -> f32>("gpsAccuracyR") };
    let mut rng = Rng::new(1545);
    for i in 0..20_000 {
        let accuracy_mm = pick(&mut rng, 0, 20_000) as u32;
        let denom = rng.f32_range(0.1, 5000.0);
        let base_r = rng.f32_range(0.1, 5000.0);
        let max_r = rng.f32_range(0.1, 50_000.0);
        let c = c_fn(accuracy_mm, denom, base_r, max_r);
        let r = gps_accuracy_r(accuracy_mm, denom, base_r, max_r);
        assert_eq!(c.to_bits(), r.to_bits(), "Schritt {i}: C {c}, Rust {r}");
    }
    // Gezielt die Grenzfälle: max_r / base_r unter, gleich und über 1
    for (base_r, max_r) in [(100.0, 50.0), (100.0, 100.0), (100.0, 1000.0)] {
        for accuracy_mm in [0, 1, 500, 1000, 20_000] {
            let denom = 1000.0f32;
            let c = c_fn(accuracy_mm, denom, base_r, max_r);
            let r = gps_accuracy_r(accuracy_mm, denom, base_r, max_r);
            assert_eq!(
                c.to_bits(),
                r.to_bits(),
                "accuracy_mm={accuracy_mm}, base_r={base_r}, max_r={max_r}"
            );
        }
    }
}

/// Güte −3 bis 100 mit Mindestgüte 0, 30, 99, 100 gegen `opticalFlowR`.
#[test]
fn optical_flow_r_matches_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    // SAFETY: Signatur aus position_estimator.c.
    let c_fn = unsafe { fc.func::<extern "C" fn(i16) -> f32>("opticalFlowR") };
    let mut cfg = bf_oracle_fc::flight::test_config();
    for min_quality in [0u8, 30, 99, 100] {
        cfg.get_mut::<PosHoldConfig>().opticalflowQualityMin = min_quality;
        fc.set_config(&cfg);
        for quality in -3..=100i16 {
            let c = c_fn(quality);
            let r = optical_flow_r(quality, min_quality);
            match r {
                None => assert_eq!(c, -1.0, "quality={quality}, min={min_quality}"),
                Some(v) => assert_eq!(
                    c.to_bits(),
                    v.to_bits(),
                    "quality={quality}, min={min_quality}: C {c}, Rust {v}"
                ),
            }
        }
    }
    // Zufällige Gütewerte für jede Mindestgüte
    let mut rng = Rng::new(1546);
    for min_quality in [0u8, 30, 99, 100] {
        cfg.get_mut::<PosHoldConfig>().opticalflowQualityMin = min_quality;
        fc.set_config(&cfg);
        for _ in 0..5000 {
            let quality = pick(&mut rng, -3, 100) as i16;
            let c = c_fn(quality);
            let r = optical_flow_r(quality, min_quality);
            match r {
                None => assert_eq!(c, -1.0, "quality={quality}, min={min_quality}"),
                Some(v) => {
                    assert_eq!(
                        c.to_bits(),
                        v.to_bits(),
                        "quality={quality}, min={min_quality}"
                    )
                }
            }
        }
    }
}

/// Sprungsperre gegen `gateZPositionStep`: genau an der Grenze, 9 und 10
/// Verwerfungen, danach normal.
#[test]
fn step_gate_matches_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    // SAFETY: Signatur aus position_estimator.c.
    let c_fn =
        unsafe { fc.func::<extern "C" fn(*mut CStepGate, f32, i32) -> i32>("gateZPositionStep") };
    let mut rng = Rng::new(1547);

    // Zufällige Folgen: Zustand nach jedem Schritt vergleichen
    for seq in 0..200 {
        let mut c_gate = CStepGate::default();
        let mut rust = StepGate::default();
        for step in 0..100 {
            let what = format!("Folge {seq}, Schritt {step}");
            let measured_cm = rng.f32_range(-1000.0, 1000.0);
            let interval_us = INTERVALS[pick(&mut rng, 0, 3) as usize];
            let c_action = c_fn(&mut c_gate, measured_cm, interval_us);
            let r_action = rust.check(measured_cm, interval_us);
            assert_eq!(
                c_action, r_action as i32,
                "{what}: C {c_action}, Rust {r_action:?}"
            );
            assert_eq!(
                c_gate.last_accepted_cm.to_bits(),
                rust.last_accepted_cm.to_bits(),
                "{what}: lastAcceptedCm"
            );
            assert_eq!(
                c_gate.has_reference, rust.has_reference,
                "{what}: hasReference"
            );
            assert_eq!(
                c_gate.consecutive_rejects, rust.consecutive_rejects,
                "{what}: consecutiveRejects"
            );
        }
    }

    // Gezielt: genau an der Grenze des Allowance.
    // intervalS = 0.02, allowance = 50 + 4000 * 0.02 = 130
    {
        let mut c_gate = CStepGate::default();
        let mut rust = StepGate::default();
        c_fn(&mut c_gate, 100.0, 20_000);
        rust.check(100.0, 20_000);
        // Genau an der Grenze: |230 - 100| = 130, nicht > 130 -> FULL
        let c1 = c_fn(&mut c_gate, 230.0, 20_000);
        let r1 = rust.check(230.0, 20_000);
        assert_eq!(c1, r1 as i32, "an der Grenze");
        assert_eq!(r1, ZAction::Full, "an der Grenze");
    }
    {
        // Knapp drüber mit frischer Referenz: |230.001 - 100| > 130 -> REJECT
        let mut c_gate = CStepGate::default();
        let mut rust = StepGate::default();
        c_fn(&mut c_gate, 100.0, 20_000);
        rust.check(100.0, 20_000);
        let c2 = c_fn(&mut c_gate, 230.001, 20_000);
        let r2 = rust.check(230.001, 20_000);
        assert_eq!(c2, r2 as i32, "knapp drüber");
        assert_eq!(r2, ZAction::Reject, "knapp drüber");
    }

    // 9 Verwerfungen, dann der 10. -> PositionOnly, danach normal
    {
        let mut c_gate = CStepGate::default();
        let mut rust = StepGate::default();
        c_fn(&mut c_gate, 0.0, 20_000);
        rust.check(0.0, 20_000);
        for i in 1..=9 {
            let c = c_fn(&mut c_gate, 10_000.0, 20_000);
            let r = rust.check(10_000.0, 20_000);
            assert_eq!(c, r as i32, "Verwerfung {i}");
            assert_eq!(r, ZAction::Reject, "Verwerfung {i}");
        }
        // 10. Verwerfung -> PositionOnly
        let c = c_fn(&mut c_gate, 10_000.0, 20_000);
        let r = rust.check(10_000.0, 20_000);
        assert_eq!(c, r as i32, "10. Verwerfung");
        assert_eq!(r, ZAction::PositionOnly, "10. Verwerfung");
        // Danach normal: der neue Referenzwert wird akzeptiert
        let c = c_fn(&mut c_gate, 10_000.0, 20_000);
        let r = rust.check(10_000.0, 20_000);
        assert_eq!(c, r as i32, "danach normal");
        assert_eq!(r, ZAction::Full, "danach normal");
    }

    // Intervalle an den Grenzen: 0, negativ, sehr gross
    {
        let mut c_gate = CStepGate::default();
        let mut rust = StepGate::default();
        c_fn(&mut c_gate, 0.0, 0);
        rust.check(0.0, 0);
        for interval_us in [0, -1, -100_000, 100_000, 1_000_000, i32::MAX, i32::MIN] {
            let measured = rng.f32_range(-500.0, 500.0);
            let c = c_fn(&mut c_gate, measured, interval_us);
            let r = rust.check(measured, interval_us);
            assert_eq!(c, r as i32, "interval_us={interval_us}");
        }
    }
}

/// Bodeneffekt gegen `baroGroundEffectRScale`: Höhen 0 bis 60 cm, Ausfall
/// 0 bis 2,1 s in Schritten von 10 ms, Quellen 0 bis 4.
#[test]
fn ground_effect_matches_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    // SAFETY: Signatur aus position_estimator.c.
    let c_fn = unsafe { fc.func::<extern "C" fn(u32) -> f32>("baroGroundEffectRScale") };
    let mut rng = Rng::new(1548);
    let mut cfg = bf_oracle_fc::flight::test_config();

    for altitude_source in 0..=4u8 {
        cfg.get_mut::<PositionConfig>().altitude_source = altitude_source;
        fc.set_config(&cfg);
        let feeds_z = altitude_source != 1 && altitude_source != 2;

        // Höhe 0 bis 60 cm, dann Ausfall 0 bis 2,1 s in 10-ms-Schritten
        for height_cm in [0, 5, 10, 19, 20, 21, 35, 49, 50, 51, 60] {
            fc.call("positionEstimatorInit");
            let mut rust = GroundEffect::default();
            let mut scene = Scene::new(1_000_000);
            let mut now_us = 1_000_000u32;

            // Gültige Messung auf der gewünschten Höhe
            scene.raw.range_cm = height_cm;
            scene.raw.range_valid_ms = now_us / 1000;
            scene.now_us = now_us;
            scene.write_c(&fc);
            let range_input = RangeInput {
                altitude_cm: scene.raw.range_cm,
                sample: Sample {
                    time_us: scene.raw.range_time,
                    interval_us: scene.raw.range_interval,
                },
            };
            let agl = range_altitude(Some(&range_input), 400.0, 0.0);
            let c = c_fn(now_us);
            let r = rust.baro_r_scale(now_us, agl, feeds_z);
            assert_eq!(
                c.to_bits(),
                r.to_bits(),
                "Quelle {altitude_source}, Höhe {height_cm} cm: C {c}, Rust {r}"
            );

            // Ausfall: rangefinder liefert keine gültige Messung mehr
            scene.raw.range_cm = -1;
            for step in 0..210 {
                now_us = now_us.wrapping_add(10_000);
                scene.now_us = now_us;
                scene.raw.range_valid_ms = now_us / 1000;
                scene.write_c(&fc);
                let c = c_fn(now_us);
                let r = rust.baro_r_scale(now_us, None, feeds_z);
                assert_eq!(
                    c.to_bits(),
                    r.to_bits(),
                    "Quelle {altitude_source}, Höhe {height_cm} cm, Ausfall-Schritt {step}: C {c}, Rust {r}"
                );
            }
        }

        // Zufällige Höhen und Ausfallzeiten
        for _ in 0..200 {
            fc.call("positionEstimatorInit");
            let mut rust = GroundEffect::default();
            let mut scene = Scene::new(1_000_000);
            let mut now_us = 1_000_000u32;
            for _ in 0..50 {
                now_us = now_us.wrapping_add(pick(&mut rng, 0, 100_000) as u32);
                scene.now_us = now_us;
                if pick(&mut rng, 0, 1) == 0 {
                    scene.raw.range_cm = pick(&mut rng, -10, 100);
                    scene.raw.range_valid_ms = now_us / 1000;
                } else {
                    scene.raw.range_cm = -1;
                }
                scene.write_c(&fc);
                let range_input = (scene.raw.range_cm >= 0).then_some(RangeInput {
                    altitude_cm: scene.raw.range_cm,
                    sample: Sample {
                        time_us: scene.raw.range_time,
                        interval_us: scene.raw.range_interval,
                    },
                });
                let agl = range_altitude(range_input.as_ref(), 400.0, 0.0);
                let c = c_fn(now_us);
                let r = rust.baro_r_scale(now_us, agl, feeds_z);
                assert_eq!(
                    c.to_bits(),
                    r.to_bits(),
                    "Quelle {altitude_source}, now_us={now_us}, range_cm={}: C {c}, Rust {r}",
                    scene.raw.range_cm
                );
            }
        }
    }
}

/// `rangefinderSampleAltitudeCm` gegen `range_altitude`.
#[test]
fn range_altitude_matches_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    // SAFETY: Signatur aus position_estimator.c.
    let c_fn = unsafe {
        fc.func::<extern "C" fn(*mut f32, f32, f32) -> bool>("rangefinderSampleAltitudeCm")
    };
    let mut rng = Rng::new(1549);
    for i in 0..20_000 {
        let mut scene = Scene::new(1_000_000);
        scene.raw.range_cm = pick(&mut rng, -10, 1000);
        let healthy = pick(&mut rng, 0, 1) == 0;
        scene.raw.range_valid_ms = if healthy {
            scene.now_us / 1000
        } else {
            scene.now_us / 1000 - 1000
        };
        if pick(&mut rng, 0, 3) == 0 {
            scene.raw.sensors &= !bf_io::data::sensors::RANGEFINDER;
        }
        scene.write_c(&fc);

        let max_cm = rng.f32_range(0.0, 1000.0);
        let min_cm = rng.f32_range(-10.0, 100.0);

        let mut c_alt = 0.0f32;
        let c_ok = c_fn(&mut c_alt, max_cm, min_cm);

        // Rust-Seite: RangeInput nur bei gesundem Sensor
        let range_ok = scene.has(bf_io::data::sensors::RANGEFINDER)
            && (scene.now_us / 1000).wrapping_sub(scene.raw.range_valid_ms) < 500;
        let range_input = range_ok.then_some(RangeInput {
            altitude_cm: scene.raw.range_cm,
            sample: Sample {
                time_us: scene.raw.range_time,
                interval_us: scene.raw.range_interval,
            },
        });
        let r = range_altitude(range_input.as_ref(), max_cm, min_cm);

        assert_eq!(c_ok, r.is_some(), "Schritt {i}: C ok={c_ok}, Rust={r:?}");
        if let (true, Some(v)) = (c_ok, r) {
            assert_eq!(
                c_alt.to_bits(),
                v.to_bits(),
                "Schritt {i}: C {c_alt}, Rust {v}"
            );
        }
    }
}
