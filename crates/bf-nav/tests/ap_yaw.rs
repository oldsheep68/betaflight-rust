// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der Kursregelung mit `autopilot_multirotor.c`: `updateYawControl` und
//! `updateHeadingHold` (TASK_MAGHOLD). Nach jedem Schritt müssen `apYawRateDps`,
//! `apYawActive`, `apYawHoldHeadingValid`, `apYawHoldHeadingDeg` und
//! `autopilotYawControlActive` bitgleich sein.
mod common;

use std::ffi::c_void;

use bf_config::gen_pg::{AutopilotConfig, RcControlsConfig};
use bf_flight::shared::{arming, mode, rc_us_span_to_norm, Shared, YAW};
use bf_nav::ap_altitude::task_interval_us;
use bf_nav::ap_yaw::YawControl;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{assert_bits, boot, pick, set_heading_valid, set_interval, shared_to_c};

/// `TASK_PERIOD_HZ(HEADING_HOLD_TASK_RATE_HZ)` mit 100 Hz
/// (`src/main/flight/autopilot_multirotor.h:84`, `src/main/scheduler/scheduler.h:27`).
const HEADING_HOLD_NOMINAL_US: u32 = 10_000;

/// Gleicher Ausgangszustand wie ein frisches `YawControl`: `autopilotInit` setzt in C
/// Rate, Anlauf und Gültigkeit über `disableYawControl` zurück, lässt aber den
/// gemerkten Winkel (`autopilot_multirotor.c:212`) und das Rescue-Ziel (`:157`) stehen.
fn reset_c_yaw(fc: &Fc) {
    fc.write("autopilot_multirotor.c:apYawHoldHeadingDeg", 0.0f32);
    fc.write("autopilot_multirotor.c:apExternalYawTargetDeg", 0.0f32);
}

/// Rescue-Ziel auf beiden Seiten setzen. C: `autopilotSetYawTarget`
/// (`src/main/flight/autopilot_multirotor.c:514`).
fn set_target_both(fc: &Fc, ctrl: &mut YawControl, target: f32) {
    // SAFETY: Signatur aus autopilot_multirotor.h.
    unsafe { fc.func::<extern "C" fn(f32)>("autopilotSetYawTarget")(target) };
    ctrl.set_target(target);
}

/// Vergleicht die fünf Werte nach einem Schritt.
fn compare_state(fc: &Fc, ctrl: &YawControl, sh: &Shared, what: &str) {
    assert_bits(
        &[fc.read::<f32>("autopilot_multirotor.c:apYawRateDps")],
        &[ctrl.rate()],
        &format!("{what}: apYawRateDps"),
    );
    assert_eq!(
        fc.read::<bool>("autopilot_multirotor.c:apYawActive"),
        ctrl.yaw_active,
        "{what}: apYawActive"
    );
    assert_eq!(
        fc.read::<bool>("autopilot_multirotor.c:apYawHoldHeadingValid"),
        ctrl.hold_heading_valid,
        "{what}: apYawHoldHeadingValid"
    );
    assert_bits(
        &[fc.read::<f32>("autopilot_multirotor.c:apYawHoldHeadingDeg")],
        &[ctrl.hold_heading_deg],
        &format!("{what}: apYawHoldHeadingDeg"),
    );
    // SAFETY: Signatur aus autopilot_multirotor.h.
    let c_active = unsafe { fc.func::<extern "C" fn() -> bool>("autopilotYawControlActive")() };
    assert_eq!(
        c_active,
        ctrl.active(sh),
        "{what}: autopilotYawControlActive: C {c_active}, Rust {}",
        ctrl.active(sh)
    );
}

/// 300 Folgen zu 300 Schritten: Kurs wandert über 0/360° (gelegentlich über den
/// ganzen i16-Bereich), Betriebsarten wechseln (MAG, POS_HOLD, GPS_RESCUE, keine),
/// Gierknüppel um die Deadband-Schwelle, scharf und entschärft, Kurs gültig und
/// ungültig, Drehrichtung umgekehrt, `maxYawRate` 0 bis 255. Mal direkt wie aus
/// `positionControl()`, mal als TASK_MAGHOLD mit gemessener Taskzeit. Nach jedem
/// Schritt müssen alle fünf Werte bitgleich sein.
#[test]
fn matches_c_over_sequences() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    let mut rng = Rng::new(1560);
    // SAFETY: Adresse der C-Variablen; `updateYawControl` liest den Schätzer nur auf
    // dem Nav-Zweig, der ohne Flugplan nie läuft (`ap.navActive` bleibt `false`).
    let est: *const c_void = fc.addr("position_estimator.c:estimate");

    for seq in 0..300u32 {
        {
            let ap = cfg.get_mut::<AutopilotConfig>();
            ap.yawP = pick(&mut rng, 0, 255) as u8;
            ap.maxYawRate = pick(&mut rng, 0, 255) as u8;
            ap.stickDeadband = pick(&mut rng, 0, 600) as u16;
            cfg.get_mut::<RcControlsConfig>().yaw_control_reversed = pick(&mut rng, 0, 1) as u8;
        }
        fc.set_config(&cfg);
        // Wie ein Neustart: yawKp neu aus der Einstellung, Regler zurückgesetzt.
        fc.call("autopilotInit");
        reset_c_yaw(&fc);
        let mut ap_cfg = *cfg.get::<AutopilotConfig>();
        let mut reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
        let mut ctrl = YawControl::new(&ap_cfg);

        // Rescue-Ziel auf beiden Seiten gleich setzen; C vergisst es über
        // `autopilotInit` nicht, ein frisches `YawControl` startet bei 0.
        let target = rng.f32_range(-720.0, 720.0);
        set_target_both(&fc, &mut ctrl, target);

        let mut yaw_ddeg = pick(&mut rng, 0, 3599) as i16;

        for step in 0..300u32 {
            let what = format!("Folge {seq}, Schritt {step}");

            // Gelegentlich die live gelesene Einstellung ändern (`maxYawRate` auch 0).
            // `yawP` wirkt erst über `autopilotInit` und bleibt in der Folge fest.
            if step % 11 == 10 {
                {
                    let ap = cfg.get_mut::<AutopilotConfig>();
                    ap.maxYawRate = pick(&mut rng, 0, 255) as u8;
                    ap.stickDeadband = pick(&mut rng, 0, 600) as u16;
                    cfg.get_mut::<RcControlsConfig>().yaw_control_reversed =
                        pick(&mut rng, 0, 1) as u8;
                }
                fc.set_config(&cfg);
                ap_cfg = *cfg.get::<AutopilotConfig>();
                reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
            }
            // Gelegentlich ein neues Rescue-Ziel, auch außerhalb 0..360°.
            if step % 13 == 12 {
                let target = rng.f32_range(-720.0, 720.0);
                set_target_both(&fc, &mut ctrl, target);
            }

            let mut sh = Shared::new();
            match pick(&mut rng, 0, 3) {
                0 => sh.set_mode(mode::MAG, true),
                1 => sh.set_mode(mode::POS_HOLD, true),
                2 => sh.set_mode(mode::GPS_RESCUE, true),
                _ => {}
            }
            if pick(&mut rng, 0, 9) < 7 {
                sh.arming_flags = arming::ARMED;
            }
            let heading_valid = pick(&mut rng, 0, 9) < 8;

            // Kurs wandert über 0/360°, gelegentlich über den ganzen i16-Bereich.
            yaw_ddeg = if step % 17 == 16 {
                pick(&mut rng, -32768, 32767) as i16
            } else {
                (i32::from(yaw_ddeg) + pick(&mut rng, -450, 450)).rem_euclid(3600) as i16
            };
            sh.attitude = [0, 0, yaw_ddeg];

            // Gierknüppel um die Deadband-Schwelle: genau darauf, knapp daneben, zufällig.
            let db = rc_us_span_to_norm(ap_cfg.stickDeadband as f32);
            sh.rc_command[YAW] = match pick(&mut rng, 0, 6) {
                0 => db,
                1 => -db,
                2 => db + 0.001,
                3 => db - 0.001,
                4 => -db + 0.001,
                5 => -db - 0.001,
                _ => rng.f32_range(-1.0, 1.0),
            };

            shared_to_c(&fc, &sh);
            set_heading_valid(&fc, heading_valid);

            if pick(&mut rng, 0, 1) == 0 {
                // Direkter Aufruf wie aus positionControl().
                let dt = rng.f32_range(0.0, 0.05);
                // SAFETY: Signatur aus autopilot_multirotor.c:808
                // (`updateYawControl(float, const positionEstimate3d_t *)`); der Schätzer
                // wird ohne Flugplan nicht gelesen.
                unsafe {
                    fc.func::<extern "C" fn(f32, *const c_void)>("updateYawControl")(dt, est)
                };
                ctrl.update(dt, &sh, &ap_cfg, reversed, heading_valid);
            } else {
                // TASK_MAGHOLD mit gemessener Taskzeit, auch 0 und negativ (Nennzeit).
                let measured = pick(&mut rng, -5_000, 60_000);
                set_interval(&fc, measured);
                // SAFETY: Signatur aus autopilot_multirotor.h
                // (`void updateHeadingHold(timeUs_t)`), das Argument bleibt ungenutzt.
                unsafe { fc.func::<extern "C" fn(u32)>("updateHeadingHold")(0) };
                let interval_us = task_interval_us(measured, HEADING_HOLD_NOMINAL_US);
                ctrl.heading_hold(interval_us, &sh, &ap_cfg, reversed, heading_valid);
            }
            compare_state(&fc, &ctrl, &sh, &what);
        }
    }
}

/// Kurswinkel genau 180° daneben: das Rescue-Ziel liegt dem Kurs genau gegenüber,
/// in beide Richtungen und über die 0/360°-Grenze hinweg. Der Fehler muss auf beiden
/// Seiten bitgleich aus `fmodf(error + 540, 360) - 180` hervorgehen, mit Anlauf rampe.
#[test]
fn opposite_heading_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    cfg.get_mut::<AutopilotConfig>().yawP = 200;
    cfg.get_mut::<AutopilotConfig>().maxYawRate = 255;
    let fc = boot(&cfg);
    fc.set_config(&cfg);
    fc.call("autopilotInit");
    reset_c_yaw(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let mut ctrl = YawControl::new(&ap_cfg);
    let mut rng = Rng::new(1561);
    // SAFETY: wie in `matches_c_over_sequences`.
    let est: *const c_void = fc.addr("position_estimator.c:estimate");

    for i in 0..200u32 {
        let what = format!("Gegenüber {i}");
        // Kurs in 0,1°; das Ziel genau 180° davor oder dahinter, in `f32` gerechnet
        // wie der Regler den Kurs liest: `attitude.values.yaw * 0.1f`.
        let yaw_ddeg = pick(&mut rng, 0, 3599) as i16;
        let heading = f32::from(yaw_ddeg) * 0.1;
        let target = if i % 2 == 0 {
            heading + 180.0
        } else {
            heading - 180.0
        };
        set_target_both(&fc, &mut ctrl, target);

        let mut sh = Shared::new();
        sh.set_mode(mode::GPS_RESCUE, true);
        sh.arming_flags = arming::ARMED;
        sh.attitude = [0, 0, yaw_ddeg];
        shared_to_c(&fc, &sh);
        set_heading_valid(&fc, true);

        let dt = rng.f32_range(0.001, 0.05);
        // SAFETY: wie in `matches_c_over_sequences`.
        unsafe { fc.func::<extern "C" fn(f32, *const c_void)>("updateYawControl")(dt, est) };
        ctrl.update(dt, &sh, &ap_cfg, false, true);
        compare_state(&fc, &ctrl, &sh, &what);
    }

    // Ankerfälle mit exakt darstellbaren Winkeln: Kurs 0°, Ziel ±180°.
    for target in [180.0f32, -180.0] {
        let what = format!("Anker Ziel {target}");
        set_target_both(&fc, &mut ctrl, target);
        let mut sh = Shared::new();
        sh.set_mode(mode::GPS_RESCUE, true);
        sh.arming_flags = arming::ARMED;
        sh.attitude = [0, 0, 0];
        shared_to_c(&fc, &sh);
        set_heading_valid(&fc, true);
        // SAFETY: wie in `matches_c_over_sequences`.
        unsafe { fc.func::<extern "C" fn(f32, *const c_void)>("updateYawControl")(0.25, est) };
        ctrl.update(0.25, &sh, &ap_cfg, false, true);
        compare_state(&fc, &ctrl, &sh, &what);
        // Fehler genau −180°: die Rate dreht mit vollem P-Anteil gegen den Uhrzeigersinn.
        assert!(
            ctrl.rate() < 0.0,
            "{what}: Rate muss negativ sein, ist {}",
            ctrl.rate()
        );
    }
}

/// `active` nach Wechsel der Betriebsart ohne neuen Durchlauf: `apYawActive` bleibt
/// stehen, aber `autopilotYawControlActive` folgt den Flags sofort, damit nach dem
/// Ausschalten keine veraltete Rate mehr einspeist wird.
#[test]
fn active_follows_mode_without_new_run() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    cfg.get_mut::<AutopilotConfig>().yawP = 100;
    cfg.get_mut::<AutopilotConfig>().maxYawRate = 200;
    let fc = boot(&cfg);
    fc.set_config(&cfg);
    fc.call("autopilotInit");
    reset_c_yaw(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let mut ctrl = YawControl::new(&ap_cfg);
    // SAFETY: wie in `matches_c_over_sequences`.
    let est: *const c_void = fc.addr("position_estimator.c:estimate");

    // Ein Durchlauf in MAG, scharf, mit gültigem Kurs: Regler aktiv.
    let mut sh = Shared::new();
    sh.set_mode(mode::MAG, true);
    sh.arming_flags = arming::ARMED;
    sh.attitude = [0, 0, 1234];
    shared_to_c(&fc, &sh);
    set_heading_valid(&fc, true);
    // SAFETY: wie in `matches_c_over_sequences`.
    unsafe { fc.func::<extern "C" fn(f32, *const c_void)>("updateYawControl")(0.01, est) };
    ctrl.update(0.01, &sh, &ap_cfg, false, true);
    compare_state(&fc, &ctrl, &sh, "MAG aktiv");
    assert!(ctrl.yaw_active, "MAG aktiv: apYawActive muss stehen");
    assert!(ctrl.active(&sh), "MAG aktiv: active muss wahr sein");

    // Betriebsart wechseln, OHNE neuen Durchlauf: nur die Flags schreiben.
    for (mask, expect) in [
        (0u16, false),
        (mode::POS_HOLD, true),
        (mode::GPS_RESCUE, true),
        (mode::MAG, true),
        (mode::ANGLE, false),
        (0, false),
    ] {
        let what = format!("nur Flags {mask:#06x}");
        let mut sh2 = sh.clone();
        sh2.flight_mode = mask;
        shared_to_c(&fc, &sh2);
        // apYawActive bleibt ohne Durchlauf stehen …
        assert_eq!(
            fc.read::<bool>("autopilot_multirotor.c:apYawActive"),
            ctrl.yaw_active,
            "{what}: apYawActive"
        );
        assert!(ctrl.yaw_active, "{what}: apYawActive muss noch stehen");
        // … aber autopilotYawControlActive folgt den Flags.
        // SAFETY: Signatur aus autopilot_multirotor.h.
        let c_active = unsafe { fc.func::<extern "C" fn() -> bool>("autopilotYawControlActive")() };
        assert_eq!(c_active, expect, "{what}: C autopilotYawControlActive");
        assert_eq!(ctrl.active(&sh2), expect, "{what}: Rust active");
        // Rate unverändert, kein neuer Durchlauf.
        assert_bits(
            &[fc.read::<f32>("autopilot_multirotor.c:apYawRateDps")],
            &[ctrl.rate()],
            &format!("{what}: apYawRateDps"),
        );
    }
}

/// `disable` gegen `autopilotDisableYawControl`: Rate, Anlauf und gültiger Haltekurs
/// sind weg, der gemerkte Winkel und das Rescue-Ziel bleiben. Nach dem Disable steuert
/// der Regler im Rescue-Modus noch auf das alte Ziel und die Anlauframpe startet neu.
#[test]
fn disable_matches_c() {
    let mut cfg = bf_oracle_fc::flight::test_config();
    {
        let ap = cfg.get_mut::<AutopilotConfig>();
        ap.yawP = 100;
        ap.maxYawRate = 255;
        ap.stickDeadband = 50;
    }
    let fc = boot(&cfg);
    fc.set_config(&cfg);
    fc.call("autopilotInit");
    reset_c_yaw(&fc);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let mut ctrl = YawControl::new(&ap_cfg);
    // SAFETY: wie in `matches_c_over_sequences`.
    let est: *const c_void = fc.addr("position_estimator.c:estimate");

    // Zustand aufbauen: erster Schritt erfasst den Haltekurs (10°), der zweite
    // dreht den Kopter auf 20°, ohne dass der Knüppel den Kurs nachführt.
    set_target_both(&fc, &mut ctrl, 42.0);
    let mut sh = Shared::new();
    sh.set_mode(mode::MAG, true);
    sh.arming_flags = arming::ARMED;
    set_heading_valid(&fc, true);
    for (yaw_ddeg, what) in [(100i16, "Schritt 1"), (200, "Schritt 2")] {
        sh.attitude = [0, 0, yaw_ddeg];
        shared_to_c(&fc, &sh);
        // SAFETY: wie in `matches_c_over_sequences`.
        unsafe { fc.func::<extern "C" fn(f32, *const c_void)>("updateYawControl")(0.5, est) };
        ctrl.update(0.5, &sh, &ap_cfg, false, true);
        compare_state(&fc, &ctrl, &sh, what);
    }
    assert!(
        ctrl.yaw_active && ctrl.hold_heading_valid,
        "vor disable: aktiv"
    );
    assert!(ctrl.rate() != 0.0, "vor disable: Rate ungleich 0");

    // Disable auf beiden Seiten.
    fc.call("autopilotDisableYawControl");
    ctrl.disable();
    compare_state(&fc, &ctrl, &sh, "disable");
    assert!(!ctrl.yaw_active, "disable: apYawActive weg");
    assert_eq!(ctrl.rate().to_bits(), 0.0f32.to_bits(), "disable: Rate weg");
    assert!(!ctrl.hold_heading_valid, "disable: Haltekurs ungültig");
    // Der gemerkte Winkel bleibt wie in C stehen (nur das Gültig-Flag wird gelöscht).
    assert_eq!(
        ctrl.hold_heading_deg.to_bits(),
        (f32::from(100i16) * 0.1).to_bits(),
        "disable: Winkel bleibt"
    );

    // Das Rescue-Ziel überlebt das Disable: Rescue-Modus, Kurs 0°, Ziel 42° voraus.
    let mut sh2 = Shared::new();
    sh2.set_mode(mode::GPS_RESCUE, true);
    sh2.arming_flags = arming::ARMED;
    sh2.attitude = [0, 0, 0];
    shared_to_c(&fc, &sh2);
    set_heading_valid(&fc, true);
    // SAFETY: wie in `matches_c_over_sequences`.
    unsafe { fc.func::<extern "C" fn(f32, *const c_void)>("updateYawControl")(0.5, est) };
    ctrl.update(0.5, &sh2, &ap_cfg, false, true);
    compare_state(&fc, &ctrl, &sh2, "nach disable, Rescue");
    // Ziel voraus (Rechtsdrehung) verlangt eine negative Rate; die Anlauframpe ist
    // nach dem Disable bei 0,5 statt bei 1,0.
    assert!(
        ctrl.rate() < 0.0,
        "nach disable: Rate muss negativ sein, ist {}",
        ctrl.rate()
    );
}
