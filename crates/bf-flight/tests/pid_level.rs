// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pid.c

//! Vergleichstest: ANGLE und HORIZON gegen `calcHorizonLevelStrength` und `pidLevel`
//! des C-Originals (20000 Schritte, beide Achsen, wechselnde Profile).

use bf_config::gen_pg::PidProfiles;
use bf_config::pg::Config;
use bf_flight::pid_init::PidRuntime;
use bf_flight::pid_level::{horizon_strength, level};
use bf_flight::shared::{mode, Shared, PITCH, ROLL};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use std::ffi::c_void;

const STEPS: usize = 20_000;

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

#[test]
fn horizon_and_level_match_c() {
    // Profile mit angle_earth_ref 0/100, horizon_ignore_sticks 0/1, horizon_delay_ms 0/500.
    for angle_earth_ref in [0u8, 100] {
        for horizon_ignore_sticks in [0u8, 1] {
            for horizon_delay_ms in [0u16, 500] {
                run_case(angle_earth_ref, horizon_ignore_sticks, horizon_delay_ms);
            }
        }
    }
}

fn run_case(angle_earth_ref: u8, horizon_ignore_sticks: u8, horizon_delay_ms: u16) {
    let fc = boot_with(|cfg| {
        let p = cfg.get_at_mut::<PidProfiles>(0);
        p.angle_earth_ref = angle_earth_ref;
        p.horizon_ignore_sticks = horizon_ignore_sticks;
        p.horizon_delay_ms = horizon_delay_ms;
        // Angemessene Werte für die Lageregelung:
        p.angle_limit = 60;
        p.pid_3_P = 50; // angle_gain = 5.0
        p.pid_3_I = 50; // horizon_gain = 0.5
        p.pid_3_D = 50; // horizon_limit_sticks = 0.5
        p.horizon_limit_degrees = 60;
    });

    let profile = readback_profile(&fc);
    let looptime = boot_looptime_us(&fc);
    let mut rt = PidRuntime::new(&profile, looptime, true, 9); // CRSF, ACC vorhanden
    let mut sh = Shared::new();

    // C: pid.c:1402 setzt `angleYawSetpoint` im PID-Hauptloop aus dem Gier-Sollwert.
    // Ohne diesen Wert ungleich 0 ist der Earth-Ref-Koppelterm in `pidLevel`
    // (`angleRate += angleYawSetpoint * sinAngle * earthRefGain`) konstant 0 und
    // Mutationen in dieser Zeile wären für den Test unsichtbar.
    let yaw_setpoint = 1.0f32;
    rt.angle_yaw_setpoint = yaw_setpoint;
    fc.set_field("pidRuntime.angleYawSetpoint", yaw_setpoint as f64);

    // C-Funktionen und statische Variablen einmal auflösen.
    // SAFETY: Signaturen aus src/main/flight/pid.c.
    let c_horizon = unsafe { fc.func::<extern "C" fn() -> f32>("calcHorizonLevelStrength") };
    let c_level = unsafe {
        fc.func::<extern "C" fn(i32, *const u8, *const i16, f32, f32) -> f32>("pidLevel")
    };
    let profile_ptr = fc.read::<*mut c_void>("currentPidProfile");

    // Statische Variablen in rc.c als Zeiger.
    let c_rc_deflection = fc.addr("rcDeflection") as *mut [f32; 3];
    let c_rc_deflection_smooth = fc.addr("rcDeflectionSmoothed") as *mut [f32; 3];
    let c_feedforward_raw = fc.addr("feedforwardRaw") as *mut [f32; 3];
    let c_feedforward_smooth = fc.addr("feedforwardSmoothed") as *mut [f32; 3];
    let c_max_rc_rate = fc.addr("maxRcRate") as *mut [f32; 3];

    let mut rng = Rng::new(1);
    let mut angle_mode_steps = 0usize;
    let mut horizon_mode_steps = 0usize;
    let mut delay_filter_steps = 0usize;

    for step in 0..STEPS {
        // Zufällige Lage (0,1°)
        let attitude = [
            rng.next_u32() as i16 % 3600, // Roll: -1800..1799 (±180°)
            rng.next_u32() as i16 % 3600, // Nick
            0,
        ];
        // Zufällige Knüppel (-1..1)
        let rc_deflection = [
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
        ];
        // Zufällige Vorsteuerung
        let feedforward = [
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
        ];
        // MaxRcRate (°/s)
        let max_rc_rate = [
            rng.f32_range(100.0, 2000.0),
            rng.f32_range(100.0, 2000.0),
            rng.f32_range(100.0, 2000.0),
        ];
        // ANGLE oder HORIZON
        let use_angle = rng.next_u32().is_multiple_of(2);
        let flight_mode = if use_angle {
            mode::ANGLE
        } else {
            mode::HORIZON
        };
        // Achse abwechselnd: Roll, Nick, Roll, Nick, ...
        let axis = if step % 2 == 0 { ROLL } else { PITCH };
        // Setpoint (-1..1)
        let setpoint = rng.f32_range(-1.0, 1.0);
        // Trims zufällig
        let trim = [
            rng.next_u32() as i16 % 200 - 100,
            rng.next_u32() as i16 % 200 - 100,
        ];

        // C: Globale Variablen setzen
        fc.write("attitude", attitude);
        fc.write("flightModeFlags", flight_mode);
        // SAFETY: Adressen aus der C-Bibliothek; `[f32; 3]`-Arrays.
        unsafe {
            *c_rc_deflection = rc_deflection;
            *c_rc_deflection_smooth = rc_deflection;
            *c_feedforward_raw = feedforward;
            *c_feedforward_smooth = feedforward;
            *c_max_rc_rate = max_rc_rate;
        }

        // Rust: derselbe Zustand
        sh.attitude = attitude;
        sh.flight_mode = flight_mode;
        sh.rc_deflection = rc_deflection;
        sh.feedforward = feedforward;
        sh.max_rc_rate = max_rc_rate;

        if use_angle {
            angle_mode_steps += 1;
        } else {
            horizon_mode_steps += 1;
        }
        if horizon_delay_ms != 0 {
            delay_filter_steps += 1;
        }

        // --- calcHorizonLevelStrength ---
        let c_strength = c_horizon();
        let rust_strength = horizon_strength(&mut rt, &sh);
        assert_bits("horizon_strength", rust_strength, c_strength as f64, step);

        // --- pidLevel ---
        let c_result = c_level(
            axis as i32,
            profile_ptr as *const u8,
            trim.as_ptr(),
            setpoint,
            c_strength,
        );
        let rust_result = level(
            &mut rt,
            &sh,
            profile.angle_limit,
            axis,
            trim,
            setpoint,
            rust_strength,
        );
        assert_bits("level", rust_result, c_result as f64, step);
    }

    // Die geprüften Zweige müssen vorkommen.
    assert!(angle_mode_steps > 0, "ANGLE-Modus nicht getestet");
    assert!(horizon_mode_steps > 0, "HORIZON-Modus nicht getestet");
    if horizon_delay_ms != 0 {
        assert!(
            delay_filter_steps > 0,
            "Horizon-Delay-Filter nicht getestet"
        );
    }
}

// ---- Gegenprüfung T-4810: zusätzliche Abdeckung (nur additiv) ----

/// Zähler für Zweige, die der Bestandstest mit Sollwert -1..1 nicht erreicht.
struct Coverage {
    clamp_steps: usize,
    wide_angle_steps: usize,
}

/// Wie `run_case`, aber mit Sollwert in °/s wie `getSetpointRate` (C: pid.c:1370)
/// statt -1..1. Zählt mit, ob die constrainf-Klemmung (C: pid.c:693) und der
/// weite sin_approx-Eingabebereich wirklich erreicht wurden.
fn run_dps_case(fc: &Fc, seed: u32, setpoint_lo: f32, setpoint_hi: f32) -> Coverage {
    let profile = readback_profile(fc);
    let looptime = boot_looptime_us(fc);
    let mut rt = PidRuntime::new(&profile, looptime, true, 9); // CRSF, ACC vorhanden
    let mut sh = Shared::new();

    let yaw_setpoint = 1.0f32;
    rt.angle_yaw_setpoint = yaw_setpoint;
    fc.set_field("pidRuntime.angleYawSetpoint", yaw_setpoint as f64);

    // SAFETY: Signaturen aus src/main/flight/pid.c.
    let c_horizon = unsafe { fc.func::<extern "C" fn() -> f32>("calcHorizonLevelStrength") };
    let c_level = unsafe {
        fc.func::<extern "C" fn(i32, *const u8, *const i16, f32, f32) -> f32>("pidLevel")
    };
    let profile_ptr = fc.read::<*mut c_void>("currentPidProfile");

    let c_rc_deflection = fc.addr("rcDeflection") as *mut [f32; 3];
    let c_rc_deflection_smooth = fc.addr("rcDeflectionSmoothed") as *mut [f32; 3];
    let c_feedforward_raw = fc.addr("feedforwardRaw") as *mut [f32; 3];
    let c_feedforward_smooth = fc.addr("feedforwardSmoothed") as *mut [f32; 3];
    let c_max_rc_rate = fc.addr("maxRcRate") as *mut [f32; 3];

    let mut rng = Rng::new(seed);
    let mut cov = Coverage {
        clamp_steps: 0,
        wide_angle_steps: 0,
    };

    for step in 0..STEPS {
        let attitude = [
            rng.next_u32() as i16 % 3600,
            rng.next_u32() as i16 % 3600,
            0,
        ];
        let rc_deflection = [
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
        ];
        let feedforward = [
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
        ];
        let max_rc_rate = [
            rng.f32_range(100.0, 2000.0),
            rng.f32_range(100.0, 2000.0),
            rng.f32_range(100.0, 2000.0),
        ];
        let use_angle = rng.next_u32().is_multiple_of(2);
        let flight_mode = if use_angle {
            mode::ANGLE
        } else {
            mode::HORIZON
        };
        let axis = if step % 2 == 0 { ROLL } else { PITCH };
        // Sollwert in °/s wie getSetpointRate, nicht auf -1..1 normiert.
        let setpoint = rng.f32_range(setpoint_lo, setpoint_hi);
        let trim = [
            rng.next_u32() as i16 % 200 - 100,
            rng.next_u32() as i16 % 200 - 100,
        ];

        fc.write("attitude", attitude);
        fc.write("flightModeFlags", flight_mode);
        // SAFETY: Adressen aus der C-Bibliothek; `[f32; 3]`-Arrays.
        unsafe {
            *c_rc_deflection = rc_deflection;
            *c_rc_deflection_smooth = rc_deflection;
            *c_feedforward_raw = feedforward;
            *c_feedforward_smooth = feedforward;
            *c_max_rc_rate = max_rc_rate;
        }

        sh.attitude = attitude;
        sh.flight_mode = flight_mode;
        sh.rc_deflection = rc_deflection;
        sh.feedforward = feedforward;
        sh.max_rc_rate = max_rc_rate;

        // Abdeckungszähler: ungestutzter Sollwinkel über dem Limit?
        let angle_limit_f = profile.angle_limit as f32;
        let pre_clamp = angle_limit_f * setpoint * (1.0 / max_rc_rate[axis]);
        if pre_clamp.abs() > angle_limit_f {
            cov.clamp_steps += 1;
        }
        // sin_approx-Eingabe der anderen Achse über 45° (Quadrant ungleich 0)?
        let other_axis = if axis == ROLL { PITCH } else { ROLL };
        if rt.angle_target[other_axis].abs() > 45.0 {
            cov.wide_angle_steps += 1;
        }

        let c_strength = c_horizon();
        let rust_strength = horizon_strength(&mut rt, &sh);
        assert_bits("horizon_strength", rust_strength, c_strength as f64, step);

        let c_result = c_level(
            axis as i32,
            profile_ptr as *const u8,
            trim.as_ptr(),
            setpoint,
            c_strength,
        );
        let rust_result = level(
            &mut rt,
            &sh,
            profile.angle_limit,
            axis,
            trim,
            setpoint,
            rust_strength,
        );
        assert_bits("level", rust_result, c_result as f64, step);
    }
    cov
}

/// Gegenprüfung T-4810: Sollwert in °/s statt -1..1. Erst damit überschreitet
/// `angleTarget` die ±angle_limit-Grenze und die constrainf-Klemmung
/// (C: pid.c:693) wird ausgeübt — im Bestandstest bleibt |angleTarget| ≤ 0,6°,
/// eine fehlende oder falsche Klemmung wäre dort unsichtbar. Deckt außerdem
/// den vollen sin_approx-Eingabebereich (alle Quadranten) und den
/// Erdreferenz-Term mit angle_earth_ref = 100 ab. Feedforward-Gain explizit
/// 1.0 (pid_3_F = 100), im Bestandstest nur der Default 0.5.
#[test]
fn level_dps_setpoint_clamp_match_c() {
    let fc = boot_with(|cfg| {
        let p = cfg.get_at_mut::<PidProfiles>(0);
        p.angle_earth_ref = 100;
        p.horizon_ignore_sticks = 0;
        p.horizon_delay_ms = 500;
        p.angle_limit = 60;
        p.pid_3_P = 50;
        p.pid_3_I = 50;
        p.pid_3_D = 50;
        p.pid_3_F = 100;
        p.horizon_limit_degrees = 60;
    });
    let profile = readback_profile(&fc);
    assert_eq!(profile.pid_3_F, 100, "Feedforward-Gain nicht übernommen");
    let cov = run_dps_case(&fc, 4810, -2000.0, 2000.0);
    assert!(cov.clamp_steps > 0, "constrainf-Klemmung nicht erreicht");
    assert!(
        cov.wide_angle_steps > 0,
        "sin_approx-Eingabe über 45° nicht erreicht"
    );
}

/// Gegenprüfung T-4810: Randprofile, die der Bestandstest nicht fährt:
/// horizon_gain-Klemmung bei pid_3_I über 100 (C: pid_init.c:418), sehr kurze
/// und sehr lange Horizon-Verzögerung (PT1-Grenzfälle, C: pid_init.c:294-297),
/// angle_earth_ref über 100 % (C: pid_init.c:416).
#[test]
fn level_edge_profiles_match_c() {
    for (pid_3_i, horizon_delay_ms, angle_earth_ref) in [
        (255u8, 500u16, 100u8),
        (50, 1, 100),
        (50, 65535, 100),
        (50, 500, 255),
    ] {
        let fc = boot_with(|cfg| {
            let p = cfg.get_at_mut::<PidProfiles>(0);
            p.angle_earth_ref = angle_earth_ref;
            p.horizon_ignore_sticks = 0;
            p.horizon_delay_ms = horizon_delay_ms;
            p.angle_limit = 60;
            p.pid_3_P = 50;
            p.pid_3_I = pid_3_i;
            p.pid_3_D = 50;
            p.pid_3_F = 100;
            p.horizon_limit_degrees = 60;
        });
        let cov = run_dps_case(&fc, 4811, -2000.0, 2000.0);
        assert!(
            cov.clamp_steps > 0,
            "Klemmung nicht erreicht (pid_3_I={pid_3_i}, delay={horizon_delay_ms})"
        );
    }
}

/// Gegenprüfung T-4810: `max_rc_rate = 0`. T-810 verlangt `1.0 / max_rc_rate`
/// ohne Schutz gegen 0, wie C (pid.c:635). Der Bestandstest fährt nur
/// 100..2000 °/s. Hier entsteht inf und über die Filterzustände eine NaN-Kette
/// (inf - inf); C und Rust müssen dabei bitgleich bleiben, auch die
/// NaN-Bitmuster. `nan_steps` beweist, dass die Kette wirklich erreicht wurde.
#[test]
fn level_zero_max_rc_rate_match_c() {
    let fc = boot_with(|cfg| {
        let p = cfg.get_at_mut::<PidProfiles>(0);
        p.angle_earth_ref = 100;
        p.horizon_ignore_sticks = 0;
        p.horizon_delay_ms = 500;
        p.angle_limit = 60;
        p.pid_3_P = 50;
        p.pid_3_I = 50;
        p.pid_3_D = 50;
        p.pid_3_F = 100;
        p.horizon_limit_degrees = 60;
    });
    let profile = readback_profile(&fc);
    let looptime = boot_looptime_us(&fc);
    let mut rt = PidRuntime::new(&profile, looptime, true, 9);
    let mut sh = Shared::new();
    rt.angle_yaw_setpoint = 1.0;
    fc.set_field("pidRuntime.angleYawSetpoint", 1.0f64);
    let c_horizon = unsafe { fc.func::<extern "C" fn() -> f32>("calcHorizonLevelStrength") };
    let c_level = unsafe {
        fc.func::<extern "C" fn(i32, *const u8, *const i16, f32, f32) -> f32>("pidLevel")
    };
    let profile_ptr = fc.read::<*mut c_void>("currentPidProfile");
    let c_rc_deflection = fc.addr("rcDeflection") as *mut [f32; 3];
    let c_rc_deflection_smooth = fc.addr("rcDeflectionSmoothed") as *mut [f32; 3];
    let c_feedforward_raw = fc.addr("feedforwardRaw") as *mut [f32; 3];
    let c_feedforward_smooth = fc.addr("feedforwardSmoothed") as *mut [f32; 3];
    let c_max_rc_rate = fc.addr("maxRcRate") as *mut [f32; 3];
    let mut rng = Rng::new(99);
    let mut nan_steps = 0usize;
    for step in 0..2000usize {
        let attitude = [
            rng.next_u32() as i16 % 3600,
            rng.next_u32() as i16 % 3600,
            0,
        ];
        let rc_deflection = [rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.0), 0.0];
        let feedforward = [rng.f32_range(-1.0, 1.0), rng.f32_range(-1.0, 1.0), 0.0];
        let max_rc_rate = [0.0f32, 0.0, 0.0];
        let flight_mode = if step % 2 == 0 {
            mode::ANGLE
        } else {
            mode::HORIZON
        };
        let axis = if step % 2 == 0 { ROLL } else { PITCH };
        let setpoint = if step % 10 == 0 {
            0.0f32
        } else {
            rng.f32_range(-2000.0, 2000.0)
        };
        let trim = [
            rng.next_u32() as i16 % 200 - 100,
            rng.next_u32() as i16 % 200 - 100,
        ];
        fc.write("attitude", attitude);
        fc.write("flightModeFlags", flight_mode);
        unsafe {
            *c_rc_deflection = rc_deflection;
            *c_rc_deflection_smooth = rc_deflection;
            *c_feedforward_raw = feedforward;
            *c_feedforward_smooth = feedforward;
            *c_max_rc_rate = max_rc_rate;
        }
        sh.attitude = attitude;
        sh.flight_mode = flight_mode;
        sh.rc_deflection = rc_deflection;
        sh.feedforward = feedforward;
        sh.max_rc_rate = max_rc_rate;
        let c_strength = c_horizon();
        let rust_strength = horizon_strength(&mut rt, &sh);
        assert_bits("horizon_strength", rust_strength, c_strength as f64, step);
        let c_result = c_level(
            axis as i32,
            profile_ptr as *const u8,
            trim.as_ptr(),
            setpoint,
            c_strength,
        );
        let rust_result = level(
            &mut rt,
            &sh,
            profile.angle_limit,
            axis,
            trim,
            setpoint,
            rust_strength,
        );
        if rust_result.is_nan() {
            nan_steps += 1;
        }
        assert_bits("level", rust_result, c_result as f64, step);
    }
    println!("nan_steps={nan_steps}");
    assert!(nan_steps > 0, "NaN-Kette nicht erreicht");
}
