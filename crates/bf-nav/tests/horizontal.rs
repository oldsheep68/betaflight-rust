// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der waagrechten Schätzung (GPS und optischer Fluss) mit
//! `position_estimator.c`. Nach jedem Schritt müssen Filter, Ursprung,
//! letzter Messzeitpunkt, Gültigkeit und Vertrauen bitgleich sein.
mod common;

use bf_common::maths::{cos_approx, sin_approx};
use bf_common::vector::{Matrix33, Vector3};
use bf_config::gen_pg::{PosHoldConfig, PositionConfig};
use bf_io::data::{arming_flag, flight_mode, sensors, state_flag};
use bf_io::gps::home::Location;
use bf_nav::gates::GpsHold;
use bf_nav::horizontal::Horizontal;
use bf_nav::kalman::Kalman;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{assert_bits, boot, c_estimate, pick, Flight};

/// Wie in `horizontal.rs`: C `DECIDEGREES_TO_RADIANS` (`src/main/common/maths.h:43`).
#[allow(clippy::excessive_precision)] // Literal wie in C
fn decidegrees_to_radians(angle: i16) -> f32 {
    angle as f32 / 10.0 * 0.0174532925
}

/// Was sich in `Flight::step` erneuert hat.
#[derive(Clone, Copy)]
struct Fresh {
    gps: bool,
    flow: bool,
}

/// Zustand nach einem Schritt gegen C prüfen: `kfEast`, `kfNorth`, `xyEnabled`,
/// `gpsArmLocationSet`, `armLocationGps`, `lastXYMeasurementUs`, `estimate.isValidXY`
/// und `estimate.trustXY`.
fn compare(fc: &Fc, h: &Horizontal, what: &str) {
    for (name, c_kf, r_kf) in [
        (
            "kfEast",
            fc.read::<Kalman>("position_estimator.c:kfEast"),
            &h.east,
        ),
        (
            "kfNorth",
            fc.read::<Kalman>("position_estimator.c:kfNorth"),
            &h.north,
        ),
    ] {
        assert_bits(&c_kf.x, &r_kf.x, &format!("{what}: {name}.x"));
        for row in 0..3 {
            assert_bits(
                &c_kf.p[row],
                &r_kf.p[row],
                &format!("{what}: {name}.p[{row}]"),
            );
        }
        assert_eq!(
            c_kf.q_jerk.to_bits(),
            r_kf.q_jerk.to_bits(),
            "{what}: {name}.q_jerk"
        );
    }
    assert_eq!(
        fc.read::<bool>("position_estimator.c:xyEnabled"),
        h.xy_enabled,
        "{what}: xyEnabled"
    );
    assert_eq!(
        fc.read::<bool>("position_estimator.c:gpsArmLocationSet"),
        h.gps_arm_location_set,
        "{what}: gpsArmLocationSet"
    );
    let c_origin: [i32; 3] = fc.read("position_estimator.c:armLocationGps");
    let r_origin = [
        h.arm_location_gps.lat,
        h.arm_location_gps.lon,
        h.arm_location_gps.alt_cm,
    ];
    assert_eq!(c_origin, r_origin, "{what}: armLocationGps");
    assert_eq!(
        fc.read::<u32>("position_estimator.c:lastXYMeasurementUs"),
        h.last_xy_measurement_us,
        "{what}: lastXYMeasurementUs"
    );
    let c_est = c_estimate(fc);
    assert_eq!(c_est.valid_xy, h.valid(), "{what}: isValidXY");
    assert_eq!(
        c_est.trust_xy.to_bits(),
        h.trust().to_bits(),
        "{what}: trustXY: C {}, Rust {}",
        c_est.trust_xy,
        h.trust()
    );
}

/// C lässt `armLocationGps` bei `positionEstimatorInit` stehen (gelöscht wird nur
/// `gpsArmLocationSet`), Rust nicht: für den bitgleichen Vergleich nachziehen.
fn sync_origin_from_c(fc: &Fc, h: &mut Horizontal) {
    let c: [i32; 3] = fc.read("position_estimator.c:armLocationGps");
    h.arm_location_gps = Location {
        lat: c[0],
        lon: c[1],
        alt_cm: c[2],
    };
}

/// Versetzt den Kopter nach Ost/Nord (cm) und schreibt die GPS-Koordinaten wie
/// `Flight::step`.
fn teleport(f: &mut Flight, east_cm: f32, north_cm: f32) {
    f.position[0] = east_cm;
    f.position[1] = north_cm;
    f.velocity[0] = 0.0;
    f.velocity[1] = 0.0;
    let s = &mut f.scene;
    s.raw.lat = 473_000_000 + (north_cm / 1.113_195) as i32;
    s.raw.lon = 85_000_000 + (east_cm / 1.113_195 / s.cos_lat) as i32;
    s.sync();
}

/// Ein Schritt für beide Seiten: Simulation weiter, `edit` darf die Lage noch
/// ändern, dann C `positionEstimatorUpdate` und Rust `step`, danach Vergleich.
#[allow(clippy::too_many_arguments)]
fn run_step(
    fc: &Fc,
    f: &mut Flight,
    rng: &mut Rng,
    h: &mut Horizontal,
    gps_hold: &mut GpsHold,
    pos_cfg: &PositionConfig,
    hold_cfg: &PosHoldConfig,
    what: &str,
    edit: impl FnOnce(&mut Flight, &mut Rng, Fresh),
) {
    let prev_gps_stamp = f.scene.gps_stamp;
    let prev_flow_time = f.scene.raw.flow_time;
    f.step(rng);
    let fresh = Fresh {
        gps: f.scene.gps_stamp != prev_gps_stamp,
        flow: f.scene.raw.flow_time != prev_flow_time,
    };
    edit(&mut *f, &mut *rng, fresh);
    f.scene.sync();

    f.scene.write_c(fc);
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
    h.step(&inputs, gps_ready, &sh, pos_cfg, hold_cfg);
    compare(fc, h, what);
}

/// 40 Flüge zu 3000 Schritten mit zufälliger Zielgeschwindigkeit bis ±800 cm/s,
/// Höhe 0 bis 600 cm, Lage mit Gier 0 bis 359,9° und Neigung bis 30°,
/// `positionSource` 0 bis 2 und `hAcc`/`sAcc` bis 20 000. Dazu zufällige Ausfälle
/// von GPS, Fluss und Abstandssensor für 0,1 bis 5 s (auch alle zugleich),
/// `flow_valid` je Achse aus, Güte an der Mindestgrenze, Scharfschalten ohne Fix
/// mit später kommendem Fix, Entschärfen und erneutes Scharfschalten an anderem
/// Ort sowie direkte Aufrufe von `reset` und `enable`. Nach jedem Schritt
/// bitgleich mit C.
#[test]
fn matches_c_over_flights() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1546);

    // Nachweise, dass die geforderten Fälle wirklich vorkamen.
    let mut late_captures = 0u32; // Ursprung durch einen späten Fix erfasst
    let mut rearm_origins = 0u32; // Ursprung bei erneutem Scharfschalten neu gesetzt

    for flight in 0..40u32 {
        {
            let hold = cfg.get_mut::<PosHoldConfig>();
            hold.positionSource = (flight % 3) as u8;
            hold.opticalflowQualityMin = [0, 30, 60, 90][(flight as usize / 3) % 4];
            hold.opticalflowMaxRange = [150, 400, 900][(flight as usize / 12) % 3];
            cfg.get_mut::<PositionConfig>().rangefinder_max_range_cm =
                [200, 500, 1000][(flight as usize / 12) % 3];
        }
        let pos_cfg = *cfg.get::<PositionConfig>();
        let hold_cfg = *cfg.get::<PosHoldConfig>();
        fc.set_config(&cfg);

        fc.call("positionEstimatorInit");
        let mut h = Horizontal::new();
        sync_origin_from_c(&fc, &mut h);
        let mut gps_hold = GpsHold::default();
        let mut f = Flight::new(1_000_000u32.wrapping_add(flight.wrapping_mul(10_000_000)));
        f.target_velocity[0] = rng.f32_range(-800.0, 800.0);
        f.target_velocity[1] = rng.f32_range(-800.0, 800.0);
        f.target_velocity[2] = rng.f32_range(-100.0, 100.0);

        let base_sensors = f.scene.raw.sensors;
        let base_state = f.scene.raw.state_flags;
        // Ausfälle: Endzeitpunkt je Sensor, 0 = keiner; gps_kind: 0 Sensor weg,
        // 1 Fix weg, 2 beides; range_kind: 0 Messwert −1, 1 Sensor weg.
        let mut gps_until = 0u32;
        let mut gps_kind = 0i32;
        let mut flow_until = 0u32;
        let mut range_until = 0u32;
        let mut range_kind = 0i32;
        // Skript (jeder vierte Flug): Scharfschalten ohne Fix, Fix kommt später,
        // dazu Entschärfen, Versetzen und erneutes Scharfschalten.
        let scripted = flight % 4 == 0;
        let mut fix_return_step = u32::MAX;
        let mut rearm_step = u32::MAX;
        let mut prev_xy_enabled = false;
        let mut prev_origin_set = false;
        let mut prev_origin = [0i32; 3];

        for step in 0..3000u32 {
            let what = format!("Flug {flight}, Schritt {step}");
            let mut direct = false;

            // Direkte Aufrufe wie ein Aufrufer außerhalb des Updates; der C-Zustand
            // entspricht noch `f.scene` (letztes write_c).
            if pick(&mut rng, 0, 119) == 0 {
                direct = true;
                let inputs = f.scene.inputs();
                fc.call("positionEstimatorResetXY");
                h.reset(inputs.gps.as_ref());
                compare(&fc, &h, &format!("{what}: direktes Reset"));
            }
            if pick(&mut rng, 0, 119) == 0 {
                direct = true;
                let on = pick(&mut rng, 0, 1) != 0;
                let inputs = f.scene.inputs();
                // SAFETY: Signatur aus position_estimator.h:
                // `void positionEstimatorEnableXY(bool)`.
                unsafe { fc.func::<extern "C" fn(bool)>("positionEstimatorEnableXY")(on) };
                h.enable(on, inputs.gps.as_ref());
                compare(&fc, &h, &format!("{what}: direktes Enable {on}"));
            }

            // Neue Ausfälle, gelegentlich alle zugleich
            if pick(&mut rng, 0, 249) == 0 {
                let until = f
                    .scene
                    .now_us
                    .wrapping_add(pick(&mut rng, 100, 5000) as u32 * 1000);
                match pick(&mut rng, 0, 3) {
                    0 => {
                        gps_until = until;
                        gps_kind = pick(&mut rng, 0, 2);
                    }
                    1 => flow_until = until,
                    2 => {
                        range_until = until;
                        range_kind = pick(&mut rng, 0, 1);
                    }
                    _ => {
                        gps_until = until;
                        gps_kind = 2;
                        flow_until = until;
                        range_until = until;
                    }
                }
            }

            run_step(
                &fc,
                &mut f,
                &mut rng,
                &mut h,
                &mut gps_hold,
                &pos_cfg,
                &hold_cfg,
                &what,
                |f: &mut Flight, rng: &mut Rng, fresh: Fresh| {
                    // Versetzen vor allem anderen, damit die Koordinaten stimmen
                    if scripted {
                        if step == 2000 {
                            f.scene.raw.arming_flags &= !arming_flag::ARMED;
                            teleport(
                                f,
                                rng.f32_range(-3000.0, 3000.0),
                                rng.f32_range(-3000.0, 3000.0),
                            );
                            rearm_step = 2030;
                        }
                    } else if rearm_step == u32::MAX && pick(rng, 0, 499) == 0 {
                        f.scene.raw.arming_flags &= !arming_flag::ARMED;
                        teleport(
                            f,
                            rng.f32_range(-3000.0, 3000.0),
                            rng.f32_range(-3000.0, 3000.0),
                        );
                        rearm_step = step + pick(rng, 10, 100) as u32;
                    }

                    let scene = &mut f.scene;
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
                    if now_us < flow_until {
                        scene.raw.sensors &= !sensors::OPTICALFLOW;
                    }
                    if now_us < range_until {
                        if range_kind == 0 {
                            scene.raw.range_cm = -1;
                        } else {
                            scene.raw.sensors &= !sensors::RANGEFINDER;
                        }
                    }

                    // Scharfschalten und Fix
                    if scripted {
                        if step == 100 {
                            scene.raw.arming_flags &= !arming_flag::ARMED;
                            scene.raw.state_flags &= !state_flag::GPS_FIX;
                            fix_return_step = 100 + pick(rng, 200, 400) as u32;
                        }
                        if step == 150 {
                            scene.raw.arming_flags |= arming_flag::ARMED;
                        }
                        if step == fix_return_step {
                            scene.raw.state_flags |= state_flag::GPS_FIX;
                        }
                        if step == rearm_step {
                            scene.raw.arming_flags |= arming_flag::ARMED;
                        }
                    } else {
                        if pick(rng, 0, 249) == 0 {
                            scene.raw.arming_flags ^= arming_flag::ARMED;
                        }
                        if step == rearm_step {
                            scene.raw.arming_flags |= arming_flag::ARMED;
                            rearm_step = u32::MAX;
                        }
                    }

                    // Betriebsarten umschalten (Zweige von WantXYFusion)
                    if pick(rng, 0, 299) == 0 {
                        scene.raw.flight_mode ^= flight_mode::POS_HOLD | flight_mode::GPS_RESCUE;
                    }

                    // Lage: gelegentlich neue Gier 0 bis 359,9° und Neigung bis 30°
                    if pick(rng, 0, 29) == 0 {
                        let roll = pick(rng, -300, 300) as i16;
                        let pitch = pick(rng, -300, 300) as i16;
                        let yaw = pick(rng, 0, 3599) as i16;
                        scene.set_attitude(roll, pitch, yaw);
                    }

                    // `Flight::step` schreibt die spezifische Kraft im NWU-Rahmen
                    // (x Nord, y West, z oben); bei gesetzter Lage gehört sie in den
                    // Körperrahmen: acc_body = r_matᵀ · f_nwu.
                    let r = scene.raw.r_mat;
                    let m = Matrix33 {
                        m: [[r[0], r[1], r[2]], [r[3], r[4], r[5]], [r[6], r[7], r[8]]],
                    };
                    let f_nwu = Vector3 {
                        x: scene.raw.acc[0],
                        y: scene.raw.acc[1],
                        z: scene.raw.acc[2],
                    };
                    let body = m.trn_mul_vec(&f_nwu);
                    scene.raw.acc = [body.x, body.y, body.z];

                    // Höhe in 0 bis 600 cm halten
                    if f.position[2] > 550.0 {
                        f.target_velocity[2] = -200.0;
                    } else if f.position[2] < 50.0 {
                        f.target_velocity[2] = 200.0;
                    }
                    // Zielgeschwindigkeit waagrecht gelegentlich neu würfeln
                    if pick(rng, 0, 199) == 0 {
                        f.target_velocity[0] = rng.f32_range(-800.0, 800.0);
                        f.target_velocity[1] = rng.f32_range(-800.0, 800.0);
                    }

                    // GPS-Genauigkeit der neuen Lösung neu würfeln
                    if fresh.gps {
                        scene.raw.h_acc = pick(rng, 0, 20000) as u32;
                        scene.raw.s_acc = pick(rng, 0, 20000) as u32;
                    }

                    // Optischer Fluss: Raten in den Körperrahmen drehen (Umkehrung
                    // der Drehung in feedOpticalFlowMeasurements), Güte an der
                    // Mindestgrenze, Achsen zeitweise aus
                    if fresh.flow {
                        let yaw_rad = decidegrees_to_radians(scene.raw.attitude[2]);
                        let sin_yaw = sin_approx(yaw_rad);
                        let cos_yaw = cos_approx(yaw_rad);
                        let cos_roll = cos_approx(decidegrees_to_radians(scene.raw.attitude[0]));
                        let cos_pitch = cos_approx(decidegrees_to_radians(scene.raw.attitude[1]));
                        let v_e = f.velocity[0];
                        let v_n = f.velocity[1];
                        let vel_forward = v_e * sin_yaw + v_n * cos_yaw;
                        let vel_right = v_n * sin_yaw - v_e * cos_yaw;
                        let alt = scene.raw.range_cm as f32;
                        if alt >= 10.0 {
                            scene.raw.flow_rates = [
                                vel_right / (alt * cos_roll) + rng.f32_range(-0.05, 0.05),
                                vel_forward / (alt * cos_pitch) + rng.f32_range(-0.05, 0.05),
                            ];
                        }
                        match pick(rng, 0, 14) {
                            0 => scene.raw.flow_quality = hold_cfg.opticalflowQualityMin as i16,
                            1 => scene.raw.flow_quality = hold_cfg.opticalflowQualityMin as i16 + 1,
                            _ => {
                                scene.raw.flow_quality =
                                    pick(rng, hold_cfg.opticalflowQualityMin as i32 + 5, 100) as i16
                            }
                        }
                        if pick(rng, 0, 19) == 0 {
                            scene.raw.flow_valid = match pick(rng, 0, 2) {
                                0 => [0, 1],
                                1 => [1, 0],
                                _ => [0, 0],
                            };
                        } else {
                            scene.raw.flow_valid = [1, 1];
                        }
                    }
                },
            );

            // Nachweise der Skriptfälle (ohne direkte Aufrufe dazwischen)
            if !direct {
                let origin = [
                    h.arm_location_gps.lat,
                    h.arm_location_gps.lon,
                    h.arm_location_gps.alt_cm,
                ];
                if h.xy_enabled
                    && !prev_xy_enabled
                    && h.gps_arm_location_set
                    && origin != prev_origin
                {
                    rearm_origins += 1;
                }
                if h.xy_enabled == prev_xy_enabled && !prev_origin_set && h.gps_arm_location_set {
                    late_captures += 1;
                }
                prev_xy_enabled = h.xy_enabled;
                prev_origin_set = h.gps_arm_location_set;
                prev_origin = origin;
            }
        }
    }
    assert!(
        late_captures > 0,
        "späte Erfassung des Ursprungs durch einen nachkommenden Fix nie vorgekommen"
    );
    assert!(
        rearm_origins > 0,
        "Ursprung bei erneutem Scharfschalten an anderem Ort nie neu gesetzt"
    );
}
