// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/mixer.c
//! Verteilung auf die Motoren und Drehzahlbegrenzung: `applyMixerAdjustment`
//! (Legacy, Linear, Dynamic, EzLanding), `applyMixToMotors`,
//! `applyThrottleLimit` und `applyRpmLimiter`. Die C-Globale `throttle`
//! und `motorMixRange` werden ueber `Throttle` und `Shared` getragen.
//! GPS-Geschwindigkeit ist bis M3 immer 0; Tricopter-Korrektur und
//! `USE_WING` entfallen.

use crate::mixer_init::MixerRuntime;
use crate::mixer_throttle::Throttle;
use crate::motor_range::estimate_max_rpm;
use crate::shared::{rc_us_to_throttle, Shared, THROTTLE};
use bf_common::maths::scale_rangef;
use bf_config::gen_pg::ControlRateProfiles;

/// C: `MIXER_LEGACY` (`src/main/flight/mixer.h`)
pub const MIXER_LEGACY: u8 = 0;
/// C: `MIXER_LINEAR` (`src/main/flight/mixer.h`)
pub const MIXER_LINEAR: u8 = 1;
/// C: `MIXER_DYNAMIC` (`src/main/flight/mixer.h`)
pub const MIXER_DYNAMIC: u8 = 2;
/// C: `MIXER_EZLANDING` (`src/main/flight/mixer.h`)
pub const MIXER_EZLANDING: u8 = 3;

/// C: `STICK_HIGH_DEADBAND` (`src/main/flight/mixer.c:415`)
const STICK_HIGH_DEADBAND: i32 = 5;

/// C: `pidRuntime.thrustLinearization` (`src/main/flight/pid.c:556`).
/// Nur der fuer `applyMixToMotors` gebrauchte Teil von `pidRuntime`.
pub struct PidRuntime {
    pub thrust_linearization: f32,
}

/// C: `mixerRuntime`, `throttle`, `motorMixRange` und `rcCommand` als
/// getragene Zustandsteile: `rt` (`mixerRuntime`), `thr` (`throttle`,
/// `motorOutputMin`, `motorOutputRange`, `motorRangeMin`, `motorRangeMax`,
/// `motorOutputMixSign`), `sh` (`motorMixRange`, `rcCommand`, `maxRcDeflectionAbs`,
/// `getDshotRpmAverage`, `failsafeIsActive`, `ARMING_FLAG(ARMED)`).
pub struct MixCtx<'a> {
    pub rt: &'a mut MixerRuntime,
    pub thr: &'a mut Throttle,
    pub sh: &'a mut Shared,
}

/// C: `constrainf` (`src/main/common/maths.h:185`)
fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: `scaleAirmodeTransition` (`src/main/flight/mixer.c:560`),
/// `DEFINE_SCALE_FN(name, 0.0f, 0.5f, 0.5f, 1.0f)`.
fn scale_airmode_transition(input: f32) -> f32 {
    // SCALE_FACTOR = (1.0 - 0.5) / (0.5 - 0.0) = 1.0, SCALE_OFFSET = 0.5.
    input * 1.0 + 0.5
}

/// C: `pidApplyThrustLinearization` (`src/main/flight/pid.c:556`).
/// `e` ist `pidRuntime.thrustLinearization`.
fn apply_thrust_linearization(motor_output: f32, e: f32) -> f32 {
    let inv = 1.0 - motor_output;
    let mut motor_output = motor_output;
    motor_output *= 1.0 + e * inv * (1.0 + e * (inv - motor_output));
    motor_output
}

/// C: `applyMixerAdjustmentLinear` (`src/main/flight/mixer.c:573`).
fn apply_mixer_adjustment_linear(
    c: &mut MixCtx,
    mixer_type: u8,
    mix: &mut [f32; 8],
    airmode: bool,
) {
    let mut airmode_transition_percent = 1.0;
    let mut motor_delta_scale = 0.5;
    if !airmode && c.thr.throttle < 0.5 {
        airmode_transition_percent = scale_airmode_transition(c.thr.throttle);
        motor_delta_scale *= airmode_transition_percent;
    }
    let motor_mix_normalization_factor = if c.sh.motor_mix_range > 1.0 {
        airmode_transition_percent / c.sh.motor_mix_range
    } else {
        airmode_transition_percent
    };
    let motor_mix_delta = motor_delta_scale * c.sh.motor_mix_range;
    // C: `FLT_MAX` / `FLT_MIN` (`src/main/flight/mixer.c:585`).
    // C-COMPAT(F-018): `FLT_MIN` ist die kleinste positive `f32`
    // (`f32::MIN_POSITIVE`), nicht `f32::MIN`; `max_motor` wird nie negativ.
    let mut min_motor = f32::MAX;
    let mut max_motor = f32::MIN_POSITIVE;
    for i in 0..c.rt.motor_count {
        let Some(v) = mix.get_mut(i) else {
            break;
        };
        if mixer_type == MIXER_LINEAR {
            *v = scale_rangef(
                c.thr.throttle,
                0.0,
                1.0,
                *v + motor_mix_delta,
                *v - motor_mix_delta,
            );
        } else {
            *v = scale_rangef(c.thr.throttle, 0.0, 1.0, *v + v.abs(), *v - v.abs());
        }
        *v *= motor_mix_normalization_factor;
        max_motor = f32::max(max_motor, *v);
        min_motor = f32::min(min_motor, *v);
    }
    c.thr.throttle = constrainf(c.thr.throttle, -min_motor, 1.0 - max_motor);
}

/// C: `calcEzLandLimit` (`src/main/flight/mixer.c:608`).
/// `speed` ist bis M3 immer 0 (GPS-Geschwindigkeit nicht portiert).
fn calc_ez_land_limit(c: &MixCtx, speed: f32) -> f32 {
    let deflection_limit = if c.rt.ez_landing_threshold > 0.0 {
        f32::min(1.0, c.sh.max_rc_deflection_abs / c.rt.ez_landing_threshold)
    } else {
        0.0
    };
    let speed_limit = if c.rt.ez_landing_speed > 0.0 {
        f32::min(1.0, speed / c.rt.ez_landing_speed)
    } else {
        0.0
    };
    let deflection_and_speed_limit = f32::max(deflection_limit, speed_limit);
    f32::max(c.rt.ez_landing_limit, deflection_and_speed_limit)
}

/// C: `applyMixerAdjustmentEzLand` (`src/main/flight/mixer.c:625`).
fn apply_mixer_adjustment_ez_land(c: &mut MixCtx, mix: &mut [f32; 8], mix_min: f32, mix_max: f32) {
    let base_normalization_factor = if c.sh.motor_mix_range > 1.0 {
        1.0 / c.sh.motor_mix_range
    } else {
        1.0
    };
    let normalized_min = mix_min * base_normalization_factor;
    let normalized_max = mix_max * base_normalization_factor;
    // GPS-Geschwindigkeit ist bis M3 immer 0.
    let ez_land_limit = calc_ez_land_limit(c, 0.0);
    let mut upper_limit = f32::max(ez_land_limit, c.thr.throttle);
    upper_limit = f32::min(upper_limit, 1.0 - normalized_max);
    let epsilon = 1e-6;
    let abs_motor_mix_min = normalized_min.abs() + epsilon;
    let lower_limit = f32::min(upper_limit, abs_motor_mix_min);
    // `ez_land_factor` darf 0 sein; `1.0 / 0.0` ist unendlich, wie in C.
    let ez_land_factor = upper_limit / abs_motor_mix_min;
    let normalization_factor = base_normalization_factor * f32::min(1.0, ez_land_factor);
    for i in 0..c.rt.motor_count {
        if let Some(v) = mix.get_mut(i) {
            *v *= normalization_factor;
        }
    }
    c.sh.motor_mix_range *= base_normalization_factor;
    c.sh.motor_mix_range = f32::max(c.sh.motor_mix_range, 1.0 / ez_land_factor);
    c.thr.throttle = constrainf(c.thr.throttle, lower_limit, upper_limit);
}

/// C: `applyMixerAdjustment` (`src/main/flight/mixer.c:672`),
/// Legacy-Zweig. Andere `mixer_type`-Werte verhalten sich wie `MIXER_LEGACY`.
fn apply_mixer_adjustment(
    c: &mut MixCtx,
    mix: &mut [f32; 8],
    mix_min: f32,
    mix_max: f32,
    airmode: bool,
) {
    let mut airmode_transition_percent = 1.0;
    if !airmode && c.thr.throttle < 0.5 {
        airmode_transition_percent = scale_airmode_transition(c.thr.throttle);
    }
    let motor_mix_normalization_factor = if c.sh.motor_mix_range > 1.0 {
        airmode_transition_percent / c.sh.motor_mix_range
    } else {
        airmode_transition_percent
    };
    for i in 0..c.rt.motor_count {
        if let Some(v) = mix.get_mut(i) {
            *v *= motor_mix_normalization_factor;
        }
    }
    let normalized_min = mix_min * motor_mix_normalization_factor;
    let normalized_max = mix_max * motor_mix_normalization_factor;
    c.thr.throttle = constrainf(c.thr.throttle, -normalized_min, 1.0 - normalized_max);
}

/// C: `applyMixerAdjustment` (`src/main/flight/mixer.c:672`),
/// Dispatch nach `mixerType_e`: `MIXER_LEGACY` (0), `MIXER_LINEAR` (1),
/// `MIXER_DYNAMIC` (2), `MIXER_EZLANDING` (3); andere Werte wie 0.
/// `mix_min`/`mix_max` sind die extremen `motorMix`-Werte vor der Anpassung.
/// `airmode` ist `isAirmodeActive()`.
pub fn adjust(
    c: &mut MixCtx,
    mixer_type: u8,
    mix: &mut [f32; 8],
    mix_min: f32,
    mix_max: f32,
    airmode: bool,
) {
    match mixer_type {
        MIXER_LINEAR | MIXER_DYNAMIC => {
            apply_mixer_adjustment_linear(c, mixer_type, mix, airmode);
        }
        MIXER_EZLANDING => {
            apply_mixer_adjustment_ez_land(c, mix, mix_min, mix_max);
        }
        _ => {
            apply_mixer_adjustment(c, mix, mix_min, mix_max, airmode);
        }
    }
}

/// C: `applyMixToMotors` (`src/main/flight/mixer.c:467`).
/// `launch` waehlt `rt.launch` statt `rt.current` (`launchControlMixer`).
/// `disarmed` ist `motor_disarmed`. Ohne Scharfschaltung ist die Ausgabe
/// immer `disarmed`, unabhaengig von der Berechnung.
pub fn apply_mix(
    c: &MixCtx,
    thrust_lin: &PidRuntime,
    dshot: bool,
    launch: bool,
    mix: &[f32; 8],
    disarmed: &[f32; 8],
    motor_out: &mut [f32; 8],
) {
    let active = if launch { &c.rt.launch } else { &c.rt.current };
    for i in 0..c.rt.motor_count {
        let (Some(mix_i), Some(active_i)) = (mix.get(i), active.get(i)) else {
            break;
        };
        let Some(out) = motor_out.get_mut(i) else {
            break;
        };
        let mut motor_output =
            f32::from(c.thr.mix_sign) * mix_i + c.thr.throttle * active_i.throttle;
        motor_output = apply_thrust_linearization(motor_output, thrust_lin.thrust_linearization);
        motor_output = c.thr.output_min + c.thr.output_range * motor_output;
        if c.sh.failsafe_active {
            if dshot && motor_output < c.thr.range_min {
                motor_output = c.rt.ends.disarm;
            }
            motor_output = constrainf(motor_output, c.rt.ends.disarm, c.thr.range_max);
        } else {
            motor_output = constrainf(motor_output, c.thr.range_min, c.thr.range_max);
        }
        *out = motor_output;
    }
    if !c.sh.armed() {
        for i in 0..c.rt.motor_count {
            if let (Some(out), Some(d)) = (motor_out.get_mut(i), disarmed.get(i)) {
                *out = *d;
            }
        }
    }
}

/// C: `applyThrottleLimit` (`src/main/flight/mixer.c:520`).
/// `p` ist `rateProfile` (`throttleLimitType`/`throttleLimitPercent`).
/// `rpm_limit_active` ist `isRpmLimiterActive()`.
pub fn throttle_limit(p: &ControlRateProfiles, rpm_limit_active: bool, throttle: f32) -> f32 {
    if p.throttle_limit_percent < 100 && !rpm_limit_active {
        let factor = f32::from(p.throttle_limit_percent) / 100.0;
        match p.throttle_limit_type {
            1 => return throttle * factor,          // THROTTLE_LIMIT_TYPE_SCALE
            2 => return f32::min(throttle, factor), // THROTTLE_LIMIT_TYPE_CLIP
            _ => {}
        }
    }
    throttle
}

/// C: `prevError` (`src/main/flight/mixer.c:419`) fuer `applyRpmLimiter`
/// (`src/main/flight/mixer.c:417`).
pub struct RpmLimiter {
    pub prev_error: f32,
}

impl RpmLimiter {
    pub fn new() -> Self {
        Self { prev_error: 0.0 }
    }

    /// C: `applyRpmLimiter` (`src/main/flight/mixer.c:417`).
    /// `maxcheck` ist `rxConfig()->maxcheck`, `kv`/`battery_voltage` die
    /// Eingaben von `motorEstimateMaxRpm`, `saturated` ist
    /// `areMotorsSaturated()`, `pid_dt` ist `pidGetDT()`.
    pub fn apply(
        &mut self,
        c: &mut MixCtx,
        maxcheck: u16,
        kv: u16,
        battery_voltage: u16,
        saturated: bool,
        pid_dt: f32,
    ) {
        let average_rpm =
            c.rt.rpm_limiter_average_rpm_filter
                .apply(c.sh.motor_rpm_average);
        let error = average_rpm - c.rt.rpm_limiter_rpm_limit;
        let p = error * c.rt.rpm_limiter_p_gain;
        let d = (error - self.prev_error) * c.rt.rpm_limiter_d_gain;
        c.rt.rpm_limiter_i += error * c.rt.rpm_limiter_i_gain;
        c.rt.rpm_limiter_i = f32::max(0.0, c.rt.rpm_limiter_i);
        let mut pid_output = p + c.rt.rpm_limiter_i + d;
        if error > 0.0 && c.sh.rc_command[THROTTLE] < rc_us_to_throttle(f32::from(maxcheck)) {
            c.rt.rpm_limiter_throttle_scale *= 1.0 - 4.8 * pid_dt;
        } else if pid_output < -400.0 * pid_dt
            && c.sh.rc_command[THROTTLE]
                >= rc_us_to_throttle((i32::from(maxcheck) - STICK_HIGH_DEADBAND) as f32)
            && !saturated
        {
            // Throttle accel corresponds with motor accel
            c.rt.rpm_limiter_throttle_scale *= 1.0 + 3.2 * pid_dt;
        }
        c.rt.rpm_limiter_throttle_scale = constrainf(c.rt.rpm_limiter_throttle_scale, 0.01, 1.0);
        let rpm_limiter_throttle_scale_offset =
            c.rt.rpm_limiter_throttle_scale_offset_filter.apply(
                constrainf(
                    c.rt.rpm_limiter_rpm_limit / estimate_max_rpm(kv, battery_voltage),
                    0.0,
                    1.0,
                ) - c.rt.rpm_limiter_initial_throttle_scale,
            );
        c.thr.throttle *= constrainf(
            c.rt.rpm_limiter_throttle_scale + rpm_limiter_throttle_scale_offset,
            0.0,
            1.0,
        );
        pid_output = f32::max(0.0, pid_output);
        c.thr.throttle = constrainf(c.thr.throttle - pid_output, 0.0, 1.0);
        self.prev_error = error;
    }
}

impl Default for RpmLimiter {
    fn default() -> Self {
        Self::new()
    }
}
