// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich von `Checks::run` mit `performSanityChecks`
//! (`src/main/flight/gps_rescue_multirotor.c:293`): Nach jedem Durchlauf sind
//! `rescueState`, die `static`-Zähler der C-Funktion, die Nase-vorn-Merkung
//! (`headingRecovery`) und das Entschärfen (`armingFlags` gegen `r.disarm`)
//! gleich. Dazu gerichtete Abläufe an jeder Zeitgrenze, die `sanityChecks`-
//! Matrix, zu naher Start, fehlender Startpunkt, Absturz in jeder Phase und
//! der Uhrüberlauf über 2^32 µs.
//!
//! Die Aufgabe nennt `position.c:altitudeCm` für `getAltitudeCm()`; das
//! Static heißt im Original `filteredAltitudeCm` (`src/main/flight/position.c:57`).
//! Der Test schreibt `position.c:filteredAltitudeCm` und prüft in `make_rig`
//! über `fc.func`, dass `getAltitudeCm()` den Wert liefert.

mod common;

use bf_config::gen_pg::{AutopilotConfig, GpsRescueConfig};
use bf_flight::shared::{arming, Shared};
use bf_io::data::state_flag;
use bf_nav::ap_altitude::AltInputs;
use bf_nav::ap_position::PositionControl;
use bf_nav::input::{Estimate, EAST, NORTH, UP};
use bf_nav::rescue_checks::Checks;
use bf_nav::rescue_state::{Failure, Intent, Phase, Rescue, RescueInputs, Sensor};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{
    assert_bits, boot, c_rescue, pick, set_c_estimate, set_rescue_inputs, CRescue, CRescueIntent,
    CRescueSensor, Scene,
};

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

/// C-Zustand aus dem Rust-Zustand; die in Rust weggelassenen Felder
/// (`newGpsData`, `currentSpeedCmS`, `currentVelocityV`, `targetVelocityEF`)
/// liest `performSanityChecks` nicht, sie stehen auf 0.
fn c_of(r: &Rescue) -> CRescue {
    CRescue {
        phase: r.phase as u8,
        failure: r.failure as u8,
        sensor: CRescueSensor {
            gps_healthy: u8::from(r.sensor.gps_healthy),
            heading_ok: u8::from(r.sensor.heading_ok),
            new_gps_data: 0,
            xy_available: u8::from(r.sensor.xy_available),
            heading_deg: r.sensor.heading_deg,
            error_angle_deg: r.sensor.error_angle_deg,
            distance_cm: r.sensor.distance_cm,
            speed_cm_s: 0.0,
            velocity: [0.0; 2],
            position: r.sensor.position,
            altitude_cm: r.sensor.altitude_cm,
        },
        intent: CRescueIntent {
            max_altitude_cm: r.intent.max_altitude_cm,
            return_altitude_cm: r.intent.return_altitude_cm,
            target_altitude_cm: r.intent.target_altitude_cm,
            target_altitude_vel: r.intent.target_altitude_vel,
            descent_distance_cm: r.intent.descent_distance_cm,
            seconds_failing: r.intent.seconds_failing,
            landing_altitude_cm: r.intent.landing_altitude_cm,
            yaw_attenuator: r.intent.yaw_attenuator,
            target_heading_deg: r.intent.target_heading_deg,
            xy_start_ramp_gain: r.intent.xy_start_ramp_gain,
            xy_start_ramp: r.intent.xy_start_ramp,
            target_speed: r.intent.target_speed,
            target_velocity: [0.0; 2],
            initial_climb_cm: r.intent.initial_climb_cm,
        },
        is_available: u8::from(r.available),
        is_ok: u8::from(r.ok),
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
        what,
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
        what,
    );
    assert_eq!(c.is_available != 0, r.available, "{what}: isAvailable");
    assert_eq!(c.is_ok != 0, r.ok, "{what}: isOK");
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

/// Alle Eingaben eines Durchlaufs, auf beiden Seiten gleich.
#[derive(Clone, Copy)]
struct World {
    /// C: `getAltitudeCm()` (`filteredAltitudeCm`)
    filtered_altitude_cm: f32,
    /// Schätzung: UP-Achse ist C `getAltitudeCmControl()`, `valid_z` ist
    /// C `isAltitudeAvailable()`.
    est: Estimate,
    /// C: `STATE(GPS_FIX)`, `STATE(GPS_FIX_HOME)`, `gpsSol.numSat`
    gps_fix: bool,
    gps_fix_home: bool,
    num_sat: u8,
    /// C: `isRxReceivingSignal()`
    rx_receiving: bool,
    /// C: `crashRecoveryModeActive()`
    crash_recovery: bool,
}

/// Ruhige Welt: Höhen konstant, GPS gut, Empfang da, kein Absturz.
fn calm_world() -> World {
    World {
        filtered_altitude_cm: 5000.0,
        est: Estimate {
            position: [0.0, 0.0, 5000.0],
            valid_z: true,
            ..Estimate::default()
        },
        gps_fix: true,
        gps_fix_home: true,
        num_sat: 10,
        rx_receiving: true,
        crash_recovery: false,
    }
}

fn random_world(rng: &mut Rng) -> World {
    World {
        filtered_altitude_cm: rng.f32_range(-500.0, 20_000.0),
        est: Estimate {
            position: [
                rng.f32_range(-2000.0, 2000.0),
                rng.f32_range(-2000.0, 2000.0),
                rng.f32_range(-500.0, 20_000.0),
            ],
            valid_z: rng.next_u32().is_multiple_of(2),
            ..Estimate::default()
        },
        gps_fix: rng.next_u32().is_multiple_of(2),
        gps_fix_home: rng.next_u32().is_multiple_of(2),
        num_sat: pick(rng, 0, 50) as u8,
        rx_receiving: !rng.next_u32().is_multiple_of(4),
        crash_recovery: rng.next_u32().is_multiple_of(16),
    }
}

/// C-Seite und Rust-Seite mit frischem Regler für die Nase-vorn-Merkung.
struct Rig {
    fc: Fc,
    ap_cfg: AutopilotConfig,
    pos: PositionControl,
    now_us: u64,
}

/// Boot mit Landehöhe 5 m (500 cm). Prüft einmalig über `fc.func`, dass die
/// C-Seite die geschriebenen Eingaben so liest, wie `Checks::run` sie annimmt.
fn make_rig() -> Rig {
    let mut cfg = bf_oracle_fc::flight::test_config();
    cfg.get_mut::<AutopilotConfig>().landingAltitudeM = 5;
    let fc = boot(&cfg);
    let ap_cfg = *cfg.get::<AutopilotConfig>();
    // Nase-vorn-Zustand wie ein frischer Rust-Regler.
    fc.write("autopilot_multirotor.c:headingRecovery", false);
    fc.write("autopilot_multirotor.c:headingRecoveryPitchDeg", 0.0f32);
    // `getAltitudeCm()` liest `filteredAltitudeCm`.
    fc.write("position.c:filteredAltitudeCm", 1234.5f32);
    // SAFETY: `float getAltitudeCm(void)` aus position.c.
    let c_filtered = unsafe { fc.func::<extern "C" fn() -> f32>("getAltitudeCm")() };
    assert_bits(
        &[c_filtered],
        &[1234.5],
        "getAltitudeCm liest filteredAltitudeCm",
    );
    // Reglerhöhe und Höhenverfügbarkeit aus der Schätzung.
    let est_low = Estimate {
        position: [0.0, 0.0, 100.0],
        valid_z: true,
        ..Estimate::default()
    };
    set_c_estimate(&fc, &est_low);
    // SAFETY: `float getAltitudeCmControl(void)` aus position.c.
    let c_control = unsafe { fc.func::<extern "C" fn() -> f32>("getAltitudeCmControl")() };
    assert_bits(
        &[c_control],
        &[100.0],
        "getAltitudeCmControl liest die Schätzung",
    );
    // SAFETY: `bool isAltitudeAvailable(void)` aus position.c.
    assert!(unsafe { fc.func::<extern "C" fn() -> bool>("isAltitudeAvailable")() });
    // SAFETY: `bool isBelowLandingAltitude(void)` aus autopilot_multirotor.c.
    assert!(unsafe { fc.func::<extern "C" fn() -> bool>("isBelowLandingAltitude")() });
    let est_high = Estimate {
        position: [0.0, 0.0, 5000.0],
        valid_z: false,
        ..Estimate::default()
    };
    set_c_estimate(&fc, &est_high);
    assert!(!unsafe { fc.func::<extern "C" fn() -> bool>("isBelowLandingAltitude")() });
    assert!(!unsafe { fc.func::<extern "C" fn() -> bool>("isAltitudeAvailable")() });
    // Empfang.
    fc.write("rx.c:rxSignalReceived", true);
    // SAFETY: `bool isRxReceivingSignal(void)` aus rx.c.
    assert!(unsafe { fc.func::<extern "C" fn() -> bool>("isRxReceivingSignal")() });
    Rig {
        fc,
        ap_cfg,
        pos: PositionControl::new(&ap_cfg),
        now_us: 1_000_000,
    }
}

/// Ein Durchlauf auf beiden Seiten mit gleichen Eingaben, danach der ganze
/// Vergleich. Die Uhr steht schon; `r.disarm` wird vorher gelöscht und
/// `armingFlags` auf scharf gesetzt (der Aufrufer führt das Entschärfen aus).
fn run_pass(
    rig: &mut Rig,
    r: &mut Rescue,
    checks: &mut Checks,
    w: &World,
    cfg: &GpsRescueConfig,
    what: &str,
) {
    r.disarm = false;
    // C-Seite: Uhr, Satelliten, State-Flags, scharf, Schätzung, Rettungszustand,
    // gefilterte Höhe, Empfang, Konfiguration, Absturzerkennung.
    let mut scene = Scene::new(rig.now_us as u32);
    scene.raw.num_sat = w.num_sat;
    scene.raw.arming_flags = arming::ARMED;
    let mut flags = 0u8;
    if w.gps_fix {
        flags |= state_flag::GPS_FIX;
    }
    if w.gps_fix_home {
        flags |= state_flag::GPS_FIX_HOME;
    }
    scene.raw.state_flags = flags;
    scene.write_c(&rig.fc);
    rig.fc.set_time(rig.now_us);
    set_c_estimate(&rig.fc, &w.est);
    rig.fc.write("rescueState", c_of(r));
    rig.fc
        .write("position.c:filteredAltitudeCm", w.filtered_altitude_cm);
    rig.fc.write("rx.c:rxSignalReceived", w.rx_receiving);
    rig.fc.write("gpsRescueConfig_System", *cfg);
    set_rescue_inputs(&rig.fc, false, w.crash_recovery);

    // Rust-Seite: dieselben Eingaben. `gps_healthy`, `heading_valid` und
    // `home_point_once` liest `performSanityChecks` nicht.
    let mut sh = Shared::new();
    sh.rx_receiving = w.rx_receiving;
    let inp = RescueInputs {
        alt: AltInputs {
            now_us: rig.now_us as u32,
            est: &w.est,
            cos_tilt: 1.0,
            cfg: &rig.ap_cfg,
            mincheck: 1100,
        },
        sh: &sh,
        cfg,
        filtered_altitude_cm: w.filtered_altitude_cm,
        gps_healthy: false,
        heading_valid: true,
        gps_fix: w.gps_fix,
        gps_fix_home: w.gps_fix_home,
        num_sat: w.num_sat,
        crash_recovery: w.crash_recovery,
        home_point_once: false,
    };

    // Beide Seiten rechnen.
    call0(&rig.fc, "gps_rescue_multirotor.c:performSanityChecks");
    checks.run(r, &inp, &mut rig.pos);

    // Vergleich nach jedem Durchlauf.
    assert_rescue(&c_rescue(&rig.fc), r, what);
    assert_checks(&c_checks(&rig.fc), checks, what);
    assert_eq!(
        rig.fc
            .read::<bool>("autopilot_multirotor.c:headingRecovery"),
        rig.pos.pitch_forward(),
        "{what}: headingRecovery"
    );
    assert_eq!(
        (rig.fc.read::<u8>("armingFlags") & arming::ARMED) == 0,
        r.disarm,
        "{what}: entschärft"
    );
}

/// `GpsRescueConfig` für die gerichteten Abläufe; gelesen wird nur
/// `sanityChecks`.
fn res_cfg(sanity_checks: u8) -> GpsRescueConfig {
    GpsRescueConfig {
        minStartDistM: 20,
        altitudeMode: 0,
        _pad3: [0],
        initialClimbM: 10,
        ascendRate: 500,
        returnAltitudeM: 50,
        groundSpeedCmS: 500,
        descentDistanceM: 200,
        descendRate: 250,
        sanityChecks: sanity_checks,
        minSats: 6,
        allowArmingWithoutFix: 0,
        _pad19: [0],
    }
}

/// Rettungszustand für die gerichteten Abläufe: gesund, verfügbar, 10 000 cm
/// vom Start, Zielhöhe wie die gefilterte Höhe, Sinkdistance 20 000 cm.
fn base_rescue(phase: Phase) -> Rescue {
    Rescue {
        phase,
        failure: Failure::Healthy,
        sensor: Sensor {
            gps_healthy: true,
            distance_cm: 10_000.0,
            ..Sensor::default()
        },
        intent: Intent {
            target_altitude_cm: 5000.0,
            descent_distance_cm: 20_000.0,
            ..Intent::default()
        },
        available: true,
        ok: true,
        disarm: false,
    }
}

/// `Checks` mit Sekundentakt ab dem ersten Durchlauf und `prev`-Werten, die
/// zur Welt passen (Änderungen also 0).
fn tick_from_start(w: &World, r: &Rescue) -> Checks {
    Checks {
        prev_altitude_cm: w.filtered_altitude_cm,
        prev_target_altitude_cm: r.intent.target_altitude_cm,
        previous_distance_to_home_cm: r.sensor.distance_cm,
        ..Checks::new()
    }
}

/// `Checks` ohne Sekundentakt für die nächsten Durchläufe: `lastSanityCheck`
/// liegt in der Zukunft, die Differenz bleibt negativ.
fn no_tick(rig: &Rig) -> Checks {
    Checks {
        one_second_passed: false,
        last_sanity_check: rig.now_us.wrapping_add(500_000) as u32,
        ..Checks::new()
    }
}

/// Ein gerichteter Ablauf: Ausgangszustand auf beiden Seiten, dann `n`
/// Durchläufe zu je `dt_us` Mikrosekunden, nach jedem verglichen.
/// Gibt den Endzustand zurück.
#[allow(clippy::too_many_arguments)] // Aufrufstellen bleiben so lesbar
fn directed(
    rig: &mut Rig,
    r: &Rescue,
    checks: &Checks,
    w: &World,
    sanity: u8,
    n: usize,
    dt_us: u64,
    what: &str,
) -> (Rescue, Checks) {
    let mut r = *r;
    let mut checks = *checks;
    rig.fc.write("rescueState", c_of(&r));
    set_c_checks(&rig.fc, &cks_of(&checks));
    let cfg = res_cfg(sanity);
    for i in 0..n {
        rig.now_us = rig.now_us.wrapping_add(dt_us);
        let what = format!("{what} [{i}]");
        run_pass(rig, &mut r, &mut checks, w, &cfg, &what);
    }
    (r, checks)
}

/// Zufälliger Rettungszustand zum Folgenbeginn.
fn random_rescue(rng: &mut Rng) -> Rescue {
    Rescue {
        phase: phase_of(pick(rng, 0, 9) as u8),
        failure: failure_of(pick(rng, 0, 9) as u8),
        sensor: Sensor {
            gps_healthy: rng.next_u32().is_multiple_of(2),
            heading_ok: rng.next_u32().is_multiple_of(2),
            xy_available: rng.next_u32().is_multiple_of(2),
            heading_deg: rng.f32_range(-360.0, 720.0),
            error_angle_deg: rng.f32_range(-180.0, 180.0),
            distance_cm: rng.f32_range(0.0, 300_000.0),
            position: [
                rng.f32_range(-2000.0, 2000.0),
                rng.f32_range(-2000.0, 2000.0),
            ],
            altitude_cm: rng.f32_range(-500.0, 20_000.0),
        },
        intent: Intent {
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
            initial_climb_cm: rng.f32_range(0.0, 10_000.0),
        },
        available: rng.next_u32().is_multiple_of(2),
        ok: rng.next_u32().is_multiple_of(2),
        disarm: false,
    }
}

/// 400 Folgen zu 6000 Durchläufen mit zufälligen Eingaben und zufällig
/// gewechselten Phasen, je Durchlauf 10 ms bis 1,2 s weiter; nach jedem
/// Durchlauf ist alles gleich.
#[test]
fn matches_c() {
    let mut rig = make_rig();
    let mut rng = Rng::new(1562);
    for seq in 0..400 {
        let mut checks = Checks::new();
        set_c_checks(&rig.fc, &cks_of(&checks));
        let mut r = random_rescue(&mut rng);
        rig.fc.write("rescueState", c_of(&r));
        for pass in 0..6000 {
            rig.now_us = rig
                .now_us
                .wrapping_add(pick(&mut rng, 10, 1200) as u64 * 1000);
            let w = random_world(&mut rng);
            // Der Test wechselt die Phasen selbst zufällig.
            if rng.next_u32().is_multiple_of(3) {
                r.phase = phase_of(pick(&mut rng, 0, 9) as u8);
            }
            r.sensor.distance_cm = rng.f32_range(0.0, 300_000.0);
            r.sensor.gps_healthy = rng.next_u32().is_multiple_of(2);
            if rng.next_u32().is_multiple_of(8) {
                r.failure = failure_of(pick(&mut rng, 0, 9) as u8);
            }
            if rng.next_u32().is_multiple_of(8) {
                r.available = rng.next_u32().is_multiple_of(2);
            }
            r.intent.target_altitude_cm = rng.f32_range(-500.0, 20_000.0);
            r.intent.target_speed = rng.f32_range(0.0, 3000.0);
            r.intent.descent_distance_cm = rng.f32_range(0.0, 50_000.0);
            if rng.next_u32().is_multiple_of(16) {
                r.intent.seconds_failing = pick(&mut rng, -5, 25) as i8;
            }
            let mut cfg = res_cfg(0);
            cfg.sanityChecks = pick(&mut rng, 0, 3) as u8;
            let what = format!("Folge {seq} Durchlauf {pass}");
            run_pass(&mut rig, &mut r, &mut checks, &w, &cfg, &what);
        }
    }
}

/// 10 s ohne Steigen in `AttainAlt`: bei 9 s noch gesund, bei 10 s `Stalled`
/// mit der gefilterten Höhe als neuer Zielhöhe.
#[test]
fn limit_attain_alt() {
    let mut rig = make_rig();
    let w = calm_world();
    let r0 = base_rescue(Phase::AttainAlt);
    let c0 = tick_from_start(&w, &r0);
    // Zielhöhe und gefilterte Höhe konstant: Fehler 0, also +1 je Sekunde.
    let (r, c) = directed(
        &mut rig,
        &r0,
        &c0,
        &w,
        0,
        9,
        1_100_000,
        "attain_alt bis 9 s",
    );
    assert_eq!(r.intent.seconds_failing, 9, "9 s gezählt");
    assert_eq!(r.failure, Failure::Healthy, "bei 9 s noch gesund");
    let (r, c) = directed(&mut rig, &r, &c, &w, 0, 1, 1_100_000, "attain_alt bei 10 s");
    assert_eq!(r.failure, Failure::Stalled, "bei 10 s Stalled");
    assert_eq!(r.intent.seconds_failing, 0, "Zähler zurückgesetzt");
    assert_bits(
        &[r.intent.target_altitude_cm],
        &[w.filtered_altitude_cm],
        "Zielhöhe ist die gefilterte Höhe",
    );
    // Der Zähler läuft ab dem nächsten Durchlauf wieder.
    let (r, _) = directed(&mut rig, &r, &c, &w, 0, 2, 1_100_000, "attain_alt danach");
    assert_eq!(r.intent.seconds_failing, 2, "Zähler läuft weiter");
}

/// 15 s Nase vorn in `PitchForward`: bei 14 s noch die Phase, bei 15 s
/// Notabstieg und Nase-vorn aus.
#[test]
fn limit_pitch_forward() {
    let mut rig = make_rig();
    // Die Phase hat die Nase-vorn-Override aktiviert.
    rig.pos.set_pitch_forward(true);
    rig.fc.write("autopilot_multirotor.c:headingRecovery", true);
    rig.fc
        .write("autopilot_multirotor.c:headingRecoveryPitchDeg", 35.0f32);
    let w = calm_world();
    let r0 = base_rescue(Phase::PitchForward);
    let c0 = tick_from_start(&w, &r0);
    let (r, c) = directed(
        &mut rig,
        &r0,
        &c0,
        &w,
        0,
        14,
        1_100_000,
        "pitch_forward bis 14 s",
    );
    assert_eq!(r.phase, Phase::PitchForward, "bei 14 s noch Nase vorn");
    assert_eq!(r.intent.seconds_failing, 14, "14 s gezählt");
    assert!(rig.pos.pitch_forward(), "Override noch aktiv");
    let (r, _) = directed(
        &mut rig,
        &r,
        &c,
        &w,
        0,
        1,
        1_100_000,
        "pitch_forward bei 15 s",
    );
    assert_eq!(r.phase, Phase::EmergDescent, "bei 15 s Notabstieg");
    assert_eq!(r.intent.seconds_failing, 0, "Zähler zurückgesetzt");
    assert!(!rig.pos.pitch_forward(), "Override beendet");
    assert!(!r.disarm, "Höhe gültig: kein Entschärfen");
}

/// 10 s Drehen in `Rotate`: nahe am Start geht es in den Abstieg, fern vom
/// Start nach Hause.
#[test]
fn limit_rotate() {
    let mut rig = make_rig();
    let w = calm_world();
    for (near, expected) in [(true, Phase::Descent), (false, Phase::FlyHome)] {
        let what = format!("rotate nah {near}");
        let mut r0 = base_rescue(Phase::Rotate);
        // Sinkdistance 20 000 cm: 1000 cm sind nah, 100 000 cm fern.
        r0.sensor.distance_cm = if near { 1000.0 } else { 100_000.0 };
        let c0 = tick_from_start(&w, &r0);
        let (r, c) = directed(&mut rig, &r0, &c0, &w, 0, 9, 1_100_000, &what);
        assert_eq!(r.phase, Phase::Rotate, "{what}: bei 9 s noch Drehen");
        assert_eq!(r.intent.seconds_failing, 9, "{what}: 9 s gezählt");
        let (r, _) = directed(&mut rig, &r, &c, &w, 0, 1, 1_100_000, &what);
        assert_eq!(r.phase, expected, "{what}: bei 10 s Wechsel");
        assert_eq!(r.intent.seconds_failing, 0, "{what}: Zähler zurückgesetzt");
    }
}

/// 20 s ohne Fortschritt in `FlyHome`: bei 19 s noch gesund, bei 20 s
/// `Flyaway`.
#[test]
fn limit_fly_home() {
    let mut rig = make_rig();
    let w = calm_world();
    let mut r0 = base_rescue(Phase::FlyHome);
    // Schwelle 0.2 * 500 = 100 cm/s; die Entfernung bleibt stehen, also
    // velocityToHome = 0 < 100 und +1 je Sekunde.
    r0.intent.target_speed = 500.0;
    let c0 = tick_from_start(&w, &r0);
    let (r, c) = directed(
        &mut rig,
        &r0,
        &c0,
        &w,
        0,
        19,
        1_100_000,
        "fly_home bis 19 s",
    );
    assert_eq!(r.intent.seconds_failing, 19, "19 s ohne Fortschritt");
    assert_eq!(r.failure, Failure::Healthy, "bei 19 s noch gesund");
    let (r, _) = directed(&mut rig, &r, &c, &w, 0, 1, 1_100_000, "fly_home bei 20 s");
    assert_eq!(r.failure, Failure::Flyaway, "bei 20 s Flyaway");
    assert_eq!(r.intent.seconds_failing, 0, "Zähler zurückgesetzt");
}

/// 15 s wenig Satelliten: bei 14 s noch kein `LowSats`, bei 15 s schon.
/// Einmal ohne Fix, einmal mit Fix aber zu wenigen Satelliten.
#[test]
fn limit_low_sats() {
    let mut rig = make_rig();
    for (gps_fix, num_sat) in [(false, 10u8), (true, 3u8)] {
        let what = format!("low_sats fix {gps_fix} sat {num_sat}");
        let mut w = calm_world();
        w.gps_fix = gps_fix;
        w.num_sat = num_sat;
        // Phase Landing über der Landehöhe mit Empfang: der Zweig nullt nur
        // secondsFailing und stört den Satellitenzähler nicht.
        let r0 = base_rescue(Phase::Landing);
        let c0 = tick_from_start(&w, &r0);
        let (r, c) = directed(&mut rig, &r0, &c0, &w, 0, 14, 1_100_000, &what);
        assert_eq!(c.seconds_low_sats, 14, "{what}: 14 s gezählt");
        assert_ne!(
            r.failure,
            Failure::LowSats,
            "{what}: bei 14 s noch kein LowSats"
        );
        let (r, c) = directed(&mut rig, &r, &c, &w, 0, 1, 1_100_000, &what);
        assert_eq!(c.seconds_low_sats, 15, "{what}: 15 s");
        assert_eq!(r.failure, Failure::LowSats, "{what}: bei 15 s LowSats");
    }
}

/// 15 s Nichtstun in `DoNothing`: bei 14 s noch die Phase, bei 15 s Abstieg.
#[test]
fn limit_do_nothing() {
    let mut rig = make_rig();
    let w = calm_world();
    let r0 = base_rescue(Phase::DoNothing);
    let c0 = tick_from_start(&w, &r0);
    let (r, c) = directed(
        &mut rig,
        &r0,
        &c0,
        &w,
        0,
        14,
        1_100_000,
        "do_nothing bis 14 s",
    );
    assert_eq!(r.phase, Phase::DoNothing, "bei 14 s noch Nichtstun");
    assert_eq!(c.seconds_doing_nothing, 14, "14 s gezählt");
    let (r, c) = directed(&mut rig, &r, &c, &w, 0, 1, 1_100_000, "do_nothing bei 15 s");
    assert_eq!(r.phase, Phase::Descent, "bei 15 s Abstieg");
    assert_eq!(c.seconds_doing_nothing, 0, "Zähler zurückgesetzt");
}

/// 15 s im Abstieg zu langsam in `Descent`: bei 14 s noch Abstieg, bei 15 s
/// Landung. Die Zielhöhe bleibt konstant, der Höhenzweig bleibt aus.
#[test]
fn limit_descent_slow() {
    let mut rig = make_rig();
    let w = calm_world();
    let mut r0 = base_rescue(Phase::Descent);
    r0.intent.target_speed = 500.0;
    let c0 = tick_from_start(&w, &r0);
    let (r, c) = directed(
        &mut rig,
        &r0,
        &c0,
        &w,
        0,
        14,
        1_100_000,
        "descent_slow bis 14 s",
    );
    assert_eq!(r.phase, Phase::Descent, "bei 14 s noch Abstieg");
    assert_eq!(c.seconds_too_slow, 14, "14 s gezählt");
    assert_eq!(r.intent.seconds_failing, 0, "Höhenzweig aus");
    let (r, c) = directed(
        &mut rig,
        &r,
        &c,
        &w,
        0,
        1,
        1_100_000,
        "descent_slow bei 15 s",
    );
    assert_eq!(r.phase, Phase::Landing, "bei 15 s Landung");
    assert_eq!(c.seconds_too_slow, 0, "Zähler zurückgesetzt");
}

/// 15 s am Boden in `Landing`: unter der Landehöhe oder ohne Empfang zählt
/// der Zweig, bei 15 s wird entschärft. Gegenprobe über der Landehöhe mit
/// Empfang: der Zweig nullt nur.
#[test]
fn limit_landing() {
    let mut rig = make_rig();
    for (below, rx) in [(true, true), (false, false)] {
        let what = format!("landing darunter {below} empfang {rx}");
        let mut w = calm_world();
        w.rx_receiving = rx;
        if below {
            w.est.position[UP] = 100.0; // unter 500 cm Landehöhe
        }
        // sonst: 5000 cm darüber, aber hardFailsafe (kein Empfang)
        let r0 = base_rescue(Phase::Landing);
        let c0 = tick_from_start(&w, &r0);
        let (r, c) = directed(&mut rig, &r0, &c0, &w, 0, 14, 1_100_000, &what);
        assert_eq!(r.phase, Phase::Landing, "{what}: bei 14 s noch Landung");
        assert_eq!(r.intent.seconds_failing, 14, "{what}: 14 s gezählt");
        assert!(!r.disarm, "{what}: bei 14 s noch nicht entschärft");
        let (r, _) = directed(&mut rig, &r, &c, &w, 0, 1, 1_100_000, &what);
        assert_eq!(r.phase, Phase::Idle, "{what}: bei 15 s entschärft");
        assert!(r.disarm, "{what}: disarm gesetzt");
        assert_eq!(r.intent.seconds_failing, 0, "{what}: Zähler zurückgesetzt");
    }
    // Gegenprobe: über der Landehöhe mit Empfang nullt der Zweig nur. Mit
    // Takt, damit der Phasen-Switch überhaupt erreicht wird.
    let w = calm_world();
    let mut r0 = base_rescue(Phase::Landing);
    r0.intent.seconds_failing = 7;
    let c0 = tick_from_start(&w, &r0);
    let (r, _) = directed(
        &mut rig,
        &r0,
        &c0,
        &w,
        0,
        1,
        1_100_000,
        "landing Gegenprobe",
    );
    assert_eq!(r.intent.seconds_failing, 0, "Zähler genullt");
    assert_eq!(r.phase, Phase::Landing, "Phase bleibt");
    assert!(!r.disarm, "nicht entschärft");
}

/// `sanityChecks` 0 bis 3 mit und ohne Empfang, mit und ohne gültige Höhe
/// und mit und ohne Verfügbarkeit, jeweils mit anstehendem Fehler.
#[test]
fn sanity_checks_matrix() {
    let mut rig = make_rig();
    let w0 = calm_world();
    for sanity in 0..=3u8 {
        for rx in [true, false] {
            for valid_z in [true, false] {
                for available in [true, false] {
                    let what =
                        format!("sanity {sanity} rx {rx} valid_z {valid_z} verfügbar {available}");
                    let mut w = w0;
                    w.rx_receiving = rx;
                    w.est.valid_z = valid_z;
                    let mut r0 = base_rescue(Phase::FlyHome);
                    r0.failure = Failure::GpsLost; // Fehler steht an
                    r0.available = available;
                    r0.intent.seconds_failing = 3;
                    let c0 = no_tick(&rig);
                    let (r, _) = directed(&mut rig, &r0, &c0, &w, sanity, 1, 10_000, &what);
                    let hard = !rx;
                    let emerg = match sanity {
                        1 => true,
                        2 => hard,
                        _ => !available && hard,
                    };
                    assert!(!r.ok, "{what}: isOK falsch bei anstehendem Fehler");
                    if emerg {
                        if valid_z {
                            assert_eq!(r.phase, Phase::EmergDescent, "{what}: Notabstieg");
                            assert_eq!(r.intent.seconds_failing, 0, "{what}: Zähler null");
                            assert!(!r.disarm, "{what}: nicht entschärft");
                        } else {
                            assert_eq!(r.phase, Phase::Idle, "{what}: ohne Höhe entschärft");
                            assert!(r.disarm, "{what}: disarm gesetzt");
                        }
                    } else {
                        assert_eq!(r.phase, Phase::FlyHome, "{what}: Phase bleibt");
                        assert_eq!(r.intent.seconds_failing, 3, "{what}: Zähler bleibt");
                        assert!(!r.disarm, "{what}: nicht entschärft");
                    }
                }
            }
        }
    }
}

/// Start in `Initialize` näher als 5 m unter der Landehöhe: entschärft und
/// zurück. Grenzen: genau 500 cm ist nicht zu nah, genau auf der Landehöhe
/// ist nicht darunter.
#[test]
fn start_too_close_below_landing() {
    let mut rig = make_rig();
    let w0 = calm_world();
    for (dist, alt, expect_disarm) in [
        (499.0f32, 100.0f32, true),
        (499.9, 499.9, true),
        (500.0, 100.0, false),
        (499.0, 500.0, false),
        (1000.0, 100.0, false),
    ] {
        let what = format!("too_close entfernung {dist} höhe {alt}");
        let mut w = w0;
        w.est.position[UP] = alt;
        let mut r0 = base_rescue(Phase::Initialize);
        r0.sensor.distance_cm = dist;
        r0.failure = Failure::GpsLost; // bleibt beim frühen Return stehen
        r0.intent.seconds_failing = 5;
        let c0 = no_tick(&rig);
        let (r, c) = directed(&mut rig, &r0, &c0, &w, 0, 1, 10_000, &what);
        if expect_disarm {
            assert_eq!(r.phase, Phase::Idle, "{what}: entschärft");
            assert!(r.disarm, "{what}: disarm gesetzt");
            assert_eq!(r.failure, Failure::GpsLost, "{what}: Fehler unverändert");
            assert_eq!(r.intent.seconds_failing, 0, "{what}: Zähler null");
            assert_bits(
                &[c.prev_altitude_cm, c.previous_distance_to_home_cm],
                &[c0.prev_altitude_cm, c0.previous_distance_to_home_cm],
                "{what}: prev-Werte unverändert",
            );
        } else {
            assert_eq!(
                r.phase,
                Phase::Initialize,
                "{what}: Initialisieren läuft weiter"
            );
            assert!(!r.disarm, "{what}: nicht entschärft");
            assert_eq!(r.failure, Failure::Healthy, "{what}: Startpunkt da");
            assert!(r.ok, "{what}: isOK");
            assert_eq!(r.intent.seconds_failing, 0, "{what}: Zähler genullt");
            assert_bits(
                &[c.prev_altitude_cm],
                &[w.filtered_altitude_cm],
                "{what}: prev Höhe",
            );
            assert_bits(
                &[c.prev_target_altitude_cm],
                &[r0.intent.target_altitude_cm],
                "{what}: prev Zielhöhe",
            );
            assert_bits(
                &[c.previous_distance_to_home_cm],
                &[dist],
                "{what}: prev Entfernung",
            );
        }
    }
}

/// Start ohne Startpunkt: `NoHomePoint`; mit `sanityChecks` 1 noch im
/// Initialisierungsdurchlauf der Notabstieg.
#[test]
fn start_without_home_point() {
    let mut rig = make_rig();
    let r0 = base_rescue(Phase::Initialize);
    // Ohne Startpunkt, sanityChecks 0, verfügbar, Empfang: Fehler steht nur an.
    let mut w = calm_world();
    w.gps_fix_home = false;
    let c0 = no_tick(&rig);
    let (r, _) = directed(
        &mut rig,
        &r0,
        &c0,
        &w,
        0,
        1,
        10_000,
        "ohne Startpunkt sanity 0",
    );
    assert_eq!(r.failure, Failure::NoHomePoint, "NoHomePoint");
    assert!(!r.ok, "isOK falsch");
    assert_eq!(r.phase, Phase::Initialize, "Phase bleibt");
    assert!(!r.disarm, "nicht entschärft");
    // Mit Startpunkt gesund.
    let w = calm_world();
    let c0 = no_tick(&rig);
    let (r, _) = directed(&mut rig, &r0, &c0, &w, 0, 1, 10_000, "mit Startpunkt");
    assert_eq!(r.failure, Failure::Healthy, "gesund");
    assert!(r.ok, "isOK");
    // sanityChecks 1: Notabstieg noch im Initialisierungsdurchlauf.
    let mut w = calm_world();
    w.gps_fix_home = false;
    let c0 = no_tick(&rig);
    let (r, _) = directed(
        &mut rig,
        &r0,
        &c0,
        &w,
        1,
        1,
        10_000,
        "ohne Startpunkt sanity 1",
    );
    assert_eq!(r.failure, Failure::NoHomePoint, "NoHomePoint");
    assert_eq!(
        r.phase,
        Phase::EmergDescent,
        "Notabstieg bei sanityChecks 1"
    );
    assert!(!r.disarm, "Höhe gültig: kein Entschärfen");
}

/// Absturz in jeder Phase: ab `Initialize` wird entschärft; `Idle` kehrt vor
/// der Absturzprüfung zurück.
#[test]
fn crash_in_every_phase() {
    let mut rig = make_rig();
    let mut w = calm_world();
    w.crash_recovery = true;
    for p in 0..=9u8 {
        let what = format!("Absturz in Phase {p}");
        let r0 = base_rescue(phase_of(p));
        let c0 = no_tick(&rig);
        let (r, _) = directed(&mut rig, &r0, &c0, &w, 0, 1, 10_000, &what);
        if p == 0 {
            assert_eq!(r.phase, Phase::Idle, "{what}: Idle bleibt");
            assert!(!r.disarm, "{what}: Idle entschärft nicht");
            assert_eq!(r.failure, Failure::Healthy, "{what}: gesund");
        } else {
            assert_eq!(r.phase, Phase::Idle, "{what}: entschärft");
            assert!(r.disarm, "{what}: disarm gesetzt");
            assert_eq!(r.intent.seconds_failing, 0, "{what}: Zähler null");
        }
    }
}

/// F-096: Die Absturzerkennung entschärft, die Funktion kehrt aber nicht
/// zurück. Steht schon ein Fehler an und ist die Höhe gültig, setzt der
/// Notabstieg die Phase von Idle gleich wieder auf EmergDescent; `disarm`
/// bleibt gesetzt. Ohne gültige Höhe bleibt es beim Entschärfen.
#[test]
fn rescue_in_c_can_disarm() {
    let mut rig = make_rig();
    let mut r0 = base_rescue(Phase::FlyHome);
    r0.failure = Failure::GpsLost; // Fehler steht schon an
    r0.intent.seconds_failing = 7;
    let mut w = calm_world();
    w.crash_recovery = true;
    let c0 = no_tick(&rig);
    let (r, _) = directed(&mut rig, &r0, &c0, &w, 1, 1, 10_000, "F-096 mit Höhe");
    assert!(r.disarm, "entschärft");
    assert_eq!(
        r.phase,
        Phase::EmergDescent,
        "C-COMPAT(F-096): Phase wieder Notabstieg"
    );
    assert_eq!(r.intent.seconds_failing, 0, "Zähler null");
    assert!(!r.ok, "isOK falsch");
    // Ohne gültige Höhe bleibt es beim Entschärfen.
    let mut w = calm_world();
    w.crash_recovery = true;
    w.est.valid_z = false;
    let c0 = no_tick(&rig);
    let (r, _) = directed(&mut rig, &r0, &c0, &w, 1, 1, 10_000, "F-096 ohne Höhe");
    assert!(r.disarm, "entschärft");
    assert_eq!(r.phase, Phase::Idle, "ohne Höhe kein Notabstieg");
}

/// Die Uhr läuft über 2^32 µs hinweg: die Zeitdifferenz bleibt mit
/// `wrapping_sub` positiv, der Sekundentakt läuft weiter. Bei negativer
/// Differenz (Uhr zurück) gibt es keinen Takt.
#[test]
fn time_wraps_u32() {
    let mut rig = make_rig();
    rig.now_us = (1u64 << 32) - 500_000;
    let w = calm_world();
    let r0 = base_rescue(Phase::DoNothing);
    let c0 = Checks {
        one_second_passed: false,
        last_sanity_check: ((1u64 << 32) - 500_000) as u32,
        ..Checks::new()
    };
    // Je 1,1 s: über den Überlauf hinweg bleibt die Differenz 1,1 s.
    let (r, c) = directed(&mut rig, &r0, &c0, &w, 0, 3, 1_100_000, "Überlauf");
    assert_eq!(c.seconds_doing_nothing, 3, "Takt läuft über 2^32 µs hinweg");
    assert_eq!(r.phase, Phase::DoNothing, "Phase bleibt");
    // Negative Differenz: kein Takt.
    let c0 = Checks {
        one_second_passed: false,
        last_sanity_check: rig.now_us.wrapping_add(500_000) as u32,
        ..Checks::new()
    };
    let (_, c) = directed(&mut rig, &r, &c0, &w, 0, 2, 10_000, "Uhr zurück");
    assert_eq!(
        c.seconds_doing_nothing, 0,
        "kein Takt bei negativer Differenz"
    );
}

/// NaN und ±unendlich in den Gleitkomma-Eingaben: `Rng::f32_range` erzeugt
/// sie nie, darum prüft dieser Test die IEEE-Randfälle gerichtet gegen C.
/// Nach jedem Durchlauf muss alles bitgleich sein; Vergleiche mit NaN sind
/// in C und Rust gleich falsch, `x == 0.0` gilt auch für −0,0.
#[test]
fn nan_and_inf_inputs() {
    let mut rig = make_rig();
    let nan = f32::NAN;
    let inf = f32::INFINITY;
    // (Name, gefilterte Höhe, Reglerhöhe UP, Entfernung, Zielhöhe, Zielgeschwindigkeit)
    let cases: [(&str, f32, f32, f32, f32, f32); 9] = [
        ("gefiltert NaN", nan, 5000.0, 10_000.0, 5000.0, 500.0),
        ("regler NaN", 5000.0, nan, 10_000.0, 5000.0, 500.0),
        ("entfernung NaN", 5000.0, 5000.0, nan, 5000.0, 500.0),
        ("zielhöhe NaN", 5000.0, 5000.0, 10_000.0, nan, 500.0),
        ("ziel speed NaN", 5000.0, 5000.0, 10_000.0, 5000.0, nan),
        ("gefiltert +inf", inf, 5000.0, 10_000.0, 5000.0, 500.0),
        (
            "gefiltert -inf",
            f32::NEG_INFINITY,
            5000.0,
            10_000.0,
            5000.0,
            500.0,
        ),
        ("zielhöhe +inf", 5000.0, 5000.0, 10_000.0, inf, 500.0),
        ("beide +inf", inf, 5000.0, 10_000.0, inf, 500.0),
    ];
    for (name, filt, ctrl, dist, target, speed) in cases {
        for phase in [
            Phase::Initialize,
            Phase::AttainAlt,
            Phase::PitchForward,
            Phase::Rotate,
            Phase::FlyHome,
            Phase::Descent,
            Phase::Landing,
            Phase::EmergDescent,
            Phase::DoNothing,
        ] {
            let what = format!("{name} phase {phase:?}");
            let mut w = calm_world();
            w.filtered_altitude_cm = filt;
            w.est.position[UP] = ctrl;
            let mut r0 = base_rescue(phase);
            r0.sensor.distance_cm = dist;
            r0.intent.target_altitude_cm = target;
            r0.intent.target_speed = speed;
            // prev-Werte aus der Welt: die Änderungen stammen aus dem Fall.
            let c0 = tick_from_start(&w, &r0);
            let _ = directed(&mut rig, &r0, &c0, &w, 0, 3, 1_100_000, &what);
        }
    }
    // −0,0 gegen 0,0: `targetAltitudeChange == 0.0f` gilt in C auch für −0,0,
    // der fabsf-Zweig muss laufen statt der Division.
    let w = calm_world();
    let mut r0 = base_rescue(Phase::Descent);
    r0.intent.target_altitude_cm = 0.0;
    let mut c0 = tick_from_start(&w, &r0);
    c0.prev_target_altitude_cm = -0.0;
    let _ = directed(&mut rig, &r0, &c0, &w, 0, 2, 1_100_000, "prev Ziel −0,0");
    // NaN in den prev-Statics.
    let mut r0 = base_rescue(Phase::FlyHome);
    r0.intent.target_speed = 500.0;
    let mut c0 = tick_from_start(&w, &r0);
    c0.prev_altitude_cm = f32::NAN;
    c0.prev_target_altitude_cm = f32::NAN;
    c0.previous_distance_to_home_cm = f32::NAN;
    let _ = directed(&mut rig, &r0, &c0, &w, 0, 2, 1_100_000, "prev Statics NaN");
}

/// Überlauf der `int8_t`-Zähler an der 127-Grenze: Im Zufallstest sind die
/// Zähler ohne Klemme (`PitchForward`, `DoNothing`) nie über 15 hinaus
/// gekommen. C läuft bei `int8_t` über (Zweierkomplement), Rust mit
/// `wrapping_add`; nach jedem Durchlauf muss alles gleich sein.
#[test]
fn counter_wrap_at_127() {
    let mut rig = make_rig();
    let w = calm_world();

    // secondsLowSats 127 mit zu wenigen Satelliten: +1 läuft zu −128 über,
    // MAX(0, …) fängt es auf 0. 126 → 127 löst dagegen LowSats aus.
    let mut w_low = w;
    w_low.gps_fix = false;
    let r0 = base_rescue(Phase::Landing);
    let mut c0 = tick_from_start(&w_low, &r0);
    c0.seconds_low_sats = 127;
    let (r, c) = directed(&mut rig, &r0, &c0, &w_low, 0, 1, 1_100_000, "low_sats 127");
    assert_eq!(c.seconds_low_sats, 0, "127 + 1 überläuft, MAX(0, …) → 0");
    assert_ne!(r.failure, Failure::LowSats, "0 < 15: kein LowSats");
    let mut c0 = tick_from_start(&w_low, &r0);
    c0.seconds_low_sats = 126;
    let (r, c) = directed(&mut rig, &r0, &c0, &w_low, 0, 1, 1_100_000, "low_sats 126");
    assert_eq!(c.seconds_low_sats, 127, "126 + 1 = 127");
    assert_eq!(r.failure, Failure::LowSats, "127 ≥ 15: LowSats");

    // secondsFailing 127 in PitchForward: +1 ohne MAX-Klemme läuft zu −128
    // über, die Phase bleibt (−128 < 15).
    let mut r0 = base_rescue(Phase::PitchForward);
    r0.intent.seconds_failing = 127;
    let c0 = tick_from_start(&w, &r0);
    let (r, _) = directed(&mut rig, &r0, &c0, &w, 0, 1, 1_100_000, "pitch_forward 127");
    assert_eq!(r.intent.seconds_failing, -128, "Überlauf ohne Klemme");
    assert_eq!(r.phase, Phase::PitchForward, "−128 < 15: Phase bleibt");

    // secondsDoingNothing 127 in DoNothing: ebenso ohne Klemme zu −128.
    let r0 = base_rescue(Phase::DoNothing);
    let mut c0 = tick_from_start(&w, &r0);
    c0.seconds_doing_nothing = 127;
    let (r, c) = directed(&mut rig, &r0, &c0, &w, 0, 1, 1_100_000, "do_nothing 127");
    assert_eq!(c.seconds_doing_nothing, -128, "Überlauf ohne Klemme");
    assert_eq!(r.phase, Phase::DoNothing, "−128 < 15: Phase bleibt");

    // secondsTooSlow 127 in Descent: +1 überläuft, MAX(0, …) fängt es.
    let mut r0 = base_rescue(Phase::Descent);
    r0.intent.target_speed = 500.0;
    let mut c0 = tick_from_start(&w, &r0);
    c0.seconds_too_slow = 127;
    let (r, c) = directed(&mut rig, &r0, &c0, &w, 0, 1, 1_100_000, "descent 127");
    assert_eq!(c.seconds_too_slow, 0, "127 + 1 überläuft, MAX(0, …) → 0");
    assert_eq!(r.phase, Phase::Descent, "0 < 15: Phase bleibt");

    // secondsFailing 127 in FlyHome mit +1: überläuft, MAX(0, …) → 0.
    let mut r0 = base_rescue(Phase::FlyHome);
    r0.intent.target_speed = 500.0;
    r0.intent.seconds_failing = 127;
    let c0 = tick_from_start(&w, &r0);
    let (r, _) = directed(&mut rig, &r0, &c0, &w, 0, 1, 1_100_000, "fly_home 127");
    assert_eq!(
        r.intent.seconds_failing, 0,
        "127 + 1 überläuft, MAX(0, …) → 0"
    );
    assert_eq!(r.failure, Failure::Healthy, "0 < 20: kein Flyaway");

    // secondsFailing −128 in FlyHome mit −1: läuft zu 127 über, MAX(0, …)
    // lässt es stehen, 127 ≥ 20 löst Flyaway aus.
    let mut r0 = base_rescue(Phase::FlyHome);
    r0.intent.target_speed = 500.0;
    r0.intent.seconds_failing = -128;
    let mut c0 = tick_from_start(&w, &r0);
    // velocityToHome = 200 ≥ 0.2 · 500 = 100, also −1.
    c0.previous_distance_to_home_cm = r0.sensor.distance_cm + 200.0;
    let (r, _) = directed(&mut rig, &r0, &c0, &w, 0, 1, 1_100_000, "fly_home −128");
    assert_eq!(r.failure, Failure::Flyaway, "−128 − 1 läuft zu 127 über");
    assert_eq!(r.intent.seconds_failing, 0, "Zähler zurückgesetzt");
}

/// `sanityChecks` außerhalb 0..=3: C und Rust behandeln jeden anderen Wert
/// wie den `default`-Zweig (nur bei fehlender Verfügbarkeit und Hard-Failsafe
/// Notabstieg). Der Zufallstest würfelt nur 0 bis 3.
#[test]
fn sanity_checks_out_of_range() {
    let mut rig = make_rig();
    for sanity in [4u8, 255] {
        for (rx, available, valid_z, expect_emerg) in [
            (false, false, true, true),
            (false, true, true, false),
            (true, false, true, false),
            (false, false, false, true),
        ] {
            let what = format!("sanity {sanity} rx {rx} verfügbar {available} höhe {valid_z}");
            let mut w = calm_world();
            w.rx_receiving = rx;
            w.est.valid_z = valid_z;
            let mut r0 = base_rescue(Phase::FlyHome);
            r0.failure = Failure::GpsLost;
            r0.available = available;
            let c0 = no_tick(&rig);
            let (r, _) = directed(&mut rig, &r0, &c0, &w, sanity, 1, 10_000, &what);
            if expect_emerg {
                if valid_z {
                    assert_eq!(r.phase, Phase::EmergDescent, "{what}: Notabstieg");
                } else {
                    assert_eq!(r.phase, Phase::Idle, "{what}: ohne Höhe entschärft");
                    assert!(r.disarm, "{what}: disarm gesetzt");
                }
            } else {
                assert_eq!(r.phase, Phase::FlyHome, "{what}: Phase bleibt");
                assert!(!r.disarm, "{what}: nicht entschärft");
            }
        }
    }
}
