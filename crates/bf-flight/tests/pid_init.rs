// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pid_init.c

use bf_common::filter::{Pt1Filter, Pt3Filter, SvfNotch};
use bf_config::gen_pg::PidProfiles;
use bf_config::pg::Config;
use bf_flight::pid_init::{AxisFilter, PidRuntime};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

// C: src/main/flight/pid_init.c:390 (pidInit) — looptime aus `pidRuntime.dT`
fn boot_looptime_us(fc: &Fc) -> u32 {
    (fc.field("pidRuntime.dT") * 1e6).round() as u32
}

// Rust-Wert für ein C-Feld; `None` = Feld wird nicht verglichen
// (Laufzeitfelder, kein Rust-Gegenstück, oder `horizonSmoothingPt1.k`
// bei `horizon_delay_ms == 0`, weil C die Filterstruktur unverändert lässt).
fn rust_value(rt: &PidRuntime, name: &str) -> Option<f64> {
    let rest = name.strip_prefix("pidRuntime.")?;
    // Float-Felder: Bits vergleichen, Ganzzahlen/Bool: exakt als f64.
    let float = |v: f32| -> f64 { v as f64 };
    match rest {
        "dT" => Some(float(rt.dt)),
        "pidFrequency" => Some(float(rt.pid_frequency)),
        "pidStabilisationEnabled" => Some(rt.pid_stabilisation_enabled as u8 as f64),
        "antiGravityEnabled" => Some(rt.anti_gravity_enabled as u8 as f64),
        "antiGravityLpf.k" => Some(float(rt.anti_gravity_lpf.k)),
        "antiGravityOsdCutoff" => Some(float(rt.anti_gravity_osd_cutoff)),
        "antiGravityThrottleD" => None, // Laufzeitwert
        "itermAccelerator" => None,     // Laufzeitwert
        "antiGravityGain" => Some(rt.anti_gravity_gain as f64),
        "antiGravityPGain" => Some(float(rt.anti_gravity_p_gain)),
        "angleGain" => Some(float(rt.angle_gain)),
        "angleFeedforwardGain" => Some(float(rt.angle_feedforward_gain)),
        "horizonGain" => Some(float(rt.horizon_gain)),
        "horizonLimitSticks" => Some(float(rt.horizon_limit_sticks)),
        "horizonLimitSticksInv" => Some(float(rt.horizon_limit_sticks_inv)),
        "horizonLimitDegrees" => Some(float(rt.horizon_limit_degrees)),
        "horizonLimitDegreesInv" => Some(float(rt.horizon_limit_degrees_inv)),
        "horizonIgnoreSticks" => Some(float(rt.horizon_ignore_sticks)),
        "inCrashRecoveryMode" => Some(rt.in_crash_recovery_mode as u8 as f64),
        "crashDetectedAtUs" => None, // Zeitabhängig
        "crashTimeLimitUs" => Some(rt.crash_time_limit_us as f64),
        "crashTimeDelayUs" => Some(rt.crash_time_delay_us as f64),
        "crashRecoveryAngleDeciDegrees" => Some(rt.crash_recovery_angle_deci_degrees as f64),
        "crashRecoveryRate" => Some(float(rt.crash_recovery_rate)),
        "crashGyroThreshold" => Some(float(rt.crash_gyro_threshold)),
        "crashDtermThreshold" => Some(float(rt.crash_dterm_threshold)),
        "crashSetpointThreshold" => Some(float(rt.crash_setpoint_threshold)),
        "crashLimitYaw" => Some(float(rt.crash_limit_yaw)),
        "itermLimit" => Some(float(rt.iterm_limit)),
        "itermLimitYaw" => Some(float(rt.iterm_limit_yaw)),
        "itermRotation" => Some(rt.iterm_rotation as u8 as f64),
        "zeroThrottleItermReset" => Some(rt.zero_throttle_iterm_reset as u8 as f64),
        "levelRaceMode" => Some(rt.level_race_mode as u8 as f64),
        "tpaFactor" => None, // Laufzeitwert
        "tpaBreakpoint" => Some(float(rt.tpa_breakpoint)),
        "tpaMultiplier" => Some(float(rt.tpa_multiplier)),
        "tpaLowBreakpoint" => Some(float(rt.tpa_low_breakpoint)),
        "tpaLowMultiplier" => Some(float(rt.tpa_low_multiplier)),
        "tpaLowAlways" => Some(rt.tpa_low_always as u8 as f64),
        "useEzDisarm" => Some(rt.use_ez_disarm as u8 as f64),
        "landingDisarmThreshold" => Some(float(rt.landing_disarm_threshold)),
        "itermRelax" => Some(rt.iterm_relax as f64),
        "itermRelaxType" => Some(rt.iterm_relax_type as f64),
        "itermRelaxCutoff" => Some(rt.iterm_relax_cutoff as f64),
        "dMaxGyroGain" => Some(float(rt.d_max_gyro_gain)),
        "dMaxSetpointGain" => Some(float(rt.d_max_setpoint_gain)),
        "dynLpfFilter" => Some(rt.dyn_lpf_filter as f64),
        "dynLpfMin" => Some(rt.dyn_lpf_min as f64),
        "dynLpfMax" => Some(rt.dyn_lpf_max as f64),
        "dynLpfCurveExpo" => Some(rt.dyn_lpf_curve_expo as f64),
        "launchControlMode" => Some(rt.launch_control_mode as f64),
        "launchControlAngleLimit" => Some(rt.launch_control_angle_limit as f64),
        "launchControlKi" => Some(float(rt.launch_control_ki)),
        "thrustLinearization" => Some(float(rt.thrust_linearization)),
        "feedforwardAveraging" => Some(rt.ff.averaging as f64),
        "feedforwardSmoothFactor" => Some(float(rt.ff.smooth_factor)),
        "feedforwardJitterFactor" => None, // Rohwert, kein Rust-Gegenstück
        "feedforwardJitterFactorInv" => Some(float(rt.ff.jitter_factor_inv)),
        "feedforwardBoostFactor" => Some(float(rt.ff.boost_factor)),
        "feedforwardTransition" => Some(float(rt.ff.transition)),
        "feedforwardTransitionInv" => Some(float(rt.ff.transition_inv)),
        "feedforwardMaxRateLimit" => Some(rt.ff.max_rate_limit as f64),
        "feedforwardYawHoldGain" => Some(float(rt.ff.yaw_hold_gain)),
        "feedforwardYawHoldTime" => Some(float(rt.ff.yaw_hold_time)),
        "feedforwardInterpolate" => Some(rt.ff.interpolate as u8 as f64),
        "horizonSmoothingPt1.k" => {
            if rt.horizon_delay_ms == 0 {
                None
            } else {
                Some(float(rt.horizon_smoothing_pt1.k))
            }
        }
        "horizonDelayMs" => Some(rt.horizon_delay_ms as f64),
        "angleYawSetpoint" => Some(float(rt.angle_yaw_setpoint)),
        "angleEarthRef" => Some(float(rt.angle_earth_ref)),
        "ptermYawLowpass.k" => Some(float(rt.pterm_yaw_lowpass.k)),
        _ => axis_value(rt, rest),
    }
}

// C: `dtermLowpass` ist eine Union; `pt1Filter.k` liegt bei Offset 4 und
// liest je nach aktivem Typ das Feld an dieser Position: `SvfLowpass.a1`,
// `Pt2Filter.state1` bzw. `Pt3Filter.state1` (nach Init 0).
fn axis_pt1_k(f: AxisFilter) -> f32 {
    match f {
        AxisFilter::Pt1(f) => f.k,
        AxisFilter::Svf(f) => f.a1,
        AxisFilter::Pt2(f) => f.state1,
        AxisFilter::Pt3(f) => f.state1,
        AxisFilter::None => 0.0,
    }
}

fn axis_value(rt: &PidRuntime, rest: &str) -> Option<f64> {
    // `previousPidSetpoint[i]`, `maxVelocity[i]`, `dMaxPercent[i]`,
    // `axisInAngleMode[i]`, `windupLpf[i].k`, `dMaxRange[i].k`,
    // `dMaxLowpass[i].k`, `pidCoefficient[i].K*`,
    // `dtermLowpass[i].pt1Filter.k`, `dtermLowpass2[i].pt1Filter.k`
    let (head, tail) = rest.split_once('[')?;
    let (idx, suffix) = tail.split_once(']')?;
    let Ok(i) = idx.parse::<usize>() else {
        return None;
    };
    if i > 2 {
        return None;
    }
    match (head, suffix) {
        ("previousPidSetpoint", "") => Some(rt.previous_pid_setpoint[i] as f64),
        ("maxVelocity", "") => Some(rt.max_velocity[i] as f64),
        ("dMaxPercent", "") => Some(rt.d_max_percent[i] as f64),
        ("axisInAngleMode", "") => Some(rt.axis_in_angle_mode[i] as u8 as f64),
        ("windupLpf", ".k") => Some(rt.windup_lpf[i].k as f64),
        ("dMaxRange", ".k") => Some(rt.d_max_range[i].k as f64),
        ("dMaxLowpass", ".k") => Some(rt.d_max_lowpass[i].k as f64),
        ("pidCoefficient", ".Kp") => Some(rt.gains[i].kp as f64),
        ("pidCoefficient", ".Ki") => Some(rt.gains[i].ki as f64),
        ("pidCoefficient", ".Kd") => Some(rt.gains[i].kd as f64),
        ("pidCoefficient", ".Kf") => Some(rt.gains[i].kf as f64),
        ("dtermLowpass", ".pt1Filter.k") => Some(axis_pt1_k(rt.dterm_lowpass[i]) as f64),
        ("dtermLowpass2", ".pt1Filter.k") => Some(axis_pt1_k(rt.dterm_lowpass2[i]) as f64),
        ("angleTarget", "") => Some(rt.angle_target[i] as f64),
        ("attitudeFilter", ".k") => {
            if i > 1 {
                None
            } else {
                Some(rt.attitude_filter[i].k as f64)
            }
        }
        ("angleFeedforwardPt3", ".k") => {
            if i > 1 {
                None
            } else {
                Some(rt.angle_feedforward_pt3[i].k as f64)
            }
        }
        _ => None,
    }
}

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

fn compare_float(name: &str, c: f64, rust: f64) {
    // Float-Felder: Bitvergleich (C `float` wird in f64 exakt abgebildet).
    let c32 = c as f32;
    let r32 = rust as f32;
    assert_eq!(
        c32.to_bits(),
        r32.to_bits(),
        "{name}: C={c32} ({}) Rust={r32} ({})",
        c32.to_bits(),
        r32.to_bits()
    );
}

fn check_profile(rng: &mut Rng, cfg: &mut Config) {
    let p = cfg.get_at_mut::<PidProfiles>(0);
    // PID-Gains (CLI-Bereiche: P/I bis 250, D bis 100, F bis 1000)
    for (pp, ii, dd, ff) in [
        (
            &mut p.pid_0_P,
            &mut p.pid_0_I,
            &mut p.pid_0_D,
            &mut p.pid_0_F,
        ),
        (
            &mut p.pid_1_P,
            &mut p.pid_1_I,
            &mut p.pid_1_D,
            &mut p.pid_1_F,
        ),
        (
            &mut p.pid_2_P,
            &mut p.pid_2_I,
            &mut p.pid_2_D,
            &mut p.pid_2_F,
        ),
        (
            &mut p.pid_3_P,
            &mut p.pid_3_I,
            &mut p.pid_3_D,
            &mut p.pid_3_F,
        ),
        (
            &mut p.pid_4_P,
            &mut p.pid_4_I,
            &mut p.pid_4_D,
            &mut p.pid_4_F,
        ),
    ] {
        *pp = (rng.next_u32() % 201) as u8;
        *ii = (rng.next_u32() % 201) as u8;
        *dd = (rng.next_u32() % 101) as u8;
        *ff = (rng.next_u32() % 1001) as u16;
    }
    p.dterm_lpf1_static_hz = (rng.next_u32() % 2001) as u16;
    p.dterm_lpf1_type = (rng.next_u32() % 4) as u8;
    p.dterm_lpf1_dyn_min_hz = (rng.next_u32() % 1001) as u16;
    p.dterm_lpf1_dyn_max_hz = (rng.next_u32() % 1001) as u16;
    p.dterm_lpf1_dyn_expo = (rng.next_u32() % 11) as u8;
    p.dterm_lpf2_static_hz = (rng.next_u32() % 2001) as u16;
    p.dterm_lpf2_type = (rng.next_u32() % 4) as u8;
    p.dterm_notch_hz = (rng.next_u32() % 2001) as u16;
    p.dterm_notch_cutoff = (rng.next_u32() % 2001) as u16;
    p.yaw_lowpass_hz = (rng.next_u32() % 2001) as u16;
    p.iterm_relax = (rng.next_u32() % 11) as u8;
    p.iterm_relax_type = (rng.next_u32() % 3) as u8;
    p.iterm_relax_cutoff = (rng.next_u32() % 251) as u8;
    p.anti_gravity_gain = (rng.next_u32() % 101) as u8;
    p.anti_gravity_cutoff_hz = (rng.next_u32() % 256) as u8;
    p.anti_gravity_p_gain = (rng.next_u32() % 101) as u8;
    p.rateAccelLimit = (rng.next_u32() % 20001) as u16;
    p.yawRateAccelLimit = (rng.next_u32() % 20001) as u16;
    p.crash_dthreshold = (rng.next_u32() % 5001) as u16;
    p.crash_gthreshold = (rng.next_u32() % 5001) as u16;
    p.crash_setpoint_threshold = (rng.next_u32() % 5001) as u16;
    p.crash_time = (rng.next_u32() % 2001) as u16;
    p.crash_delay = (rng.next_u32() % 2001) as u16;
    p.crash_recovery_angle = (rng.next_u32() % 91) as u8;
    p.crash_recovery_rate = (rng.next_u32() % 101) as u8;
    p.crash_limit_yaw = (rng.next_u32() % 2001) as u16;
    p.itermWindup = (rng.next_u32() % 11) as u8;
    p.pidSumLimit = (rng.next_u32() % 1001) as u16;
    p.pidSumLimitYaw = (rng.next_u32() % 1001) as u16;
    p.throttle_boost = (rng.next_u32() % 101) as u8;
    p.throttle_boost_cutoff = (rng.next_u32() % 2001) as u8;
    p.iterm_rotation = (rng.next_u32() % 2) as u8;
    p.level_race_mode = (rng.next_u32() % 2) as u8;
    p.tpa_rate = (rng.next_u32() % 201) as u8;
    p.tpa_breakpoint = 1000 + (rng.next_u32() % 1001) as u16;
    p.tpa_low_rate = (rng.next_u32() % 201) as i8;
    p.tpa_low_breakpoint = 1000 + (rng.next_u32() % 1001) as u16;
    p.tpa_low_always = (rng.next_u32() % 2) as u8;
    p.landing_disarm_threshold = (rng.next_u32() % 11) as u8;
    p.feedforward_transition = (rng.next_u32() % 201) as u8;
    p.feedforward_averaging = (rng.next_u32() % 4) as u8;
    p.feedforward_smooth_factor = (rng.next_u32() % 21) as u8;
    p.feedforward_jitter_factor = (rng.next_u32() % 11) as u8;
    p.feedforward_boost = (rng.next_u32() % 101) as u8;
    p.feedforward_max_rate_limit = (rng.next_u32() % 11) as u8;
    p.feedforward_yaw_hold_gain = (rng.next_u32() % 101) as u8;
    p.feedforward_yaw_hold_time = (rng.next_u32() % 201) as u8;
    p.horizon_delay_ms = (rng.next_u32() % 1001) as u16;
    p.angle_feedforward_smoothing_ms = 1 + (rng.next_u32() % 200) as u8;
    p.angle_earth_ref = (rng.next_u32() % 201) as u8;
    p.horizon_limit_degrees = (rng.next_u32() % 181) as u8;
    p.horizon_ignore_sticks = (rng.next_u32() % 2) as u8;
    p.launchControlMode = (rng.next_u32() % 3) as u8;
    p.launchControlAngleLimit = (rng.next_u32() % 91) as u8;
    p.launchControlGain = (rng.next_u32() % 101) as u8;
    p.thrustLinearization = (rng.next_u32() % 101) as u8;
    p.d_max[0] = (rng.next_u32() % 101) as u8;
    p.d_max[1] = (rng.next_u32() % 101) as u8;
    p.d_max[2] = (rng.next_u32() % 101) as u8;
    p.d_max_gain = (rng.next_u32() % 101) as u8;
    p.d_max_advance = (rng.next_u32() % 101) as u8;
    // `throttle_boost_cutoff` ist u8 — auf den CLI-Bereich begrenzt
    p.throttle_boost_cutoff = (rng.next_u32() % 256) as u8;

    let fc = Fc::new();
    fc.boot(cfg);
    // `boot` validiert/ändert das Profil (config.c: adjustFilterLimit,
    // Notch-/Dyn-LPF-Reset, d_max-Reset); Rust muss das zurückgelesene
    // Profil aus `fc.pg(14)` (erste von vier Profilen) verwenden.
    let profile = readback_profile(&fc);
    let looptime = boot_looptime_us(&fc);
    let rt = PidRuntime::new(&profile, looptime, true, 9); // CRSF, ACC vorhanden
    for name in fc.field_names() {
        if !name.starts_with("pidRuntime.") {
            continue;
        }
        let Some(rust) = rust_value(&rt, &name) else {
            continue;
        };
        let c = fc.field(&name);
        // Float-Felder erkennen: Rust-Wert aus einem `f32` (kein Ganzzahl-Feld
        // hat dieselbe Bitrepräsentation wie ein Float — Ganzzahlen vergleichen
        // wir exakt, Floats bitgenau).
        let is_float = name.contains(".k")
            || name.contains("Gain")
            || name.contains("Factor")
            || name.contains("Cutoff")
            || name.contains("Threshold")
            || name.contains("Velocity")
            || name.contains("Percent")
            || name.contains("Limit")
            || name.contains("Angle")
            || name.contains("earthRef")
            || name.contains("dT")
            || name.contains("Frequency")
            || name.contains("itermLimit")
            || name.contains("Transition")
            || name.contains("Smooth")
            || name.contains("Jitter")
            || name.contains("Boost")
            || name.contains("YawHold")
            || name.contains("RecoveryRate")
            || name.contains("pidCoefficient")
            || name.contains("Setpoint")
            || name.contains("tpa");
        if is_float {
            compare_float(&name, c, rust);
        } else {
            assert_eq!(c, rust, "{name}: C={c} Rust={rust}");
        }
    }
}

#[test]
fn random_profiles_match_oracle() {
    let mut rng = Rng::new(1);
    for _ in 0..60 {
        let mut cfg = test_config();
        check_profile(&mut rng, &mut cfg);
    }
}

// Oracle-Referenzfilter: ein Enum, weil die C-Structs je Typ verschieden sind.
enum OracleFilter {
    Pt1(bf_oracle::Pt1Filter),
    Svf(bf_oracle::SvfLowpassFilter),
    Pt2(bf_oracle::Pt2Filter),
    Pt3(bf_oracle::Pt3Filter),
}

impl OracleFilter {
    fn new(kind: u8, hz: f32, dt: f32) -> Self {
        match kind {
            0 => {
                let mut f = bf_oracle::Pt1Filter { state: 0.0, k: 0.0 };
                unsafe {
                    bf_oracle::pt1FilterInit(&mut f, bf_oracle::pt1FilterGain(hz, dt));
                }
                Self::Pt1(f)
            }
            1 => {
                let mut f = bf_oracle::SvfLowpassFilter {
                    f: 0.0,
                    a1: 0.0,
                    a2: 0.0,
                    ic1: 0.0,
                    ic2: 0.0,
                };
                unsafe {
                    bf_oracle::svfLowpassFilterInit(&mut f, hz, dt);
                }
                Self::Svf(f)
            }
            2 => {
                let mut f = bf_oracle::Pt2Filter {
                    state: 0.0,
                    state1: 0.0,
                    k: 0.0,
                };
                unsafe {
                    bf_oracle::pt2FilterInit(&mut f, bf_oracle::pt2FilterGain(hz, dt));
                }
                Self::Pt2(f)
            }
            _ => {
                let mut f = bf_oracle::Pt3Filter {
                    state: 0.0,
                    state1: 0.0,
                    state2: 0.0,
                    k: 0.0,
                };
                unsafe {
                    bf_oracle::pt3FilterInit(&mut f, bf_oracle::pt3FilterGain(hz, dt));
                }
                Self::Pt3(f)
            }
        }
    }

    fn apply(&mut self, x: f32) -> f32 {
        unsafe {
            match self {
                Self::Pt1(f) => bf_oracle::pt1FilterApply(f, x),
                Self::Svf(f) => bf_oracle::svfLowpassFilterApply(f, x),
                Self::Pt2(f) => bf_oracle::pt2FilterApply(f, x),
                Self::Pt3(f) => bf_oracle::pt3FilterApply(f, x),
            }
        }
    }
}

#[test]
fn axis_filter_matches_oracle_primitives() {
    // C: src/main/common/filter.c — Gain- und Apply-Verhalten je Filtertyp.
    let dt = 125e-6;
    let nyquist = 3800u32; // 95% von 4000 Hz
    let inputs = [0.0f32, 1.0, -2.0, 0.5, 3.25, -1.0, 0.25];
    for kind in 0..=3u8 {
        let mut rust = AxisFilter::new(kind, 250, dt, nyquist);
        // Oracle-Referenzfilter
        let mut ref_filter = OracleFilter::new(kind, 250.0, dt);
        for &x in &inputs {
            let r = rust.apply(x);
            let c = ref_filter.apply(x);
            assert_eq!(
                r.to_bits(),
                c.to_bits(),
                "kind={kind} x={x}: Rust={r} C={c}"
            );
        }
    }
    // SVF oberhalb der 95%-Nyquistfrequenz → kein Filter; unbekannter Typ → None.
    assert!(matches!(
        AxisFilter::new(1, 3800, dt, nyquist),
        AxisFilter::None
    ));
    assert!(matches!(
        AxisFilter::new(99, 250, dt, nyquist),
        AxisFilter::None
    ));
    assert!(matches!(
        AxisFilter::new(0, 0, dt, nyquist),
        AxisFilter::None
    ));
    // `None` gibt den Eingang unverändert zurück.
    let mut none = AxisFilter::new(99, 250, dt, nyquist);
    assert_eq!(none.apply(42.5), 42.5);
}

#[test]
fn set_config_preserves_filter_states() {
    // C: src/main/flight/pid_init.c:390 — `pidInit` ruft `pidInitFilters`
    // und `pidInitConfig` auf; in-flight-Änderungen (nur `pidInitConfig`)
    // lassen Filterzustände bestehen.
    let cfg = test_config();
    let p0 = *cfg.get_at::<PidProfiles>(0);
    let mut rt = PidRuntime::new(&p0, 125, true, 9);
    // Filterzustände provozieren
    rt.dterm_lowpass[0].apply(1.0);
    rt.dterm_lowpass[1].apply(2.0);
    rt.dterm_lowpass2[0].apply(3.0);
    rt.pterm_yaw_lowpass.apply(4.0);
    rt.windup_lpf[0].apply(5.0);
    let state_before = rt.dterm_lowpass[0];
    let yaw_k_before = rt.pterm_yaw_lowpass.k;
    // Neues Profil mit geänderten Gains
    let mut p1 = p0;
    p1.pid_0_P = 100;
    p1.pid_1_I = 50;
    rt.set_config(&p1, true, 9);
    // Gains geändert, Filterzustände unverändert
    assert_eq!(rt.gains[0].kp.to_bits(), (0.032029f32 * 100.0).to_bits());
    assert_eq!(rt.gains[1].ki.to_bits(), (0.244381f32 * 50.0).to_bits());
    assert_eq!(rt.dterm_lowpass[0], state_before);
    assert_eq!(rt.pterm_yaw_lowpass.k, yaw_k_before);
    // `set_config` entspricht einem frischen `new` in allen Config-Feldern
    let fresh = PidRuntime::new(&p1, 125, true, 9);
    assert_eq!(rt.gains[0].kp.to_bits(), fresh.gains[0].kp.to_bits());
    assert_eq!(rt.angle_gain.to_bits(), fresh.angle_gain.to_bits());
    assert_eq!(
        rt.ff.smooth_factor.to_bits(),
        fresh.ff.smooth_factor.to_bits()
    );
    assert_eq!(
        rt.d_max_gyro_gain.to_bits(),
        fresh.d_max_gyro_gain.to_bits()
    );
    assert_eq!(rt.tpa_breakpoint.to_bits(), fresh.tpa_breakpoint.to_bits());
}

#[test]
fn dterm_filters_run_1000_values() {
    // Dterm-Filter 1 und 2 über 1000 Werte, gegen Oracle-Primitiven.
    let cfg = test_config();
    let p = *cfg.get_at::<PidProfiles>(0);
    let dt = 125e-6;
    let mut rt = PidRuntime::new(&p, 125, true, 9);
    let mut rng = Rng::new(7);
    let mut check = |idx: usize, rust: &mut AxisFilter, kind: u8, hz: u16| {
        let mut ref_filter = OracleFilter::new(kind, hz as f32, dt);
        for _ in 0..1000 {
            let x = rng.f32_range(-5.0, 5.0);
            let r = rust.apply(x);
            let c = ref_filter.apply(x);
            assert_eq!(
                r.to_bits(),
                c.to_bits(),
                "filter {idx} kind={kind} x={x}: Rust={r} C={c}"
            );
        }
    };
    // Dterm-Filter 1: Typ/HZ wie im Default-Profil (falls Typ != None)
    if let AxisFilter::Pt1(_) | AxisFilter::Svf(_) | AxisFilter::Pt2(_) | AxisFilter::Pt3(_) =
        rt.dterm_lowpass[0]
    {
        check(
            0,
            &mut rt.dterm_lowpass[0],
            p.dterm_lpf1_type,
            if p.dterm_lpf1_dyn_min_hz != 0 {
                p.dterm_lpf1_dyn_min_hz
            } else {
                p.dterm_lpf1_static_hz
            },
        );
    }
    // Dterm-Filter 2
    if let AxisFilter::Pt1(_) | AxisFilter::Svf(_) | AxisFilter::Pt2(_) | AxisFilter::Pt3(_) =
        rt.dterm_lowpass2[0]
    {
        check(
            1,
            &mut rt.dterm_lowpass2[0],
            p.dterm_lpf2_type,
            p.dterm_lpf2_static_hz,
        );
    }
}

#[test]
fn looptime_zero_counts_as_one() {
    // F-005: `looptime_us == 0` zählt als 1 µs.
    let cfg = test_config();
    let p = *cfg.get_at::<PidProfiles>(0);
    let rt = PidRuntime::new(&p, 0, true, 9);
    assert_eq!(rt.dt.to_bits(), (1e-6f32).to_bits());
    assert_eq!(rt.pid_frequency.to_bits(), (1.0f32 / 1e-6f32).to_bits());
}

#[test]
fn dterm_notch_matches_oracle_and_limits() {
    // 8 kHz: 95 % von Nyquist sind 3799 oder 3800 Hz, je nach Rundung von `pid_frequency`.
    let mut p = *test_config().get_at::<PidProfiles>(0);
    for (hz, cutoff, used) in [
        (0u16, 200u16, None),
        (260, 0, None),
        (260, 160, Some(260.0f32)),
        (3799, 160, Some(3799.0)),
        (3801, 160, Some(3799.0)), // zu hoch: auf die Grenze gesetzt
        (3801, 3801, None),        // Grenzwert ebenfalls zu hoch: aus
    ] {
        p.dterm_notch_hz = hz;
        p.dterm_notch_cutoff = cutoff;
        let mut rt = PidRuntime::new(&p, 125, true, 9);
        assert_eq!(rt.dterm_notch_enabled, used.is_some(), "{hz}/{cutoff}");
        let Some(center) = used else { continue };
        let limit = ((rt.pid_frequency / 2.0) * 0.95) as u32 as f32;
        let center = if hz as f32 > limit { limit } else { center };
        let q = bf_common::filter::filter_get_notch_q(center, cutoff as f32);
        let mut expected = SvfNotch::new(center, rt.dt, q);
        for axis in 0..3 {
            assert_eq!(rt.dterm_notch[axis], expected, "{hz}/{cutoff}");
        }
        for x in [1.0f32, -3.0, 0.5] {
            assert_eq!(rt.dterm_notch[1].apply(x), expected.apply(x));
        }
    }
}

#[test]
fn optional_filters_stay_off_when_their_setting_is_zero() {
    let mut p = *test_config().get_at::<PidProfiles>(0);
    p.yaw_lowpass_hz = 0;
    p.iterm_relax = 0;
    p.horizon_delay_ms = 0;
    let rt = PidRuntime::new(&p, 125, true, 9);
    assert_eq!(rt.pterm_yaw_lowpass, Pt1Filter::default());
    assert_eq!(rt.windup_lpf[0], Pt1Filter::default());
    assert_eq!(rt.horizon_smoothing_pt1, Pt1Filter::default());
    p.yaw_lowpass_hz = 1;
    p.iterm_relax = 1;
    p.horizon_delay_ms = 1;
    let rt = PidRuntime::new(&p, 125, true, 9);
    assert!(rt.pterm_yaw_lowpass.k > 0.0);
    assert!(rt.windup_lpf[2].k > 0.0);
    assert!(rt.horizon_smoothing_pt1.k > 0.0);
}

#[test]
fn without_acc_nothing_of_the_attitude_part_is_set() {
    let mut p = *test_config().get_at::<PidProfiles>(0);
    p.horizon_delay_ms = 500;
    p.angle_earth_ref = 100;
    p.launchControlAngleLimit = 30;
    let rt = PidRuntime::new(&p, 125, false, 9);
    assert_eq!(rt.attitude_filter[0], Pt3Filter::default());
    assert_eq!(rt.angle_feedforward_pt3[1], Pt3Filter::default());
    assert_eq!(rt.horizon_delay_ms, 0);
    assert_eq!(rt.angle_earth_ref, 0.0);
    assert_eq!(rt.launch_control_angle_limit, 0);
}

#[test]
fn only_crsf_turns_interpolation_off() {
    let p = *test_config().get_at::<PidProfiles>(0);
    for provider in 0..=16 {
        assert_eq!(
            PidRuntime::new(&p, 125, true, provider).ff.interpolate,
            provider != 9
        );
    }
}
