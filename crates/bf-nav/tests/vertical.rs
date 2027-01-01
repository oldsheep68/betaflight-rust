// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der Höhen-Schätzung (GPS, Barometer, Abstandssensor) mit
//! `position_estimator.c`. Nach jedem Schritt müssen Filter, Nullpunkte,
//! letzter Messzeitpunkt, Gültigkeit und Vertrauen bitgleich sein.
mod common;

use bf_config::gen_pg::PositionConfig;
use bf_io::data::{arming_flag, flight_mode, sensors, state_flag};
use bf_nav::gates::GpsHold;
use bf_nav::kalman::Kalman;
use bf_nav::vertical::Vertical;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{assert_bits, boot, c_estimate, pick, Flight, Scene};

/// Zustand nach einem Schritt gegen C prüfen: `kfUp`, die drei Nullpunkte,
/// `lastZMeasurementUs`, `estimate.isValidZ` und `estimate.trustZ`.
fn compare(fc: &Fc, v: &Vertical, what: &str) {
    let c_kf = fc.read::<Kalman>("position_estimator.c:kfUp");
    assert_bits(&c_kf.x, &v.kf.x, &format!("{what}: kfUp.x"));
    for row in 0..3 {
        assert_bits(
            &c_kf.p[row],
            &v.kf.p[row],
            &format!("{what}: kfUp.p[{row}]"),
        );
    }
    assert_eq!(
        c_kf.q_jerk.to_bits(),
        v.kf.q_jerk.to_bits(),
        "{what}: kfUp.q_jerk"
    );
    for (name, c, r) in [
        (
            "baroAltOffsetCm",
            fc.read::<f32>("position_estimator.c:baroAltOffsetCm"),
            v.baro_alt_offset_cm,
        ),
        (
            "gpsAltOffsetCm",
            fc.read::<f32>("position_estimator.c:gpsAltOffsetCm"),
            v.gps_alt_offset_cm,
        ),
        (
            "rangefinderAltOffsetCm",
            fc.read::<f32>("position_estimator.c:rangefinderAltOffsetCm"),
            v.rangefinder_alt_offset_cm,
        ),
    ] {
        assert_eq!(c.to_bits(), r.to_bits(), "{what}: {name}: C {c}, Rust {r}");
    }
    assert_eq!(
        fc.read::<u32>("position_estimator.c:lastZMeasurementUs"),
        v.last_z_measurement_us,
        "{what}: lastZMeasurementUs"
    );
    let c_est = c_estimate(fc);
    assert_eq!(c_est.valid_z, v.valid(), "{what}: isValidZ");
    assert_eq!(
        c_est.trust_z.to_bits(),
        v.trust().to_bits(),
        "{what}: trustZ: C {}, Rust {}",
        c_est.trust_z,
        v.trust()
    );
}

/// Ein Schritt für beide Seiten: Simulation weiter, `edit` darf die Lage noch
/// ändern, dann C `positionEstimatorUpdate` und Rust `step`, danach Vergleich.
/// Ein Wechsel des Scharfschalters setzt auf beiden Seiten zurück, wie
/// `positionUpdate` (`src/main/flight/position.c:166`).
#[allow(clippy::too_many_arguments)]
fn run_step(
    fc: &Fc,
    f: &mut Flight,
    rng: &mut Rng,
    v: &mut Vertical,
    gps_hold: &mut GpsHold,
    pos_cfg: &PositionConfig,
    prev_armed: &mut bool,
    what: &str,
    edit: impl FnOnce(&mut Scene, bool, bool),
) {
    let prev_baro_time = f.scene.raw.baro_time;
    let prev_range_time = f.scene.raw.range_time;
    f.step(rng);
    let baro_updated = f.scene.raw.baro_time != prev_baro_time;
    let range_updated = f.scene.raw.range_time != prev_range_time;
    edit(&mut f.scene, baro_updated, range_updated);

    let armed = f.scene.raw.arming_flags & arming_flag::ARMED != 0;
    let arm_changed = armed != *prev_armed;
    *prev_armed = armed;

    f.scene.write_c(fc);
    if arm_changed {
        fc.call("positionEstimatorResetZ");
        v.reset();
    }
    fc.call("positionEstimatorUpdate");

    let inputs = f.scene.inputs();
    let sh = f.scene.shared();
    // C: feedGPSMeasurements setzt gpsDataAvailable ohne GPS oder Fix zurück und
    // fragt die Haltezeit sonst genau einmal je Durchlauf ab.
    let gps_ready = match &inputs.gps {
        Some(g) => gps_hold.ready(inputs.now_us, g),
        None => {
            gps_hold.lost();
            false
        }
    };
    v.step(&inputs, gps_ready, &sh, pos_cfg);
    compare(fc, v, what);
}

/// 40 Flüge zu 3000 Schritten mit zufälliger Zielgeschwindigkeit (−300 bis 800 cm/s
/// nach oben), Scharfschalten und Entschärfen (danach Reset auf beiden Seiten),
/// `altitude_source` 0 bis 4 und `altitude_prefer_baro` 0, 10, 49, 50, 100.
/// Dazu zufällige Ausfälle von GPS, Barometer und Abstandssensor für 0,1 bis 5 s,
/// Barometer-Sprünge um +500 cm für 1 bis 20 Messungen und Abstandssensor-Sprünge
/// über ein Hindernis. Nach jedem Schritt bitgleich mit C.
#[test]
fn matches_c_over_flights() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1544);
    const PREFER_BARO: [u8; 5] = [0, 10, 49, 50, 100];

    for flight in 0..40u32 {
        // Alle 25 Kombinationen aus Quelle und Baro-Vorzug kommen vor.
        {
            let pos = cfg.get_mut::<PositionConfig>();
            pos.altitude_source = (flight % 5) as u8;
            pos.altitude_prefer_baro = PREFER_BARO[(flight as usize / 5) % 5];
        }
        let pos_cfg = *cfg.get::<PositionConfig>();
        fc.set_config(&cfg);

        fc.call("positionEstimatorInit");
        let mut v = Vertical::new();
        let mut gps_hold = GpsHold::default();
        let mut f = Flight::new(1_000_000u32.wrapping_add(flight.wrapping_mul(10_000_000)));
        f.target_velocity[2] = rng.f32_range(-300.0, 800.0);

        let base_sensors = f.scene.raw.sensors;
        let base_state = f.scene.raw.state_flags;
        let mut prev_armed = false;
        // Ausfälle: Endzeitpunkt je Sensor, 0 = keiner; gps_kind: 0 Sensor weg,
        // 1 Fix weg, 2 beides.
        let mut gps_until = 0u32;
        let mut gps_kind = 0i32;
        let mut baro_until = 0u32;
        let mut range_until = 0u32;
        // Sprünge: verbleibende Messungen des Sensors
        let mut baro_jump_left = 0i32;
        let mut range_jump_left = 0i32;
        let mut obstacle_cm = 0i32;

        for step in 0..3000 {
            let what = format!("Flug {flight}, Schritt {step}");

            if pick(&mut rng, 0, 299) == 0 {
                f.scene.raw.arming_flags ^= arming_flag::ARMED;
            }
            if pick(&mut rng, 0, 249) == 0 {
                let until = f
                    .scene
                    .now_us
                    .wrapping_add(pick(&mut rng, 100, 5000) as u32 * 1000);
                match pick(&mut rng, 0, 2) {
                    0 => {
                        gps_until = until;
                        gps_kind = pick(&mut rng, 0, 2);
                    }
                    1 => baro_until = until,
                    _ => range_until = until,
                }
            }
            if baro_jump_left == 0 && pick(&mut rng, 0, 149) == 0 {
                baro_jump_left = pick(&mut rng, 1, 20);
            }
            if range_jump_left == 0 && pick(&mut rng, 0, 149) == 0 {
                range_jump_left = pick(&mut rng, 1, 20);
                obstacle_cm = pick(&mut rng, 50, 600);
            }

            run_step(
                &fc,
                &mut f,
                &mut rng,
                &mut v,
                &mut gps_hold,
                &pos_cfg,
                &mut prev_armed,
                &what,
                |scene, baro_updated, range_updated| {
                    let now_us = scene.now_us;
                    // Ausgangszustand der Schalter, dann aktive Ausfälle darüberlegen
                    scene.raw.sensors = base_sensors;
                    scene.raw.state_flags = base_state;
                    if now_us < gps_until {
                        if gps_kind != 1 {
                            scene.raw.sensors &= !sensors::GPS;
                        }
                        if gps_kind != 0 {
                            scene.raw.state_flags &= !state_flag::GPS_FIX;
                        }
                    }
                    if now_us < baro_until {
                        scene.raw.sensors &= !sensors::BARO;
                    }
                    if now_us < range_until {
                        scene.raw.range_cm = -1;
                    }
                    // Sprünge nur auf frische Messungen anwenden, damit der
                    // gehaltene Wert zwischen zwei Messungen unverändert bleibt
                    if baro_jump_left > 0 && baro_updated {
                        scene.raw.baro_cm += 500.0;
                        baro_jump_left -= 1;
                    }
                    if range_jump_left > 0 && range_updated {
                        let jumped = scene.raw.range_cm.wrapping_sub(obstacle_cm);
                        scene.raw.range_cm = if jumped >= 0 { jumped } else { -1 };
                        range_jump_left -= 1;
                    }
                },
            );
        }
    }
}

/// Erster gültiger Wert des Abstandssensors in der Luft, einmal ohne und einmal
/// mit aktivem Höhehalten (`raw.flight_mode`). Der Kopter steigt geschärft ohne
/// Abstandssensor, bis die Schätzung gültig und vom Ursprung weg ist; dann kommt
/// der erste Messwert und setzt den Nullpunkt.
#[test]
fn first_rangefinder_sample_in_air() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    cfg.get_mut::<PositionConfig>().altitude_source = 0; // DEFAULT
    let fc = boot(&cfg);
    let pos_cfg = *cfg.get::<PositionConfig>();
    let mut rng = Rng::new(1545);

    for with_alt_hold in [false, true] {
        fc.call("positionEstimatorInit");
        let mut v = Vertical::new();
        let mut gps_hold = GpsHold::default();
        let mut f = Flight::new(2_000_000);
        f.target_velocity[2] = 400.0;
        f.scene.raw.arming_flags |= arming_flag::ARMED;
        let mut prev_armed = false;

        // Phase 1: steigen, der Abstandssensor ist außer Reichweite
        let mut steps = 0;
        while !(v.valid() && v.kf.position() > 100.0) {
            assert!(
                steps < 600,
                "Höhehalten {with_alt_hold}: Schätzung nicht rechtzeitig gültig und hoch"
            );
            let what = format!("Phase 1, Höhehalten {with_alt_hold}, Schritt {steps}");
            run_step(
                &fc,
                &mut f,
                &mut rng,
                &mut v,
                &mut gps_hold,
                &pos_cfg,
                &mut prev_armed,
                &what,
                |scene, _, _| scene.raw.range_cm = -1,
            );
            steps += 1;
        }

        // Phase 2: der erste gültige Messwert setzt den Nullpunkt
        if with_alt_hold {
            f.scene.raw.flight_mode = flight_mode::ALT_HOLD;
        }
        let mut seeded = false;
        for step in 0..200 {
            let what = format!("Phase 2, Höhehalten {with_alt_hold}, Schritt {step}");
            run_step(
                &fc,
                &mut f,
                &mut rng,
                &mut v,
                &mut gps_hold,
                &pos_cfg,
                &mut prev_armed,
                &what,
                |_, _, _| {},
            );
            if !seeded && fc.read::<bool>("position_estimator.c:rangefinderOffsetSet") {
                seeded = true;
                // Vorbedingungen der Fälle 2 und 3: geschärft, gültig, nicht am Ursprung
                assert!(v.valid(), "{what}: Schätzung gültig");
                assert!(v.kf.position() > 50.0, "{what}: Schätzung vom Ursprung weg");
                if with_alt_hold {
                    // Höhehalten verbietet den Umbau: der Rahmen bleibt stehen und
                    // die Differenz wandert in den Nullpunkt.
                    assert!(
                        v.rangefinder_alt_offset_cm != 0.0,
                        "{what}: Differenz im Nullpunkt absorbiert"
                    );
                } else {
                    // Umbau auf den AGL-Rahmen: Nullpunkt null.
                    assert_eq!(
                        v.rangefinder_alt_offset_cm.to_bits(),
                        0.0f32.to_bits(),
                        "{what}: Nullpunkt null nach Umbau"
                    );
                }
            }
        }
        assert!(
            seeded,
            "Höhehalten {with_alt_hold}: Abstandssensor-Nullpunkt wurde nicht gesetzt"
        );
    }
}
