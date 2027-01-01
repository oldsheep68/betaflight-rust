// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüfstand für die Positionsschätzung: C rechnet mit den Messwerten aus `common::Scene`.
mod common;

use bf_flight::shared::arming;
use bf_nav::input::Estimate;
use bf_oracle::Rng;
use common::{
    assert_bits, boot, c_estimate, c_rescue, pick, set_c_estimate, set_failsafe, set_heading_valid,
    set_interval, set_rescue_inputs, shared_to_c, Flight, Scene,
};

#[test]
fn linear_accel_matches_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    let mut rng = Rng::new(1540);
    for i in 0..5000 {
        let mut s = Scene::new(1_000_000);
        s.set_attitude(
            pick(&mut rng, -1800, 1800) as i16,
            pick(&mut rng, -900, 900) as i16,
            pick(&mut rng, 0, 3599) as i16,
        );
        s.raw.acc = [0; 3].map(|_: i32| rng.f32_range(-32768.0, 32767.0));
        s.write_c(&fc);
        let mut c = [0.0f32; 3];
        let [e, n, u] = &mut c;
        // SAFETY: Signatur aus position_estimator.c.
        unsafe {
            fc.func::<extern "C" fn(*mut f32, *mut f32, *mut f32)>("getLinearAccelENU")(e, n, u);
        }
        let r = s.accel();
        assert_bits(&c, &[r.x, r.y, r.z], &format!("{i}"));
    }
}

/// Der simulierte Flug ergibt in C eine Schätzung nahe an der Wahrheit. Sonst prüfen die Tests nur Unsinn.
#[test]
fn simulated_flight_is_plausible() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    let mut rng = Rng::new(7);
    let mut f = Flight::new(5_000_000);
    for i in 0..6000 {
        if i == 200 {
            f.scene.raw.arming_flags = arming::ARMED;
        }
        f.target_velocity = match i {
            0..=399 => [0.0; 3],
            400..=999 => [0.0, 0.0, 200.0],
            1000..=2999 => [300.0, -200.0, 0.0],
            3000..=3999 => [0.0; 3],
            _ => [-100.0, 50.0, -60.0],
        };
        f.step(&mut rng);
        f.scene.write_c(&fc);
        fc.call("positionUpdate");
        let e = c_estimate(&fc);
        if i > 1200 {
            assert!(e.valid_xy && e.valid_z, "{i}: ungültig");
            for a in 0..3 {
                let d = (e.position[a] - f.position[a]).abs();
                assert!(d < 150.0, "{i}, Achse {a}: {d} cm daneben");
                let d = (e.velocity[a] - f.velocity[a]).abs();
                assert!(d < 80.0, "{i}, Achse {a}: {d} cm/s daneben");
            }
        }
    }
}

/// Alle Hilfen in `common` treffen die richtigen C-Variablen.
#[test]
fn helpers_reach_c() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    let s = Scene::new(3_000_000);
    s.write_c(&fc);
    let e = Estimate {
        position: [1.0, 2.0, 3.0],
        velocity: [4.0, 5.0, 6.0],
        acceleration: [7.0, 8.0, 9.0],
        trust_xy: 0.25,
        trust_z: 0.5,
        valid_xy: true,
        valid_z: false,
    };
    set_c_estimate(&fc, &e);
    assert_eq!(c_estimate(&fc), e);
    let mut sh = s.shared();
    sh.setpoint = [10.0, 20.0, 30.0];
    sh.rc_deflection_abs = [0.1, 0.2, 0.3];
    sh.max_rc_rate = [600.0, 700.0, 800.0];
    sh.failsafe_active = true;
    sh.rx_receiving = true;
    sh.arming_disabled = 5;
    shared_to_c(&fc, &sh);
    set_failsafe(&fc, true, 2);
    set_interval(&fc, 12_345);
    // SAFETY: Signaturen aus rc.h, position.h, failsafe.h, imu.h, rx.h, autopilot.h.
    unsafe {
        let axis = |name: &str, i| fc.func::<extern "C" fn(i32) -> f32>(name)(i);
        assert_eq!(axis("getSetpointRate", 1), 20.0);
        assert_eq!(axis("getRcDeflectionAbs", 2), 0.3);
        assert_eq!(axis("getMaxRcRate", 0), 600.0);
        let value = |name: &str| fc.func::<extern "C" fn() -> f32>(name)();
        assert_eq!(value("getAltitudeCmControl"), 3.0);
        assert_eq!(value("getAltitudeDerivativeControl"), 6.0);
        assert_eq!(value("getAltitudeAccelerationControl"), 9.0);
        assert_eq!(value("getCosTiltAngle"), 1.0);
        let flag = |name: &str| fc.func::<extern "C" fn() -> bool>(name)();
        assert!(flag("failsafeIsActive"));
        assert!(flag("isRxReceivingSignal"));
        assert!(flag("rangefinderIsHealthy") && flag("isOpticalflowHealthy"));
        assert_eq!(fc.func::<extern "C" fn() -> u8>("failsafePhase")(), 2);
        for ok in [true, false] {
            set_heading_valid(&fc, ok);
            assert_eq!(flag("imuIsHeadingValid"), ok);
        }
        let interval = fc.func::<extern "C" fn(u32) -> u32>("autopilotTaskIntervalUs");
        assert_eq!(interval(10_000), 12_345);
        assert_eq!(
            fc.func::<extern "C" fn() -> u32>("getArmingDisableFlags")(),
            5
        );
    }
}

/// GPS Rescue in C: Aufbau von `rescueState` stimmt, und das Original kann im Test entschärfen.
#[test]
fn rescue_in_c_can_disarm() {
    let fc = boot(&bf_oracle_fc::flight::test_config());
    let mut s = Scene::new(3_000_000);
    s.raw.arming_flags = 1;
    s.raw.flight_mode = bf_flight::shared::mode::GPS_RESCUE;
    s.raw.state_flags = 0;
    s.write_c(&fc);
    let e = Estimate {
        position: [600.0, 800.0, 100.0],
        valid_xy: true,
        valid_z: true,
        ..Estimate::default()
    };
    set_c_estimate(&fc, &e);
    set_heading_valid(&fc, true);
    set_rescue_inputs(&fc, true, false);
    let update = || unsafe { fc.func::<extern "C" fn()>("gpsRescueUpdate")() };
    update();
    let r = c_rescue(&fc);
    assert_eq!(r.sensor.distance_cm, 1000.0);
    assert_eq!(r.sensor.altitude_cm, 100.0);
    assert_eq!((r.sensor.gps_healthy, r.sensor.heading_ok), (1, 1));
    assert_eq!((r.phase, r.failure), (8, 7), "ohne Startpunkt Notabstieg");
    assert!((r.intent.target_heading_deg - 216.87).abs() < 0.01);
    set_rescue_inputs(&fc, true, true);
    update();
    assert_eq!(fc.read::<u8>("armingFlags") & 1, 0, "entschärft");
    assert_eq!(c_rescue(&fc).phase, 8, "F-096: C bleibt im Notabstieg");
}
