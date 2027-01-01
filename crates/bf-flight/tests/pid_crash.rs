// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pid.c

//! Vergleichstest gegen das C-Original: `detectAndSetCrashRecovery` und
//! `handleCrashRecovery` über Folgen (Absturz, Verzögerung, Rückkehr zur
//! Waagerechten, Zeitablauf, ohne Beschleunigungssensor), `disarmOnImpact`
//! und `applyLaunchControl` für alle Achsen, Arten und Winkel um die Grenze.

use bf_config::gen_pg::PidProfiles;
use bf_config::pg::Config;
use bf_flight::pid_crash::{
    crash_recovery, disarm_on_impact, launch_control_rate, CrashState, LAUNCH_CONTROL_ANGLE_WINDOW,
    LAUNCH_CONTROL_MAX_RATE,
};
use bf_flight::pid_init::PidRuntime;
use bf_flight::shared::{arming, disable, mode, sensor, DisarmReason, Shared, PITCH, ROLL, YAW};
use bf_oracle_fc::{flight::test_config, Fc};

const T0: u32 = 1_000_000;

const GYRO_FIELDS: [&str; 3] = ["gyro.gyroADCf[0]", "gyro.gyroADCf[1]", "gyro.gyroADCf[2]"];
const I_FIELDS: [&str; 3] = ["pidData[0].I", "pidData[1].I", "pidData[2].I"];

fn boot_with(edit: impl FnOnce(&mut Config)) -> Fc {
    let mut cfg = test_config();
    edit(&mut cfg);
    let fc = Fc::new();
    fc.boot(&cfg);
    fc
}

// C: src/main/flight/pid_init.c:390 (pidInit) — looptime aus `pidRuntime.dT`
fn boot_looptime_us(fc: &Fc) -> u32 {
    (fc.field("pidRuntime.dT") * 1e6).round() as u32
}

/// Profil so, wie der C-Code es nach der Validierung beim Boot nutzt.
fn readback_profile(fc: &Fc) -> PidProfiles {
    let bytes = fc.pg(14).expect("PidProfiles fehlt in C");
    assert!(
        bytes.len() >= std::mem::size_of::<PidProfiles>(),
        "pg(14) zu kurz: {} Bytes",
        bytes.len()
    );
    let size = std::mem::size_of::<PidProfiles>();
    let mut buf = [0u8; 234];
    buf.copy_from_slice(&bytes[..size]);
    // SAFETY: `PidProfiles` ist `#[repr(C)]` und enthält nur Ganzzahlen;
    // `gen_pg` prüft Größe und Offsets (234 Bytes). Jedes Bitmuster ist gültig.
    unsafe { std::mem::transmute_copy(&buf) }
}

fn assert_bits(what: &str, rust: f32, c: f64, step: usize) {
    // C `float` wird in f64 exakt abgebildet; Bitvergleich.
    let c32 = c as f32;
    assert_eq!(
        rust.to_bits(),
        c32.to_bits(),
        "{what} Schritt {step}: Rust={rust:?} ({:#x}) C={c32:?} ({:#x})",
        rust.to_bits(),
        c32.to_bits()
    );
}

/// Die aus dem Profil abgeleiteten Reglerwerte müssen auf beiden Seiten gleich sein.
fn assert_runtime_fields(fc: &Fc, rt: &PidRuntime) {
    for (name, rust) in [
        ("pidRuntime.angleGain", rt.angle_gain),
        ("pidRuntime.crashDtermThreshold", rt.crash_dterm_threshold),
        ("pidRuntime.crashGyroThreshold", rt.crash_gyro_threshold),
        (
            "pidRuntime.crashSetpointThreshold",
            rt.crash_setpoint_threshold,
        ),
        ("pidRuntime.crashRecoveryRate", rt.crash_recovery_rate),
        ("pidRuntime.crashLimitYaw", rt.crash_limit_yaw),
    ] {
        assert_bits(name, rust, fc.field(name), 0);
    }
    for (name, rust) in [
        ("pidRuntime.crashTimeLimitUs", rt.crash_time_limit_us),
        ("pidRuntime.crashTimeDelayUs", rt.crash_time_delay_us),
        (
            "pidRuntime.crashRecoveryAngleDeciDegrees",
            rt.crash_recovery_angle_deci_degrees,
        ),
    ] {
        assert_eq!(fc.field(name) as i32, rust, "{name}");
    }
}

/// Profil mit bekannten Crash-Schwellen: dterm 50000, gyro 400, Sollwert 350,
/// Zeitlimit 500 ms, Verzögerung 100 ms, Winkel 100 (0,1°), Rate 100 °/s, Gier 200 °/s.
fn boot_crash() -> (Fc, PidRuntime) {
    let fc = boot_with(|cfg| {
        let p = cfg.get_at_mut::<PidProfiles>(0);
        p.crash_dthreshold = 50;
        p.crash_gthreshold = 400;
        p.crash_setpoint_threshold = 350;
        p.crash_time = 500;
        p.crash_delay = 100;
        p.crash_recovery_angle = 10;
        p.crash_recovery_rate = 100;
        p.crash_limit_yaw = 200;
        p.pid_3_P = 50; // angle_gain = 5.0
    });
    let profile = readback_profile(&fc);
    let looptime = boot_looptime_us(&fc);
    let rt = PidRuntime::new(&profile, looptime, true, 9); // CRSF, ACC vorhanden
    assert_runtime_fields(&fc, &rt);
    (fc, rt)
}

#[derive(Clone, Copy)]
struct DetectStep {
    mode: u8,
    axis: usize,
    now_us: u32,
    delta: f32,
    error_rate: f32,
    armed: bool,
    gps_rescue: bool,
    overflow: bool,
    mix_range: f32,
    setpoint: f32,
    active: bool,
    detected_at_us: u32,
}

#[test]
fn detect_matches_c() {
    let (fc, rt) = boot_crash();
    let mut sh = Shared::new();
    sh.arming_disabled = fc.arming_disable_flags();
    let mut cs = CrashState::default();

    // SAFETY: Signatur aus src/main/flight/pid.c:796.
    let c_detect =
        unsafe { fc.func::<extern "C" fn(u8, i32, u32, f32, f32)>("detectAndSetCrashRecovery") };

    let (d_big, e_big, e_small) = (
        rt.crash_dterm_threshold + 1000.0,
        rt.crash_gyro_threshold + 100.0,
        rt.crash_gyro_threshold - 100.0,
    );
    let (sp_small, sp_big) = (
        rt.crash_setpoint_threshold - 100.0,
        rt.crash_setpoint_threshold + 100.0,
    );
    let base = DetectStep {
        mode: crash_recovery::ON,
        axis: ROLL,
        now_us: T0,
        delta: d_big,
        error_rate: e_big,
        armed: true,
        gps_rescue: false,
        overflow: false,
        mix_range: 1.5,
        setpoint: sp_small,
        active: false,
        detected_at_us: 0,
    };
    let steps = [
        // Absturz erkannt
        base,
        // Verzögerung läuft, Lage weiterhin schlecht: bleibt aktiv
        DetectStep {
            now_us: T0 + 50_000,
            active: true,
            detected_at_us: T0,
            ..base
        },
        // Abbruch während der Verzögerung: Fehler wieder klein
        DetectStep {
            now_us: T0 + 50_000,
            error_rate: e_small,
            active: true,
            detected_at_us: T0,
            ..base
        },
        // Abbruch während der Verzögerung: Sollwert wieder groß
        DetectStep {
            now_us: T0 + 50_000,
            setpoint: sp_big,
            active: true,
            detected_at_us: T0,
            ..base
        },
        // kein Absturz: delta zu klein
        DetectStep {
            delta: rt.crash_dterm_threshold * 0.5,
            ..base
        },
        // kein Absturz: Sollwert zu groß
        DetectStep {
            setpoint: sp_big,
            ..base
        },
        // kein Absturz: MotorReserve unter 1
        DetectStep {
            mix_range: 0.9,
            ..base
        },
        // DISARM-Auslösung
        DetectStep {
            mode: crash_recovery::DISARM,
            ..base
        },
        // GPS Rescue erkennt auch bei crash_recovery == OFF
        DetectStep {
            mode: crash_recovery::OFF,
            gps_rescue: true,
            ..base
        },
        // OFF ohne GPS Rescue: nichts
        DetectStep {
            mode: crash_recovery::OFF,
            ..base
        },
        // Gyro-Überlauf blockt die Erkennung
        DetectStep {
            overflow: true,
            ..base
        },
        // nicht scharf: laufende Recovery wird beendet
        DetectStep {
            armed: false,
            now_us: T0 + 10,
            active: true,
            detected_at_us: T0,
            ..base
        },
        // bereits aktiv: keine erneute Erkennung, Zeitstempel bleibt
        DetectStep {
            now_us: T0 + 200_000,
            active: true,
            detected_at_us: 123,
            ..base
        },
    ];

    let (mut detected, mut gps_rescue_detected, mut cancelled, mut disarmed) = (0, 0, 0, 0);
    let (mut overflow_blocked, mut disarmed_cancelled, mut kept_timestamp) = (0, 0, 0);
    for (i, step) in steps.iter().enumerate() {
        let s = DetectStep {
            axis: i % 3,
            ..*step
        };
        // C-Zustand
        fc.write("armingFlags", if s.armed { arming::ARMED } else { 0 });
        fc.write(
            "flightModeFlags",
            if s.gps_rescue { mode::GPS_RESCUE } else { 0 },
        );
        fc.write("gyro.c:overflowDetected", s.overflow);
        fc.write("mixer.c:motorMixRange", s.mix_range);
        fc.write("rc.c:setpointRate", [s.setpoint; 3]);
        fc.set_field("pidRuntime.inCrashRecoveryMode", s.active as u8 as f64);
        fc.set_field("pidRuntime.crashDetectedAtUs", s.detected_at_us as f64);
        // Rust-Zustand
        sh.arming_flags = if s.armed { arming::ARMED } else { 0 };
        sh.flight_mode = if s.gps_rescue { mode::GPS_RESCUE } else { 0 };
        sh.gyro_overflow = s.overflow;
        sh.motor_mix_range = s.mix_range;
        sh.setpoint = [s.setpoint; 3];
        sh.disarm_event = None;
        cs.active = s.active;
        cs.detected_at_us = s.detected_at_us;

        let eligible = s.mix_range >= 1.0
            && !s.active
            && s.delta.abs() > rt.crash_dterm_threshold
            && s.error_rate.abs() > rt.crash_gyro_threshold
            && s.setpoint.abs() < rt.crash_setpoint_threshold;

        c_detect(s.mode, s.axis as i32, s.now_us, s.delta, s.error_rate);
        cs.detect(
            &rt,
            &mut sh,
            s.mode,
            s.axis,
            s.now_us,
            s.delta,
            s.error_rate,
        );

        assert_eq!(
            fc.field("pidRuntime.inCrashRecoveryMode") != 0.0,
            cs.active,
            "Schritt {i}: inCrashRecoveryMode"
        );
        assert_eq!(
            fc.field("pidRuntime.crashDetectedAtUs") as u32,
            cs.detected_at_us,
            "Schritt {i}: crashDetectedAtUs"
        );
        assert_eq!(
            fc.read::<u8>("armingFlags"),
            sh.arming_flags,
            "Schritt {i}: armingFlags"
        );
        assert_eq!(
            fc.arming_disable_flags(),
            sh.arming_disabled,
            "Schritt {i}: armingDisableFlags"
        );

        // Die geprüften Zweige müssen vorkommen.
        if !s.active && cs.active {
            detected += 1;
            if s.mode == crash_recovery::OFF && s.gps_rescue {
                gps_rescue_detected += 1;
            }
        }
        if s.active && !cs.active {
            if s.armed {
                cancelled += 1;
            } else {
                disarmed_cancelled += 1;
            }
        }
        if sh.disarm_event == Some(DisarmReason::CrashProtection) {
            disarmed += 1;
            assert!(!sh.armed(), "Schritt {i}: nach DISARM muss !armed() gelten");
        }
        if s.overflow && eligible && s.armed && (s.mode != crash_recovery::OFF || s.gps_rescue) {
            overflow_blocked += 1;
            assert!(!cs.active, "Schritt {i}: Gyro-Überlauf muss blockieren");
        }
        if s.active && cs.active && s.detected_at_us == 123 {
            kept_timestamp += 1;
        }
    }
    assert!(detected > 0, "Absturzerkennung nicht getestet");
    assert!(
        gps_rescue_detected > 0,
        "GPS-Rescue-Erkennung nicht getestet"
    );
    assert!(cancelled > 0, "Abbruch während Verzögerung nicht getestet");
    assert!(disarmed > 0, "DISARM-Auslösung nicht getestet");
    assert!(
        overflow_blocked > 0,
        "Gyro-Überlauf-Blockade nicht getestet"
    );
    assert!(
        disarmed_cancelled > 0,
        "Abbruch im nicht scharf Zustand nicht getestet"
    );
    assert!(kept_timestamp > 0, "Zeitstempel-Erhalt nicht getestet");
}

#[derive(Clone, Copy)]
struct HandleStep {
    mode: u8,
    axis: usize,
    now_us: u32,
    trim: [i16; 2],
    attitude: [i16; 3],
    gyro: [f32; 3],
    sensors: u32,
    mix_range: f32,
    active: bool,
    detected_at_us: u32,
    setpoint_in: f32,
    error_in: f32,
    p_i_in: f32,
}

#[test]
fn handle_matches_c() {
    let (fc, rt) = boot_crash();
    let mut sh = Shared::new();
    let mut cs = CrashState::default();

    // SAFETY: Signatur aus src/main/flight/pid.c:754.
    let c_handle = unsafe {
        fc.func::<extern "C" fn(u8, *const i16, i32, u32, f32, *mut f32, *mut f32)>(
            "handleCrashRecovery",
        )
    };

    let base = HandleStep {
        mode: crash_recovery::ON,
        axis: ROLL,
        now_us: T0 + 200_000, // nach der Verzögerung (100 ms), vor dem Zeitlimit (500 ms)
        trim: [0, 0],
        attitude: [300, -100, 0],
        gyro: [10.0, 20.0, 30.0],
        sensors: sensor::ACC,
        mix_range: 1.5,
        active: true,
        detected_at_us: T0,
        setpoint_in: 50.0,
        error_in: 40.0,
        p_i_in: 123.0,
    };
    let steps = [
        // Roll-Achse mit ACC: Sollwert und Fehler aus der Lageregelung
        base,
        // Nick-Achse
        HandleStep {
            axis: PITCH,
            attitude: [0, -200, 0],
            ..base
        },
        // Roll-Achse mit Trim ungleich null
        HandleStep {
            trim: [20, -30],
            attitude: [320, -100, 0],
            ..base
        },
        // Gier-Achse: Fehler auf ±crashLimitYaw begrenzt
        HandleStep {
            axis: YAW,
            error_in: 500.0,
            ..base
        },
        // BEEP-Modus
        HandleStep {
            mode: crash_recovery::BEEP,
            ..base
        },
        // Zeitablauf, ohne Beschleunigungssensor: Recovery endet
        HandleStep {
            now_us: T0 + 600_000,
            sensors: 0,
            ..base
        },
        // Rückkehr zur Waagerechten bei ruhigem Kopter: Recovery endet
        HandleStep {
            attitude: [50, -50, 0],
            mix_range: 0.5,
            ..base
        },
        // Waagerechte-Prüfung mit Trim ungleich null: Recovery endet
        HandleStep {
            trim: [20, -30],
            attitude: [70, -80, 0],
            mix_range: 0.5,
            ..base
        },
        // nicht waagerecht: Recovery bleibt aktiv
        HandleStep {
            attitude: [500, 0, 0],
            mix_range: 0.5,
            ..base
        },
        // ohne ACC, ruhiger Kopter: Recovery endet ohne Lagerei
        HandleStep {
            sensors: 0,
            mix_range: 0.5,
            ..base
        },
        // vor Ablauf der Verzögerung: nichts geschieht
        HandleStep {
            now_us: T0 + 50_000,
            ..base
        },
    ];

    let (mut setpoint_computed, mut yaw_clamped, mut exit_time, mut exit_level) = (0, 0, 0, 0);
    let (mut exit_noacc, mut stayed_not_level, mut noop_before_delay) = (0, 0, 0);
    for (i, s) in steps.iter().enumerate() {
        let after_delay = (s.now_us.wrapping_sub(s.detected_at_us) as i32) > rt.crash_time_delay_us;
        // C-Zustand
        fc.set_field("pidRuntime.inCrashRecoveryMode", s.active as u8 as f64);
        fc.set_field("pidRuntime.crashDetectedAtUs", s.detected_at_us as f64);
        fc.write("attitude", s.attitude);
        fc.write("enabledSensors", s.sensors);
        fc.write("mixer.c:motorMixRange", s.mix_range);
        for (a, g) in s.gyro.iter().enumerate() {
            fc.set_field(GYRO_FIELDS[a], *g as f64);
        }
        fc.set_field(I_FIELDS[s.axis], s.p_i_in as f64);
        // Rust-Zustand
        sh.attitude = s.attitude;
        sh.sensors = s.sensors;
        sh.motor_mix_range = s.mix_range;
        sh.gyro = s.gyro;
        sh.pid[s.axis].i = s.p_i_in;
        cs.active = s.active;
        cs.detected_at_us = s.detected_at_us;
        cs.beep = false;

        let (mut c_setpoint, mut c_error) = (s.setpoint_in, s.error_in);
        let (mut r_setpoint, mut r_error) = (s.setpoint_in, s.error_in);

        c_handle(
            s.mode,
            s.trim.as_ptr(),
            s.axis as i32,
            s.now_us,
            s.gyro[s.axis],
            &mut c_setpoint,
            &mut c_error,
        );
        cs.handle(
            &rt,
            &mut sh,
            s.mode,
            s.trim,
            s.axis,
            s.now_us,
            &mut r_setpoint,
            &mut r_error,
        );

        assert_eq!(
            fc.field("pidRuntime.inCrashRecoveryMode") != 0.0,
            cs.active,
            "Schritt {i}: inCrashRecoveryMode"
        );
        assert_bits("currentPidSetpoint", r_setpoint, c_setpoint as f64, i);
        assert_bits("errorRate", r_error, c_error as f64, i);
        assert_bits("pidData.I", sh.pid[s.axis].i, fc.field(I_FIELDS[s.axis]), i);
        // BEEP_ON steht am Anfang des Verzögerungs-Zweigs, BEEP_OFF am Ende;
        // bleibt die Recovery aktiv, muss beep dem BEEP-Modus entsprechen.
        assert_eq!(
            cs.beep,
            s.mode == crash_recovery::BEEP && s.active && after_delay && cs.active,
            "Schritt {i}: beep"
        );

        // Die geprüften Zweige müssen vorkommen.
        if s.active && cs.active && after_delay && s.axis != YAW && s.sensors & sensor::ACC != 0 {
            setpoint_computed += 1;
        }
        if s.active
            && cs.active
            && after_delay
            && s.axis == YAW
            && s.error_in.abs() > rt.crash_limit_yaw
        {
            yaw_clamped += 1;
        }
        if s.active && !cs.active {
            if (s.now_us.wrapping_sub(s.detected_at_us) as i32) > rt.crash_time_limit_us {
                exit_time += 1;
            } else if s.sensors & sensor::ACC == 0 {
                exit_noacc += 1;
            } else {
                exit_level += 1;
            }
        }
        let calm = s.mix_range < 1.0
            && s.gyro[ROLL].abs() < rt.crash_recovery_rate
            && s.gyro[PITCH].abs() < rt.crash_recovery_rate
            && s.gyro[YAW].abs() < rt.crash_recovery_rate;
        if s.active && cs.active && after_delay && calm && s.sensors & sensor::ACC != 0 {
            stayed_not_level += 1;
        }
        if s.active && !after_delay {
            noop_before_delay += 1;
        }
    }
    assert!(setpoint_computed > 0, "Lageregelung nicht getestet");
    assert!(yaw_clamped > 0, "Gier-Begrenzung nicht getestet");
    assert!(exit_time > 0, "Zeitablauf-Beendigung nicht getestet");
    assert!(exit_level > 0, "Waagerechte-Rückkehr nicht getestet");
    assert!(exit_noacc > 0, "Beendigung ohne ACC nicht getestet");
    assert!(
        stayed_not_level > 0,
        "Bleiben bei Schieflage nicht getestet"
    );
    assert!(noop_before_delay > 0, "Verzögerungs-Zweig nicht getestet");
}

#[test]
fn disarm_on_impact_matches_c() {
    let fc = boot_with(|_| {});
    // SAFETY: Signatur aus src/main/flight/pid.c:994; autoLanding == false (kein Autopilot).
    let c_impact = unsafe { fc.func::<extern "C" fn(f32, bool)>("disarmOnImpact") };

    let threshold = 10.0f32;
    let mut sh = Shared::new();
    sh.arming_disabled = fc.arming_disable_flags();

    // (jerk, max_deflection, rc_throttle, throttle_raised, armed)
    let steps: &[(f32, f32, f32, bool, bool)] = &[
        (15.0, 0.01, 0.02, true, true),  // Aufsetzen: entschärft
        (5.0, 0.01, 0.02, true, true),   // Ruck zu klein
        (15.0, 0.10, 0.02, true, true),  // Knüppel nicht zentriert
        (15.0, 0.01, 0.06, true, true),  // Gas über 5 %
        (15.0, 0.01, 0.02, false, true), // Start nie ausgelöst
        (15.0, 0.01, 0.02, true, false), // nicht scharf: nur Flag
        (10.0, 0.01, 0.02, true, true),  // Grenze: Ruck == Schwelle
        (15.0, 0.05, 0.02, true, true),  // Grenze: Knüppel == 5 %
        (15.0, 0.01, 0.05, true, true),  // Grenze: Gas == 5 %
    ];

    let (mut disarmed, mut no_jerk, mut no_sticks, mut no_throttle, mut no_raised, mut flag_only) =
        (0, 0, 0, 0, 0, 0);
    for (i, &(jerk, max_defl, rc_throttle, raised, armed)) in steps.iter().enumerate() {
        // C-Zustand
        fc.set_field("acc.jerkMagnitude", jerk as f64);
        fc.write("mixer.c:rcThrottle", rc_throttle);
        fc.write("rc.c:maxRcDeflectionAbs", max_defl);
        fc.write("core.c:throttleRaised", raised);
        fc.write("armingFlags", if armed { arming::ARMED } else { 0 });
        fc.write("flightModeFlags", 0u16); // kein ALT_HOLD/GPS_RESCUE
                                           // Rust-Zustand
        sh.jerk_magnitude = jerk;
        sh.rc_throttle = rc_throttle;
        sh.max_rc_deflection_abs = max_defl;
        sh.throttle_raised = raised;
        sh.arming_flags = if armed { arming::ARMED } else { 0 };
        sh.disarm_event = None;

        c_impact(threshold, false);
        disarm_on_impact(&mut sh, threshold);

        assert_eq!(
            fc.read::<u8>("armingFlags"),
            sh.arming_flags,
            "Schritt {i}: armingFlags"
        );
        assert_eq!(
            fc.arming_disable_flags(),
            sh.arming_disabled,
            "Schritt {i}: armingDisableFlags"
        );

        // Die geprüften Zweige müssen vorkommen.
        if sh.disarm_event == Some(DisarmReason::Landing) {
            disarmed += 1;
            assert!(
                !sh.armed(),
                "Schritt {i}: nach dem Aufsetzen muss !armed() gelten"
            );
        } else if !raised {
            no_raised += 1;
        } else if max_defl >= 0.05 {
            no_sticks += 1;
        } else if rc_throttle >= 0.05 {
            no_throttle += 1;
        } else if jerk <= threshold {
            no_jerk += 1;
        }
        if !armed && sh.arming_disabled & disable::ARM_SWITCH != 0 {
            flag_only += 1;
        }
    }
    assert!(disarmed > 0, "Aufsetzen-Entschärfung nicht getestet");
    assert!(no_jerk > 0, "Ruck-Schwelle nicht getestet");
    assert!(no_sticks > 0, "Knüppel-Zweige nicht getestet");
    assert!(no_throttle > 0, "Gas-Zweige nicht getestet");
    assert!(
        no_raised > 0,
        "Startkontrolle (throttleRaised) nicht getestet"
    );
    assert!(flag_only > 0, "Flag ohne Scharfschalten nicht getestet");
}

#[test]
fn launch_control_matches_c() {
    let fc = Fc::new();
    // SAFETY: Signatur aus src/main/flight/pid.c:1030.
    let c_launch =
        unsafe { fc.func::<extern "C" fn(i32, *const i16) -> f32>("applyLaunchControl") };

    let mut rt = PidRuntime::default();
    let mut sh = Shared::new();

    let (mut limit_zeroed, mut scaled, mut unscaled) = (0, 0, 0);
    let mut step = 0usize;
    for axis in 0..3usize {
        for lc_mode in 0..=2u8 {
            for limit in [0u8, 30] {
                for defl in [-1.0f32, -0.5, -0.25, 0.0, 0.25, 0.5, 0.75, 1.0] {
                    for trim_pitch in [-50i16, 0, 50] {
                        // Winkel um die Grenze (0,1°), auch weit darunter (Fenster-Rand)
                        for att_pitch in [
                            limit as i32 * 10 - 300,
                            limit as i32 * 10 - 200,
                            limit as i32 * 10 - 20,
                            limit as i32 * 10 - 10,
                            limit as i32 * 10 - 1,
                            limit as i32 * 10,
                            limit as i32 * 10 + 1,
                            limit as i32 * 10 + 100,
                        ] {
                            step += 1;
                            let attitude = [0i16, att_pitch as i16, 0];
                            let deflections = [defl, defl, defl];
                            let trim = [0i16, trim_pitch];

                            // C-Zustand
                            fc.set_field("pidRuntime.launchControlMode", lc_mode as f64);
                            fc.set_field("pidRuntime.launchControlAngleLimit", limit as f64);
                            fc.write("rc.c:rcDeflection", deflections);
                            fc.write("rc.c:rcDeflectionSmoothed", deflections);
                            fc.write("attitude", attitude);
                            // Rust-Zustand
                            rt.launch_control_mode = lc_mode;
                            rt.launch_control_angle_limit = limit;
                            sh.rc_deflection = deflections;
                            sh.attitude = attitude;

                            let c_ret = c_launch(axis as i32, trim.as_ptr());
                            let r_ret = launch_control_rate(&rt, &sh, axis, trim_pitch);
                            assert_bits("applyLaunchControl", r_ret, c_ret as f64, step);

                            // Die geprüften Zweige müssen vorkommen.
                            let ret_orig = LAUNCH_CONTROL_MAX_RATE * defl.clamp(-0.5, 0.5) * 2.0;
                            if axis == PITCH && limit > 0 && ret_orig > 0.0 {
                                let current_angle = (att_pitch - trim_pitch as i32) as f32 / 10.0;
                                if current_angle >= limit as f32 {
                                    limit_zeroed += 1;
                                } else if limit as f32 - current_angle
                                    <= LAUNCH_CONTROL_ANGLE_WINDOW
                                {
                                    scaled += 1;
                                } else {
                                    unscaled += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(limit_zeroed > 0, "Winkelgrenze (ret = 0) nicht getestet");
    assert!(scaled > 0, "Skalierung im Winkel-Fenster nicht getestet");
    assert!(
        unscaled > 0,
        "Unveränderte Rate außerhalb des Fensters nicht getestet"
    );
}

/// Grenzen und Uhrüberlauf für `detectAndSetCrashRecovery`: Schwellen exakt
/// erreicht (nicht nur davor/darüber), Verzögerung exakt erreicht und
/// `cmpTimeUs` über den Überlauf der 32-Bit-Mikrosekunden hinweg.
/// Deckt Fälle ab, die `detect_matches_c` nicht erreicht.
#[test]
fn detect_boundaries_match_c() {
    let (fc, rt) = boot_crash();
    let mut sh = Shared::new();
    sh.arming_disabled = fc.arming_disable_flags();
    let mut cs = CrashState::default();

    // SAFETY: Signatur aus src/main/flight/pid.c:796.
    let c_detect =
        unsafe { fc.func::<extern "C" fn(u8, i32, u32, f32, f32)>("detectAndSetCrashRecovery") };

    // Knapp vor dem Überlauf der 32-Bit-Mikrosekunden (2^32 = 4_294_967_296).
    const WRAP_AT: u32 = 4_294_900_000;

    let d_ok = rt.crash_dterm_threshold + 1000.0;
    let e_ok = rt.crash_gyro_threshold + 100.0;
    let sp_small = rt.crash_setpoint_threshold - 100.0;
    let delay = rt.crash_time_delay_us as u32;

    #[derive(Clone, Copy)]
    struct Step {
        mode: u8,
        now_us: u32,
        delta: f32,
        error_rate: f32,
        mix_range: f32,
        setpoint: f32,
        active: bool,
        detected_at_us: u32,
        expect_active: bool,
        expect_detected_at_us: u32,
        expect_disarm: bool,
    }

    let base = Step {
        mode: crash_recovery::ON,
        now_us: T0,
        delta: d_ok,
        error_rate: e_ok,
        mix_range: 1.5,
        setpoint: sp_small,
        active: false,
        detected_at_us: 0,
        expect_active: false,
        expect_detected_at_us: 0,
        expect_disarm: false,
    };

    let steps = [
        // Reserve genau 1.0: Erkennung erlaubt (>=)
        Step {
            mix_range: 1.0,
            expect_active: true,
            expect_detected_at_us: T0,
            ..base
        },
        // delta genau auf der Schwelle: keine Erkennung (strikt >)
        Step {
            delta: rt.crash_dterm_threshold,
            ..base
        },
        // Fehler genau auf der Schwelle: keine Erkennung (strikt >)
        Step {
            error_rate: rt.crash_gyro_threshold,
            ..base
        },
        // Sollwert genau auf der Schwelle: keine Erkennung (strikt <)
        Step {
            setpoint: rt.crash_setpoint_threshold,
            ..base
        },
        // verstrichene Zeit genau die Verzögerung: kein Abbruch (strikt <)
        Step {
            now_us: T0 + delay,
            error_rate: 0.0,
            active: true,
            detected_at_us: T0,
            expect_active: true,
            expect_detected_at_us: T0,
            ..base
        },
        // Fehler genau auf der Gyro-Schwelle während der Verzögerung: kein Abbruch
        Step {
            now_us: T0 + delay - 1,
            error_rate: rt.crash_gyro_threshold,
            active: true,
            detected_at_us: T0,
            expect_active: true,
            expect_detected_at_us: T0,
            ..base
        },
        // Sollwert genau auf der Schwelle während der Verzögerung: kein Abbruch
        Step {
            now_us: T0 + delay - 1,
            setpoint: rt.crash_setpoint_threshold,
            active: true,
            detected_at_us: T0,
            expect_active: true,
            expect_detected_at_us: T0,
            ..base
        },
        // Fehler klein während der Verzögerung: Abbruch (Kontrollfall)
        Step {
            now_us: T0 + delay - 1,
            error_rate: 0.0,
            active: true,
            detected_at_us: T0,
            expect_detected_at_us: T0,
            ..base
        },
        // Uhrüberlauf: 167296 µs verstrichen, über der Verzögerung:
        // kein Abbruch, Zeitstempel bleibt
        Step {
            now_us: 100_000,
            active: true,
            detected_at_us: WRAP_AT,
            expect_active: true,
            expect_detected_at_us: WRAP_AT,
            ..base
        },
        // Uhr scheinbar rückwärts (Überlauf): negative Differenz bricht ab
        Step {
            now_us: 50_000,
            error_rate: 0.0,
            active: true,
            detected_at_us: 100_000,
            expect_detected_at_us: 100_000,
            ..base
        },
        // Erkennung nach dem Überlauf: Zeitstempel ist die aktuelle Zeit
        Step {
            now_us: 50_000,
            expect_active: true,
            expect_detected_at_us: 50_000,
            ..base
        },
        // DISARM an der Reserve-Grenze 1.0
        Step {
            mode: crash_recovery::DISARM,
            mix_range: 1.0,
            expect_disarm: true,
            ..base
        },
    ];

    let (mut detected, mut aborted, mut disarmed) = (0, 0, 0);
    for (i, s) in steps.iter().enumerate() {
        // C-Zustand
        fc.write("armingFlags", arming::ARMED);
        fc.write("flightModeFlags", 0u16);
        fc.write("gyro.c:overflowDetected", false);
        fc.write("mixer.c:motorMixRange", s.mix_range);
        fc.write("rc.c:setpointRate", [s.setpoint; 3]);
        fc.set_field("pidRuntime.inCrashRecoveryMode", s.active as u8 as f64);
        fc.set_field("pidRuntime.crashDetectedAtUs", s.detected_at_us as f64);
        // Rust-Zustand
        sh.arming_flags = arming::ARMED;
        sh.flight_mode = 0;
        sh.gyro_overflow = false;
        sh.motor_mix_range = s.mix_range;
        sh.setpoint = [s.setpoint; 3];
        sh.disarm_event = None;
        cs.active = s.active;
        cs.detected_at_us = s.detected_at_us;
        cs.beep = false;

        c_detect(s.mode, ROLL as i32, s.now_us, s.delta, s.error_rate);
        cs.detect(&rt, &mut sh, s.mode, ROLL, s.now_us, s.delta, s.error_rate);

        assert_eq!(
            fc.field("pidRuntime.inCrashRecoveryMode") != 0.0,
            cs.active,
            "Schritt {i}: inCrashRecoveryMode"
        );
        assert_eq!(
            fc.field("pidRuntime.crashDetectedAtUs") as u32,
            cs.detected_at_us,
            "Schritt {i}: crashDetectedAtUs"
        );
        assert_eq!(
            fc.read::<u8>("armingFlags"),
            sh.arming_flags,
            "Schritt {i}: armingFlags"
        );
        assert_eq!(
            fc.arming_disable_flags(),
            sh.arming_disabled,
            "Schritt {i}: armingDisableFlags"
        );
        assert_eq!(cs.active, s.expect_active, "Schritt {i}: erwartet aktiv");
        assert_eq!(
            cs.detected_at_us, s.expect_detected_at_us,
            "Schritt {i}: erwarteter Zeitstempel"
        );
        assert_eq!(
            sh.disarm_event == Some(DisarmReason::CrashProtection),
            s.expect_disarm,
            "Schritt {i}: erwartete Entschärfung"
        );

        if !s.active && cs.active {
            detected += 1;
        }
        if s.active && !cs.active {
            aborted += 1;
        }
        if s.expect_disarm {
            disarmed += 1;
            assert!(!sh.armed(), "Schritt {i}: nach DISARM muss !armed() gelten");
        }
    }
    assert_eq!(detected, 2, "Erkennungen an den Grenzen");
    assert_eq!(aborted, 2, "Abbrüche an den Grenzen");
    assert_eq!(disarmed, 1, "DISARM an der Reserve-Grenze");
}

/// Grenzen und Uhrüberlauf für `handleCrashRecovery`: Verzögerung und
/// Zeitlimit exakt erreicht, Zeitlimit mit ACC (waagerecht/schief), Lagewinkel
/// exakt an der Schwelle, Gier-Begrenzung exakt und `cmpTimeUs` über den
/// Überlauf der 32-Bit-Mikrosekunden hinweg. Deckt Fälle ab, die
/// `handle_matches_c` nicht erreicht.
#[test]
fn handle_boundaries_match_c() {
    let (fc, rt) = boot_crash();
    let mut sh = Shared::new();
    let mut cs = CrashState::default();

    // SAFETY: Signatur aus src/main/flight/pid.c:754.
    let c_handle = unsafe {
        fc.func::<extern "C" fn(u8, *const i16, i32, u32, f32, *mut f32, *mut f32)>(
            "handleCrashRecovery",
        )
    };

    // Knapp vor dem Überlauf der 32-Bit-Mikrosekunden.
    const WRAP_AT: u32 = 4_294_900_000;

    let delay = rt.crash_time_delay_us as u32;
    let limit = rt.crash_time_limit_us as u32;

    #[derive(Clone, Copy)]
    struct Step {
        axis: usize,
        now_us: u32,
        trim: [i16; 2],
        attitude: [i16; 3],
        gyro: [f32; 3],
        sensors: u32,
        mix_range: f32,
        active: bool,
        detected_at_us: u32,
        setpoint_in: f32,
        error_in: f32,
        p_i_in: f32,
        expect_active: bool,
    }

    let base = Step {
        axis: ROLL,
        now_us: T0 + 200_000,
        trim: [0, 0],
        attitude: [300, -100, 0],
        gyro: [10.0, 20.0, 30.0],
        sensors: sensor::ACC,
        mix_range: 1.5,
        active: true,
        detected_at_us: T0,
        setpoint_in: 50.0,
        error_in: 40.0,
        p_i_in: 123.0,
        expect_active: true,
    };

    let steps = [
        // verstrichene Zeit genau die Verzögerung: nichts geschieht (strikt >)
        Step {
            now_us: T0 + delay,
            ..base
        },
        // verstrichene Zeit genau das Zeitlimit, nicht ruhig: keine Beendigung (strikt >)
        Step {
            now_us: T0 + limit,
            ..base
        },
        // Zeitlimit überschritten, ACC, waagerecht: Beendigung über die Lage
        Step {
            now_us: T0 + limit + 100_000,
            attitude: [50, -50, 0],
            expect_active: false,
            ..base
        },
        // Zeitlimit überschritten, ACC, schief: bleibt aktiv
        Step {
            now_us: T0 + limit + 100_000,
            ..base
        },
        // Zeitlimit überschritten und ruhig, ACC, schief: bleibt aktiv
        Step {
            now_us: T0 + limit + 100_000,
            mix_range: 0.5,
            ..base
        },
        // Uhrüberlauf: 167296 µs verstrichen, über der Verzögerung: Recovery läuft
        Step {
            now_us: 100_000,
            detected_at_us: WRAP_AT,
            ..base
        },
        // Uhr scheinbar rückwärts: negative Differenz, nichts geschieht
        Step {
            now_us: 50_000,
            detected_at_us: 100_000,
            ..base
        },
        // Lagewinkel knapp unter der Schwelle, ruhig: Beendigung
        Step {
            attitude: [99, 0, 0],
            mix_range: 0.5,
            expect_active: false,
            ..base
        },
        // Lagewinkel genau auf der Schwelle, ruhig: keine Beendigung (strikt <)
        Step {
            attitude: [100, 0, 0],
            mix_range: 0.5,
            ..base
        },
        // Gier-Fehler genau auf der Begrenzung: unverändert
        Step {
            axis: YAW,
            error_in: rt.crash_limit_yaw,
            ..base
        },
    ];

    let (mut noop, mut exited, mut stayed_past_limit) = (0, 0, 0);
    for (i, s) in steps.iter().enumerate() {
        // C-Zustand
        fc.set_field("pidRuntime.inCrashRecoveryMode", s.active as u8 as f64);
        fc.set_field("pidRuntime.crashDetectedAtUs", s.detected_at_us as f64);
        fc.write("attitude", s.attitude);
        fc.write("enabledSensors", s.sensors);
        fc.write("mixer.c:motorMixRange", s.mix_range);
        for (a, g) in s.gyro.iter().enumerate() {
            fc.set_field(GYRO_FIELDS[a], *g as f64);
        }
        fc.set_field(I_FIELDS[s.axis], s.p_i_in as f64);
        // Rust-Zustand
        sh.attitude = s.attitude;
        sh.sensors = s.sensors;
        sh.motor_mix_range = s.mix_range;
        sh.gyro = s.gyro;
        sh.pid[s.axis].i = s.p_i_in;
        cs.active = s.active;
        cs.detected_at_us = s.detected_at_us;
        cs.beep = false;

        let (mut c_setpoint, mut c_error) = (s.setpoint_in, s.error_in);
        let (mut r_setpoint, mut r_error) = (s.setpoint_in, s.error_in);

        c_handle(
            crash_recovery::ON,
            s.trim.as_ptr(),
            s.axis as i32,
            s.now_us,
            s.gyro[s.axis],
            &mut c_setpoint,
            &mut c_error,
        );
        cs.handle(
            &rt,
            &mut sh,
            crash_recovery::ON,
            s.trim,
            s.axis,
            s.now_us,
            &mut r_setpoint,
            &mut r_error,
        );

        assert_eq!(
            fc.field("pidRuntime.inCrashRecoveryMode") != 0.0,
            cs.active,
            "Schritt {i}: inCrashRecoveryMode"
        );
        assert_bits("currentPidSetpoint", r_setpoint, c_setpoint as f64, i);
        assert_bits("errorRate", r_error, c_error as f64, i);
        assert_bits("pidData.I", sh.pid[s.axis].i, fc.field(I_FIELDS[s.axis]), i);
        assert_eq!(cs.active, s.expect_active, "Schritt {i}: erwartet aktiv");

        let diff = s.now_us.wrapping_sub(s.detected_at_us) as i32;
        let changed =
            r_setpoint != s.setpoint_in || r_error != s.error_in || sh.pid[s.axis].i != s.p_i_in;
        if !changed {
            noop += 1;
        }
        if s.active && !cs.active {
            exited += 1;
        }
        if s.active && cs.active && diff > rt.crash_time_limit_us {
            stayed_past_limit += 1;
        }
    }
    assert_eq!(
        noop, 2,
        "Schritte ohne Wirkung (Verzögerungs- und Überlauf-Grenze)"
    );
    assert_eq!(
        exited, 2,
        "Beendigungen (Zeitlimit waagerecht, Lage knapp darunter)"
    );
    assert_eq!(
        stayed_past_limit, 2,
        "Aktiv trotz überschrittenem Zeitlimit bei Schieflage"
    );
}
