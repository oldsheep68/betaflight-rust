// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pid.c

//! Vergleichstest der Regler-Hauptfunktion `pidController` gegen das
//! C-Original (`bf-oracle-fc`): 40000 Takte zu 125 µs mit identischen
//! Eingaben auf beiden Seiten, dazu je 2000 Takte für Yaw-Spin, Gyro-Überlauf,
//! Stabilisierung aus, I-Reset, Startkontrolle (drei Zustände), D-Max,
//! `level_race_mode` und die Beschleunigungsgrenze. Jeder Takt vergleicht
//! alle `pidData`-Anteile bitgleich.

use bf_config::gen_pg::{AccelerometerConfig, PidProfiles};
use bf_config::pg::Config;
use bf_flight::pid::{Pid, LEVEL_MODE_OFF, LEVEL_MODE_R, LEVEL_MODE_RP};
use bf_flight::pid_parts::dyn_lpf_dterm_update;
use bf_flight::shared::{arming, mode, Shared};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use std::ffi::c_void;

const TICK_US: u32 = 125;
const MAIN_TICKS: usize = 40_000;
const SCENARIO_TICKS: usize = 2_000;

// C: src/main/fc/core.h:32 (`launchControlState_e`): 0 = aus, 1 = aktiv,
// 2 = ausgelöst (aktiv ist nur `LAUNCH_CONTROL_ACTIVE`).

// C: src/main/flight/pid.h:157 (`pidStabilisationState_e`)
const STABILISATION_OFF: u32 = 0;
const STABILISATION_ON: u32 = 1;

// C: src/main/flight/pid.c:390 (`pidInit`) — looptime aus `pidRuntime.dT`
fn boot_looptime_us(fc: &Fc) -> u32 {
    (fc.field("pidRuntime.dT") * 1e6).round() as u32
}

/// Profil so, wie der C-Code es nach der Validierung beim Boot nutzt
/// (wie in `tests/pid_parts.rs`).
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

/// Alle vier Profile gleich setzen, damit `currentPidProfile` und das
/// Rücklesen (`pg(14)`, Profil 0) übereinstimmen.
fn set_all_profiles(cfg: &mut Config, edit: impl Fn(&mut PidProfiles)) {
    for i in 0..4 {
        edit(cfg.get_at_mut::<PidProfiles>(i));
    }
}

/// Eine Takt-Eingabe; auf beiden Seiten identisch gesetzt.
struct Inputs {
    gyro: [f32; 3],
    setpoint: [f32; 3],
    feedforward: [f32; 3],
    rc_deflection: [f32; 3],
    attitude: [i16; 3],
    motor_mix_range: f32,
    max_rc_rate: [f32; 3],
    flight_mode: u16,
    arming_flags: u8,
    throttle: f32,
}

fn random_inputs(rng: &mut Rng) -> Inputs {
    let flight_mode = match rng.next_u32() % 3 {
        0 => 0, // Acro
        1 => mode::ANGLE,
        _ => mode::HORIZON,
    };
    Inputs {
        gyro: [
            rng.f32_range(-2000.0, 2000.0),
            rng.f32_range(-2000.0, 2000.0),
            rng.f32_range(-2000.0, 2000.0),
        ],
        setpoint: [
            rng.f32_range(-1000.0, 1000.0),
            rng.f32_range(-1000.0, 1000.0),
            rng.f32_range(-1000.0, 1000.0),
        ],
        feedforward: [
            rng.f32_range(-1000.0, 1000.0),
            rng.f32_range(-1000.0, 1000.0),
            rng.f32_range(-1000.0, 1000.0),
        ],
        rc_deflection: [
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
        ],
        attitude: [
            rng.next_u32() as i16 % 3600,
            rng.next_u32() as i16 % 3600,
            0,
        ],
        motor_mix_range: rng.f32_range(0.5, 1.5),
        max_rc_rate: [
            rng.f32_range(100.0, 2000.0),
            rng.f32_range(100.0, 2000.0),
            rng.f32_range(100.0, 2000.0),
        ],
        flight_mode,
        arming_flags: if rng.next_u32().is_multiple_of(4) {
            0
        } else {
            arming::ARMED
        },
        throttle: rng.f32_range(0.0, 1.0),
    }
}

/// Zeiger auf die C-seitigen Eingaben und Funktionen.
struct CRefs {
    setpoint_rate: *mut [f32; 3],
    raw_setpoint: *mut [f32; 3],
    ff_smooth: *mut [f32; 3],
    ff_raw: *mut [f32; 3],
    rc_defl: *mut [f32; 3],
    rc_defl_smooth: *mut [f32; 3],
    rc_defl_abs: *mut [f32; 3],
    max_rc_rate: *mut [f32; 3],
    motor_mix_range: *mut f32,
    launch_state: *mut u8,
    yaw_spin: *mut bool,
    overflow: *mut bool,
    pid_data: *const [f32; 18],
    profile_ptr: *const u8,
    pid_controller: extern "C" fn(*const u8, u32),
    update_tpa: extern "C" fn(f32),
    update_ag: extern "C" fn(f32),
    dyn_lpf_update: extern "C" fn(f32),
    stabilisation_state: extern "C" fn(u32),
    iterm_reset: extern "C" fn(bool),
    anti_gravity_state: extern "C" fn(bool),
}

impl CRefs {
    fn resolve(fc: &Fc) -> Self {
        // SAFETY: Alle Namen sind Symbole der C-Bibliothek (dateistatische
        // Variablen über die Symboltabelle); die Typen folgen den C-
        // Deklarationen (`bool` = `_Bool`, Enum = `int`, Arrays `[f32; 3]`).
        unsafe {
            Self {
                setpoint_rate: fc.addr("setpointRate") as *mut [f32; 3],
                raw_setpoint: fc.addr("rawSetpoint") as *mut [f32; 3],
                ff_smooth: fc.addr("feedforwardSmoothed") as *mut [f32; 3],
                ff_raw: fc.addr("feedforwardRaw") as *mut [f32; 3],
                rc_defl: fc.addr("rcDeflection") as *mut [f32; 3],
                rc_defl_smooth: fc.addr("rcDeflectionSmoothed") as *mut [f32; 3],
                rc_defl_abs: fc.addr("rcDeflectionAbs") as *mut [f32; 3],
                max_rc_rate: fc.addr("maxRcRate") as *mut [f32; 3],
                motor_mix_range: fc.addr("motorMixRange") as *mut f32,
                launch_state: fc.addr("launchControlState") as *mut u8,
                yaw_spin: fc.addr("yawSpinDetected") as *mut bool,
                overflow: fc.addr("overflowDetected") as *mut bool,
                pid_data: fc.addr("pidData") as *const [f32; 18],
                profile_ptr: fc.read::<*mut c_void>("currentPidProfile") as *const u8,
                pid_controller: fc.func("pidController"),
                update_tpa: fc.func("pidUpdateTpaFactor"),
                update_ag: fc.func("pidUpdateAntiGravityThrottleFilter"),
                dyn_lpf_update: fc.func("dynLpfDTermUpdate"),
                stabilisation_state: fc.func("pidStabilisationState"),
                iterm_reset: fc.func("pidSetItermReset"),
                anti_gravity_state: fc.func("pidSetAntiGravityState"),
            }
        }
    }
}

/// C- und Rust-Seite eines Reglers mit identischem Zustand.
struct Rig {
    fc: Fc,
    pid: Pid,
    profile: PidProfiles,
    sh: Shared,
    trim: [i16; 2],
    now_us: u32,
    c: CRefs,
}

impl Rig {
    fn new(edit: impl FnOnce(&mut Config), trim: [i16; 2]) -> Self {
        let mut cfg = test_config();
        {
            // C liest die Trims aus `accelerometerConfig()`
            let acc = cfg.get_mut::<AccelerometerConfig>();
            acc.accelerometerTrims_values_roll = trim[0];
            acc.accelerometerTrims_values_pitch = trim[1];
        }
        edit(&mut cfg);
        let fc = Fc::new();
        fc.boot(&cfg);
        let profile = readback_profile(&fc);
        let pid = Pid::new(&profile, boot_looptime_us(&fc), true, 9); // CRSF, ACC vorhanden
        let c = CRefs::resolve(&fc);
        let mut rig = Self {
            fc,
            pid,
            profile,
            sh: Shared::new(),
            trim,
            now_us: 0,
            c,
        };
        // C: `enabledSensors` ist nach dem Boot gesetzt (u. a. ACC);
        // `handleCrashRecovery` liest `sensors(ACC)`.
        rig.sh.sensors = rig.fc.read::<u32>("enabledSensors");
        assert_ne!(rig.sh.sensors & 0b10, 0, "ACC nicht aktiviert");
        // C: `pidRuntime.pidStabilisationEnabled` ist BSS-null; ohne
        // `pidStabilisationState(PID_STABILISATION_ON)` würden alle
        // Reglerausgänge auf 0 gesetzt.
        rig.set_stabilisation(true);
        rig
    }

    /// C: `launchControlState` (core.c); aktiv ist nur `LAUNCH_CONTROL_ACTIVE`.
    fn set_launch_state(&mut self, state: u8) {
        // SAFETY: `launchControlState` ist ein C-Enum mit Initialwert 0; ein
        // Ein-Byte-Schreiben setzt den Wert auf Little-Endian korrekt (die
        // übrigen Bytes bleiben 0).
        unsafe { *self.c.launch_state = state };
        self.sh.launch_control = state == 1; // LAUNCH_CONTROL_ACTIVE
    }

    /// C: `yawSpinDetected` (gyro.c, `_Bool`)
    fn set_yaw_spin(&mut self, on: bool) {
        // SAFETY: Zeiger aus der C-Bibliothek, Typ `_Bool`.
        unsafe { *self.c.yaw_spin = on };
        self.sh.yaw_spin = on;
    }

    /// C: `overflowDetected` (gyro.c, `_Bool`)
    fn set_overflow(&mut self, on: bool) {
        // SAFETY: Zeiger aus der C-Bibliothek, Typ `_Bool`.
        unsafe { *self.c.overflow = on };
        self.sh.gyro_overflow = on;
    }

    /// C: src/main/flight/pid.c:314 (`pidStabilisationState`)
    fn set_stabilisation(&mut self, on: bool) {
        (self.c.stabilisation_state)(if on {
            STABILISATION_ON
        } else {
            STABILISATION_OFF
        });
        self.pid.set_stabilisation(on);
    }

    /// C: src/main/flight/pid.c:1735 (`pidSetItermReset`)
    fn set_iterm_reset(&mut self, on: bool) {
        (self.c.iterm_reset)(on);
        self.pid.set_iterm_reset(on);
    }

    /// C: src/main/flight/pid.c:1676 (`pidSetAntiGravityState`)
    fn set_anti_gravity(&mut self, on: bool) {
        (self.c.anti_gravity_state)(on);
        self.pid.set_anti_gravity(on);
    }

    /// C: `pidRuntime.levelRaceMode` (Laufzeitfeld, aus dem Profil initialisiert)
    fn set_level_race_mode(&mut self, on: bool) {
        self.fc
            .set_field("pidRuntime.levelRaceMode", on as u8 as f64);
        self.pid.rt.level_race_mode = on;
    }

    /// Ein Takt zu 125 µs: identische Eingaben auf C- und Rust-Seite,
    /// danach Bitvergleich aller `pidData`-Anteile.
    fn tick(&mut self, inp: &Inputs, step: usize) {
        self.now_us = self.now_us.wrapping_add(TICK_US);
        self.fc.set_time(self.now_us as u64);
        for (i, &g) in inp.gyro.iter().enumerate() {
            self.fc.set_field(&format!("gyro.gyroADCf[{i}]"), g as f64);
        }
        // SAFETY: Zeiger aus der C-Bibliothek; `[f32; 3]`-Arrays und `float`.
        unsafe {
            *self.c.setpoint_rate = inp.setpoint;
            *self.c.raw_setpoint = inp.setpoint;
            *self.c.ff_smooth = inp.feedforward;
            *self.c.ff_raw = inp.feedforward;
            *self.c.rc_defl = inp.rc_deflection;
            *self.c.rc_defl_smooth = inp.rc_deflection;
            *self.c.rc_defl_abs = inp.rc_deflection.map(f32::abs);
            *self.c.max_rc_rate = inp.max_rc_rate;
            *self.c.motor_mix_range = inp.motor_mix_range;
        }
        self.fc.write("attitude", inp.attitude);
        self.fc.write("flightModeFlags", inp.flight_mode);
        self.fc.write("armingFlags", inp.arming_flags);
        (self.c.update_tpa)(inp.throttle);
        (self.c.update_ag)(inp.throttle);
        (self.c.dyn_lpf_update)(inp.throttle);
        (self.c.pid_controller)(self.c.profile_ptr, self.now_us);

        self.sh.gyro = inp.gyro;
        self.sh.setpoint = inp.setpoint;
        self.sh.feedforward = inp.feedforward;
        self.sh.rc_deflection = inp.rc_deflection;
        self.sh.rc_deflection_abs = inp.rc_deflection.map(f32::abs);
        self.sh.max_rc_rate = inp.max_rc_rate;
        self.sh.attitude = inp.attitude;
        self.sh.flight_mode = inp.flight_mode;
        self.sh.arming_flags = inp.arming_flags;
        self.sh.motor_mix_range = inp.motor_mix_range;
        self.pid.parts.update_tpa(&self.pid.rt, inp.throttle);
        self.pid
            .parts
            .update_anti_gravity(&mut self.pid.rt, inp.throttle);
        dyn_lpf_dterm_update(&mut self.pid.rt, inp.throttle);
        self.pid
            .run(&mut self.sh, &self.profile, self.trim, self.now_us);

        // C: `pidData` ist `pidAxisData_t[3]` (P, I, D, F, S, Sum je Achse,
        // in dieser Reihenfolge wie `PidAxis`).
        // SAFETY: globales C-Array; Layout wie `bf_flight::shared::PidAxis`
        // (`#[repr(C)]`, sechs `f32`).
        let c_pid = unsafe { &*self.c.pid_data };
        for axis in 0..3 {
            let r = &self.sh.pid[axis];
            let c = &c_pid[axis * 6..axis * 6 + 6];
            assert_bits(&format!("pidData[{axis}].P"), r.p, c[0] as f64, step);
            assert_bits(&format!("pidData[{axis}].I"), r.i, c[1] as f64, step);
            assert_bits(&format!("pidData[{axis}].D"), r.d, c[2] as f64, step);
            assert_bits(&format!("pidData[{axis}].F"), r.f, c[3] as f64, step);
            assert_bits(&format!("pidData[{axis}].S"), r.s, c[4] as f64, step);
            assert_bits(&format!("pidData[{axis}].Sum"), r.sum, c[5] as f64, step);
        }
    }
}

#[test]
fn pid_controller_matches_c() {
    let trim = [7i16, -11];
    let mut rig = Rig::new(
        |cfg| {
            set_all_profiles(cfg, |p| {
                p.crash_recovery = 1; // PID_CRASH_RECOVERY_ON
                p.landing_disarm_threshold = 0;
                p.angle_limit = 60;
                p.pid_3_P = 50; // angle_gain = 5.0
                p.pid_3_I = 50; // horizon_gain = 0.5
                p.pid_3_D = 50; // horizon_limit_sticks = 0.5
                p.pid_3_F = 50; // angle_feedforward_gain = 0.5
            });
        },
        trim,
    );
    assert_eq!(rig.profile.crash_recovery, 1);
    assert!(!rig.pid.rt.use_ez_disarm);
    let mut rng = Rng::new(1);
    let mut level_steps = 0u32;
    let mut acro_steps = 0u32;
    let mut anti_gravity_steps = 0u32;
    let mut crash_active_steps = 0u32;
    for step in 0..MAIN_TICKS {
        if step == MAIN_TICKS / 2 {
            rig.set_anti_gravity(true);
        }
        let inp = random_inputs(&mut rng);
        // Zweigzaehler: Spiegel der C-Bedingungen
        if inp.flight_mode & (mode::ANGLE | mode::HORIZON) != 0 {
            level_steps += 1;
        } else {
            acro_steps += 1;
        }
        if rig.pid.rt.anti_gravity_enabled {
            anti_gravity_steps += 1;
        }
        if rig.pid.crash.active {
            crash_active_steps += 1;
        }
        rig.tick(&inp, step);
    }
    assert!(level_steps > 0, "Lageregel-Modus nie erreicht");
    assert!(acro_steps > 0, "Acro-Modus nie erreicht");
    assert!(anti_gravity_steps > 0, "Anti-Gravity wurde nie aktiviert");
    assert!(crash_active_steps > 0, "Crash-Recovery wurde nie aktiv");
}

#[test]
fn yaw_spin_matches_c() {
    let mut rig = Rig::new(|_| {}, [0, 0]);
    let mut rng = Rng::new(2);
    let mut on_steps = 0u32;
    let mut off_steps = 0u32;
    for step in 0..SCENARIO_TICKS {
        let on = rng.next_u32().is_multiple_of(2);
        rig.set_yaw_spin(on);
        if on {
            on_steps += 1;
        } else {
            off_steps += 1;
        }
        rig.tick(&random_inputs(&mut rng), step);
    }
    assert!(on_steps > 0, "Yaw-Spin nie aktiv");
    assert!(off_steps > 0, "Yaw-Spin nie inaktiv");
}

#[test]
fn gyro_overflow_matches_c() {
    let mut rig = Rig::new(|_| {}, [0, 0]);
    let mut rng = Rng::new(3);
    let mut on_steps = 0u32;
    let mut off_steps = 0u32;
    for step in 0..SCENARIO_TICKS {
        let on = rng.next_u32().is_multiple_of(2);
        rig.set_overflow(on);
        if on {
            on_steps += 1;
        } else {
            off_steps += 1;
        }
        rig.tick(&random_inputs(&mut rng), step);
    }
    assert!(on_steps > 0, "Gyro-Überlauf nie aktiv");
    assert!(off_steps > 0, "Gyro-Überlauf nie inaktiv");
}

#[test]
fn stabilisation_off_matches_c() {
    let mut rig = Rig::new(|_| {}, [0, 0]);
    let mut rng = Rng::new(4);
    let mut on_steps = 0u32;
    let mut off_steps = 0u32;
    for step in 0..SCENARIO_TICKS {
        let on = !rng.next_u32().is_multiple_of(3);
        rig.set_stabilisation(on);
        if on {
            on_steps += 1;
        } else {
            off_steps += 1;
        }
        rig.tick(&random_inputs(&mut rng), step);
    }
    assert!(on_steps > 0, "Stabilisierung nie aktiv");
    assert!(off_steps > 0, "Stabilisierung nie abgeschaltet");
}

#[test]
fn iterm_reset_matches_c() {
    let mut rig = Rig::new(|_| {}, [0, 0]);
    let mut rng = Rng::new(5);
    let mut reset_steps = 0u32;
    for step in 0..SCENARIO_TICKS {
        if step == SCENARIO_TICKS / 4 {
            // erst sammeln, dann zurücksetzen
            rig.set_iterm_reset(true);
        }
        let reset_active = rig.pid.rt.zero_throttle_iterm_reset
            && rig.pid.rt.pid_stabilisation_enabled
            && !rig.sh.gyro_overflow;
        if reset_active {
            reset_steps += 1;
        }
        rig.tick(&random_inputs(&mut rng), step);
        if reset_active {
            // C: `pidResetIterm` setzt I nach der Summenbildung auf 0
            for axis in 0..3 {
                assert_eq!(
                    rig.sh.pid[axis].i.to_bits(),
                    0.0f32.to_bits(),
                    "I nicht zurückgesetzt (Schritt {step}, Achse {axis})"
                );
            }
        }
    }
    assert!(reset_steps > 0, "I-Reset-Zweig nie genommen");
}

#[test]
fn launch_control_matches_c() {
    // C: `LAUNCH_CONTROL_MODE_FULL` und `LAUNCH_CONTROL_MODE_PITCHONLY`
    for launch_mode in [2u8, 1u8] {
        let mut rig = Rig::new(
            |cfg| {
                set_all_profiles(cfg, |p| {
                    p.launchControlMode = launch_mode;
                    p.launchControlAngleLimit = 30;
                });
            },
            [0, 0],
        );
        assert_eq!(rig.profile.launchControlMode, launch_mode);
        assert_eq!(rig.profile.launchControlAngleLimit, 30);
        let mut rng = Rng::new(10 + launch_mode as u32);
        let mut counts = [0u32; 3];
        for step in 0..SCENARIO_TICKS {
            let state = (step % 3) as u8;
            rig.set_launch_state(state);
            counts[state as usize] += 1;
            rig.tick(&random_inputs(&mut rng), step);
        }
        assert!(
            counts.iter().all(|&n| n > 0),
            "Startkontroll-Zustand nie erreicht (Modus {launch_mode}): {counts:?}"
        );
    }
}

#[test]
fn d_max_matches_c() {
    let mut rig = Rig::new(
        |cfg| {
            set_all_profiles(cfg, |p| {
                p.pid_0_D = 20;
                p.pid_1_D = 20;
                p.pid_2_D = 20;
                p.d_max = [255, 255, 255];
                p.d_max_gain = 100;
                p.d_max_advance = 100;
            });
        },
        [0, 0],
    );
    for axis in 0..3 {
        assert!(
            rig.pid.rt.d_max_percent[axis] > 1.0,
            "D-Max inaktiv auf Achse {axis}"
        );
    }
    let mut rng = Rng::new(20);
    let mut dmax_steps = 0u32;
    let mut d_steps = 0u32;
    for step in 0..SCENARIO_TICKS {
        let inp = random_inputs(&mut rng);
        // Zweigzaehler: Spiegel der C-Bedingungen
        if rig.pid.rt.d_max_percent.iter().any(|&p| p > 1.0) {
            dmax_steps += 1;
        }
        if rig.pid.rt.gains.iter().any(|g| g.kd > 0.0) {
            d_steps += 1;
        }
        rig.tick(&inp, step);
    }
    assert!(dmax_steps > 0, "D-Max-Zweig nie genommen");
    assert!(d_steps > 0, "D-Anteil nie berechnet");
}

#[test]
fn level_race_mode_matches_c() {
    let mut rig = Rig::new(
        |cfg| {
            set_all_profiles(cfg, |p| {
                p.level_race_mode = 1;
                p.angle_limit = 60;
                p.pid_3_P = 50;
                p.pid_3_I = 50;
                p.pid_3_D = 50;
            });
        },
        [0, 0],
    );
    assert!(rig.pid.rt.level_race_mode);
    let mut rng = Rng::new(30);
    // 0 = OFF, 1 = R, 2 = RP (Werte wie `levelMode_e`)
    let mut counts = [0u32; 3];
    for step in 0..SCENARIO_TICKS {
        if step % 500 == 0 {
            rig.set_level_race_mode((step / 500) % 2 == 0);
        }
        let inp = random_inputs(&mut rng);
        // Nur Acro/ANGLE/HORIZON: der externe Winkelwunsch ist false
        let is_level = inp.flight_mode & (mode::ANGLE | mode::HORIZON) != 0;
        let level_mode = if !is_level {
            LEVEL_MODE_OFF
        } else if rig.pid.rt.level_race_mode {
            LEVEL_MODE_R
        } else {
            LEVEL_MODE_RP
        };
        counts[level_mode as usize] += 1;
        rig.tick(&inp, step);
    }
    assert!(
        counts.iter().all(|&n| n > 0),
        "Level-Modus-Zweig nie erreicht: {counts:?}"
    );
}

#[test]
fn acceleration_limit_matches_c() {
    let mut rig = Rig::new(
        |cfg| {
            set_all_profiles(cfg, |p| {
                p.rateAccelLimit = 100;
                p.yawRateAccelLimit = 50;
            });
        },
        [0, 0],
    );
    assert!(rig.pid.rt.max_velocity.iter().all(|&v| v > 0.0));
    let mut rng = Rng::new(40);
    let mut prev = [0.0f32; 3]; // Spiegel von `previousSetpoint` (C: BSS-null)
    let mut limited = 0u32;
    let mut free = 0u32;
    for step in 0..SCENARIO_TICKS {
        let mut inp = random_inputs(&mut rng);
        for (axis, prev_val) in prev.iter_mut().enumerate() {
            if step % 2 == 0 {
                // kleine Sollwertänderung: Freigabezweig
                inp.setpoint[axis] = *prev_val + rng.f32_range(-0.5, 0.5);
            }
            // Zweigzaehler: Spiegel von `accelerationLimit` (pid.c:903)
            let max_v = rig.pid.rt.max_velocity[axis];
            let cur_vel = inp.setpoint[axis] - *prev_val;
            if cur_vel.abs() > max_v {
                limited += 1;
                *prev_val = if cur_vel > 0.0 {
                    *prev_val + max_v
                } else {
                    *prev_val - max_v
                };
            } else {
                free += 1;
                *prev_val = inp.setpoint[axis];
            }
        }
        rig.tick(&inp, step);
    }
    assert!(
        limited > 0 && free > 0,
        "Beschleunigungsgrenze: limited={limited}, free={free}"
    );
}

#[test]
fn crash_guard_timeout_matches_c() {
    // C: pid.c:1196-1201 — nach dem Eintritt in einen Lageregelmodus ist die
    // Absturzerkennung für CRASH_RECOVERY_DETECTION_DELAY_US (1 s) gesperrt.
    // Kein bestehender Test hält den Modus lange genug durch, um den Ablauf
    // der Sperre zu erreichen; hier durchgehend ANGLE über die Sperre hinweg.
    // Bei 125 µs je Takt endet die Sperre rechnerisch mit Schritt 8001.
    let mut rig = Rig::new(
        |cfg| {
            set_all_profiles(cfg, |p| {
                p.crash_recovery = 1; // PID_CRASH_RECOVERY_ON
                p.landing_disarm_threshold = 0;
            });
        },
        [0, 0],
    );
    let mut rng = Rng::new(50);
    let mut detected_steps = 0u32;
    for step in 0..12_000usize {
        let mut inp = random_inputs(&mut rng);
        inp.flight_mode = mode::ANGLE;
        rig.tick(&inp, step);
        if step <= 8_000 {
            // Sperre noch aktiv: detectAndSetCrashRecovery wurde nicht
            // aufgerufen, der Zustand kann nicht eingetreten sein.
            assert!(
                !rig.pid.crash.active,
                "Absturzerkennung trotz Guard aktiv (Schritt {step})"
            );
        } else if rig.pid.crash.active {
            detected_steps += 1;
        }
    }
    assert!(
        detected_steps > 0,
        "Absturzerkennung nach Ablauf der Sperre nie aktiv"
    );
}

#[test]
fn dterm_notch_matches_c() {
    // C: pid.c:1252 — dtermNotchApplyFn läuft vor den beiden D-Tiefpässen.
    // Mit der Voreinstellung dterm_notch_hz = 0 ist der Zweig in allen
    // anderen Tests aus; hier ist der Notch aktiviert. Die C-Validierung
    // (config.c:289) nullt dterm_notch_hz bei cutoff >= hz, darum cutoff
    // kleiner als hz wählen.
    let mut rig = Rig::new(
        |cfg| {
            set_all_profiles(cfg, |p| {
                p.dterm_notch_hz = 400;
                p.dterm_notch_cutoff = 300;
            });
        },
        [0, 0],
    );
    assert!(rig.pid.rt.dterm_notch_enabled, "D-Notch nicht aktiviert");
    let mut rng = Rng::new(60);
    for step in 0..SCENARIO_TICKS {
        rig.tick(&random_inputs(&mut rng), step);
    }
}

#[test]
fn yaw_lowpass_off_matches_c() {
    // C: pid_init.c:259-263 — bei yaw_lowpass_hz == 0 ist
    // ptermYawLowpassApplyFn nullFilterApply. Die Voreinstellung (100)
    // lässt diesen Zweig in allen anderen Tests ausser Acht.
    let mut rig = Rig::new(
        |cfg| {
            set_all_profiles(cfg, |p| {
                p.yaw_lowpass_hz = 0;
            });
        },
        [0, 0],
    );
    let mut rng = Rng::new(70);
    for step in 0..SCENARIO_TICKS {
        rig.tick(&random_inputs(&mut rng), step);
    }
}
