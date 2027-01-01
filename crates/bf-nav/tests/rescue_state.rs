// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des GPS-Rescue-Zustands mit `gps_rescue_multirotor.c`: jede
//! Funktion einzeln mit zufälligen Zuständen und Eingaben aufgerufen, nach
//! jedem Aufruf der ganze `rescueState` bitgleich — ohne die weggelassenen
//! Felder (`newGpsData`, `currentSpeedCmS`, `currentVelocityV`,
//! `targetVelocityEF`) — dazu `apExternalYawTargetDeg`, `targetVelocity` und
//! Gas (`throttleOut`, `altitudeI`).
//!
//! `libm::atan2f` ist nicht überall bitgleich zur C-libm (siehe
//! [`libm_atan2f_within_tolerance`]); die Zufallspositionen werden darum so
//! gewählt, dass sie bitgleich sind ([`safe_pos`]), wie `safe_heading` im
//! Positions-Test für `sinf`/`cosf`.
mod common;

use bf_config::gen_pg::{AutopilotConfig, GpsRescueConfig, RcControlsConfig, RxConfig, PG_META};
use bf_flight::shared::{arming, mode, Shared, YAW};
use bf_io::data::state_flag;
use bf_nav::ap_altitude::{task_interval_us, AltInputs, AltitudeControl};
use bf_nav::ap_position::{PosInputs, PositionControl};
use bf_nav::ap_yaw::YawControl;
use bf_nav::input::{Estimate, EAST, NORTH, UP};
use bf_nav::rescue_state::{Controls, Failure, Intent, Phase, Rescue, RescueInputs, Sensor};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{
    assert_bits, boot, c_rescue, pick, set_c_estimate, set_heading_valid, set_rescue_inputs,
    CRescue, CRescueIntent, CRescueSensor,
};

extern "C" {
    fn atan2f(y: f32, x: f32) -> f32;
    fn sinf(x: f32) -> f32;
    fn cosf(x: f32) -> f32;
}

/// C: `landing` (`src/main/flight/autopilot_multirotor.c:173`)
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
    unsafe { *base.add(8) = u8::from(on) };
}

/// C-Funktion ohne Parameter und Rückgabewert aufrufen.
fn call0(fc: &Fc, name: &str) {
    // SAFETY: Aufrufer nennt nur `void f(void)` aus gps_rescue_multirotor.c.
    unsafe { fc.func::<extern "C" fn()>(name)() }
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

fn failure_of(v: u8) -> Failure {
    match v {
        0 => Failure::Healthy,
        1 => Failure::Flyaway,
        2 => Failure::GpsLost,
        3 => Failure::LowSats,
        4 => Failure::CrashflipDetected,
        5 => Failure::Stalled,
        6 => Failure::TooClose,
        7 => Failure::NoHomePoint,
        8 => Failure::NoAltitude,
        9 => Failure::NoHeading,
        _ => panic!("unbekannter Fehler {v}"),
    }
}

/// Rust-Zustand wie der C-Zustand `c` (ohne die weggelassenen Felder).
fn rust_of(c: &CRescue) -> Rescue {
    Rescue {
        phase: phase_of(c.phase),
        failure: failure_of(c.failure),
        sensor: Sensor {
            gps_healthy: c.sensor.gps_healthy != 0,
            heading_ok: c.sensor.heading_ok != 0,
            xy_available: c.sensor.xy_available != 0,
            heading_deg: c.sensor.heading_deg,
            error_angle_deg: c.sensor.error_angle_deg,
            distance_cm: c.sensor.distance_cm,
            position: c.sensor.position,
            altitude_cm: c.sensor.altitude_cm,
        },
        intent: Intent {
            max_altitude_cm: c.intent.max_altitude_cm,
            return_altitude_cm: c.intent.return_altitude_cm,
            target_altitude_cm: c.intent.target_altitude_cm,
            target_altitude_vel: c.intent.target_altitude_vel,
            descent_distance_cm: c.intent.descent_distance_cm,
            seconds_failing: c.intent.seconds_failing,
            landing_altitude_cm: c.intent.landing_altitude_cm,
            yaw_attenuator: c.intent.yaw_attenuator,
            target_heading_deg: c.intent.target_heading_deg,
            xy_start_ramp_gain: c.intent.xy_start_ramp_gain,
            xy_start_ramp: c.intent.xy_start_ramp,
            target_speed: c.intent.target_speed,
            initial_climb_cm: c.intent.initial_climb_cm,
        },
        available: c.is_available != 0,
        ok: c.is_ok != 0,
        disarm: false,
    }
}

/// Genullter C-Zustand, wie `rescueState` nach dem Boot vor `gpsRescueInit`.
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

/// Zufälliger C-Zustand zum Vorgeben. Positionen atan2f-sicher ([`safe_pos`]).
fn random_c_rescue(rng: &mut Rng) -> CRescue {
    CRescue {
        phase: pick(rng, 0, 9) as u8,
        failure: pick(rng, 0, 9) as u8,
        sensor: CRescueSensor {
            gps_healthy: u8::from(rng.next_u32().is_multiple_of(2)),
            heading_ok: u8::from(rng.next_u32().is_multiple_of(2)),
            new_gps_data: u8::from(rng.next_u32().is_multiple_of(2)),
            xy_available: u8::from(rng.next_u32().is_multiple_of(2)),
            heading_deg: rng.f32_range(-360.0, 720.0),
            error_angle_deg: rng.f32_range(-180.0, 180.0),
            distance_cm: rng.f32_range(0.0, 300_000.0),
            speed_cm_s: rng.f32_range(0.0, 5000.0),
            velocity: [
                rng.f32_range(-2000.0, 2000.0),
                rng.f32_range(-2000.0, 2000.0),
            ],
            position: safe_pos(rng, -200_000.0, 200_000.0),
            altitude_cm: rng.f32_range(-500.0, 20_000.0),
        },
        intent: CRescueIntent {
            max_altitude_cm: rng.f32_range(-500.0, 20_000.0),
            return_altitude_cm: rng.f32_range(-500.0, 20_000.0),
            target_altitude_cm: rng.f32_range(-500.0, 20_000.0),
            target_altitude_vel: rng.f32_range(-2000.0, 2000.0),
            descent_distance_cm: rng.f32_range(0.0, 50_000.0),
            seconds_failing: pick(rng, -128, 127) as i8,
            landing_altitude_cm: rng.f32_range(0.0, 25_000.0),
            yaw_attenuator: rng.f32_range(0.0, 1.5),
            target_heading_deg: rng.f32_range(-360.0, 720.0),
            xy_start_ramp_gain: rng.f32_range(0.0, 10.0),
            xy_start_ramp: rng.f32_range(0.0, 1.5),
            target_speed: rng.f32_range(0.0, 3000.0),
            target_velocity: [
                rng.f32_range(-3000.0, 3000.0),
                rng.f32_range(-3000.0, 3000.0),
            ],
            initial_climb_cm: rng.f32_range(0.0, 10_000.0),
        },
        is_available: u8::from(rng.next_u32().is_multiple_of(2)),
        is_ok: u8::from(rng.next_u32().is_multiple_of(2)),
    }
}

/// Vergleicht den ganzen Zustand ohne die weggelassenen Felder, bitgleich.
fn assert_rescue(c: &CRescue, r: &Rescue, what: &str) {
    assert_eq!(c.phase, r.phase as u8, "{what}: Phase");
    assert_eq!(c.failure, r.failure as u8, "{what}: Failure");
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
            c.sensor.error_angle_deg,
            c.sensor.distance_cm,
            c.sensor.position[EAST],
            c.sensor.position[NORTH],
            c.sensor.altitude_cm,
        ],
        &[
            r.sensor.heading_deg,
            r.sensor.error_angle_deg,
            r.sensor.distance_cm,
            r.sensor.position[EAST],
            r.sensor.position[NORTH],
            r.sensor.altitude_cm,
        ],
        &format!("{what}: Sensor"),
    );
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
            c.intent.target_heading_deg,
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
            r.intent.target_heading_deg,
            r.intent.xy_start_ramp_gain,
            r.intent.xy_start_ramp,
            r.intent.target_speed,
            r.intent.initial_climb_cm,
        ],
        &format!("{what}: Intent"),
    );
    assert_eq!(c.is_available != 0, r.available, "{what}: isAvailable");
    assert_eq!(c.is_ok != 0, r.ok, "{what}: isOK");
}

/// Zufällige Position (Ost, Nord), an der `libm::atan2f` bitgleich zur C-libm
/// ist. Bitweise Gleichheit gilt nicht überall (beide Bibliotheken runden
/// unterschiedlich), darum wird verworfen und neu gezogen — analog zu
/// `safe_heading` in `tests/ap_position.rs`.
fn safe_pos(rng: &mut Rng, lo: f32, hi: f32) -> [f32; 2] {
    for _ in 0..1000 {
        let p = [rng.f32_range(lo, hi), rng.f32_range(lo, hi)];
        // SAFETY: C-Signatur `float atan2f(float, float)` aus der System-libm,
        // dieselbe Bibliothek, gegen die der Shim gelinkt ist.
        let same = unsafe {
            libm::atan2f(-p[EAST], -p[NORTH]).to_bits() == atan2f(-p[EAST], -p[NORTH]).to_bits()
        };
        if same {
            return p;
        }
    }
    panic!("keine atan2f-sichere Position gefunden");
}

/// Kurs in 0,1 Grad, an dem `libm::sinf`/`cosf` bitgleich zur C-libm sind
/// (wie `safe_heading` in `tests/ap_position.rs`).
#[allow(clippy::excessive_precision)] // Literal wie in C
fn safe_heading(mut yaw_ddeg: i16) -> i16 {
    loop {
        let rad = f32::from(yaw_ddeg) / 10.0 * 0.0174532925;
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

/// Zufällige Schätzung: Position ±200 000 cm, manchmal 0 bis 100 cm um den
/// Startpunkt, Höhe −500 bis 20 000 cm; `valid_xy` fällt manchmal aus.
fn random_est(rng: &mut Rng) -> Estimate {
    let (lo, hi) = if rng.next_u32().is_multiple_of(4) {
        (-100.0, 100.0)
    } else {
        (-200_000.0, 200_000.0)
    };
    let p = safe_pos(rng, lo, hi);
    Estimate {
        position: [p[EAST], p[NORTH], rng.f32_range(-500.0, 20_000.0)],
        velocity: [
            rng.f32_range(-2000.0, 2000.0),
            rng.f32_range(-2000.0, 2000.0),
            rng.f32_range(-2000.0, 2000.0),
        ],
        acceleration: [
            rng.f32_range(-1000.0, 1000.0),
            rng.f32_range(-1000.0, 1000.0),
            rng.f32_range(-1000.0, 1000.0),
        ],
        trust_xy: 1.0,
        trust_z: 1.0,
        valid_xy: !rng.next_u32().is_multiple_of(4),
        valid_z: !rng.next_u32().is_multiple_of(8),
    }
}

fn random_rescue_config(rng: &mut Rng) -> GpsRescueConfig {
    GpsRescueConfig {
        minStartDistM: pick(rng, 0, 40) as u16,
        altitudeMode: pick(rng, 0, 3) as u8,
        _pad3: [0],
        initialClimbM: pick(rng, 0, 100) as u16,
        ascendRate: pick(rng, 0, 2500) as u16,
        returnAltitudeM: pick(rng, 0, 1000) as u16,
        groundSpeedCmS: if rng.next_u32().is_multiple_of(8) {
            0
        } else {
            pick(rng, 1, 3000) as u16
        },
        descentDistanceM: pick(rng, 0, 500) as u16,
        descendRate: pick(rng, 0, 500) as u16,
        sanityChecks: pick(rng, 0, 2) as u8,
        minSats: pick(rng, 0, 50) as u8,
        allowArmingWithoutFix: pick(rng, 0, 1) as u8,
        _pad19: [0],
    }
}

/// Alle Eingaben eines Durchlaufs, auf beiden Seiten gleich.
struct World {
    est: Estimate,
    sh: Shared,
    res_cfg: GpsRescueConfig,
    cos_tilt: f32,
    gps_healthy: bool,
    heading_valid: bool,
    gps_fix: bool,
    gps_fix_home: bool,
    num_sat: u8,
    crash_recovery: bool,
    home_point_once: bool,
    filtered_altitude_cm: f32,
}

fn random_world(rng: &mut Rng) -> World {
    let mut sh = Shared::new();
    sh.attitude = [
        pick(rng, -1800, 1800) as i16,
        pick(rng, -1800, 1800) as i16,
        pick(rng, 0, 3599) as i16,
    ];
    sh.arming_flags = if rng.next_u32().is_multiple_of(2) {
        arming::ARMED
    } else {
        0
    };
    sh.flight_mode = pick(rng, 0, 0x0fff) as u16;
    World {
        est: random_est(rng),
        sh,
        res_cfg: random_rescue_config(rng),
        cos_tilt: rng.f32_range(-1.0, 1.0),
        gps_healthy: rng.next_u32().is_multiple_of(2),
        heading_valid: rng.next_u32().is_multiple_of(2),
        gps_fix: rng.next_u32().is_multiple_of(2),
        gps_fix_home: rng.next_u32().is_multiple_of(2),
        num_sat: pick(rng, 0, 50) as u8,
        crash_recovery: rng.next_u32().is_multiple_of(2),
        home_point_once: rng.next_u32().is_multiple_of(2),
        // Bewusst unabhängig von der Reglerhöhe: `filtered_altitude_cm` darf
        // von keiner Funktion hier gelesen werden (das prüft der Vergleich).
        filtered_altitude_cm: rng.f32_range(-500.0, 20_000.0),
    }
}

/// Stellt die Welt in C ein: Uhr, `rMat` (daraus liest `getCosTiltAngle()`
/// m[2][2]), State-Flags, Schätzung samt Reglerhöhe, Lage, Flags, Kursgültigkeit,
/// GPS-Gesundheit, Absturzmodus, `gps_set_home_point_once` und `gpsRescueConfig`.
fn set_world_c(fc: &Fc, w: &World, now_us: u32) {
    fc.set_time(u64::from(now_us));
    let mut r_mat = [[0.0f32; 3]; 3];
    r_mat[2][2] = w.cos_tilt;
    fc.write("rMat", r_mat);
    let mut flags = state_flag::GPS_FIX_EVER;
    if w.gps_fix {
        flags |= state_flag::GPS_FIX;
    }
    if w.gps_fix_home {
        flags |= state_flag::GPS_FIX_HOME;
    }
    fc.write("stateFlags", flags);
    set_c_estimate(fc, &w.est);
    fc.write("attitude", w.sh.attitude);
    fc.write("armingFlags", w.sh.arming_flags);
    fc.write("flightModeFlags", w.sh.flight_mode);
    set_heading_valid(fc, w.heading_valid);
    set_rescue_inputs(fc, w.gps_healthy, w.crash_recovery);
    set_home_point_once(fc, w.home_point_once);
    fc.write("gpsRescueConfig_System", w.res_cfg);
}

/// Dieselbe Welt als Rust-Eingaben.
fn inputs_of<'a>(
    w: &'a World,
    ap_cfg: &'a AutopilotConfig,
    mincheck: u16,
    now_us: u32,
) -> RescueInputs<'a> {
    RescueInputs {
        alt: AltInputs {
            now_us,
            est: &w.est,
            cos_tilt: w.cos_tilt,
            cfg: ap_cfg,
            mincheck,
        },
        sh: &w.sh,
        cfg: &w.res_cfg,
        filtered_altitude_cm: w.filtered_altitude_cm,
        gps_healthy: w.gps_healthy,
        heading_valid: w.heading_valid,
        gps_fix: w.gps_fix,
        gps_fix_home: w.gps_fix_home,
        num_sat: w.num_sat,
        crash_recovery: w.crash_recovery,
        home_point_once: w.home_point_once,
    }
}

/// C-Seite und Rust-Seite mit frischen, gleichen Reglern.
struct Rig {
    fc: Fc,
    ap_cfg: AutopilotConfig,
    mincheck: u16,
    alt: AltitudeControl,
    pos: PositionControl,
    yaw: YawControl,
    now_us: u32,
}

/// Boot mit fester Autopilot-Einstellung, danach beide Seiten auf frischen,
/// gleichen Reglerstand bringen (Ritual wie in den ap_altitude/ap_position-Tests).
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
    let mincheck = c_mincheck(&fc);
    fc.call("autopilotInit");
    fc.call("resetAltitudeControl");
    fc.call("autopilotClearAltHoldHoverThrottle");
    // Was ein frischer Rust-Regler bei 0 hat, die Initialisierung in C aber
    // stehen lässt, explizit gleichziehen.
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
    Rig {
        fc,
        ap_cfg,
        mincheck,
        alt: AltitudeControl::new(&ap_cfg),
        pos: PositionControl::new(&ap_cfg),
        yaw: YawControl::new(&ap_cfg),
        now_us: 1_000_000,
    }
}

/// Was `control_yaw` nach C-Formel aus den öffentlichen Feldern rechnen muss.
fn expected_yaw_target(r: &Rescue) -> f32 {
    r.sensor.heading_deg - r.sensor.error_angle_deg * r.intent.yaw_attenuator
}

/// Was `control_velocity` nach C-Formel aus den öffentlichen Feldern rechnen muss.
fn expected_velocity(r: &Rescue) -> [f32; 2] {
    if r.sensor.distance_cm > 1.0 {
        let scale = r.intent.target_speed / r.sensor.distance_cm;
        let neg_scale = -scale;
        [
            r.sensor.position[EAST] * neg_scale,
            r.sensor.position[NORTH] * neg_scale,
        ]
    } else {
        [0.0, 0.0]
    }
}

fn assert_yaw_target(fc: &Fc, expected: f32, what: &str) {
    assert_bits(
        &[fc.read::<f32>("autopilot_multirotor.c:apExternalYawTargetDeg")],
        &[expected],
        &format!("{what}: apExternalYawTargetDeg"),
    );
}

fn assert_target_velocity(fc: &Fc, expected: [f32; 2], what: &str) {
    assert_bits(
        &fc.read::<[f32; 2]>("autopilot_multirotor.c:targetVelocity"),
        &expected,
        &format!("{what}: targetVelocity"),
    );
}

/// Gas und I-Anteil des Höhenreglers.
fn assert_throttle(fc: &Fc, alt: &AltitudeControl, what: &str) {
    assert_bits(
        &[
            fc.read::<f32>("autopilot_multirotor.c:throttleOut"),
            fc.read::<f32>("autopilot_multirotor.c:altitudeI"),
        ],
        &[alt.throttle(), alt.altitude_i],
        &format!("{what}: Gas"),
    );
}

/// `libm::atan2f` gegen das C-`atan2f`: bitweise Gleichheit gilt nicht
/// überall, die Portierungsregeln garantieren relative Abweichung höchstens
/// 1e-5. Gezählt wird, an wie vielen Werten sie bitweise verschieden sind —
/// genau diese Positionen schließt [`safe_pos`] aus.
#[test]
fn libm_atan2f_within_tolerance() {
    let mut rng = Rng::new(1560);
    let mut mismatches = 0u32;
    for _ in 0..100_000 {
        let y = rng.f32_range(-200_000.0, 200_000.0);
        let x = rng.f32_range(-200_000.0, 200_000.0);
        let rust = libm::atan2f(y, x);
        // SAFETY: C-Signatur `float atan2f(float, float)` aus der System-libm,
        // dieselbe Bibliothek, gegen die der Shim gelinkt ist.
        let c = unsafe { atan2f(y, x) };
        if rust.to_bits() != c.to_bits() {
            mismatches += 1;
        }
        assert!(
            rust == c || (rust - c).abs() <= 1e-5 * rust.abs().max(c.abs()),
            "libm atan2f weicht bei y {y}, x {x} zu stark ab: Rust {rust}, C {c}"
        );
    }
    eprintln!("libm atan2f: {mismatches} von 100000 Werten bitweise verschieden");
}

/// `gpsRescueInit` gegen `Rescue::new`: zufällige Konfiguration, `groundSpeedCmS`
/// auch 0 (dann ist die Anlaufverstärkung 0), auf genulltem `rescueState`.
#[test]
fn new_matches_c() {
    let rig = make_rig();
    let mut rng = Rng::new(1561);
    for i in 0..2000 {
        let what = format!("new {i}");
        let rc = random_rescue_config(&mut rng);
        rig.fc.write("gpsRescueConfig_System", rc);
        rig.fc.write("rescueState", zero_c_rescue());
        rig.fc.call("gpsRescueInit");
        let r = Rescue::new(&rc, &rig.ap_cfg);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }
    // Groundspeed 0 ausdrücklich: Anlaufverstärkung muss 0 sein.
    let mut rc = random_rescue_config(&mut rng);
    rc.groundSpeedCmS = 0;
    rig.fc.write("gpsRescueConfig_System", rc);
    rig.fc.write("rescueState", zero_c_rescue());
    rig.fc.call("gpsRescueInit");
    let r = Rescue::new(&rc, &rig.ap_cfg);
    assert_eq!(r.intent.xy_start_ramp_gain.to_bits(), 0.0f32.to_bits());
    assert_rescue(&c_rescue(&rig.fc), &r, "new groundSpeedCmS 0");
}

/// `sensorUpdate` gegen `update_sensors`: zufällige Welt und Zustände,
/// `valid_xy` fällt manchmal aus (dann bleibt die Position stehen, Entfernung
/// und Kurs werden trotzdem neu gerechnet).
#[test]
fn update_sensors_matches_c() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1562);
    for i in 0..12_000 {
        let what = format!("update_sensors {i}");
        let w = random_world(&mut rng);
        let preset = random_c_rescue(&mut rng);
        rig.now_us += 10_000;
        set_world_c(&rig.fc, &w, rig.now_us);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        let inp = inputs_of(&w, &rig.ap_cfg, rig.mincheck, rig.now_us);
        call0(&rig.fc, "gps_rescue_multirotor.c:sensorUpdate");
        r.update_sensors(&inp);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }
}

/// `valid_xy` fällt aus: die letzte Position bleibt stehen, Entfernung und
/// Kurs werden aus ihr neu gerechnet. Gegenteilig mit `valid_xy` an.
#[test]
fn update_sensors_xy_lost() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1563);
    for &valid_xy in &[false, true] {
        let what = format!("update_sensors valid_xy {valid_xy}");
        let mut w = random_world(&mut rng);
        w.est.valid_xy = valid_xy;
        let mut preset = random_c_rescue(&mut rng);
        // Gespeicherte Position weit weg, Schätzung woanders:
        // nur mit valid_xy darf die Schätzung übernehmen.
        preset.sensor.position = safe_pos(&mut rng, 50_000.0, 100_000.0);
        w.est.position[EAST] = rng.f32_range(-100.0, 100.0);
        w.est.position[NORTH] = rng.f32_range(-100.0, 100.0);
        rig.now_us += 10_000;
        set_world_c(&rig.fc, &w, rig.now_us);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        let inp = inputs_of(&w, &rig.ap_cfg, rig.mincheck, rig.now_us);
        call0(&rig.fc, "gps_rescue_multirotor.c:sensorUpdate");
        r.update_sensors(&inp);
        if !valid_xy {
            assert_eq!(
                r.sensor.position, preset.sensor.position,
                "{what}: Position"
            );
        }
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }
}

/// `checkGPSRescueIsAvailable` und `updateMaxAltitude` gegen ihre Rust-Seiten.
#[test]
fn availability_and_max_altitude_match_c() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1564);
    for i in 0..6000 {
        let what = format!("update_available {i}");
        let w = random_world(&mut rng);
        let preset = random_c_rescue(&mut rng);
        rig.now_us += 10_000;
        set_world_c(&rig.fc, &w, rig.now_us);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        let inp = inputs_of(&w, &rig.ap_cfg, rig.mincheck, rig.now_us);
        call0(&rig.fc, "gps_rescue_multirotor.c:checkGPSRescueIsAvailable");
        r.update_available(&inp);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }
    for i in 0..6000 {
        let what = format!("update_max_altitude {i}");
        let w = random_world(&mut rng);
        let preset = random_c_rescue(&mut rng);
        rig.now_us += 10_000;
        set_world_c(&rig.fc, &w, rig.now_us);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        let inp = inputs_of(&w, &rig.ap_cfg, rig.mincheck, rig.now_us);
        call0(&rig.fc, "gps_rescue_multirotor.c:updateMaxAltitude");
        r.update_max_altitude(&inp);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }
}

/// `updateMaxAltitude` gezielt: scharf/entschärft, `gps_set_home_point_once`
/// an/aus, und `disarm` — dann gilt der Kopter als entschärft, auch wenn `sh`
/// noch scharfschaltet (in C hat `disarm()` das Flag schon gelöscht, darum ist
/// die C-Seite dort entschärft).
#[test]
fn update_max_altitude_directed() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1565);
    for armed in [false, true] {
        for home_point_once in [false, true] {
            for disarm in [false, true] {
                let what =
                    format!("max_altitude armed {armed} hpo {home_point_once} disarm {disarm}");
                let mut w = random_world(&mut rng);
                // C-Seite: bei disarm hat disarm() ARMED schon gelöscht.
                w.sh.arming_flags = if armed && !disarm { arming::ARMED } else { 0 };
                w.home_point_once = home_point_once;
                let mut preset = random_c_rescue(&mut rng);
                preset.sensor.altitude_cm = 5000.0;
                preset.intent.max_altitude_cm = 3000.0;
                preset.intent.target_altitude_cm = 1.0;
                rig.now_us += 10_000;
                set_world_c(&rig.fc, &w, rig.now_us);
                rig.fc.write("rescueState", preset);
                let mut r = rust_of(&preset);
                // Rust-Seite: sh zeigt den Stand vor dem Entschärfen.
                let mut sh = w.sh;
                sh.arming_flags = if armed { arming::ARMED } else { 0 };
                let w_rust = World { sh, ..w };
                r.disarm = disarm;
                let inp = inputs_of(&w_rust, &rig.ap_cfg, rig.mincheck, rig.now_us);
                call0(&rig.fc, "gps_rescue_multirotor.c:updateMaxAltitude");
                r.update_max_altitude(&inp);
                assert_rescue(&c_rescue(&rig.fc), &r, &what);
            }
        }
    }
}

/// `rescueStop` und `descendIfNeeded` gegen ihre Rust-Seiten.
#[test]
fn stop_and_descend_if_needed_match_c() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1566);
    for i in 0..6000 {
        let what = format!("stop {i}");
        let preset = random_c_rescue(&mut rng);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        call0(&rig.fc, "gps_rescue_multirotor.c:rescueStop");
        r.stop(&mut rig.pos);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
        assert_eq!(
            rig.fc
                .read::<bool>("autopilot_multirotor.c:headingRecovery"),
            rig.pos.pitch_forward(),
            "{what}: headingRecovery"
        );
    }
    for i in 0..6000 {
        let what = format!("descend_if_needed {i}");
        let preset = random_c_rescue(&mut rng);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        // SAFETY: `bool descendIfNeeded(void)` in gps_rescue_multirotor.c.
        let c_ret = unsafe {
            rig.fc
                .func::<extern "C" fn() -> bool>("gps_rescue_multirotor.c:descendIfNeeded")(
            )
        };
        let r_ret = r.descend_if_needed();
        assert_eq!(c_ret, r_ret, "{what}: Rückgabewert");
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }
}

/// Die Anlauframpen und `updateTargetSpeed` gegen ihre Rust-Seiten.
#[test]
fn ramps_and_speed_match_c() {
    let rig = make_rig();
    let mut rng = Rng::new(1567);
    for i in 0..6000 {
        let what = format!("ramp_yaw {i}");
        let preset = random_c_rescue(&mut rng);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        call0(
            &rig.fc,
            "gps_rescue_multirotor.c:updateYawStartupAttenuator",
        );
        r.ramp_yaw();
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }
    for i in 0..6000 {
        let what = format!("ramp_speed {i}");
        let preset = random_c_rescue(&mut rng);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        call0(
            &rig.fc,
            "gps_rescue_multirotor.c:updateVelocityStartupAttenuator",
        );
        r.ramp_speed();
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }
    for i in 0..6000 {
        let what = format!("update_speed {i}");
        let w = random_world(&mut rng);
        let preset = random_c_rescue(&mut rng);
        rig.fc.write("gpsRescueConfig_System", w.res_cfg);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        call0(&rig.fc, "gps_rescue_multirotor.c:updateTargetSpeed");
        r.update_speed(&w.res_cfg);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }
}

/// `updateTargetSpeed` an der Grenze von 150 cm (Knie) und darunter.
#[test]
fn update_speed_boundaries() {
    let rig = make_rig();
    let mut rng = Rng::new(1568);
    for &distance_cm in &[0.5f32, 30.0, 149.99, 150.0, 150.01, 1000.0] {
        for &ground_speed in &[100u16, 150, 3000] {
            for &ramp in &[0.0f32, 0.5, 1.0] {
                let what = format!("update_speed d {distance_cm} gs {ground_speed} ramp {ramp}");
                let mut w = random_world(&mut rng);
                w.res_cfg.groundSpeedCmS = ground_speed;
                let mut preset = random_c_rescue(&mut rng);
                preset.sensor.distance_cm = distance_cm;
                preset.intent.xy_start_ramp = ramp;
                rig.fc.write("gpsRescueConfig_System", w.res_cfg);
                rig.fc.write("rescueState", preset);
                let mut r = rust_of(&preset);
                call0(&rig.fc, "gps_rescue_multirotor.c:updateTargetSpeed");
                r.update_speed(&w.res_cfg);
                assert_rescue(&c_rescue(&rig.fc), &r, &what);
            }
        }
    }
}

/// `controlYaw`, `controlVelocity`, `clearTargetVelocity` gegen ihre
/// Rust-Seiten, dazu `apExternalYawTargetDeg` und `targetVelocity` gegen das,
/// was die C-Formel aus den öffentlichen Feldern rechnen muss. Was tatsächlich
/// in den Reglern ankommt, prüft [`control_outputs_observed`].
#[test]
fn yaw_and_velocity_outputs_match_c() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1569);
    for i in 0..6000 {
        let what = format!("control_yaw {i}");
        let preset = random_c_rescue(&mut rng);
        rig.fc.write("rescueState", preset);
        let r = rust_of(&preset);
        call0(&rig.fc, "gps_rescue_multirotor.c:controlYaw");
        r.control_yaw(&mut rig.yaw);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
        assert_yaw_target(&rig.fc, expected_yaw_target(&r), &what);
    }
    for i in 0..6000 {
        let what = format!("control_velocity {i}");
        let preset = random_c_rescue(&mut rng);
        rig.fc.write("rescueState", preset);
        let r = rust_of(&preset);
        call0(&rig.fc, "gps_rescue_multirotor.c:controlVelocity");
        r.control_velocity(&mut rig.pos);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
        assert_target_velocity(&rig.fc, expected_velocity(&r), &what);
    }
    for i in 0..6000 {
        let what = format!("clear_velocity {i}");
        let preset = random_c_rescue(&mut rng);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        call0(&rig.fc, "gps_rescue_multirotor.c:clearTargetVelocity");
        r.clear_velocity(&mut rig.pos);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
        assert_target_velocity(&rig.fc, [0.0, 0.0], &what);
    }
}

/// `initRescueValues` gegen `init_values`: zufällige Zustände, dazu `Gas`,
/// `apExternalYawTargetDeg` (hier der aktuelle Kurs) und `targetVelocity`.
#[test]
fn init_values_matches_c() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1570);
    for i in 0..6000 {
        let what = format!("init_values {i}");
        let w = random_world(&mut rng);
        let preset = random_c_rescue(&mut rng);
        rig.now_us += 10_000;
        set_world_c(&rig.fc, &w, rig.now_us);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        let inp = inputs_of(&w, &rig.ap_cfg, rig.mincheck, rig.now_us);
        rig.fc.call("initRescueValues");
        let mut ctl = Controls {
            alt: &mut rig.alt,
            pos: &mut rig.pos,
            yaw: &mut rig.yaw,
        };
        r.init_values(&inp, &mut ctl);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
        // Zielkurs ist hier der aktuelle Kurs (Ganzzahldivision durch 10).
        let expected = f32::from(w.sh.attitude[YAW] / 10);
        assert_yaw_target(&rig.fc, expected, &what);
        assert_target_velocity(&rig.fc, [0.0, 0.0], &what);
        assert_throttle(&rig.fc, &rig.alt, &what);
    }
}

/// `initRescueValues` gezielt: `altitudeMode` 0 bis 3 (jeder andere Wert wie 0),
/// Entfernung knapp unter und über `minStartDistM * 100`, Landehöhe über der
/// Rückkehrhöhe.
#[test]
fn init_values_directed() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1571);
    for altitude_mode in 0..=3u8 {
        for &dist_off in &[-0.5f32, 0.0, 0.5] {
            for &landing_high in &[false, true] {
                let what = format!(
                    "init_values mode {altitude_mode} off {dist_off} landing_high {landing_high}"
                );
                let mut w = random_world(&mut rng);
                w.res_cfg.altitudeMode = altitude_mode;
                w.res_cfg.minStartDistM = 20;
                w.res_cfg.returnAltitudeM = 50;
                w.res_cfg.initialClimbM = 10;
                let mut preset = random_c_rescue(&mut rng);
                // Entfernung knapp unter/über der Startdistanz (20 m = 2000 cm).
                preset.sensor.distance_cm = 2000.0 + dist_off;
                preset.sensor.altitude_cm = 500.0;
                preset.intent.initial_climb_cm = 1000.0;
                preset.intent.max_altitude_cm = 800.0;
                if landing_high {
                    // Landehöhe über der Rückkehrhöhe: der fmaxf-Zweig muss greifen.
                    preset.intent.landing_altitude_cm = 30_000.0;
                } else {
                    preset.intent.landing_altitude_cm = 100.0;
                }
                rig.now_us += 10_000;
                set_world_c(&rig.fc, &w, rig.now_us);
                rig.fc.write("rescueState", preset);
                let mut r = rust_of(&preset);
                let inp = inputs_of(&w, &rig.ap_cfg, rig.mincheck, rig.now_us);
                rig.fc.call("initRescueValues");
                let mut ctl = Controls {
                    alt: &mut rig.alt,
                    pos: &mut rig.pos,
                    yaw: &mut rig.yaw,
                };
                r.init_values(&inp, &mut ctl);
                assert_rescue(&c_rescue(&rig.fc), &r, &what);
            }
        }
    }
}

/// `updateAltitudeControl`, `descend` und `land` gegen ihre Rust-Seiten, dazu
/// Gas und I-Anteil; bei `land` auch die Landungs-Zielhöhe.
#[test]
fn altitude_outputs_match_c() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1572);
    for i in 0..6000 {
        let what = format!("control_altitude {i}");
        let w = random_world(&mut rng);
        let preset = random_c_rescue(&mut rng);
        rig.now_us += 10_000;
        set_world_c(&rig.fc, &w, rig.now_us);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        let inp = inputs_of(&w, &rig.ap_cfg, rig.mincheck, rig.now_us);
        call0(&rig.fc, "gps_rescue_multirotor.c:updateAltitudeControl");
        r.control_altitude(&inp, &mut rig.alt);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
        assert_throttle(&rig.fc, &rig.alt, &what);
    }
    for i in 0..6000 {
        let what = format!("descend {i}");
        let w = random_world(&mut rng);
        let preset = random_c_rescue(&mut rng);
        rig.fc.write("gpsRescueConfig_System", w.res_cfg);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        call0(&rig.fc, "gps_rescue_multirotor.c:descend");
        r.descend(&w.res_cfg);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }
    for i in 0..6000 {
        let what = format!("land {i}");
        let w = random_world(&mut rng);
        let preset = random_c_rescue(&mut rng);
        rig.now_us += 10_000;
        set_world_c(&rig.fc, &w, rig.now_us);
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        let inp = inputs_of(&w, &rig.ap_cfg, rig.mincheck, rig.now_us);
        call0(&rig.fc, "gps_rescue_multirotor.c:land");
        r.land(&inp, &mut rig.alt);
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
        assert_throttle(&rig.fc, &rig.alt, &what);
        // SAFETY: `float autopilotLandingTargetAltitudeCm(void)` aus autopilot_multirotor.h.
        let c_target = unsafe {
            rig.fc
                .func::<extern "C" fn() -> f32>("autopilotLandingTargetAltitudeCm")()
        };
        assert_bits(
            &[c_target],
            &[rig.alt.landing_target_cm()],
            &format!("{what}: Landungs-Zielhöhe"),
        );
    }
}

/// `descend` gezielt: Sinkrate bei 1000 und 5000 cm, darunter und darüber
/// (dort klemmt `constrainf`), mit verschiedenen `descendRate`.
#[test]
fn descend_boundaries() {
    let rig = make_rig();
    let mut rng = Rng::new(1573);
    for &altitude_cm in &[500.0f32, 999.99, 1000.0, 3000.0, 5000.0, 5000.01, 20_000.0] {
        for &descend_rate in &[0u16, 25, 250, 500] {
            let what = format!("descend h {altitude_cm} rate {descend_rate}");
            let mut w = random_world(&mut rng);
            w.res_cfg.descendRate = descend_rate;
            let mut preset = random_c_rescue(&mut rng);
            preset.intent.target_altitude_cm = altitude_cm;
            rig.fc.write("gpsRescueConfig_System", w.res_cfg);
            rig.fc.write("rescueState", preset);
            let mut r = rust_of(&preset);
            call0(&rig.fc, "gps_rescue_multirotor.c:descend");
            r.descend(&w.res_cfg);
            assert_rescue(&c_rescue(&rig.fc), &r, &what);
        }
    }
}

/// Was in den Reglern ankommt, sichtbar gemacht: `control_yaw` und
/// `control_velocity` auf beiden Seiten, dann ein Regelschritt des Positions-
/// und Gierreglers (beide aus T-1552/T-1554 bitgleich verifiziert). Rate,
/// Winkel und Rückgabewert müssen bitgleich sein — so wird auch ein Fehler
/// in den Formeln von `control_yaw`/`control_velocity` selbst bemerkt, nicht
/// nur in ihren Eingaben.
#[test]
fn control_outputs_observed() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1574);
    // Positions-Ritual wie `start_flight` in tests/ap_position.rs.
    let est0 = {
        let mut e = random_est(&mut rng);
        e.valid_xy = true;
        e.position[EAST] = 0.0;
        e.position[NORTH] = 0.0;
        e.position[UP] = 100.0;
        e
    };
    set_c_estimate(&rig.fc, &est0);
    // SAFETY: `void resetPositionControl(unsigned)` aus autopilot_multirotor.h.
    unsafe { rig.fc.func::<extern "C" fn(u32)>("resetPositionControl")(100) };
    rig.fc.write("autopilot_multirotor.c:isPositionHeld", false);
    rig.fc
        .write("autopilot_multirotor.c:headingRecoveryPitchDeg", 0.0f32);
    rig.fc.write("autopilotAngle", [0.0f32; 2]);
    rig.fc
        .write("autopilot_multirotor.c:apYawHoldHeadingDeg", 0.0f32);
    rig.fc
        .write("autopilot_multirotor.c:apExternalYawTargetDeg", 0.0f32);
    // SAFETY: `void positionEstimatorEnableXY(bool)` aus position_estimator.h.
    unsafe {
        rig.fc
            .func::<extern "C" fn(bool)>("positionEstimatorEnableXY")(true)
    };
    let mut pos = PositionControl::new(&rig.ap_cfg);
    pos.reset(&est0, &rig.ap_cfg);
    let mut yaw = YawControl::new(&rig.ap_cfg);
    yaw.disable();
    // Taskintervall fest auf die Nennzeit (10 000 µs).
    let interval_us = task_interval_us(10_000, 10_000);
    // SAFETY: Signatur aus shim/nav.c.
    unsafe { rig.fc.func::<extern "C" fn(i32)>("bf_nav_interval")(10_000) };

    let mut sh = Shared::new();
    sh.arming_flags = arming::ARMED;
    sh.set_mode(mode::GPS_RESCUE, true);

    // Warm-up: ein Schritt, damit `isPositionHeld` auf beiden Seiten steht
    // (der erste Schritt nach `reset` nullt die Zielgeschwindigkeit in C wie
    // in Rust, wie im echten Ablauf nach dem Rescue-Start).
    {
        let mut w = random_world(&mut rng);
        w.est = est0;
        w.est.valid_xy = true;
        w.sh = sh.clone();
        w.heading_valid = true;
        w.sh.attitude[YAW] = safe_heading(0);
        rig.now_us += 10_000;
        set_world_c(&rig.fc, &w, rig.now_us);
        let inp = PosInputs {
            est: &w.est,
            sh: &w.sh,
            cfg: &rig.ap_cfg,
            interval_us,
            yaw_reversed: false,
            heading_valid: true,
        };
        // SAFETY: `bool positionControl(void)` aus autopilot_multirotor.h.
        let c_ok = unsafe { rig.fc.func::<extern "C" fn() -> bool>("positionControl")() };
        let r_ok = pos.update(&inp, &mut yaw);
        assert_eq!(c_ok, r_ok, "Warm-up: Rückgabewert");
        assert_bits(
            &rig.fc.read::<[f32; 2]>("autopilotAngle"),
            &pos.angle(),
            "Warm-up: Winkel",
        );
    }

    for i in 0..2000 {
        let what = format!("beobachtet {i}");
        let mut w = random_world(&mut rng);
        // Kleine Positionen und moderates Tempo, damit der Zaun möglichst
        // nicht auslöst und der Winkel auf die Zielgeschwindigkeit reagiert.
        w.est.valid_xy = true;
        w.est.position[EAST] = rng.f32_range(-200.0, 200.0);
        w.est.position[NORTH] = rng.f32_range(-200.0, 200.0);
        w.sh = sh.clone();
        w.sh.attitude[YAW] = safe_heading(pick(&mut rng, 0, 3599) as i16);
        w.heading_valid = true;
        let mut preset = random_c_rescue(&mut rng);
        preset.sensor.position = [rng.f32_range(-200.0, 200.0), rng.f32_range(-200.0, 200.0)];
        preset.sensor.distance_cm = rng.f32_range(2.0, 1000.0);
        preset.intent.target_speed = rng.f32_range(0.0, 500.0);
        rig.now_us += 10_000;
        set_world_c(&rig.fc, &w, rig.now_us);
        rig.fc.write("rescueState", preset);
        let r = rust_of(&preset);

        call0(&rig.fc, "gps_rescue_multirotor.c:controlYaw");
        call0(&rig.fc, "gps_rescue_multirotor.c:controlVelocity");
        r.control_yaw(&mut yaw);
        r.control_velocity(&mut pos);
        assert_yaw_target(&rig.fc, expected_yaw_target(&r), &what);
        assert_target_velocity(&rig.fc, expected_velocity(&r), &what);

        let inp = PosInputs {
            est: &w.est,
            sh: &w.sh,
            cfg: &rig.ap_cfg,
            interval_us,
            yaw_reversed: false,
            heading_valid: true,
        };
        // SAFETY: `bool positionControl(void)` aus autopilot_multirotor.h.
        let c_ok = unsafe { rig.fc.func::<extern "C" fn() -> bool>("positionControl")() };
        let r_ok = pos.update(&inp, &mut yaw);
        assert_eq!(c_ok, r_ok, "{what}: Rückgabewert");
        assert_bits(
            &rig.fc.read::<[f32; 2]>("autopilotAngle"),
            &pos.angle(),
            &format!("{what}: Winkel"),
        );
        assert_bits(
            &[rig.fc.read::<f32>("autopilot_multirotor.c:apYawRateDps")],
            &[yaw.rate()],
            &format!("{what}: apYawRateDps"),
        );
        assert_eq!(
            rig.fc.read::<bool>("autopilot_multirotor.c:apYawActive"),
            yaw.yaw_active,
            "{what}: apYawActive"
        );
    }
}

/// Randwerte, die die Zufallsbereiche nie treffen: NaN, Unendlich,
/// Vorzeichen-Null und die kleinste Denormal. Die Auswahlfunktionen
/// (`fmaxf`/`fminf`), die Vergleiche und die Divisionen müssen sich auch dort
/// bitgleich verhalten; die Zufallstests speisen nur endliche Normalwerte ein.
/// `sensorUpdate` ist bewusst nicht dabei: Dort wirkt die dokumentierte
/// `atan2f`-Abweichung von libm, und ein NaN im Fehlerwinkel ist im echten
/// Ablauf unerreichbar (NaN-Entfernung aktualisiert den Zielkurs nicht).
#[test]
fn edge_values_match_c() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1575);
    let edges = [
        0.0f32,
        -0.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1.0,
        -1.0,
        f32::MAX,
        f32::MIN_POSITIVE,
        f32::from_bits(1),
    ];

    // updateMaxAltitude: fmaxf(Höhe, Maximum) mit Randwerten, scharf geschaltet.
    for &alt in &edges {
        for &max in &edges {
            let what = format!("edge max_altitude alt {alt:?} max {max:?}");
            let mut w = random_world(&mut rng);
            w.sh.arming_flags = arming::ARMED;
            w.home_point_once = false;
            let mut preset = random_c_rescue(&mut rng);
            preset.sensor.altitude_cm = alt;
            preset.intent.max_altitude_cm = max;
            rig.now_us += 10_000;
            set_world_c(&rig.fc, &w, rig.now_us);
            rig.fc.write("rescueState", preset);
            let mut r = rust_of(&preset);
            let inp = inputs_of(&w, &rig.ap_cfg, rig.mincheck, rig.now_us);
            call0(&rig.fc, "gps_rescue_multirotor.c:updateMaxAltitude");
            r.update_max_altitude(&inp);
            assert_rescue(&c_rescue(&rig.fc), &r, &what);
        }
    }

    // updateYawStartupAttenuator: fminf(Attenuator + Intervall, 1.0).
    for &att in &edges {
        let what = format!("edge ramp_yaw att {att:?}");
        let mut preset = random_c_rescue(&mut rng);
        preset.intent.yaw_attenuator = att;
        rig.fc.write("rescueState", preset);
        let mut r = rust_of(&preset);
        call0(
            &rig.fc,
            "gps_rescue_multirotor.c:updateYawStartupAttenuator",
        );
        r.ramp_yaw();
        assert_rescue(&c_rescue(&rig.fc), &r, &what);
    }

    // updateVelocityStartupAttenuator: fminf(Rampe + Intervall * Verstärkung, 1.0).
    for &ramp in &edges {
        for &gain in &edges {
            let what = format!("edge ramp_speed ramp {ramp:?} gain {gain:?}");
            let mut preset = random_c_rescue(&mut rng);
            preset.intent.xy_start_ramp = ramp;
            preset.intent.xy_start_ramp_gain = gain;
            rig.fc.write("rescueState", preset);
            let mut r = rust_of(&preset);
            call0(
                &rig.fc,
                "gps_rescue_multirotor.c:updateVelocityStartupAttenuator",
            );
            r.ramp_speed();
            assert_rescue(&c_rescue(&rig.fc), &r, &what);
        }
    }

    // updateTargetSpeed: fminf(Bodengeschwindigkeit, Annäherung) und sqrtf.
    for &dist in &edges {
        for &ramp in &edges {
            for &gs in &[0u16, 150, 3000] {
                let what = format!("edge update_speed dist {dist:?} ramp {ramp:?} gs {gs}");
                let mut w = random_world(&mut rng);
                w.res_cfg.groundSpeedCmS = gs;
                let mut preset = random_c_rescue(&mut rng);
                preset.sensor.distance_cm = dist;
                preset.intent.xy_start_ramp = ramp;
                rig.fc.write("gpsRescueConfig_System", w.res_cfg);
                rig.fc.write("rescueState", preset);
                let mut r = rust_of(&preset);
                call0(&rig.fc, "gps_rescue_multirotor.c:updateTargetSpeed");
                r.update_speed(&w.res_cfg);
                assert_rescue(&c_rescue(&rig.fc), &r, &what);
            }
        }
    }

    // descendIfNeeded: Vergleich mit NaN und Vorzeichen-Null.
    for &dist in &edges {
        for &dd in &edges {
            let what = format!("edge descend_if_needed dist {dist:?} dd {dd:?}");
            let mut preset = random_c_rescue(&mut rng);
            preset.sensor.distance_cm = dist;
            preset.intent.descent_distance_cm = dd;
            rig.fc.write("rescueState", preset);
            let mut r = rust_of(&preset);
            // SAFETY: `bool descendIfNeeded(void)` in gps_rescue_multirotor.c.
            let c_ret = unsafe {
                rig.fc
                    .func::<extern "C" fn() -> bool>("gps_rescue_multirotor.c:descendIfNeeded")(
                )
            };
            let r_ret = r.descend_if_needed();
            assert_eq!(c_ret, r_ret, "{what}: Rückgabewert");
            assert_rescue(&c_rescue(&rig.fc), &r, &what);
        }
    }

    // descend: constrainf und scaleRangef mit Randwerten.
    for &alt in &edges {
        for &rate in &[0u16, 250, 500] {
            let what = format!("edge descend alt {alt:?} rate {rate}");
            let mut w = random_world(&mut rng);
            w.res_cfg.descendRate = rate;
            let mut preset = random_c_rescue(&mut rng);
            preset.intent.target_altitude_cm = alt;
            rig.fc.write("gpsRescueConfig_System", w.res_cfg);
            rig.fc.write("rescueState", preset);
            let mut r = rust_of(&preset);
            call0(&rig.fc, "gps_rescue_multirotor.c:descend");
            r.descend(&w.res_cfg);
            assert_rescue(&c_rescue(&rig.fc), &r, &what);
        }
    }

    // initRescueValues: alle fmaxf-Zweige mit Randwerten, Entfernung unter und
    // über der Startdistanz. `-0.0` ist bei initial_climb_cm und
    // max_altitude_cm bewusst nicht dabei: An einem ±0-Gleichstand entscheidet
    // die im C-Standard nicht festgelegte Tie-Regel von fmaxf, und der
    // Vergleichsbuild vertauscht zusätzlich die fmaxf-Argumente (gcc).
    // Details in spec/evidence/review/T-1560.md.
    for mode in 0..=3u8 {
        for &alt in &edges {
            for &climb in &[0.0f32, f32::NAN, 1000.0] {
                for &max in &[0.0f32, f32::NAN] {
                    for &landing in &[100.0f32, -100.0, f32::NAN] {
                        for &dist in &[1999.5f32, 2000.5] {
                            let what = format!(
                                "edge init_values mode {mode} alt {alt:?} climb {climb:?} max {max:?} landing {landing:?} dist {dist}"
                            );
                            let mut w = random_world(&mut rng);
                            w.res_cfg.altitudeMode = mode;
                            w.res_cfg.minStartDistM = 20;
                            w.res_cfg.returnAltitudeM = 50;
                            let mut preset = random_c_rescue(&mut rng);
                            preset.sensor.altitude_cm = alt;
                            preset.sensor.distance_cm = dist;
                            preset.intent.initial_climb_cm = climb;
                            preset.intent.max_altitude_cm = max;
                            preset.intent.landing_altitude_cm = landing;
                            rig.now_us += 10_000;
                            set_world_c(&rig.fc, &w, rig.now_us);
                            rig.fc.write("rescueState", preset);
                            let mut r = rust_of(&preset);
                            let inp = inputs_of(&w, &rig.ap_cfg, rig.mincheck, rig.now_us);
                            rig.fc.call("initRescueValues");
                            let mut ctl = Controls {
                                alt: &mut rig.alt,
                                pos: &mut rig.pos,
                                yaw: &mut rig.yaw,
                            };
                            r.init_values(&inp, &mut ctl);
                            assert_rescue(&c_rescue(&rig.fc), &r, &what);
                            assert_target_velocity(&rig.fc, [0.0, 0.0], &what);
                        }
                    }
                }
            }
        }
    }
}
