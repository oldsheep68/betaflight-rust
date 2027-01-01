// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des ganzen GPS-Rescue-Ablaufs (`GpsRescue::update` gegen
//! `gpsRescueUpdate`, `src/main/flight/gps_rescue_multirotor.c:580`) über
//! simulierte Rettungen von Start bis Landung.
//!
//! Gemeinsamer Ablauf je 10 ms auf beiden Seiten: `Flight::step`, Eingaben
//! setzen, dann C `positionUpdate` → `gpsRescueUpdate` → `updatePosHold` und
//! Rust `Position::update` → `GpsRescue::update` → `PosHold::update`. Damit
//! der Kopter wirklich heimfliegt, steuert der Test die Welt aus den
//! C-Werten: `Flight::target_velocity` aus `targetVelocity` und
//! `intent.target_altitude_vel`, die Gier aus der Gierrate. Verglichen nach
//! jedem Schritt: Schätzer, gefilterte Höhe, Phase, Fehler, Sensor, `intent`,
//! Gas, `autopilotAngle`, Gierrate, `available`, `ok`, die Statics der
//! Überwachung und das Entschärfen.
//!
//! **Bitgleichheit und `libm::atan2f`.** Alles wird mit `assert_bits`
//! bitgleich verglichen — außer den drei Größen, die über `libm::atan2f` aus
//! der Schätzerposition entstehen (Kurs über Grund `target_heading_deg`,
//! `error_angle_deg` und daraus die Gierrate): Die C-libm und `libm` runden
//! `atan2f` auf rund 0,25 % der Eingaben um 1 ulp verschieden (in allen
//! Wertebereichen, siehe `libm_atan2f_within_tolerance`), und diese eine ulp
//! pflanzt sich über die exakt nachgebauten Rechnungen fort. Über einen
//! Vollablauf mit hunderttausenden Aufrufen ist ein bitweiser Vergleich
//! dieser drei Größen darum unmöglich; sie werden mit der in den
//! Portierungsregeln für `libm` erlaubten Abweichung verglichen (relativ
//! höchstens 1e-5 plus ein absoluter Anteil, der die ulp-Kette um null
//! abdeckt). Die Welt folgt dabei den C-Werten, darum läuft die Abweichung
//! nicht über die Simulation zurück und bleibt auf wenige ulp begrenzt.
//! Alles andere — einschließlich Phase und Fehler, deren Wechsel auf diesen
//! Werten beruhen — bleibt bitgleich.
//!
//! **Kurse.** Wie in `tests/pos_hold.rs` wandert die Gier nur über Kurse, an
//! denen `libm::sinf`/`cosf` bitgleich zur C-libm sind ([`safe_heading`]),
//! denn der Positionsregler dreht mit ihnen ins Körperframe.
//!
//! **Zyklen.** Jede Rettung startet frisch und auf beiden Seiten gleich: C
//! bekommt genulltes `rescueState` plus `gpsRescueInit` und die
//! Boot-Zustände der `static`-Variablen, Rust einen frischen `GpsRescue`;
//! der Schätzer wird wie `positionInit` auf beiden Seiten neu gestartet. Die
//! Regler (Höhe, Position, Gier) und `PosHold` laufen über die Rettungen
//! weiter, wie die C-Statics es tun.

mod common;

use bf_common::maths::{cos_approx, sin_approx};
use bf_common::vector::{Matrix33, Vector3};
use bf_config::gen_pg::{
    AutopilotConfig, FailsafeConfig, GpsRescueConfig, PosHoldConfig, PositionConfig,
    RcControlsConfig, RxConfig, PG_META,
};
use bf_flight::shared::{arming, disable, mode, Shared};
use bf_io::data::{arming_flag, sensors, state_flag};
use bf_nav::ap_altitude::{task_interval_us, AltInputs, AltitudeControl};
use bf_nav::ap_position::PositionControl;
use bf_nav::ap_yaw::YawControl;
use bf_nav::estimator::Position;
use bf_nav::input::{EAST, NORTH, UP};
use bf_nav::pos_hold::{PosHold, PosHoldInputs};
use bf_nav::rescue::{configured, GpsRescue};
use bf_nav::rescue_checks::Checks;
use bf_nav::rescue_state::{Controls, Failure, Phase, RescueInputs};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{
    assert_bits, assert_estimate, boot, c_estimate, c_rescue, pick, set_heading_valid,
    set_interval, set_rescue_inputs, shared_to_c, CRescue, CRescueIntent, CRescueSensor, Flight,
};

/// Sensoren wie `Scene::new`: Gyro, Acc, Baro, GPS, Rangefinder, optischer Fluss.
const BASE_SENSORS: u32 = sensors::GYRO
    | sensors::ACC
    | sensors::BARO
    | sensors::GPS
    | sensors::RANGEFINDER
    | sensors::OPTICALFLOW;
/// Schrittgrenze je Rettung: 90 s zu 10 ms.
const RESCUE_CAP: u32 = 9000;

extern "C" {
    fn atan2f(y: f32, x: f32) -> f32;
    fn sinf(x: f32) -> f32;
    fn cosf(x: f32) -> f32;
}

/// C: `updatePosHold(timeUs_t)` (`src/main/flight/pos_hold_multirotor.h`).
fn c_update_pos_hold(fc: &Fc, now_us: u32) {
    // SAFETY: Signatur aus pos_hold_multirotor.h, `timeUs_t` ist `uint32_t`.
    unsafe { fc.func::<extern "C" fn(u32)>("updatePosHold")(now_us) }
}

/// C-Funktion ohne Argument mit `bool`-Rückgabe.
fn c_flag(fc: &Fc, name: &str) -> bool {
    // SAFETY: Aufrufer nennt nur `bool f(void)` gemäß den Headern.
    unsafe { fc.func::<extern "C" fn() -> bool>(name)() }
}

/// C-Funktion ohne Argument mit `float`-Rückgabe.
fn c_f32(fc: &Fc, name: &str) -> f32 {
    // SAFETY: Aufrufer nennt nur `float f(void)` gemäß den Headern.
    unsafe { fc.func::<extern "C" fn() -> f32>(name)() }
}

/// C: `autopilotGetYawRate` (`src/main/flight/autopilot_multirotor.h`).
fn c_yaw_rate(fc: &Fc) -> f32 {
    c_f32(fc, "autopilotGetYawRate")
}

fn phase_of(v: u8) -> Phase {
    match v {
        0 => Phase::Idle,
        1 => Phase::Initialize,
        2 => Phase::AttainAlt,
        3 => Phase::PitchForward,
        4 => Phase::Rotate,
        5 => Phase::FlyHome,
        6 => Phase::Descent,
        7 => Phase::Landing,
        8 => Phase::EmergDescent,
        9 => Phase::DoNothing,
        _ => panic!("unbekannte Phase {v}"),
    }
}

/// Kurs in 0,1 Grad, an dem `libm::sinf`/`cosf` bitgleich zur C-libm sind;
/// wie in `tests/pos_hold.rs` (dort steht die Begründung).
#[allow(clippy::excessive_precision)] // Literal wie in C
fn safe_heading(mut yaw_ddeg: i16) -> i16 {
    loop {
        let rad = f32::from(yaw_ddeg) / 10.0 * 0.017_453_292;
        // SAFETY: C-Signaturen `float sinf(float)`/`float cosf(float)` aus der
        // System-libm, dieselbe Bibliothek, gegen die der Shim gelinkt ist.
        let safe = unsafe {
            libm::sinf(rad).to_bits() == sinf(rad).to_bits()
                && libm::cosf(rad).to_bits() == cosf(rad).to_bits()
        };
        if safe {
            return yaw_ddeg;
        }
        yaw_ddeg = (yaw_ddeg + 1).rem_euclid(3600);
    }
}

/// Vergleich mit der für `libm` erlaubten Abweichung (relativ höchstens
/// 1e-5) plus einem absoluten Anteil für Werte um null. Nur für die drei
/// Größen über `libm::atan2f` (siehe Dateikopf); alles andere vergleicht
/// [`assert_bits`] bitgleich.
fn assert_libm_close(c: f32, rust: f32, abs: f32, what: &str) {
    let tol = 1e-5 * c.abs().max(rust.abs()) + abs;
    assert!(
        (c - rust).abs() <= tol,
        "{what}: C {c}, Rust {rust}, Abstand {}, Toleranz {tol}",
        (c - rust).abs()
    );
}

/// C: `landing` (`src/main/flight/autopilot_multirotor.c:173`).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CLanding {
    target_altitude_cm: f32,
    last_request_us: u32,
    requested: bool,
}

/// `rxConfig()->mincheck`, wie C es nach dem Übertragen der Konfiguration sieht.
fn c_mincheck(fc: &Fc) -> u16 {
    let meta = PG_META
        .iter()
        .find(|m| m.name == "rxConfig")
        .expect("rxConfig in PG_META");
    let bytes = fc.pg(meta.pgn).expect("rxConfig in C");
    let off = core::mem::offset_of!(RxConfig, mincheck);
    u16::from_le_bytes([bytes[off], bytes[off + 1]])
}

/// `gpsConfig()->gps_set_home_point_once` setzen.
fn set_home_point_once(fc: &Fc, on: bool) {
    let base = fc.addr("gpsConfig_System").cast::<u8>();
    // SAFETY: `gps_set_home_point_once` ist das neunte Byte von `gpsConfig_t`
    // (`src/main/pg/gps.h:39`), hinter sieben `uint8_t`/`bool`.
    unsafe { *base.add(8) = u8::from(on) }
}

/// Genullter C-Zustand, wie `rescueState` vor `gpsRescueInit`.
fn zero_c_rescue() -> CRescue {
    CRescue {
        phase: 0,
        failure: 0,
        sensor: CRescueSensor {
            gps_healthy: 0,
            heading_ok: 0,
            new_gps_data: 0,
            xy_available: 0,
            heading_deg: 0.0,
            error_angle_deg: 0.0,
            distance_cm: 0.0,
            speed_cm_s: 0.0,
            velocity: [0.0; 2],
            position: [0.0; 2],
            altitude_cm: 0.0,
        },
        intent: CRescueIntent {
            max_altitude_cm: 0.0,
            return_altitude_cm: 0.0,
            target_altitude_cm: 0.0,
            target_altitude_vel: 0.0,
            descent_distance_cm: 0.0,
            seconds_failing: 0,
            landing_altitude_cm: 0.0,
            yaw_attenuator: 0.0,
            target_heading_deg: 0.0,
            xy_start_ramp_gain: 0.0,
            xy_start_ramp: 0.0,
            target_speed: 0.0,
            target_velocity: [0.0; 2],
            initial_climb_cm: 0.0,
        },
        is_available: 0,
        is_ok: 0,
    }
}

/// Die `static`-Variablen von `performSanityChecks` auf der C-Seite.
#[derive(Clone, Copy, Debug, Default)]
struct CCks {
    prev_altitude_cm: f32,
    prev_target_altitude_cm: f32,
    previous_distance_to_home_cm: f32,
    seconds_low_sats: i8,
    seconds_doing_nothing: i8,
    seconds_too_slow: i8,
    last_sanity_check: u32,
    one_second_passed: bool,
}

fn c_checks(fc: &Fc) -> CCks {
    CCks {
        prev_altitude_cm: fc.read("gps_rescue_multirotor.c:prevAltitudeCm"),
        prev_target_altitude_cm: fc.read("gps_rescue_multirotor.c:prevTargetAltitudeCm"),
        previous_distance_to_home_cm: fc.read("gps_rescue_multirotor.c:previousDistanceToHomeCm"),
        seconds_low_sats: fc.read("gps_rescue_multirotor.c:secondsLowSats"),
        seconds_doing_nothing: fc.read("gps_rescue_multirotor.c:secondsDoingNothing"),
        seconds_too_slow: fc.read("gps_rescue_multirotor.c:secondsTooSlow"),
        last_sanity_check: fc.read("gps_rescue_multirotor.c:lastSanityCheck"),
        one_second_passed: fc.read("gps_rescue_multirotor.c:oneSecondPassed"),
    }
}

fn set_c_checks(fc: &Fc, c: &CCks) {
    fc.write("gps_rescue_multirotor.c:prevAltitudeCm", c.prev_altitude_cm);
    fc.write(
        "gps_rescue_multirotor.c:prevTargetAltitudeCm",
        c.prev_target_altitude_cm,
    );
    fc.write(
        "gps_rescue_multirotor.c:previousDistanceToHomeCm",
        c.previous_distance_to_home_cm,
    );
    fc.write("gps_rescue_multirotor.c:secondsLowSats", c.seconds_low_sats);
    fc.write(
        "gps_rescue_multirotor.c:secondsDoingNothing",
        c.seconds_doing_nothing,
    );
    fc.write("gps_rescue_multirotor.c:secondsTooSlow", c.seconds_too_slow);
    fc.write(
        "gps_rescue_multirotor.c:lastSanityCheck",
        c.last_sanity_check,
    );
    fc.write(
        "gps_rescue_multirotor.c:oneSecondPassed",
        c.one_second_passed,
    );
}

fn cks_of(c: &Checks) -> CCks {
    CCks {
        prev_altitude_cm: c.prev_altitude_cm,
        prev_target_altitude_cm: c.prev_target_altitude_cm,
        previous_distance_to_home_cm: c.previous_distance_to_home_cm,
        seconds_low_sats: c.seconds_low_sats,
        seconds_doing_nothing: c.seconds_doing_nothing,
        seconds_too_slow: c.seconds_too_slow,
        last_sanity_check: c.last_sanity_check,
        one_second_passed: c.one_second_passed,
    }
}

fn assert_checks(c: &CCks, r: &Checks, what: &str) {
    assert_bits(
        &[
            c.prev_altitude_cm,
            c.prev_target_altitude_cm,
            c.previous_distance_to_home_cm,
        ],
        &[
            r.prev_altitude_cm,
            r.prev_target_altitude_cm,
            r.previous_distance_to_home_cm,
        ],
        what,
    );
    assert_eq!(
        c.seconds_low_sats, r.seconds_low_sats,
        "{what}: secondsLowSats"
    );
    assert_eq!(
        c.seconds_doing_nothing, r.seconds_doing_nothing,
        "{what}: secondsDoingNothing"
    );
    assert_eq!(
        c.seconds_too_slow, r.seconds_too_slow,
        "{what}: secondsTooSlow"
    );
    assert_eq!(
        c.last_sanity_check, r.last_sanity_check,
        "{what}: lastSanityCheck"
    );
    assert_eq!(
        c.one_second_passed, r.one_second_passed,
        "{what}: oneSecondPassed"
    );
}

/// Vom Szenario gesetzte Eingaben, die nicht in `Scene::raw` stehen.
#[derive(Clone, Copy)]
struct Flags {
    /// C: `imuIsHeadingValid()`
    heading_valid: bool,
    /// C: `gpsIsHealthy()`
    gps_healthy: bool,
    /// C: `crashRecoveryModeActive()`
    crash: bool,
    /// C: `isRxReceivingSignal()`
    rx_receiving: bool,
}

/// Alles gesund: Kurs gültig, GPS gesund, kein Absturz, Empfang da.
const HEALTHY: Flags = Flags {
    heading_valid: true,
    gps_healthy: true,
    crash: false,
    rx_receiving: true,
};

/// Ergebnis eines Schritts für die Szenario-Logik.
struct Report {
    phase: Phase,
    disarm: bool,
}

/// C-Seite und Rust-Seite mit gleichen Reglern und gleichem Schätzer.
struct Rig {
    fc: Fc,
    ap_cfg: AutopilotConfig,
    pos_cfg: PositionConfig,
    hold_cfg: PosHoldConfig,
    mincheck: u16,
    yaw_reversed: bool,
    /// Rettungskonfiguration des laufenden Zyklus (in C unter
    /// `gpsRescueConfig_System`).
    res_cfg: GpsRescueConfig,
    alt: AltitudeControl,
    pos_ctl: PositionControl,
    yaw: YawControl,
    pos_hold: PosHold,
    /// Schätzer; wird je Zyklus wie `positionInit` neu gestartet.
    pos: Position,
    /// Rettungsablauf; wird je Zyklus frisch gestartet.
    rescue: GpsRescue,
    /// Gier in 0,1 Grad, auf die die simulierte Lage folgt.
    yaw_acc: f32,
    /// Letzte Gierrate von C in Grad/s.
    c_rate: f32,
}

/// Boot mit fester Autopilot-Einstellung; das Ritual aus `tests/rescue_state.rs`
/// bringt die C-Statics auf den Stand frischer Rust-Regler.
fn make_rig() -> Rig {
    let mut cfg = bf_oracle_fc::flight::test_config();
    {
        let ap = cfg.get_mut::<AutopilotConfig>();
        ap.landingAltitudeM = 5;
        ap.hoverThrottle = 0;
        ap.throttleMin = 1000;
        ap.throttleMax = 2000;
        ap.altitudeP = 60;
        ap.altitudeI = 20;
        ap.altitudeD = 30;
        ap.altitudeA = 10;
        ap.altitudeF = 40;
        ap.positionP = 100;
        ap.positionI = 50;
        ap.positionD = 80;
        ap.positionA = 40;
        ap.positionF = 60;
        ap.positionCutoff = 30;
        ap.stopThreshold = 50;
        ap.maxAngle = 45;
        ap.velocityDragCoeff = 100;
        ap.maxVelocity = 1000;
        ap.stickDeadband = 50;
        ap.yawP = 100;
        ap.maxYawRate = 200;
    }
    cfg.get_mut::<RcControlsConfig>().yaw_control_reversed = 0;
    cfg.get_mut::<RxConfig>().mincheck = 1100;
    let fc = boot(&cfg);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    let pos_cfg = *cfg.get::<PositionConfig>();
    let hold_cfg = *cfg.get::<PosHoldConfig>();
    let mincheck = c_mincheck(&fc);
    let yaw_reversed = cfg.get::<RcControlsConfig>().yaw_control_reversed != 0;
    // Was ein frischer Rust-Regler bei 0 hat, die Initialisierung in C aber
    // stehen lässt, explizit gleichziehen (Ritual wie in `tests/rescue_state.rs`).
    fc.call("autopilotInit");
    fc.call("resetAltitudeControl");
    fc.call("autopilotClearAltHoldHoverThrottle");
    fc.write("autopilot_multirotor.c:landing", CLanding::default());
    fc.write("autopilot_multirotor.c:altHoldCapturedHoverPwm", 0u16);
    fc.write("autopilot_multirotor.c:targetVelocity", [0.0f32; 2]);
    fc.write("autopilot_multirotor.c:previousTargetVelocity", [0.0f32; 2]);
    fc.write("autopilot_multirotor.c:abortNavRequested", false);
    fc.write("autopilot_multirotor.c:headingRecovery", false);
    fc.write("autopilot_multirotor.c:headingRecoveryPitchDeg", 0.0f32);
    fc.write("autopilot_multirotor.c:isPositionHeld", false);
    fc.write("autopilotAngle", [0.0f32; 2]);
    fc.write("autopilot_multirotor.c:apExternalYawTargetDeg", 0.0f32);
    fc.write("autopilot_multirotor.c:apYawHoldHeadingDeg", 0.0f32);
    fc.write("autopilot_multirotor.c:apYawRateDps", 0.0f32);
    fc.write("autopilot_multirotor.c:apYawActive", false);
    fc.write("autopilot_multirotor.c:apYawAttenuator", 0.0f32);
    fc.write("autopilot_multirotor.c:apYawHoldHeadingValid", false);
    set_home_point_once(&fc, false);
    let res_cfg = directed_config();
    // Wie das übrige Ritual: die C-Seite auf den Stand des frischen Rust-
    // `GpsRescue` bringen (Rettungszustand, Konfiguration, Statics), sonst
    // vergliche der erste Schritt noch C-Boot-Defaults gegen Rust.
    reset_rescue_c(&fc, &res_cfg);
    let mut yaw = YawControl::new(&ap_cfg);
    yaw.disable();
    Rig {
        fc,
        ap_cfg,
        pos_cfg,
        hold_cfg,
        mincheck,
        yaw_reversed,
        res_cfg,
        alt: AltitudeControl::new(&ap_cfg),
        pos_ctl: PositionControl::new(&ap_cfg),
        yaw,
        pos_hold: PosHold::new(&hold_cfg),
        pos: Position::new(&pos_cfg, false),
        rescue: GpsRescue::new(&res_cfg, &ap_cfg),
        yaw_acc: 0.0,
        c_rate: 0.0,
    }
}

/// C-Rettungszustand frisch wie Boot: genullt, dann `gpsRescueInit`, dazu die
/// Boot-Zustände der `static`-Variablen.
fn reset_rescue_c(fc: &Fc, cfg: &GpsRescueConfig) {
    fc.write("gpsRescueConfig_System", *cfg);
    fc.write("rescueState", zero_c_rescue());
    fc.call("gpsRescueInit");
    set_c_checks(fc, &cks_of(&Checks::new()));
    fc.write("gps_rescue_multirotor.c:returnAltitudeLow", true);
}

/// Alles nach einem Schritt vergleichen. Bitgleich, außer den drei Größen
/// über `libm::atan2f` (siehe Dateikopf und [`assert_libm_close`]).
fn compare_step(rig: &Rig, f: &Flight, sh: &Shared, disarm: bool, what: &str) {
    let fc = &rig.fc;
    let c = c_rescue(fc);
    let r = &rig.rescue.state;

    // Schätzer und gefilterte Höhe.
    assert_estimate(&c_estimate(fc), rig.pos.estimate(), what);
    assert_bits(
        &[c_f32(fc, "getAltitudeCm")],
        &[rig.pos.altitude_cm()],
        &format!("{what}: getAltitudeCm"),
    );

    // Phase und Fehler.
    assert_eq!(c.phase, r.phase as u8, "{what}: Phase");
    assert_eq!(c.failure, r.failure as u8, "{what}: Failure");

    // Sensor.
    assert_eq!(
        c.sensor.gps_healthy != 0,
        r.sensor.gps_healthy,
        "{what}: gpsHealthy"
    );
    assert_eq!(
        c.sensor.heading_ok != 0,
        r.sensor.heading_ok,
        "{what}: isHeadingOK"
    );
    assert_eq!(
        c.sensor.xy_available != 0,
        r.sensor.xy_available,
        "{what}: positionXYAvailable"
    );
    assert_bits(
        &[
            c.sensor.heading_deg,
            c.sensor.distance_cm,
            c.sensor.position[EAST],
            c.sensor.position[NORTH],
            c.sensor.altitude_cm,
        ],
        &[
            r.sensor.heading_deg,
            r.sensor.distance_cm,
            r.sensor.position[EAST],
            r.sensor.position[NORTH],
            r.sensor.altitude_cm,
        ],
        &format!("{what}: Sensor"),
    );
    assert_libm_close(
        c.sensor.error_angle_deg,
        r.sensor.error_angle_deg,
        1e-3,
        &format!("{what}: errorAngleDeg"),
    );

    // Intent: alles bitgleich außer dem Kurs aus `atan2f`.
    assert_eq!(
        c.intent.seconds_failing, r.intent.seconds_failing,
        "{what}: secondsFailing"
    );
    assert_bits(
        &[
            c.intent.max_altitude_cm,
            c.intent.return_altitude_cm,
            c.intent.target_altitude_cm,
            c.intent.target_altitude_vel,
            c.intent.descent_distance_cm,
            c.intent.landing_altitude_cm,
            c.intent.yaw_attenuator,
            c.intent.xy_start_ramp_gain,
            c.intent.xy_start_ramp,
            c.intent.target_speed,
            c.intent.initial_climb_cm,
        ],
        &[
            r.intent.max_altitude_cm,
            r.intent.return_altitude_cm,
            r.intent.target_altitude_cm,
            r.intent.target_altitude_vel,
            r.intent.descent_distance_cm,
            r.intent.landing_altitude_cm,
            r.intent.yaw_attenuator,
            r.intent.xy_start_ramp_gain,
            r.intent.xy_start_ramp,
            r.intent.target_speed,
            r.intent.initial_climb_cm,
        ],
        &format!("{what}: Intent"),
    );
    assert_libm_close(
        c.intent.target_heading_deg,
        r.intent.target_heading_deg,
        1e-3,
        &format!("{what}: targetHeadingDeg"),
    );

    // Verfügbarkeit und OK, auch über die Zugriffsfunktionen.
    assert_eq!(c.is_available != 0, r.available, "{what}: isAvailable");
    assert_eq!(c.is_ok != 0, r.ok, "{what}: isOK");
    assert_eq!(
        c_flag(fc, "gpsRescueIsAvailable"),
        rig.rescue.available(),
        "{what}: gpsRescueIsAvailable"
    );
    assert_eq!(
        c_flag(fc, "gpsRescueIsHeadingOK"),
        rig.rescue.heading_ok(),
        "{what}: gpsRescueIsHeadingOK"
    );
    assert_eq!(
        c_flag(fc, "gpsRescueIsOK"),
        rig.rescue.ok(),
        "{what}: gpsRescueIsOK"
    );
    assert_bits(
        &[c_f32(fc, "gpsRescueGetMaxAltitudeCm")],
        &[rig.rescue.max_altitude_cm()],
        &format!("{what}: gpsRescueGetMaxAltitudeCm"),
    );

    // Gas und Winkel.
    assert_bits(
        &[
            fc.read::<f32>("autopilot_multirotor.c:throttleOut"),
            fc.read::<f32>("autopilot_multirotor.c:altitudeI"),
        ],
        &[rig.alt.throttle(), rig.alt.altitude_i],
        &format!("{what}: Gas"),
    );
    assert_bits(
        &fc.read::<[f32; 2]>("autopilotAngle"),
        &rig.pos_ctl.angle(),
        &format!("{what}: autopilotAngle"),
    );

    // Gier: Rate mit libm-Toleranz, Flags bitgleich.
    assert_libm_close(
        c_yaw_rate(fc),
        rig.yaw.rate(),
        5e-3,
        &format!("{what}: Gierrate"),
    );
    assert_eq!(
        fc.read::<bool>("autopilot_multirotor.c:apYawActive"),
        rig.yaw.yaw_active,
        "{what}: apYawActive"
    );
    assert_eq!(
        fc.read::<bool>("autopilot_multirotor.c:headingRecovery"),
        rig.pos_ctl.pitch_forward(),
        "{what}: headingRecovery"
    );

    // Statics der Überwachung.
    assert_checks(&c_checks(fc), &rig.rescue.checks, what);

    // Entschärfen: C hat ARMED gelöscht und ARM_SWITCH gesetzt; der Aufrufer
    // (hier der Test) hat dasselbe an `sh` getan.
    if f.scene.raw.arming_flags & arming_flag::ARMED != 0 {
        assert_eq!(
            fc.read::<u8>("armingFlags") & arming_flag::ARMED == 0,
            disarm,
            "{what}: entschärft"
        );
    }
    assert_eq!(
        fc.read::<u32>("runtime_config.c:armingDisableFlags") & disable::ARM_SWITCH != 0,
        sh.arming_disabled & disable::ARM_SWITCH != 0,
        "{what}: ARMING_DISABLED_ARM_SWITCH"
    );
}

/// Ein Schritt zu 10 ms auf beiden Seiten mit gleichem Ablauf und anschließendem
/// Vergleich; danach folgt die Welt den C-Werten. `flags` und die Felder von
/// `f.scene.raw` (Sensoren, Flags, Betriebsart, Schärfe) stellt der Aufrufer
/// vorher ein.
fn step_once(rig: &mut Rig, f: &mut Flight, rng: &mut Rng, flags: &Flags, what: &str) -> Report {
    // Die Beschleunigung, mit der `Flight::step` gleich rechnet: aus Ziel- und
    // Istgeschwindigkeit vor dem Schritt, auf ±600 cm/s² begrenzt.
    let v_prev = f.velocity;
    let tv = f.target_velocity;
    f.step(rng);
    // Szenario-Änderungen an `raw` seit dem letzten `sync` nachziehen.
    f.scene.sync();

    // Die Gier folgt der Gierrate des letzten Schritts (von C), gerastet auf
    // bitweise sichere Kurse (siehe Dateikopf). Die Rate ist wie am Gyro
    // CCW-positiv, der Kurs CW-positiv (autopilot_multirotor.c:899), darum
    // zieht die Rate den Kurs ab. 10 ms bei Grad/s sind rate/10 in 0,1 Grad.
    rig.yaw_acc -= rig.c_rate * 0.1;
    let snapped = safe_heading((rig.yaw_acc as i32).rem_euclid(3600) as i16);
    f.scene.set_attitude(0, 0, snapped);
    rig.yaw_acc = f32::from(snapped);

    // `Flight::step` schreibt die Beschleunigung für Kurs 0 in Körperachsen.
    // Mit gedrehter Gier wird sie hier ins aktuelle Körperframe gedreht, damit
    // der Schätzer dieselbe ENU-Beschleunigung sieht wie die wirkliche
    // Bewegung. `linear_accel_enu` rechnet `ef = rMat * acc / 2048` und daraus
    // Ost = −ef.y·g, Nord = ef.x·g, Oben = (ef.z−1)·g; umgekehrt ergibt sich
    // das Körperframe über die Transponierte.
    const GRAVITY: f32 = 980.665;
    let accel = [
        (tv[0] - v_prev[0]).clamp(-600.0, 600.0),
        (tv[1] - v_prev[1]).clamp(-600.0, 600.0),
        (tv[2] - v_prev[2]).clamp(-600.0, 600.0),
    ];
    let ef = Vector3 {
        x: accel[1] / GRAVITY,
        y: -accel[0] / GRAVITY,
        z: 1.0 + accel[2] / GRAVITY,
    };
    let rm = &f.scene.raw.r_mat;
    let m = Matrix33 {
        m: [
            [rm[0], rm[1], rm[2]],
            [rm[3], rm[4], rm[5]],
            [rm[6], rm[7], rm[8]],
        ],
    };
    let body = m.trn_mul_vec(&ef).scale(2048.0);
    let noise = |_rng: &mut Rng| 0.0; // TEMP: exakte Prüfung der Drehung
    f.scene.raw.acc = [
        body.x + noise(rng),
        body.y + noise(rng),
        body.z + noise(rng),
    ];
    // Kontrolle der Drehung: der Schätzer muss die gewollte ENU-Beschleunigung
    // sehen, bis auf das Rauschen (±20/2048 g ≈ ±9,6 cm/s² je Achse).
    let seen = f.scene.accel();
    for (axis, (have, want)) in [seen.x, seen.y, seen.z]
        .iter()
        .zip(accel.iter())
        .enumerate()
    {
        assert!(
            (have - want).abs() <= 0.01, // TEMP: exakte Prüfung ohne Rauschen
            "{what}: ENU-Beschleunigung Achse {axis}: gesehen {have}, gewollt {want}"
        );
    }

    // Wie die Beschleunigung steht auch der optische Fluss im Körperframe:
    // `Flight::step` schreibt die Raten für Kurs 0, der Schätzer dreht sie
    // mit dem Kurs nach ENU (`feedOpticalFlowMeasurements`,
    // `src/main/flight/position_estimator.c:1165`). Der Test dreht sie hier
    // mit demselben Kurs ins Körperframe zurück — nur in den Takten, in denen
    // `Flight::step` den Fluss erneuert (50 Hz); dazwischen hält der Sensor
    // sein letztes Sample wie echte Hardware. Die Umkehrung der Drehung des
    // Schätzers: rechts = r0·cos + r1·sin, vorn = r1·cos − r0·sin.
    if (f.scene.now_us / 10_000).is_multiple_of(2) {
        // C: `DECIDEGREES_TO_RADIANS` (`src/main/common/maths.h:43`)
        #[allow(clippy::excessive_precision)] // Literal wie in C
        let yaw_rad = f32::from(snapped) / 10.0 * 0.017_453_292;
        let sin_yaw = sin_approx(yaw_rad);
        let cos_yaw = cos_approx(yaw_rad);
        let rates = f.scene.raw.flow_rates;
        f.scene.raw.flow_rates = [
            rates[0] * cos_yaw + rates[1] * sin_yaw,
            rates[1] * cos_yaw - rates[0] * sin_yaw,
        ];
    }

    // Eingaben für beide Seiten; Knüppel neutral.
    let inputs = f.scene.inputs();
    let mut sh = Shared::new();
    f.scene.write_shared(&mut sh);
    sh.rc_deflection_abs = [0.0; 3];
    sh.setpoint = [0.0; 3];
    sh.rc_command = [0.0; 4];
    sh.max_rc_rate = [500.0; 3];
    sh.rx_receiving = flags.rx_receiving;

    // C-Seite: Messwerte, dann Knüppel und Flags (`shared_to_c` muss nach
    // `write_c` laufen), dann die drei Tasks in der Reihenfolge des Tests.
    f.scene.write_c(&rig.fc);
    shared_to_c(&rig.fc, &sh);
    set_heading_valid(&rig.fc, flags.heading_valid);
    set_rescue_inputs(&rig.fc, flags.gps_healthy, flags.crash);
    set_interval(&rig.fc, 10_000);
    rig.fc.call("positionUpdate");
    rig.fc.call("gpsRescueUpdate");
    c_update_pos_hold(&rig.fc, f.scene.now_us);

    // Rust-Seite: dieselbe Folge mit denselben Eingaben.
    rig.pos.update(&inputs, &sh, &rig.pos_cfg, &rig.hold_cfg);
    let disarm = {
        let inp = RescueInputs {
            alt: AltInputs {
                now_us: f.scene.now_us,
                est: rig.pos.estimate(),
                cos_tilt: f.scene.raw.r_mat[8],
                cfg: &rig.ap_cfg,
                mincheck: rig.mincheck,
            },
            sh: &sh,
            cfg: &rig.res_cfg,
            filtered_altitude_cm: rig.pos.altitude_cm(),
            gps_healthy: flags.gps_healthy,
            heading_valid: flags.heading_valid,
            gps_fix: f.scene.gps_fix(),
            gps_fix_home: f.scene.raw.state_flags & state_flag::GPS_FIX_HOME != 0,
            num_sat: f.scene.raw.num_sat,
            crash_recovery: flags.crash,
            home_point_once: false,
        };
        let mut ctl = Controls {
            alt: &mut rig.alt,
            pos: &mut rig.pos_ctl,
            yaw: &mut rig.yaw,
        };
        rig.rescue.update(&inp, &mut ctl)
    };
    if disarm {
        // Der Aufrufer führt aus, was C in `rescueDisarmNow` selbst tut;
        // `updatePosHold` sieht das bei C schon im selben Schritt.
        sh.arming_flags &= !arming::ARMED;
        sh.arming_disabled |= disable::ARM_SWITCH;
    }
    let hold_inp = PosHoldInputs {
        nav: inputs,
        sh: &sh,
        ap: &rig.ap_cfg,
        cfg: &rig.hold_cfg,
        interval_us: task_interval_us(10_000, 10_000),
        yaw_reversed: rig.yaw_reversed,
        heading_valid: flags.heading_valid,
        flow_present: f.scene.has(sensors::OPTICALFLOW),
    };
    rig.pos_hold
        .update(&hold_inp, &mut rig.pos, &mut rig.pos_ctl, &mut rig.yaw);

    compare_step(rig, f, &sh, disarm, what);

    // Die Welt folgt den C-Werten (bis auf die libm-Toleranz bitgleich mit
    // Rust). Nur bei eingeschalteter Rettung — sonst kommandiert der Test.
    let c = c_rescue(&rig.fc);
    if f.scene.raw.flight_mode & mode::GPS_RESCUE != 0 {
        let c_tv: [f32; 2] = rig.fc.read("autopilot_multirotor.c:targetVelocity");
        f.target_velocity = [c_tv[0], c_tv[1], c.intent.target_altitude_vel];
    }
    rig.c_rate = c_yaw_rate(&rig.fc);

    Report {
        phase: phase_of(c.phase),
        disarm,
    }
}

/// Anflug-Versuche, bevor [`fly_to_and_stop`] aufgibt.
const ANFLUG_VERSUCHE: u32 = 12;
/// Ankunftstoleranz je Achse in cm. Innerhalb davon capturet der Schätzer
/// seinen Ursprung beim Schärfen genau genug am Testrahmen, dass die
/// Szenario-Angaben (Entfernung von Heimat, Starthöhe) und der
/// Einpendel-Vergleich in [`fly_to`] stimmen.
const ANKUNFT_CM: f32 = 10.0;

/// Zum Punkt fliegen und dort zur Ruhe kommen (Betriebsart aus, der Test
/// kommandiert aus der wahren Position). Weit weg bremst der Anflug mit der
/// Kurve `0,5·sqrt(1200·dist)` — `Flight::step` begrenzt die Beschleunigung
/// auf ±600 cm/s², die Kurve ist die halbe Bremsstrecke dazu —, unter 400 cm
/// homt er proportional (`t = 0,5·d`, gedämpft mit ζ ≈ 0,707, damit er nicht
/// überschwingt). Ist er auf 5 cm herangekommen und langsam, bremst der Test
/// auf Zielgeschwindigkeit null und prüft die Position. Überschwingt er
/// trotzdem, fliegt er den Punkt noch einmal an; die Wiederholung ist das
/// Sicherheitsnetz, im Regelfall reicht ein Versuch.
fn fly_to_and_stop(rig: &mut Rig, f: &mut Flight, rng: &mut Rng, target: [f32; 3], what: &str) {
    for versuch in 0..ANFLUG_VERSUCHE {
        for step in 0..9000u32 {
            let d = [
                target[0] - f.position[0],
                target[1] - f.position[1],
                target[2] - f.position[2],
            ];
            let dist = libm::sqrtf(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
            let v = f.velocity;
            let speed = libm::sqrtf(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
            if dist < 5.0 && speed < 10.0 {
                break;
            }
            let t = if dist > 400.0 {
                let speed = libm::fminf(
                    libm::fminf(dist * 2.0, 1500.0),
                    0.5 * libm::sqrtf(1200.0 * dist),
                );
                [
                    d[0] / dist * speed,
                    d[1] / dist * speed,
                    d[2] / dist * speed,
                ]
            } else {
                [0.5 * d[0], 0.5 * d[1], 0.5 * d[2]]
            };
            f.target_velocity = t;
            step_once(
                rig,
                f,
                rng,
                &HEALTHY,
                &format!("{what}: anflug {versuch}.{step}"),
            );
        }
        // Bremsen bis zum Stillstand.
        f.target_velocity = [0.0; 3];
        for step in 0..600u32 {
            step_once(
                rig,
                f,
                rng,
                &HEALTHY,
                &format!("{what}: bremsen {versuch}.{step}"),
            );
            let v = f.velocity;
            if v[0].abs() < 1.0 && v[1].abs() < 1.0 && v[2].abs() < 1.0 {
                break;
            }
        }
        let p = f.position;
        if (p[0] - target[0]).abs() < ANKUNFT_CM
            && (p[1] - target[1]).abs() < ANKUNFT_CM
            && (p[2] - target[2]).abs() < ANKUNFT_CM
        {
            return;
        }
    }
    panic!(
        "{what}: nicht bei {target:?} zur Ruhe gekommen, steht bei {:?} mit {:?}",
        f.position, f.velocity
    );
}

/// Zum Testursprung zurückfliegen (Betriebsart aus, entschärft, der Test
/// kommandiert aus der wahren Position). Der Schätzer capturet seinen
/// Ursprung beim Schärfen neu (`positionEstimatorInit` löscht ihn, die
/// erste XY-Fusion setzt ihn auf die aktuelle GPS-Position); nur am
/// Ursprung stimmen sein Rahmen und der Testrahmen überein. Darauf bauen
/// alle Szenario-Angaben auf (Entfernung von Heimat, Starthöhe, Landehöhe)
/// und der Einpendel-Vergleich in [`fly_to`].
fn return_to_origin(rig: &mut Rig, f: &mut Flight, rng: &mut Rng, what: &str) {
    fly_to_and_stop(rig, f, rng, [0.0, 0.0, 0.0], &format!("{what}: zurück"));
}

/// Neuer Rettungszyklus: beide Seiten frisch und gleich (Rettungszustand und
/// Schätzer), dann scharf schalten und warten, bis die Schätzung gültig am
/// Ursprung steht. Vorher fliegt der Kopter zum Testursprung zurück, damit
/// Schätzer- und Testrahmen übereinstimmen (siehe [`return_to_origin`]).
fn begin_cycle(rig: &mut Rig, f: &mut Flight, rng: &mut Rng, cfg: &GpsRescueConfig, what: &str) {
    f.scene.raw.arming_flags = 0;
    f.scene.raw.flight_mode = 0;
    f.scene.raw.sensors = BASE_SENSORS;
    f.scene.raw.state_flags =
        state_flag::GPS_FIX | state_flag::GPS_FIX_HOME | state_flag::GPS_FIX_EVER;
    f.scene.raw.num_sat = 12;
    rig.c_rate = 0.0;

    // Zurück zum Ursprung, damit der beim Schärfen neu capturete Ursprung des
    // Schätzers mit dem Testrahmen zusammenfällt.
    return_to_origin(rig, f, rng, what);

    f.velocity = [0.0; 3];
    f.target_velocity = [0.0; 3];

    // Rettung frisch auf beiden Seiten.
    rig.res_cfg = *cfg;
    reset_rescue_c(&rig.fc, cfg);
    rig.rescue = GpsRescue::new(cfg, &rig.ap_cfg);

    // Schätzer frisch wie `positionInit`; die Lage steht vorher in C, damit
    // `wasArmed` auf beiden Seiten vom selben Scharfschalter steht.
    f.scene.write_c(&rig.fc);
    rig.fc.call("positionInit");
    rig.pos = Position::new(&rig.pos_cfg, false);

    // Scharf schalten und warten, bis die Schätzung gültig am Ursprung steht.
    f.scene.raw.arming_flags = arming_flag::ARMED;
    let mut ok = false;
    for step in 0..600 {
        step_once(rig, f, rng, &HEALTHY, &format!("{what}: scharf {step}"));
        let e = rig.pos.estimate();
        if e.valid_xy
            && e.valid_z
            && e.position[EAST].abs() < 150.0
            && e.position[NORTH].abs() < 150.0
        {
            ok = true;
            break;
        }
    }
    assert!(ok, "{what}: Schätzung wurde am Ursprung nicht gültig");
}

/// Zum Startpunkt fliegen (Betriebsart aus, der Test kommandiert), dort zur
/// Ruhe kommen und warten, bis die Schätzung der wirklichen Position folgt.
fn fly_to(rig: &mut Rig, f: &mut Flight, rng: &mut Rng, target: [f32; 3], what: &str) {
    fly_to_and_stop(rig, f, rng, target, &format!("{what}: hinflug"));
    // Einpendeln: der Schätzer muss der wahren Position folgen. Sein Rahmen
    // steht durch [`return_to_origin`] auf dem Testrahmen, darum misst der
    // Vergleich hier die Tracking-Güte, nicht einen Rahmenversatz.
    let mut ok = false;
    for step in 0..900 {
        step_once(rig, f, rng, &HEALTHY, &format!("{what}: einpendeln {step}"));
        let e = rig.pos.estimate();
        if e.valid_xy
            && e.valid_z
            && (e.position[EAST] - f.position[0]).abs() < 150.0
            && (e.position[NORTH] - f.position[1]).abs() < 150.0
            && (e.position[UP] - f.position[2]).abs() < 300.0
        {
            ok = true;
            break;
        }
    }
    assert!(ok, "{what}: Schätzung pendelt nicht auf die Position ein");
}

/// Schritte laufen lassen, bis die gemeldete Phase `target` erreicht ist.
/// Liefert `false` bei Schrittgrenze oder Entschärfen.
fn run_until_phase(
    rig: &mut Rig,
    f: &mut Flight,
    rng: &mut Rng,
    flags: &Flags,
    target: Phase,
    cap: u32,
    what: &str,
) -> bool {
    for step in 0..cap {
        let rep = step_once(rig, f, rng, flags, &format!("{what}: warte {step}"));
        if rep.phase == target {
            return true;
        }
        if rep.disarm {
            return false;
        }
    }
    false
}

/// Rettungskonfiguration für die gerichteten Szenarien: feste Rückkehrhöhe
/// 60 m, Steigen 8 m/s, Heimflug 12 m/s, Sinkdistance 50 m, Sinken 2 m/s.
fn directed_config() -> GpsRescueConfig {
    GpsRescueConfig {
        minStartDistM: 20,
        altitudeMode: 1, // GPS_RESCUE_ALT_MODE_FIXED
        _pad3: [0],
        initialClimbM: 20,
        ascendRate: 800,
        returnAltitudeM: 60,
        groundSpeedCmS: 1200,
        descentDistanceM: 50,
        descendRate: 200,
        sanityChecks: 0,
        minSats: 8,
        allowArmingWithoutFix: 0,
        _pad19: [0],
    }
}

/// Zufällige Rettungskonfiguration für die 60 Rettungen. Die Raten bleiben
/// dabei in Bereichen, in denen eine Rettung von Start bis Landung durchführbar
/// ist (steigen, heimfliegen, sinken jeweils mit positiver Rate).
fn random_rescue_config(rng: &mut Rng) -> GpsRescueConfig {
    GpsRescueConfig {
        minStartDistM: pick(rng, 5, 50) as u16,
        altitudeMode: pick(rng, 0, 2) as u8,
        _pad3: [0],
        initialClimbM: pick(rng, 10, 40) as u16,
        ascendRate: pick(rng, 500, 1500) as u16,
        returnAltitudeM: pick(rng, 30, 100) as u16,
        groundSpeedCmS: pick(rng, 1000, 2500) as u16,
        descentDistanceM: pick(rng, 30, 80) as u16,
        descendRate: pick(rng, 100, 300) as u16,
        sanityChecks: pick(rng, 0, 2) as u8,
        minSats: pick(rng, 5, 15) as u8,
        allowArmingWithoutFix: pick(rng, 0, 1) as u8,
        _pad19: [0],
    }
}

/// `libm::atan2f` gegen das C-`atan2f`: bitweise Gleichheit gilt nicht
/// überall (siehe Dateikopf), die Portierungsregeln erlauben relativ höchstens
/// 1e-5. Gezählt wird, wie oft sie bitweise verschieden sind und wie oft die
/// Abweichung die Umrechnung in Grad überlebt — genau diese Werte schließt der
/// bitgleiche Vergleich aus.
#[test]
fn libm_atan2f_within_tolerance() {
    let mut rng = Rng::new(1564);
    let mut mismatches = 0u32;
    let mut in_degrees = 0u32;
    for _ in 0..100_000 {
        let y = rng.f32_range(-30_000.0, 30_000.0);
        let x = rng.f32_range(-30_000.0, 30_000.0);
        let rust = libm::atan2f(y, x);
        // SAFETY: C-Signatur `float atan2f(float, float)` aus der System-libm,
        // dieselbe Bibliothek, gegen die der Shim gelinkt ist.
        let c = unsafe { atan2f(y, x) };
        if rust.to_bits() != c.to_bits() {
            mismatches += 1;
            // C: `RADIANS_TO_DEGREES` als Division durch `M_PIf / 180`.
            if (rust / 0.017_453_292).to_bits() != (c / 0.017_453_292).to_bits() {
                in_degrees += 1;
            }
        }
        assert!(
            rust == c || (rust - c).abs() <= 1e-5 * rust.abs().max(c.abs()),
            "libm atan2f weicht bei y {y}, x {x} zu stark ab: Rust {rust}, C {c}"
        );
    }
    eprintln!(
        "libm atan2f: {mismatches} von 100000 Werten bitweise verschieden, \
         {in_degrees} davon auch in Grad"
    );
    assert!(mismatches > 0, "Abweichung nie beobachtet — Doku prüfen");
}

/// 60 Rettungen von Start bis Landung: Start 0 bis 300 m entfernt und 0 bis
/// 80 m hoch, `altitudeMode` 0 bis 2, zufällige `GpsRescueConfig`. Je siebte
/// Rettung mit ungültigem Kurs am Start (Nase vorn), je fünfte mit
/// GPS-Ausfall mittendrin (mit `sanityChecks` 1 in den Notabstieg), je zehnte
/// nah am Start unter der Landehöhe (Nichtstun), je elfte ohne Startpunkt am
/// Anfang (Initialisieren bleibt stehen). Nach jedem Schritt ist alles
/// verglichen; am Ende müssen alle Phasen ausser DoNothing (F-122) vorgekommen sein und
/// mindestens 20 Rettungen gelandet und entschärft haben.
#[test]
fn matches_c_over_rescues() {
    let mut rig = make_rig();
    let mut f = Flight::new(1_000_000);
    let mut rng = Rng::new(1564);

    let mut phases_seen = 0u32;
    let mut landed = 0u32;
    let mut disarmed = 0u32;

    for rescue in 0..60u32 {
        let what = format!("Rettung {rescue}");
        let mut cfg = random_rescue_config(&mut rng);
        let heading_bad = rescue % 7 == 3;
        let gps_drop = rescue % 5 == 2;
        let close_low = rescue % 10 == 5;
        let no_home = rescue % 11 == 4;
        if gps_drop {
            // RESCUE_SANITY_ON: der Ausfall führt in den Notabstieg.
            cfg.sanityChecks = 1;
        }
        if no_home {
            // Sonst führt der fehlende Startpunkt sofort in den Notabstieg.
            cfg.sanityChecks = 0;
        }
        begin_cycle(&mut rig, &mut f, &mut rng, &cfg, &what);

        // Startpunkt: 0 bis 300 m entfernt, 0 bis 80 m hoch. Nah am Start
        // unter der Landehöhe bleibt der Kopter für das Nichtstun stehen.
        let origin = f.position;
        let target = if close_low {
            [origin[0], origin[1], 150.0]
        } else {
            let dist = rng.f32_range(0.0, 30_000.0);
            let angle = rng.f32_range(0.0, 2.0 * core::f32::consts::PI);
            [
                origin[0] + dist * libm::sinf(angle),
                origin[1] + dist * libm::cosf(angle),
                rng.f32_range(0.0, 8000.0),
            ]
        };
        fly_to(&mut rig, &mut f, &mut rng, target, &what);
        if close_low {
            // Genauer einpendeln: die Entfernung muss unter 30 cm liegen und
            // die Höhe unter der Landehöhe (500 cm).
            f.target_velocity = [0.0; 3];
            let mut ok = false;
            for step in 0..900 {
                step_once(
                    &mut rig,
                    &mut f,
                    &mut rng,
                    &HEALTHY,
                    &format!("{what}: fein {step}"),
                );
                let e = rig.pos.estimate();
                let xy = libm::sqrtf(
                    e.position[EAST] * e.position[EAST] + e.position[NORTH] * e.position[NORTH],
                );
                if e.valid_xy && e.valid_z && xy < 25.0 && e.position[UP] < 400.0 {
                    ok = true;
                    break;
                }
            }
            assert!(ok, "{what}: nicht genau genug am Start eingependelt");
        }

        // Rettung einschalten; ohne Startpunkt bleibt `Initialize` stehen.
        if no_home {
            f.scene.raw.state_flags &= !state_flag::GPS_FIX_HOME;
        }
        f.scene.raw.flight_mode = mode::GPS_RESCUE;
        let mut flags = HEALTHY;
        if heading_bad {
            flags.heading_valid = false;
        }

        let mut prev_phase = Phase::Idle;
        let mut drop_started = false;
        let mut drop_until = 0u32;
        for step in 0..RESCUE_CAP {
            if no_home && step == 100 {
                f.scene.raw.state_flags |= state_flag::GPS_FIX_HOME;
            }
            if gps_drop && !drop_started && prev_phase == Phase::FlyHome {
                drop_started = true;
                drop_until = step + 250;
                f.scene.raw.sensors &= !sensors::GPS;
                f.scene.raw.state_flags &= !state_flag::GPS_FIX;
                flags.gps_healthy = false;
            }
            if drop_started && step == drop_until {
                f.scene.raw.sensors |= sensors::GPS;
                f.scene.raw.state_flags |= state_flag::GPS_FIX;
                flags.gps_healthy = true;
            }
            let rep = step_once(
                &mut rig,
                &mut f,
                &mut rng,
                &flags,
                &format!("{what}: schritt {step}"),
            );
            phases_seen |= 1 << (rep.phase as u32);
            if heading_bad && rep.phase == Phase::PitchForward && prev_phase == Phase::PitchForward
            {
                // Kurs ab PitchForward wieder gültig (ereignisgesteuert wie in
                // "kurs A"): Ein fester Zeitpunkt wäre unzuverlässig, weil das
                // Steigen auf die Rückkehrhöhe je nach Start länger dauert.
                // Der Wechsel wirkt ab dem nächsten Durchlauf.
                flags.heading_valid = true;
            }
            if rep.disarm {
                disarmed += 1;
                // `rescueDisarmNow` stellt die Phase auf Idle (rescueStop);
                // „gelandet" zählt die Phase, in der der Durchlauf begann.
                if prev_phase == Phase::Landing {
                    landed += 1;
                }
                break;
            }
            prev_phase = rep.phase;
        }

        // Rettung beenden: Betriebsart aus, entschärft, Sensoren gesund.
        f.scene.raw.flight_mode = 0;
        f.scene.raw.arming_flags = 0;
        f.scene.raw.sensors = BASE_SENSORS;
        f.scene.raw.state_flags =
            state_flag::GPS_FIX | state_flag::GPS_FIX_HOME | state_flag::GPS_FIX_EVER;
        for step in 0..10 {
            let rep = step_once(
                &mut rig,
                &mut f,
                &mut rng,
                &HEALTHY,
                &format!("{what}: aus {step}"),
            );
            phases_seen |= 1 << (rep.phase as u32);
        }
    }

    assert_eq!(
        phases_seen & 0x3ff,
        0x1ff,
        "Phasen: {phases_seen:#012b}, erwartet alle ausser DoNothing (im Original unerreichbar, F-122)"
    );
    assert!(
        disarmed >= 20,
        "nur {disarmed} Rettungen entschärft, mindestens 20 gefordert"
    );
    assert!(
        landed >= 20,
        "nur {landed} Rettungen landeten und entschärften, mindestens 20 gefordert"
    );
}

/// Kurs ungültig beim Start: erst Nase vorn (`PitchForward`), nach 3 s gültiger
/// Kurs und die Rettung läuft bis zur Landung. Bleibt der Kurs ungültig, gibt
/// die Überwachung nach 15 s auf: Notabstieg, Nase vorn aus, kein Entschärfen
/// bei güliger Höhe.
#[test]
fn heading_invalid_at_start() {
    let mut rig = make_rig();
    let mut f = Flight::new(2_000_000);
    let mut rng = Rng::new(1565);
    let cfg = directed_config();

    // Teil A: Kurs ungültig beim Start, ab PitchForward wieder gültig.
    begin_cycle(&mut rig, &mut f, &mut rng, &cfg, "kurs A");
    let origin = f.position;
    fly_to(
        &mut rig,
        &mut f,
        &mut rng,
        [origin[0], origin[1] + 15_000.0, 4000.0],
        "kurs A",
    );
    f.scene.raw.flight_mode = mode::GPS_RESCUE;
    let mut flags = Flags {
        heading_valid: false,
        ..HEALTHY
    };
    let mut saw_pitch = false;
    let mut saw_rotate = false;
    let mut disarmed = false;
    let mut prev_phase = Phase::Idle;
    for step in 0..RESCUE_CAP {
        let rep = step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &flags,
            &format!("kurs A: schritt {step}"),
        );
        if rep.phase == Phase::PitchForward {
            saw_pitch = true;
            if prev_phase == Phase::PitchForward {
                // Der PitchForward-Zweig ist gelaufen (der Phasenwechsel wirkt
                // erst im nächsten Durchlauf): Nase vorn muss aktiv sein.
                assert!(
                    rig.pos_ctl.pitch_forward(),
                    "kurs A: Nase vorn nicht aktiv in PitchForward"
                );
                assert!(
                    !rig.rescue.available(),
                    "kurs A: bei ungültigem Kurs verfügbar"
                );
                // Kurs ab jetzt wieder gültig: der nächste Durchlauf verlässt
                // PitchForward über initPositionHold in Richtung Rotate. (Ein
                // fester Zeitpunkt wäre unzuverlässig: Das Steigen auf die
                // Rückkehrhöhe dauert je nach Startlänge länger.)
                flags.heading_valid = true;
            }
        }
        if rep.phase == Phase::Rotate {
            saw_rotate = true;
        }
        if rep.disarm {
            disarmed = true;
            break;
        }
        prev_phase = rep.phase;
    }
    assert!(saw_pitch, "kurs A: PitchForward nie erreicht");
    assert!(saw_rotate, "kurs A: nach gültigem Kurs nie Rotate");
    assert!(disarmed, "kurs A: Rettung lief nicht bis zur Entschärfung");

    // Teil B: Kurs bleibt ungültig.
    begin_cycle(&mut rig, &mut f, &mut rng, &cfg, "kurs B");
    let origin = f.position;
    fly_to(
        &mut rig,
        &mut f,
        &mut rng,
        [origin[0], origin[1] + 15_000.0, 4000.0],
        "kurs B",
    );
    f.scene.raw.flight_mode = mode::GPS_RESCUE;
    let flags = Flags {
        heading_valid: false,
        ..HEALTHY
    };
    let mut saw_emerg = false;
    for step in 0..3000 {
        let rep = step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &flags,
            &format!("kurs B: schritt {step}"),
        );
        assert!(!rep.disarm, "kurs B: Entschärfen vor dem Notabstieg");
        if rep.phase == Phase::EmergDescent {
            assert!(
                !rig.pos_ctl.pitch_forward(),
                "kurs B: Nase vorn nach 15 s nicht aus"
            );
            saw_emerg = true;
            break;
        }
    }
    assert!(saw_emerg, "kurs B: Notabstieg nach 15 s nie erreicht");
}

/// GPS-Ausfall für 2 s mitten im Heimflug: sofort nicht mehr verfügbar,
/// `GpsLost` beim nächsten Sekundentakt, nach der Erholung wieder verfügbar;
/// der Fehler bleibt stehen, wie C ihn nie löscht.
#[test]
fn gps_dropout_two_seconds() {
    let mut rig = make_rig();
    let mut f = Flight::new(3_000_000);
    let mut rng = Rng::new(1566);
    let cfg = directed_config();
    begin_cycle(&mut rig, &mut f, &mut rng, &cfg, "gps 2s");
    let origin = f.position;
    fly_to(
        &mut rig,
        &mut f,
        &mut rng,
        [origin[0], origin[1] + 20_000.0, 5000.0],
        "gps 2s",
    );
    f.scene.raw.flight_mode = mode::GPS_RESCUE;
    assert!(
        run_until_phase(
            &mut rig,
            &mut f,
            &mut rng,
            &HEALTHY,
            Phase::FlyHome,
            6000,
            "gps 2s"
        ),
        "gps 2s: FlyHome nie erreicht"
    );

    // GPS für 2 s weg: Sensor, Fix und Gesundheit.
    f.scene.raw.sensors &= !sensors::GPS;
    f.scene.raw.state_flags &= !state_flag::GPS_FIX;
    let flags = Flags {
        gps_healthy: false,
        ..HEALTHY
    };
    let mut saw_unavailable = false;
    let mut saw_lost = false;
    for step in 0..200 {
        step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &flags,
            &format!("gps 2s: aus {step}"),
        );
        if !rig.rescue.available() {
            saw_unavailable = true;
        }
        if rig.rescue.state.failure == Failure::GpsLost {
            saw_lost = true;
        }
    }
    assert!(saw_unavailable, "gps 2s: nie nicht verfügbar");
    assert!(saw_lost, "gps 2s: GpsLost nie gesetzt");

    // GPS zurück; der Fehler bleibt stehen, die Verfügbarkeit kehrt zurück.
    f.scene.raw.sensors |= sensors::GPS;
    f.scene.raw.state_flags |= state_flag::GPS_FIX;
    let mut recovered = false;
    for step in 0..RESCUE_CAP {
        let rep = step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &HEALTHY,
            &format!("gps 2s: zurück {step}"),
        );
        assert_eq!(
            rig.rescue.state.failure,
            Failure::GpsLost,
            "gps 2s: Fehler verschwand von selbst"
        );
        if rig.rescue.available() && rig.pos.estimate().valid_xy {
            recovered = true;
        }
        if rep.disarm {
            break;
        }
    }
    assert!(recovered, "gps 2s: Verfügbarkeit kehrte nicht zurück");
}

/// GPS-Ausfall für immer mit `sanityChecks` 1 (RESCUE_SANITY_ON): nach dem
/// Sekundentakt mit `GpsLost` führt die Überwachung in den Notabstieg; bei
/// güliger Höhe und Empfang wird dort nicht entschärft.
#[test]
fn gps_lost_forever() {
    let mut rig = make_rig();
    let mut f = Flight::new(4_000_000);
    let mut rng = Rng::new(1567);
    let mut cfg = directed_config();
    cfg.sanityChecks = 1; // RESCUE_SANITY_ON
    begin_cycle(&mut rig, &mut f, &mut rng, &cfg, "gps weg");
    let origin = f.position;
    fly_to(
        &mut rig,
        &mut f,
        &mut rng,
        [origin[0], origin[1] + 20_000.0, 5000.0],
        "gps weg",
    );
    f.scene.raw.flight_mode = mode::GPS_RESCUE;
    assert!(
        run_until_phase(
            &mut rig,
            &mut f,
            &mut rng,
            &HEALTHY,
            Phase::FlyHome,
            6000,
            "gps weg"
        ),
        "gps weg: FlyHome nie erreicht"
    );

    f.scene.raw.sensors &= !sensors::GPS;
    f.scene.raw.state_flags &= !state_flag::GPS_FIX;
    let flags = Flags {
        gps_healthy: false,
        ..HEALTHY
    };
    let mut saw_emerg = false;
    for step in 0..600 {
        let rep = step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &flags,
            &format!("gps weg: schritt {step}"),
        );
        assert!(!rep.disarm, "gps weg: Entschärfen bei güliger Höhe");
        if rep.phase == Phase::EmergDescent {
            saw_emerg = true;
            break;
        }
    }
    assert!(saw_emerg, "gps weg: Notabstieg nie erreicht");
    assert!(!rig.rescue.available(), "gps weg: noch verfügbar");
    for step in 0..300 {
        let rep = step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &flags,
            &format!("gps weg: not {step}"),
        );
        assert_eq!(
            rep.phase,
            Phase::EmergDescent,
            "gps weg: Notabstieg verlassen"
        );
        assert!(
            !rep.disarm,
            "gps weg: entschärft bei güliger Höhe und Empfang"
        );
    }
}

/// Höhe ungültig (Baro, Rangefinder und GPS weg) mit `sanityChecks` 1: der
/// Notabstieg findet keine güllige Höhe und entschärft.
#[test]
fn altitude_invalid_disarms() {
    let mut rig = make_rig();
    let mut f = Flight::new(5_000_000);
    let mut rng = Rng::new(1568);
    let mut cfg = directed_config();
    cfg.sanityChecks = 1; // RESCUE_SANITY_ON
    begin_cycle(&mut rig, &mut f, &mut rng, &cfg, "höhe weg");
    let origin = f.position;
    fly_to(
        &mut rig,
        &mut f,
        &mut rng,
        [origin[0], origin[1] + 10_000.0, 3000.0],
        "höhe weg",
    );
    f.scene.raw.flight_mode = mode::GPS_RESCUE;
    assert!(
        run_until_phase(
            &mut rig,
            &mut f,
            &mut rng,
            &HEALTHY,
            Phase::FlyHome,
            6000,
            "höhe weg"
        ),
        "höhe weg: FlyHome nie erreicht"
    );

    // Alle Höhensensoren weg.
    f.scene.raw.sensors &= !(sensors::BARO | sensors::RANGEFINDER | sensors::GPS);
    f.scene.raw.state_flags &= !state_flag::GPS_FIX;
    let flags = Flags {
        gps_healthy: false,
        ..HEALTHY
    };
    let mut saw_unavailable = false;
    let mut disarmed = false;
    for step in 0..900 {
        let rep = step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &flags,
            &format!("höhe weg: schritt {step}"),
        );
        if !rig.rescue.available() {
            saw_unavailable = true;
        }
        if rep.disarm {
            assert_eq!(rep.phase, Phase::Idle, "höhe weg: nicht in Idle entschärft");
            disarmed = true;
            break;
        }
    }
    assert!(saw_unavailable, "höhe weg: nie nicht verfügbar");
    assert!(disarmed, "höhe weg: bei ungültiger Höhe nie entschärft");
}

/// Empfang weg und wieder da: ein kurzer GPS-Gesundheitsaussetzer setzt
/// `GpsLost` (der Fix bleibt, der Schätzer läuft weiter), dann führt der
/// Empfangsverlust mit `sanityChecks` 2 (RESCUE_SANITY_FS_ONLY) und
/// anstehendem Fehler in den Notabstieg. Mit Empfang bleibt der Notabstieg
/// ohne Entschärfen stehen.
#[test]
fn rx_lost_and_back() {
    let mut rig = make_rig();
    let mut f = Flight::new(6_000_000);
    let mut rng = Rng::new(1569);
    let mut cfg = directed_config();
    cfg.sanityChecks = 2; // RESCUE_SANITY_FS_ONLY
    begin_cycle(&mut rig, &mut f, &mut rng, &cfg, "empfang");
    let origin = f.position;
    fly_to(
        &mut rig,
        &mut f,
        &mut rng,
        [origin[0], origin[1] + 15_000.0, 5000.0],
        "empfang",
    );
    f.scene.raw.flight_mode = mode::GPS_RESCUE;
    assert!(
        run_until_phase(
            &mut rig,
            &mut f,
            &mut rng,
            &HEALTHY,
            Phase::FlyHome,
            6000,
            "empfang"
        ),
        "empfang: FlyHome nie erreicht"
    );

    // Gesundheitsaussetzer setzt GpsLost beim Sekundentakt; der Fix bleibt.
    let mut flags = Flags {
        gps_healthy: false,
        ..HEALTHY
    };
    for step in 0..150 {
        step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &flags,
            &format!("empfang: aussetzer {step}"),
        );
    }
    flags.gps_healthy = true;
    assert_eq!(
        rig.rescue.state.failure,
        Failure::GpsLost,
        "empfang: GpsLost nicht gesetzt"
    );

    // Empfang weg: hardFailsafe mit anstehendem Fehler und FS_ONLY.
    flags.rx_receiving = false;
    let mut saw_emerg = false;
    for step in 0..400 {
        let rep = step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &flags,
            &format!("empfang: weg {step}"),
        );
        if rep.phase == Phase::EmergDescent {
            saw_emerg = true;
            break;
        }
    }
    assert!(
        saw_emerg,
        "empfang: Notabstieg nach Empfangsverlust nie erreicht"
    );

    // Empfang wieder da: der Notabstieg bleibt ohne Entschärfen stehen.
    flags.rx_receiving = true;
    for step in 0..200 {
        let rep = step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &flags,
            &format!("empfang: zurück {step}"),
        );
        assert_eq!(
            rep.phase,
            Phase::EmergDescent,
            "empfang: Notabstieg verlassen"
        );
        assert!(
            !rep.disarm,
            "empfang: entschärft bei güliger Höhe und Empfang"
        );
    }
}

/// Betriebsart mitten im Flug aus- und wieder einschalten: beim Ausschalten
/// zurück in `Idle` (Nase vorn aus), beim Wiedereinschalten ein frischer
/// Anlauf ab `Initialize` mit genullten Anlauframpen, dann bis zur Landung.
#[test]
fn mode_toggled_mid_flight() {
    let mut rig = make_rig();
    let mut f = Flight::new(7_000_000);
    let mut rng = Rng::new(1570);
    let cfg = directed_config();
    begin_cycle(&mut rig, &mut f, &mut rng, &cfg, "modus");
    let origin = f.position;
    fly_to(
        &mut rig,
        &mut f,
        &mut rng,
        [origin[0], origin[1] + 20_000.0, 3000.0],
        "modus",
    );
    f.scene.raw.flight_mode = mode::GPS_RESCUE;
    assert!(
        run_until_phase(
            &mut rig,
            &mut f,
            &mut rng,
            &HEALTHY,
            Phase::FlyHome,
            6000,
            "modus"
        ),
        "modus: FlyHome nie erreicht"
    );

    // Betriebsart für 1 s aus.
    f.scene.raw.flight_mode = 0;
    for step in 0..100 {
        let rep = step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &HEALTHY,
            &format!("modus: aus {step}"),
        );
        assert_eq!(rep.phase, Phase::Idle, "modus: ausgeschaltet nicht in Idle");
        assert!(!rig.pos_ctl.pitch_forward(), "modus: Nase vorn an beim Aus");
    }

    // Wieder an: frischer Anlauf. Die Anlauframpen stehen wieder auf 0
    // (vorher lief die Rettung schon im Heimflug).
    f.scene.raw.flight_mode = mode::GPS_RESCUE;
    let rep = step_once(&mut rig, &mut f, &mut rng, &HEALTHY, "modus: wieder an");
    assert_eq!(
        rig.rescue.state.intent.xy_start_ramp.to_bits(),
        0.0f32.to_bits(),
        "modus: Geschwindigkeitsrampe nicht genullt"
    );
    assert_eq!(
        rig.rescue.state.intent.yaw_attenuator.to_bits(),
        0.0f32.to_bits(),
        "modus: Gierrampe nicht genullt"
    );
    assert!(
        rep.phase == Phase::AttainAlt || rep.phase == Phase::DoNothing,
        "modus: kein frischer Anlauf nach dem Wiedereinschalten (Phase {:?})",
        rep.phase
    );

    // Bis zur Landung weiterfliegen.
    let mut landed = false;
    let mut prev_phase = rep.phase;
    for step in 0..RESCUE_CAP {
        let rep = step_once(
            &mut rig,
            &mut f,
            &mut rng,
            &HEALTHY,
            &format!("modus: weiter {step}"),
        );
        if rep.disarm {
            // `rescueDisarmNow` stellt die Phase auf Idle (rescueStop); für
            // „gelandet" zählt die Phase, in der der Durchlauf begonnen hat.
            landed = prev_phase == Phase::Landing;
            break;
        }
        prev_phase = rep.phase;
    }
    assert!(
        landed,
        "modus: Rettung nach Wiedereinschalten nicht gelandet"
    );
}

/// `configured` gegen C `gpsRescueIsConfigured` für alle Werte von
/// `failsafe_procedure` (auch ungültige) mit und ohne BEDIENT-Bedingung für
/// BOXGPSRESCUE.
#[test]
fn configured_matches_c() {
    let cfg = bf_oracle_fc::flight::test_config();
    let fc = boot(&cfg);
    // SAFETY: `bool gpsRescueIsConfigured(void)` aus gps_rescue_multirotor.c.
    let c_configured = unsafe { fc.func::<extern "C" fn() -> bool>("gpsRescueIsConfigured") };
    let pgn_of = |name: &str| {
        PG_META
            .iter()
            .find(|m| m.name == name)
            .expect("PG in PG_META")
            .pgn
    };
    let fs_pgn = pgn_of("failsafeConfig");
    let mac_pgn = pgn_of("modeActivationConditions");
    let proc_off = core::mem::offset_of!(FailsafeConfig, failsafe_procedure);

    for procedure in [0u8, 1, 2, 3, 255] {
        for box_present in [false, true] {
            let mut fs = fc.pg(fs_pgn).expect("failsafeConfig in C");
            fs[proc_off] = procedure;
            assert!(fc.set_pg(fs_pgn, &fs), "failsafeConfig nicht gesetzt");
            // modeActivationConditions: 20 Einträge zu 6 Byte; Eintrag 0 mit
            // modeId BOXGPSRESCUE (10) und nutzbarem Bereich (start < end).
            let mut mac = [0u8; 20 * 6];
            if box_present {
                mac[0] = 10; // modeId
                mac[2] = 5; // range_startStep
                mac[3] = 10; // range_endStep
            }
            assert!(
                fc.set_pg(mac_pgn, &mac),
                "modeActivationConditions nicht gesetzt"
            );
            assert_eq!(
                c_configured(),
                configured(procedure, box_present),
                "procedure {procedure}, box {box_present}"
            );
        }
    }
}
