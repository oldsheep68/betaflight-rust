// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/mixer.c
//! `adjust` (Legacy, Linear, Dynamic, EzLanding), `apply_mix`,
//! `throttle_limit` und `RpmLimiter::apply` gegen C: je Verteilung 20000
//! zufaellige Faelle mit Airmode an/aus und 4/8 Motoren, 10000 Faelle
//! ohne Scharfschaltung. Eingaben werden aus dem Rust-Zustand in die
//! C-Globale geschrieben, dann wird die C-Funktion aufgerufen und danach
//! die Rust-Funktion; `throttle` und `motorMixRange` werden vor und
//! nachher verglichen (`to_bits()`).
//! `applyMixerAdjustmentLinear` liest `mixerConfig()->mixer_type`
//! (`src/main/flight/mixer.c:585`), daher wird die PG vor jedem Schritt
//! gesetzt. `applyRpmLimiter` liest `dshotRpmAverage`, `rxConfig()->maxcheck`,
//! `pidRuntime.dT`, `motorConfig()->kv`/`maxthrottle` und
//! `voltageMeter.displayFiltered` (Batteriespannung).

use bf_common::filter::Pt1Filter;
use bf_config::gen_pg::{
    ControlRateProfiles, CustomMotorMixer, MixerConfig, MotorConfig, RxConfig,
};
use bf_config::pg::{find, Config};
use bf_flight::mixer_adjust::{adjust, apply_mix, throttle_limit, MixCtx, PidRuntime, RpmLimiter};
use bf_flight::mixer_init::MixerRuntime;
use bf_flight::mixer_throttle::Throttle;
use bf_flight::motor_range::MotorEndpoints;
use bf_flight::shared::{arming, Shared, THROTTLE};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

const STEPS: usize = 20_000;
const PG_MIXER: u16 = 20; // C: PG_MIXER_CONFIG
const PG_MOTOR: u16 = 6; // C: PG_MOTOR_CONFIG
const PG_RX: u16 = 24; // C: PG_RX_CONFIG
const PG_RATE: u16 = 12; // C: PG_CONTROL_RATE_PROFILES

type LegacyFn = extern "C" fn(*mut f32, f32, f32, bool);
type LinearFn = extern "C" fn(*mut f32, bool);
type EzLandFn = extern "C" fn(*mut f32, f32, f32);
type MixFn = extern "C" fn(*const f32, *const CustomMotorMixer);
type ThrottleLimitFn = extern "C" fn(f32) -> f32;
type RpmFn = extern "C" fn(*mut u8);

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
        current: [CustomMotorMixer {
            throttle: 0.0,
            roll: 0.0,
            pitch: 0.0,
            yaw: 0.0,
        }; 8],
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

fn set_rt_fields(fc: &Fc, rt: &MixerRuntime) {
    fc.set_field("mixerRuntime.motorCount", rt.motor_count as f64);
    fc.set_field("mixerRuntime.disarmMotorOutput", rt.ends.disarm as f64);
    fc.set_field(
        "mixerRuntime.ezLandingThreshold",
        rt.ez_landing_threshold as f64,
    );
    fc.set_field("mixerRuntime.ezLandingLimit", rt.ez_landing_limit as f64);
    fc.set_field("mixerRuntime.ezLandingSpeed", rt.ez_landing_speed as f64);
    fc.set_field(
        "mixerRuntime.rpmLimiterRpmLimit",
        rt.rpm_limiter_rpm_limit as f64,
    );
    fc.set_field(
        "mixerRuntime.rpmLimiterThrottleScale",
        rt.rpm_limiter_throttle_scale as f64,
    );
    fc.set_field(
        "mixerRuntime.rpmLimiterInitialThrottleScale",
        rt.rpm_limiter_initial_throttle_scale as f64,
    );
    fc.set_field("mixerRuntime.rpmLimiterPGain", rt.rpm_limiter_p_gain as f64);
    fc.set_field("mixerRuntime.rpmLimiterIGain", rt.rpm_limiter_i_gain as f64);
    fc.set_field("mixerRuntime.rpmLimiterDGain", rt.rpm_limiter_d_gain as f64);
    fc.set_field("mixerRuntime.rpmLimiterI", rt.rpm_limiter_i as f64);
    fc.set_field(
        "mixerRuntime.rpmLimiterAverageRpmFilter.k",
        rt.rpm_limiter_average_rpm_filter.k as f64,
    );
    fc.set_field(
        "mixerRuntime.rpmLimiterThrottleScaleOffsetFilter.k",
        rt.rpm_limiter_throttle_scale_offset_filter.k as f64,
    );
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
        let l = &rt.launch[i];
        fc.set_field(
            &format!("mixerRuntime.launchControlMixer[{i}].throttle"),
            l.throttle as f64,
        );
        fc.set_field(
            &format!("mixerRuntime.launchControlMixer[{i}].roll"),
            l.roll as f64,
        );
        fc.set_field(
            &format!("mixerRuntime.launchControlMixer[{i}].pitch"),
            l.pitch as f64,
        );
        fc.set_field(
            &format!("mixerRuntime.launchControlMixer[{i}].yaw"),
            l.yaw as f64,
        );
    }
}

/// `failsafeState.active` ist Byte 3 der Struktur (`int16_t` + 2 `bool`).
fn set_failsafe(fc: &Fc, active: bool) {
    // SAFETY: `failsafe.c:failsafeState` ist eine statische Variable;
    // Offset 3 ist `active` laut `src/main/flight/failsafe.h`.
    unsafe {
        let ptr = fc.addr("failsafe.c:failsafeState") as *mut u8;
        *ptr.add(3) = if active { 1 } else { 0 };
    }
}

#[test]
fn adjust_matches_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let mut cfg = test_config();
    let legacy_fn = unsafe { fc.func::<LegacyFn>("mixer.c:applyMixerAdjustment") };
    let linear_fn = unsafe { fc.func::<LinearFn>("mixer.c:applyMixerAdjustmentLinear") };
    let ezland_fn = unsafe { fc.func::<EzLandFn>("mixer.c:applyMixerAdjustmentEzLand") };
    let mut rng = Rng::new(1);
    let types = [0u8, 1, 2, 3, 99];
    for (type_idx, &mixer_type) in types.iter().enumerate() {
        for step in 0..STEPS {
            let motor_count = if rng.next_u32().is_multiple_of(2) {
                4
            } else {
                8
            };
            let airmode = rng.next_u32().is_multiple_of(2);
            let mut mix = [0.0f32; 8];
            for v in mix.iter_mut().take(motor_count) {
                *v = rng.f32_range(-1.2, 1.2);
            }
            let (mix_min, mix_max) = mix[..motor_count]
                .iter()
                .fold((f32::MAX, f32::MIN), |(lo, hi), &v| {
                    (f32::min(lo, v), f32::max(hi, v))
                });
            let mut rt = base_rt(motor_count);
            rt.ez_landing_threshold = rng.f32_range(0.0, 1.5);
            rt.ez_landing_limit = rng.f32_range(0.0, 1.0);
            rt.ez_landing_speed = rng.f32_range(0.0, 20.0);
            let mut thr = Throttle::new();
            thr.throttle = rng.f32_range(-0.2, 1.2);
            let mut sh = Shared::new();
            sh.motor_mix_range = rng.f32_range(0.2, 3.0);
            sh.max_rc_deflection_abs = rng.f32_range(0.0, 1.2);
            // C-Eingaben setzen.
            set_rt_fields(&fc, &rt);
            fc.write::<f32>("mixer.c:throttle", thr.throttle);
            fc.write::<f32>("mixer.c:motorMixRange", sh.motor_mix_range);
            fc.write::<f32>("rc.c:maxRcDeflectionAbs", sh.max_rc_deflection_abs);
            if mixer_type == 1 || mixer_type == 2 {
                cfg.get_mut::<MixerConfig>().mixer_type = mixer_type;
                push_pg(&fc, &cfg, PG_MIXER);
            }
            let mut c_mix = mix;
            match mixer_type {
                1 | 2 => linear_fn(c_mix.as_mut_ptr(), airmode),
                3 => ezland_fn(c_mix.as_mut_ptr(), mix_min, mix_max),
                _ => legacy_fn(c_mix.as_mut_ptr(), mix_min, mix_max, airmode),
            }
            let c_throttle = fc.read::<f32>("mixer.c:throttle");
            let c_range = fc.read::<f32>("mixer.c:motorMixRange");
            // Rust mit demselben Ausgangszustand.
            let mut ctx = MixCtx {
                rt: &mut rt,
                thr: &mut thr,
                sh: &mut sh,
            };
            adjust(&mut ctx, mixer_type, &mut mix, mix_min, mix_max, airmode);
            let step_label = step + type_idx * STEPS;
            for i in 0..motor_count {
                assert_bits(mix[i], c_mix[i], "motorMix", step_label);
            }
            assert_bits(thr.throttle, c_throttle, "throttle", step_label);
            assert_bits(sh.motor_mix_range, c_range, "motorMixRange", step_label);
        }
    }
}

#[test]
fn apply_mix_matches_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let mix_fn = unsafe { fc.func::<MixFn>("mixer.c:applyMixToMotors") };
    let mut rng = Rng::new(1);
    for step in 0..STEPS {
        let motor_count = if rng.next_u32().is_multiple_of(2) {
            4
        } else {
            8
        };
        let armed = rng.next_u32().is_multiple_of(2);
        let failsafe = rng.next_u32().is_multiple_of(2);
        let dshot = rng.next_u32().is_multiple_of(2);
        let launch = rng.next_u32().is_multiple_of(2);
        let mut rt = base_rt(motor_count);
        for i in 0..8 {
            rt.current[i] = CustomMotorMixer {
                throttle: rng.f32_range(-0.2, 1.2),
                roll: rng.f32_range(-1.0, 1.0),
                pitch: rng.f32_range(-1.0, 1.0),
                yaw: rng.f32_range(-1.0, 1.0),
            };
            rt.launch[i] = CustomMotorMixer {
                throttle: rng.f32_range(-0.2, 1.2),
                roll: rng.f32_range(-1.0, 1.0),
                pitch: rng.f32_range(-1.0, 1.0),
                yaw: rng.f32_range(-1.0, 1.0),
            };
        }
        rt.ends.disarm = rng.f32_range(0.05, 0.4);
        let mut thr = Throttle::new();
        thr.throttle = rng.f32_range(-0.2, 1.2);
        thr.output_min = rng.f32_range(0.0, 0.3);
        thr.output_range = rng.f32_range(0.5, 1.5);
        thr.range_min = rng.f32_range(0.1, 0.4);
        thr.range_max = rng.f32_range(0.6, 1.2);
        thr.mix_sign = if rng.next_u32().is_multiple_of(2) {
            1
        } else {
            -1
        };
        let mut sh = Shared::new();
        sh.arming_flags = if armed { arming::ARMED } else { 0 };
        sh.failsafe_active = failsafe;
        let thrust = PidRuntime {
            thrust_linearization: rng.f32_range(0.0, 1.5),
        };
        let mut mix = [0.0f32; 8];
        for v in mix.iter_mut().take(motor_count) {
            *v = rng.f32_range(-1.2, 1.2);
        }
        let disarmed = [
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
        ];
        // C-Eingaben setzen.
        set_rt_fields(&fc, &rt);
        fc.write::<f32>("mixer.c:throttle", thr.throttle);
        fc.write::<f32>("mixer.c:motorOutputMin", thr.output_min);
        fc.write::<f32>("mixer.c:motorOutputRange", thr.output_range);
        fc.write::<f32>("mixer.c:motorRangeMin", thr.range_min);
        fc.write::<f32>("mixer.c:motorRangeMax", thr.range_max);
        fc.write::<i8>("mixer.c:motorOutputMixSign", thr.mix_sign);
        fc.write::<u8>("armingFlags", sh.arming_flags);
        fc.write::<bool>("motor.c:motorProtocolDshot", dshot);
        fc.write::<[f32; 8]>("motor_disarmed", disarmed);
        fc.set_field(
            "pidRuntime.thrustLinearization",
            thrust.thrust_linearization as f64,
        );
        set_failsafe(&fc, failsafe);
        let active = if launch { &rt.launch } else { &rt.current };
        mix_fn(mix.as_ptr(), active.as_ptr());
        let c_motor = fc.read::<[f32; 8]>("motor");
        let mut out = [0.0f32; 8];
        let ctx = MixCtx {
            rt: &mut rt,
            thr: &mut thr,
            sh: &mut sh,
        };
        apply_mix(&ctx, &thrust, dshot, launch, &mix, &disarmed, &mut out);
        for i in 0..motor_count {
            assert_bits(out[i], c_motor[i], "motor", step);
            if !armed {
                assert_eq!(
                    out[i].to_bits(),
                    disarmed[i].to_bits(),
                    "disarmed an Schritt {step}"
                );
            }
        }
    }
}

#[test]
fn apply_mix_disarmed_only() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let mix_fn = unsafe { fc.func::<MixFn>("mixer.c:applyMixToMotors") };
    let mut rng = Rng::new(2);
    for step in 0..10_000 {
        let motor_count = if rng.next_u32().is_multiple_of(2) {
            4
        } else {
            8
        };
        let mut rt = base_rt(motor_count);
        rt.ends.disarm = rng.f32_range(0.05, 0.4);
        let mut thr = Throttle::new();
        thr.throttle = rng.f32_range(-1.0, 2.0);
        thr.output_min = rng.f32_range(-1.0, 1.0);
        thr.output_range = rng.f32_range(-2.0, 2.0);
        thr.range_min = rng.f32_range(-1.0, 1.0);
        thr.range_max = rng.f32_range(-1.0, 1.0);
        thr.mix_sign = if rng.next_u32().is_multiple_of(2) {
            1
        } else {
            -1
        };
        let mut sh = Shared::new();
        sh.arming_flags = 0;
        sh.failsafe_active = rng.next_u32().is_multiple_of(2);
        let thrust = PidRuntime {
            thrust_linearization: rng.f32_range(0.0, 1.5),
        };
        let mix = [
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
            rng.f32_range(-2.0, 2.0),
        ];
        let disarmed = [
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
            rng.f32_range(0.0, 0.4),
        ];
        set_rt_fields(&fc, &rt);
        fc.write::<f32>("mixer.c:throttle", thr.throttle);
        fc.write::<f32>("mixer.c:motorOutputMin", thr.output_min);
        fc.write::<f32>("mixer.c:motorOutputRange", thr.output_range);
        fc.write::<f32>("mixer.c:motorRangeMin", thr.range_min);
        fc.write::<f32>("mixer.c:motorRangeMax", thr.range_max);
        fc.write::<i8>("mixer.c:motorOutputMixSign", thr.mix_sign);
        fc.write::<u8>("armingFlags", 0);
        fc.write::<bool>(
            "motor.c:motorProtocolDshot",
            rng.next_u32().is_multiple_of(2),
        );
        fc.write::<[f32; 8]>("motor_disarmed", disarmed);
        fc.set_field(
            "pidRuntime.thrustLinearization",
            thrust.thrust_linearization as f64,
        );
        set_failsafe(&fc, sh.failsafe_active);
        mix_fn(mix.as_ptr(), rt.current.as_ptr());
        let c_motor = fc.read::<[f32; 8]>("motor");
        let mut out = [0.0f32; 8];
        let ctx = MixCtx {
            rt: &mut rt,
            thr: &mut thr,
            sh: &mut sh,
        };
        apply_mix(&ctx, &thrust, false, false, &mix, &disarmed, &mut out);
        for i in 0..motor_count {
            assert_bits(out[i], c_motor[i], "motor", step);
            assert_eq!(
                out[i].to_bits(),
                disarmed[i].to_bits(),
                "disarmed an Schritt {step}"
            );
        }
    }
}

#[test]
fn throttle_limit_matches_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let limit_fn = unsafe { fc.func::<ThrottleLimitFn>("mixer.c:applyThrottleLimit") };
    let mut cfg = test_config();
    let mut rng = Rng::new(1);
    for step in 0..STEPS {
        let profile = cfg.get_at_mut::<ControlRateProfiles>(0);
        profile.throttle_limit_type = rng.next_u32() as u8 % 4;
        profile.throttle_limit_percent = rng.next_u32() as u8 % 120;
        let rpm_active = rng.next_u32().is_multiple_of(2);
        cfg.get_mut::<MixerConfig>().rpm_limit = if rpm_active { 1 } else { 0 };
        push_pg(&fc, &cfg, PG_RATE);
        push_pg(&fc, &cfg, PG_MIXER);
        let profile = *cfg.get_at::<ControlRateProfiles>(0);
        let throttle = rng.f32_range(-0.5, 1.5);
        let c = limit_fn(throttle);
        let rust = throttle_limit(&profile, rpm_active, throttle);
        assert_bits(rust, c, "throttleLimit", step);
    }
}

#[test]
fn rpm_limiter_matches_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let rpm_fn = unsafe { fc.func::<RpmFn>("mixer.c:applyRpmLimiter") };
    let mut cfg = test_config();
    let mut rng = Rng::new(1);
    let mut rt = base_rt(4);
    rt.rpm_limiter_rpm_limit = rng.f32_range(100.0, 3000.0);
    rt.rpm_limiter_p_gain = rng.f32_range(0.0, 0.01);
    rt.rpm_limiter_i_gain = rng.f32_range(0.0, 0.001);
    rt.rpm_limiter_d_gain = rng.f32_range(0.0, 0.01);
    rt.rpm_limiter_throttle_scale = rng.f32_range(0.01, 1.0);
    rt.rpm_limiter_initial_throttle_scale = rng.f32_range(0.0, 1.0);
    rt.rpm_limiter_average_rpm_filter.k = rng.f32_range(0.0, 1.0);
    rt.rpm_limiter_throttle_scale_offset_filter.k = rng.f32_range(0.0, 1.0);
    let mut thr = Throttle::new();
    let mut sh = Shared::new();
    let mut limiter = RpmLimiter::new();
    let maxcheck = 1900u16;
    let kv = 1700u16;
    let battery_voltage = 840u16;
    cfg.get_mut::<RxConfig>().maxcheck = maxcheck;
    let mc = cfg.get_mut::<MotorConfig>();
    mc.kv = kv;
    mc.maxthrottle = 2000;
    push_pg(&fc, &cfg, PG_RX);
    push_pg(&fc, &cfg, PG_MOTOR);
    set_rt_fields(&fc, &rt);
    for step in 0..STEPS {
        let rpm_avg = rng.f32_range(0.0, 5000.0);
        let pid_dt = rng.f32_range(0.001, 0.01);
        let saturated = rng.next_u32().is_multiple_of(2);
        thr.throttle = rng.f32_range(0.0, 1.0);
        sh.motor_rpm_average = rpm_avg;
        sh.rc_command[THROTTLE] = rng.f32_range(0.0, 2.0);
        // C-Eingaben aus dem Rust-Zustand setzen.
        set_rt_fields(&fc, &rt);
        fc.write::<f32>("mixer.c:throttle", thr.throttle);
        fc.write::<[f32; 4]>("rcCommand", sh.rc_command);
        fc.write::<f32>("dshot.c:dshotRpmAverage", rpm_avg);
        fc.set_field("pidRuntime.dT", pid_dt as f64);
        let motors: [f32; 8] = if saturated {
            [2000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        } else {
            [
                1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0,
            ]
        };
        fc.write::<[f32; 8]>("motor", motors);
        let vm = [
            battery_voltage as u8,
            (battery_voltage >> 8) as u8,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ];
        fc.write::<[u8; 16]>("battery.c:voltageMeter", vm);
        rpm_fn(fc.addr("mixerRuntime") as *mut u8);
        let c_throttle = fc.read::<f32>("mixer.c:throttle");
        let c_i = fc.field("mixerRuntime.rpmLimiterI") as f32;
        let c_scale = fc.field("mixerRuntime.rpmLimiterThrottleScale") as f32;
        // Rust mit demselben Ausgangszustand.
        let mut ctx = MixCtx {
            rt: &mut rt,
            thr: &mut thr,
            sh: &mut sh,
        };
        limiter.apply(&mut ctx, maxcheck, kv, battery_voltage, saturated, pid_dt);
        assert_bits(thr.throttle, c_throttle, "throttle", step);
        assert_bits(rt.rpm_limiter_i, c_i, "rpmLimiterI", step);
        assert_bits(
            rt.rpm_limiter_throttle_scale,
            c_scale,
            "rpmLimiterThrottleScale",
            step,
        );
    }
}
