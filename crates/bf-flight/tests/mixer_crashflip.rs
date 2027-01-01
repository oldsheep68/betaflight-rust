// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/mixer.c
//! `applyCrashFlipModeToMotors` gegen C: Stabbreich-Raster über Roll, Pitch
//! und Yaw in Schritten von 0,05, Drehsequenz der Lage von -1 bis +1,
//! danach deaktivieren und erneut aktivieren; ohne Beschleunigungssensor
//! und mit `crashflip_rate` 0. Eingaben werden aus dem Rust-Zustand in die
//! C-Globale geschrieben (`crashFlipModeActive`, `rcDeflection`,
//! `rcDeflectionAbs`, `rMat.m[2][2]`, `gyro.gyroADCf`, `enabledSensors`,
//! `mixerRuntime`-Felder, `mixer.c:motorOutputMin`/`motorOutputRange` und
//! die `PG_MIXER_CONFIG`), dann wird die C-Funktion aufgerufen und danach
//! `CrashFlip::apply`; Rückgabewert, Motorwerte und `crashflipSuccess`
//! werden mit `to_bits()` verglichen. Der Startzustand der C-Funktions-
//! statics entspricht einem frischen `CrashFlip::new()`.

use bf_common::filter::Pt1Filter;
use bf_config::gen_pg::{CustomMotorMixer, MixerConfig, RxConfig};
use bf_config::pg::{find, Config};
use bf_flight::mixer_crashflip::CrashFlip;
use bf_flight::mixer_init::MixerRuntime;
use bf_flight::mixer_throttle::Throttle;
use bf_flight::motor_range::MotorEndpoints;
use bf_flight::shared::{sensor, Shared, PITCH, ROLL, YAW};
use bf_oracle_fc::{flight::test_config, Fc};

const PG_MIXER: u16 = 20; // C: PG_MIXER_CONFIG
const PG_RX: u16 = 24; // C: PG_RX_CONFIG
const SENTINEL: f32 = 42.0;

type CrashFlipFn = extern "C" fn() -> bool;

fn assert_bits(actual: f32, c: f32, what: &str, step: usize) {
    assert_eq!(
        actual.to_bits(),
        c.to_bits(),
        "{what} an Schritt {step}: {actual:?} != {c:?}"
    );
}

fn push_pg(fc: &Fc, cfg: &Config, pgn: u16) {
    let idx = find(pgn).expect("PGN fehlt");
    assert!(
        fc.set_pg(pgn, cfg.bytes(idx)),
        "set_pg({pgn}) fehlgeschlagen"
    );
}

fn base_rt(motor_count: usize) -> MixerRuntime {
    MixerRuntime {
        mixer_mode: 0,
        motor_count,
        current: [
            CustomMotorMixer {
                throttle: 1.0,
                roll: 1.0,
                pitch: 1.0,
                yaw: 1.0,
            },
            CustomMotorMixer {
                throttle: 1.0,
                roll: -1.0,
                pitch: 1.0,
                yaw: -1.0,
            },
            CustomMotorMixer {
                throttle: 1.0,
                roll: -1.0,
                pitch: -1.0,
                yaw: 1.0,
            },
            CustomMotorMixer {
                throttle: 1.0,
                roll: 1.0,
                pitch: -1.0,
                yaw: -1.0,
            },
            CustomMotorMixer {
                throttle: 1.0,
                roll: 1.0,
                pitch: 1.0,
                yaw: 1.0,
            },
            CustomMotorMixer {
                throttle: 1.0,
                roll: -1.0,
                pitch: 1.0,
                yaw: -1.0,
            },
            CustomMotorMixer {
                throttle: 1.0,
                roll: -1.0,
                pitch: -1.0,
                yaw: 1.0,
            },
            CustomMotorMixer {
                throttle: 1.0,
                roll: 1.0,
                pitch: -1.0,
                yaw: -1.0,
            },
        ],
        launch: [CustomMotorMixer {
            throttle: 0.0,
            roll: 0.0,
            pitch: 0.0,
            yaw: 0.0,
        }; 8],
        feature3d_enabled: false,
        ends: MotorEndpoints {
            low: 0.25,
            high: 1.0,
            disarm: 0.1,
            deadband3d_high: 0.65,
            deadband3d_low: 0.35,
        },
        dyn_idle_max_increase: 0.0,
        dyn_idle_start_increase: 0.0,
        dyn_idle_min_rps: 0.0,
        dyn_idle_p_gain: 0.0,
        prev_min_rps: 0.0,
        dyn_idle_i_gain: 0.0,
        dyn_idle_d_gain: 0.0,
        dyn_idle_i: 0.0,
        min_rps_delay_k: 0.0,
        vbat_sag_compensation_factor: 0.0,
        vbat_full: 420.0,
        vbat_range_to_compensate: 100.0,
        rpm_limiter_rpm_limit: 0.0,
        rpm_limiter_throttle_scale: 0.0,
        rpm_limiter_initial_throttle_scale: 0.0,
        rpm_limiter_p_gain: 0.0,
        rpm_limiter_i_gain: 0.0,
        rpm_limiter_d_gain: 0.0,
        rpm_limiter_i: 0.0,
        rpm_limiter_average_rpm_filter: Pt1Filter::new(0.0),
        rpm_limiter_throttle_scale_offset_filter: Pt1Filter::new(0.0),
        ez_landing_threshold: 0.0,
        ez_landing_limit: 0.0,
        ez_landing_speed: 0.0,
    }
}

fn base_thr() -> Throttle {
    Throttle {
        throttle: 0.0,
        rc_throttle: 0.0,
        output_min: 0.25,
        range_min: 0.25,
        range_max: 1.0,
        output_range: 0.75,
        mix_sign: 1,
        rc_throttle_previous: 0.0,
        reversal_time_us: 0,
        iterm_hold_active: false,
        motor_range_min_increase: 0.0,
    }
}

fn set_rt_fields(fc: &Fc, rt: &MixerRuntime) {
    fc.set_field("mixerRuntime.motorCount", rt.motor_count as f64);
    fc.set_field("mixerRuntime.disarmMotorOutput", rt.ends.disarm as f64);
    for i in 0..8 {
        let c = &rt.current[i];
        fc.set_field(
            &format!("mixerRuntime.currentMixer[{i}].throttle"),
            c.throttle as f64,
        );
        fc.set_field(
            &format!("mixerRuntime.currentMixer[{i}].roll"),
            c.roll as f64,
        );
        fc.set_field(
            &format!("mixerRuntime.currentMixer[{i}].pitch"),
            c.pitch as f64,
        );
        fc.set_field(&format!("mixerRuntime.currentMixer[{i}].yaw"), c.yaw as f64);
    }
}

fn set_pg_config(fc: &Fc, cfg: &mut Config, yaw_reversed: u8, percent: u8, rate: u8) {
    let mc = cfg.get_mut::<MixerConfig>();
    mc.yaw_motors_reversed = yaw_reversed;
    mc.crashflip_motor_percent = percent;
    mc.crashflip_rate = rate;
    push_pg(fc, cfg, PG_MIXER);
}

/// Ein Schritt: C-Eingaben schreiben, C aufrufen, Rust aufrufen, vergleichen.
#[allow(clippy::too_many_arguments)]
fn run_step(
    fc: &Fc,
    fn_ptr: CrashFlipFn,
    cf: &mut CrashFlip,
    rt: &MixerRuntime,
    thr: &Throttle,
    sh: &Shared,
    cfg: &MixerConfig,
    cos_tilt: f32,
    step: usize,
) {
    fc.write::<bool>("core.c:crashFlipModeActive", sh.crash_flip);
    fc.write::<[f32; 3]>("rcDeflection", sh.rc_deflection);
    fc.write::<[f32; 3]>("rcDeflectionAbs", sh.rc_deflection_abs);
    for i in 0..3 {
        fc.set_field(&format!("gyro.gyroADCf[{i}]"), sh.gyro[i] as f64);
    }
    fc.set_field("rMat.m[2][2]", cos_tilt as f64);
    fc.write::<[f32; 8]>("motor", [SENTINEL; 8]);

    let c_ret = fn_ptr();
    let c_motor: [f32; 8] = fc.read("motor");

    let mut rust_motor = [SENTINEL; 8];
    let rust_ret = cf.apply(rt, thr, sh, cfg, cos_tilt, &mut rust_motor);

    assert_eq!(rust_ret, c_ret, "Rückgabewert an Schritt {step}");
    for i in 0..8 {
        assert_bits(rust_motor[i], c_motor[i], &format!("motor[{i}]"), step);
    }
    assert_eq!(
        cf.crashflip_success,
        fc.read::<bool>("mixer.c:crashflipSuccess"),
        "crashflipSuccess an Schritt {step}"
    );
}

#[allow(clippy::too_many_arguments)]
fn fresh_setup(
    fc: &Fc,
    cfg: &mut Config,
    rt: &MixerRuntime,
    thr: &Throttle,
    sensors: u32,
    yaw_reversed: u8,
    percent: u8,
    rate: u8,
) {
    set_rt_fields(fc, rt);
    fc.write::<f32>("mixer.c:motorOutputMin", thr.output_min);
    fc.write::<f32>("mixer.c:motorOutputRange", thr.output_range);
    fc.write::<u32>("enabledSensors", sensors);
    set_pg_config(fc, cfg, yaw_reversed, percent, rate);
    // `getRcDeflection` muss die Rohwerte lesen, sonst liest C `rcDeflectionSmoothed`.
    cfg.get_mut::<RxConfig>().rc_smoothing = 0;
    push_pg(fc, cfg, PG_RX);
}

#[test]
fn stick_raster_matches_c() {
    let fc = Fc::new();
    let mut cfg = test_config();
    fc.boot(&cfg);
    let crashflip_fn = unsafe { fc.func::<CrashFlipFn>("mixer.c:applyCrashFlipModeToMotors") };
    let rt = base_rt(4);
    let thr = base_thr();
    fresh_setup(
        &fc,
        &mut cfg,
        &rt,
        &thr,
        sensor::GYRO | sensor::ACC,
        0,
        50,
        35,
    );
    let cfg_mixer = cfg.get::<MixerConfig>();
    let mut cf = CrashFlip::new();
    let mut step = 0usize;
    for roll_step in -20..=20 {
        for pitch_step in -20..=20 {
            for yaw_step in -20..=20 {
                let mut sh = Shared::new();
                sh.crash_flip = true;
                sh.sensors = sensor::GYRO | sensor::ACC;
                sh.rc_deflection = [
                    roll_step as f32 * 0.05,
                    pitch_step as f32 * 0.05,
                    yaw_step as f32 * 0.05,
                ];
                sh.rc_deflection_abs = [
                    sh.rc_deflection[ROLL].abs(),
                    sh.rc_deflection[PITCH].abs(),
                    sh.rc_deflection[YAW].abs(),
                ];
                run_step(
                    &fc,
                    crashflip_fn,
                    &mut cf,
                    &rt,
                    &thr,
                    &sh,
                    cfg_mixer,
                    1.0,
                    step,
                );
                step += 1;
            }
        }
    }
}

#[test]
fn tilt_rotation_disable_reenable_matches_c() {
    let fc = Fc::new();
    let mut cfg = test_config();
    fc.boot(&cfg);
    let crashflip_fn = unsafe { fc.func::<CrashFlipFn>("mixer.c:applyCrashFlipModeToMotors") };
    let rt = base_rt(4);
    let thr = base_thr();
    fresh_setup(
        &fc,
        &mut cfg,
        &rt,
        &thr,
        sensor::GYRO | sensor::ACC,
        0,
        50,
        35,
    );
    let cfg_mixer = cfg.get::<MixerConfig>();
    let mut cf = CrashFlip::new();
    let mut step = 0usize;
    // Pitch voll, Roll/Yaw in der Mitte: nur Pitch wird gefahren.
    let mut sh = Shared::new();
    sh.crash_flip = true;
    sh.sensors = sensor::GYRO | sensor::ACC;
    sh.rc_deflection = [0.0, -1.0, 0.0];
    sh.rc_deflection_abs = [0.0, 1.0, 0.0];
    for tilt_step in -20..=20 {
        run_step(
            &fc,
            crashflip_fn,
            &mut cf,
            &rt,
            &thr,
            &sh,
            cfg_mixer,
            tilt_step as f32 * 0.05,
            step,
        );
        step += 1;
    }
    // Deaktivieren: Rückgabewert false, Motoren unverändert.
    sh.crash_flip = false;
    run_step(
        &fc,
        crashflip_fn,
        &mut cf,
        &rt,
        &thr,
        &sh,
        cfg_mixer,
        1.0,
        step,
    );
    step += 1;
    // Erneut aktivieren: Startlage wird neu gespeichert.
    sh.crash_flip = true;
    for tilt in [-1.0, -0.5, 0.0, 1.0] {
        run_step(
            &fc,
            crashflip_fn,
            &mut cf,
            &rt,
            &thr,
            &sh,
            cfg_mixer,
            tilt,
            step,
        );
        step += 1;
    }
}

#[test]
fn no_acc_zero_rate_and_reversed_yaw_match_c() {
    // Ohne Beschleunigungssensor: keine Lage-Dämpfung, Startlage bleibt unset.
    {
        let fc = Fc::new();
        let mut cfg = test_config();
        fc.boot(&cfg);
        let crashflip_fn = unsafe { fc.func::<CrashFlipFn>("mixer.c:applyCrashFlipModeToMotors") };
        let rt = base_rt(4);
        let thr = base_thr();
        fresh_setup(&fc, &mut cfg, &rt, &thr, sensor::GYRO, 0, 50, 35);
        let cfg_mixer = cfg.get::<MixerConfig>();
        let mut cf = CrashFlip::new();
        let mut sh = Shared::new();
        sh.crash_flip = true;
        sh.sensors = sensor::GYRO;
        sh.rc_deflection = [0.0, -1.0, 0.0];
        sh.rc_deflection_abs = [0.0, 1.0, 0.0];
        for (step, tilt) in (-10..=10).enumerate() {
            run_step(
                &fc,
                crashflip_fn,
                &mut cf,
                &rt,
                &thr,
                &sh,
                cfg_mixer,
                tilt as f32 * 0.1,
                step,
            );
        }
    }
    // crashflip_rate 0: beide Dämpfungen aus, trotz hoher Drehgeschwindigkeit.
    {
        let fc = Fc::new();
        let mut cfg = test_config();
        fc.boot(&cfg);
        let crashflip_fn = unsafe { fc.func::<CrashFlipFn>("mixer.c:applyCrashFlipModeToMotors") };
        let rt = base_rt(4);
        let thr = base_thr();
        fresh_setup(
            &fc,
            &mut cfg,
            &rt,
            &thr,
            sensor::GYRO | sensor::ACC,
            0,
            50,
            0,
        );
        let cfg_mixer = cfg.get::<MixerConfig>();
        let mut cf = CrashFlip::new();
        let mut sh = Shared::new();
        sh.crash_flip = true;
        sh.sensors = sensor::GYRO | sensor::ACC;
        sh.rc_deflection = [0.0, -1.0, 0.0];
        sh.rc_deflection_abs = [0.0, 1.0, 0.0];
        sh.gyro = [600.0, 400.0, 0.0];
        for step in 0..3 {
            run_step(
                &fc,
                crashflip_fn,
                &mut cf,
                &rt,
                &thr,
                &sh,
                cfg_mixer,
                1.0,
                step,
            );
        }
    }
    // Umgekehrte Yaw-Motoren, crashflip_motor_percent 0: negative Werte werden 0.
    {
        let fc = Fc::new();
        let mut cfg = test_config();
        fc.boot(&cfg);
        let crashflip_fn = unsafe { fc.func::<CrashFlipFn>("mixer.c:applyCrashFlipModeToMotors") };
        let rt = base_rt(4);
        let thr = base_thr();
        fresh_setup(
            &fc,
            &mut cfg,
            &rt,
            &thr,
            sensor::GYRO | sensor::ACC,
            1,
            0,
            35,
        );
        let cfg_mixer = cfg.get::<MixerConfig>();
        let mut cf = CrashFlip::new();
        let mut sh = Shared::new();
        sh.crash_flip = true;
        sh.sensors = sensor::GYRO | sensor::ACC;
        sh.rc_deflection = [0.0, 0.0, -1.0];
        sh.rc_deflection_abs = [0.0, 0.0, 1.0];
        for step in 0..2 {
            run_step(
                &fc,
                crashflip_fn,
                &mut cf,
                &rt,
                &thr,
                &sh,
                cfg_mixer,
                1.0,
                step,
            );
        }
    }
}

#[test]
fn cos_threshold_boundary_matches_c() {
    // `cos_phi == cos_threshold` muss die Exklusiv-Auswahl nicht auslösen.
    // Die Roll-Werte sind `f32::from_bits`-Werte nahe 2 - sqrt(3):
    // darunter und darüber liegt `cos_phi` jeweils eine Stufe daneben.
    let fc = Fc::new();
    let mut cfg = test_config();
    fc.boot(&cfg);
    let crashflip_fn = unsafe { fc.func::<CrashFlipFn>("mixer.c:applyCrashFlipModeToMotors") };
    let rt = base_rt(4);
    let thr = base_thr();
    fresh_setup(
        &fc,
        &mut cfg,
        &rt,
        &thr,
        sensor::GYRO | sensor::ACC,
        0,
        50,
        35,
    );
    let cfg_mixer = cfg.get::<MixerConfig>();
    let mut cf = CrashFlip::new();
    let roll_bits = [0x3e89309du32, 0x3e8930a0u32, 0x3e8930a7u32, 0x3e8930a3u32];
    for (step, bits) in roll_bits.iter().enumerate() {
        let roll_abs = f32::from_bits(*bits);
        // Die Grenzwert-Eigenschaft wird mit derselben Rechnung wie im Code
        // nachgeprüft, damit ein falscher Bits-Wert nicht still durchgeht.
        let length = libm::sqrtf(1.0 * 1.0 + roll_abs * roll_abs);
        let cos_phi = (1.0 + roll_abs) / (libm::sqrtf(2.0) * length);
        let cos_threshold = libm::sqrtf(3.0) / 2.0;
        if *bits == 0x3e8930a0 || *bits == 0x3e8930a7 {
            assert_eq!(
                cos_phi.to_bits(),
                cos_threshold.to_bits(),
                "Roll-Bits {bits:#x} müssen cos_phi == cos_threshold geben"
            );
        }
        let mut sh = Shared::new();
        sh.crash_flip = true;
        sh.sensors = sensor::GYRO | sensor::ACC;
        sh.rc_deflection = [roll_abs, 1.0, 0.0];
        sh.rc_deflection_abs = [roll_abs, 1.0, 0.0];
        run_step(
            &fc,
            crashflip_fn,
            &mut cf,
            &rt,
            &thr,
            &sh,
            cfg_mixer,
            1.0,
            step,
        );
    }
}

#[test]
fn gyro_rate_attenuation_matches_c() {
    // Gyro-Raten auf beiden Achsen über die halbe und die volle
    // `crashflip_rate`-Grenze (35 * 10 = 350 Grad/s). Lage bleibt
    // konstant, die Lage-Dämpfung ist 1; nur die Raten-Dämpfung wirkt.
    let fc = Fc::new();
    let mut cfg = test_config();
    fc.boot(&cfg);
    let crashflip_fn = unsafe { fc.func::<CrashFlipFn>("mixer.c:applyCrashFlipModeToMotors") };
    let rt = base_rt(4);
    let thr = base_thr();
    fresh_setup(
        &fc,
        &mut cfg,
        &rt,
        &thr,
        sensor::GYRO | sensor::ACC,
        0,
        50,
        35,
    );
    let cfg_mixer = cfg.get::<MixerConfig>();
    let mut cf = CrashFlip::new();
    let gyro_pairs = [
        (0.0, 0.0),
        (10.0, 0.0),
        (100.0, 0.0),
        (175.0, 0.0),
        (176.0, 0.0),
        (262.5, 0.0),
        (349.0, 0.0),
        (350.0, 0.0),
        (351.0, 0.0),
        (600.0, 0.0),
        (-100.0, 0.0),
        (0.0, 100.0),
        (0.0, 175.0),
        (0.0, 262.5),
        (0.0, 350.0),
        (0.0, 600.0),
        (200.0, 300.0),
        (300.0, 200.0),
        (-350.0, -175.0),
        (87.5, 87.5),
    ];
    for (step, (gyro_roll, gyro_pitch)) in gyro_pairs.iter().enumerate() {
        let mut sh = Shared::new();
        sh.crash_flip = true;
        sh.sensors = sensor::GYRO | sensor::ACC;
        sh.rc_deflection = [0.0, -1.0, 0.0];
        sh.rc_deflection_abs = [0.0, 1.0, 0.0];
        sh.gyro = [*gyro_roll, *gyro_pitch, 0.0];
        run_step(
            &fc,
            crashflip_fn,
            &mut cf,
            &rt,
            &thr,
            &sh,
            cfg_mixer,
            1.0,
            step,
        );
    }
}

#[test]
fn crashflip_motor_percent_one_matches_c() {
    // `crashflip_motor_percent == 1` muss negative Motorwerte mit 1 %
    // statt mit 0 umkehren. Mit Pitch-Mix -3 ist der umgekehrte Wert
    // 0,03 und damit oberhalb des Motor-Deadbands.
    for percent in [1u8, 2u8] {
        let fc = Fc::new();
        let mut cfg = test_config();
        fc.boot(&cfg);
        let crashflip_fn = unsafe { fc.func::<CrashFlipFn>("mixer.c:applyCrashFlipModeToMotors") };
        let mut rt = base_rt(4);
        for m in rt.current.iter_mut() {
            m.pitch = -3.0;
            m.roll = 0.0;
            m.yaw = 0.0;
        }
        let thr = base_thr();
        fresh_setup(
            &fc,
            &mut cfg,
            &rt,
            &thr,
            sensor::GYRO | sensor::ACC,
            0,
            percent,
            35,
        );
        let cfg_mixer = cfg.get::<MixerConfig>();
        let mut cf = CrashFlip::new();
        let mut sh = Shared::new();
        sh.crash_flip = true;
        sh.sensors = sensor::GYRO | sensor::ACC;
        sh.rc_deflection = [0.0, -1.0, 0.0];
        sh.rc_deflection_abs = [0.0, 1.0, 0.0];
        run_step(
            &fc,
            crashflip_fn,
            &mut cf,
            &rt,
            &thr,
            &sh,
            cfg_mixer,
            1.0,
            0,
        );
    }
}

#[test]
fn motor_deadband_boundary_matches_c() {
    // `motor_output_normalised == 0,02` muss nicht auf den Disarm-Wert
    // fallen: Pitch-Mix 0,02 bei Pitch-Knüppel -1 gibt exakt 0,02
    // (Leistung 1,0). Der Gegenfall (Knüppel +1) gibt nach Umkehr
    // 0,01 und muss den Disarm-Wert geben.
    let fc = Fc::new();
    let mut cfg = test_config();
    fc.boot(&cfg);
    let crashflip_fn = unsafe { fc.func::<CrashFlipFn>("mixer.c:applyCrashFlipModeToMotors") };
    let mut rt = base_rt(4);
    for m in rt.current.iter_mut() {
        m.pitch = 0.02;
        m.roll = 0.0;
        m.yaw = 0.0;
    }
    let thr = base_thr();
    fresh_setup(
        &fc,
        &mut cfg,
        &rt,
        &thr,
        sensor::GYRO | sensor::ACC,
        0,
        50,
        35,
    );
    let cfg_mixer = cfg.get::<MixerConfig>();
    let mut cf = CrashFlip::new();
    for (pitch, step) in [(-1.0f32, 0usize), (1.0f32, 1usize)] {
        let mut sh = Shared::new();
        sh.crash_flip = true;
        sh.sensors = sensor::GYRO | sensor::ACC;
        sh.rc_deflection = [0.0, pitch, 0.0];
        sh.rc_deflection_abs = [0.0, pitch.abs(), 0.0];
        run_step(
            &fc,
            crashflip_fn,
            &mut cf,
            &rt,
            &thr,
            &sh,
            cfg_mixer,
            1.0,
            step,
        );
    }
}
