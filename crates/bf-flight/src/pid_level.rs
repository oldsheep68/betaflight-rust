// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pid.c

use crate::pid_init::PidRuntime;
use crate::shared::{mode, Shared, PITCH, ROLL};
use bf_common::maths::{sin_approx, RAD};

/// C: src/main/common/maths.h:185 (constrainf)
fn constrainf(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// C: src/main/flight/pid.c:582 (calcHorizonLevelStrength)
/// 0 = keine, 1 = volle Lageregelung
pub fn horizon_strength(rt: &mut PidRuntime, sh: &Shared) -> f32 {
    // C: pid.c:584 — `abs()` auf `int16_t` wird in C zu `int` promoviert
    let roll_abs = (sh.attitude[ROLL] as i32).abs();
    let pitch_abs = (sh.attitude[PITCH] as i32).abs();
    let max_abs = if roll_abs > pitch_abs {
        roll_abs
    } else {
        pitch_abs
    };
    let current_inclination = max_abs as f32 * 0.1;

    // C: pid.c:586
    let roll_defl = sh.rc_deflection[ROLL].abs();
    let pitch_defl = sh.rc_deflection[PITCH].abs();
    let abs_max_stick = if roll_defl > pitch_defl {
        roll_defl
    } else {
        pitch_defl
    };

    // C: pid.c:589
    let v = (rt.horizon_limit_degrees - current_inclination) * rt.horizon_limit_degrees_inv;
    let mut strength = if v > 0.0 { v } else { 0.0 };

    // C: pid.c:591
    let v = (rt.horizon_limit_sticks - abs_max_stick) * rt.horizon_limit_sticks_inv;
    strength *= if v > rt.horizon_ignore_sticks {
        v
    } else {
        rt.horizon_ignore_sticks
    };

    // C: pid.c:594
    strength *= rt.horizon_gain;

    // C: pid.c:596-599
    if rt.horizon_delay_ms != 0 {
        let smoothed = rt.horizon_smoothing_pt1.apply(strength);
        if strength < smoothed {
            strength
        } else {
            smoothed
        }
    } else {
        strength
    }
}

/// C: src/main/flight/pid.c:627 (pidLevel)
/// `trim` = accelerometerTrims [Roll, Nick] in 0,1°; liefert den neuen Sollwert in °/s
pub fn level(
    rt: &mut PidRuntime,
    sh: &Shared,
    angle_limit: u8,
    axis: usize,
    trim: [i16; 2],
    setpoint: f32,
    horizon_strength: f32,
) -> f32 {
    // C: pid.c:632
    let angle_limit_f = angle_limit as f32;
    // C: pid.c:635 — ohne Schutz gegen 0, wie C
    let max_setpoint_rate_inv = 1.0 / sh.max_rc_rate[axis];

    // C: pid.c:638-641 (USE_FEEDFORWARD ist aktiv)
    let angle_feedforward = rt.angle_feedforward_pt3[axis].apply(
        angle_limit_f * sh.feedforward[axis] * rt.angle_feedforward_gain * max_setpoint_rate_inv,
    );

    // C: pid.c:644
    let mut angle_target = angle_limit_f * setpoint * max_setpoint_rate_inv;

    // M3: GPS Rescue (USE_WING, USE_GPS_RESCUE, USE_POSITION_HOLD, USE_LAUNCH_WING weggelassen)

    // C: pid.c:693
    angle_target = constrainf(angle_target, -angle_limit_f, angle_limit_f);

    // C: pid.c:695
    let current_angle = ((sh.attitude[axis] as i32 - trim[axis] as i32) as f32) / 10.0;
    // C: pid.c:696
    let error_angle = angle_target - current_angle;
    // C: pid.c:697
    let mut angle_rate = error_angle * rt.angle_gain + angle_feedforward;

    // C: pid.c:702
    let other_axis = if axis == ROLL { PITCH } else { ROLL };
    let mut sin_angle = sin_approx(rt.angle_target[other_axis] * RAD);
    // C: pid.c:703
    sin_angle *= if axis == ROLL { -1.0 } else { 1.0 };
    // M3: GPS Rescue (C: pid.c:704: GPS_RESCUE_MODE | ALT_HOLD_MODE weggelassen): immer angleEarthRef
    let earth_ref_gain = rt.angle_earth_ref;
    // C: pid.c:705
    angle_rate += rt.angle_yaw_setpoint * sin_angle * earth_ref_gain;
    // C: pid.c:706
    rt.angle_target[axis] = angle_target;

    // M3: GPS Rescue (USE_WING && USE_ALTITUDE_HOLD weggelassen)

    // C: pid.c:716
    angle_rate = rt.attitude_filter[axis].apply(angle_rate);

    // M3: GPS Rescue (C: pid.c:718-723: GPS_RESCUE_MODE, POS_HOLD_MODE, LAUNCH_MODE weggelassen)
    if sh.in_mode(mode::ANGLE) {
        angle_rate
    } else {
        // HORIZON mode - crossfade Angle rate and Acro rate
        setpoint * (1.0 - horizon_strength) + angle_rate * horizon_strength
    }
}
