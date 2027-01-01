// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/rc.c

use bf_config::gen_pg::ControlRateProfiles;

/// C: src/main/fc/rc.c:179
pub const SETPOINT_RATE_LIMIT: f32 = 1998.0;

/// C: src/main/common/maths.h:185
fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: src/main/common/maths.h (power3)
fn power3(x: f32) -> f32 {
    x * x * x
}

/// C: src/main/common/maths.h (power5)
fn power5(x: f32) -> f32 {
    x * x * x * x * x
}

/// C: src/main/fc/rc.c:184
pub fn apply_betaflight_rates(
    p: &ControlRateProfiles,
    axis: usize,
    mut rc_commandf: f32,
    rc_commandf_abs: f32,
) -> f32 {
    let Some(rc_expo) = p.rcExpo.get(axis) else {
        return 0.0;
    };
    let Some(rc_rate_raw) = p.rcRates.get(axis) else {
        return 0.0;
    };
    let Some(rates_raw) = p.rates.get(axis) else {
        return 0.0;
    };
    if *rc_expo != 0 {
        let expof = f32::from(*rc_expo) / 100.0;
        rc_commandf = rc_commandf * power3(rc_commandf_abs) * expof + rc_commandf * (1.0 - expof);
    }

    let mut rc_rate = f32::from(*rc_rate_raw) / 100.0;
    if rc_rate > 2.0 {
        rc_rate += 14.54 * (rc_rate - 2.0);
    }
    let mut angle_rate = 200.0 * rc_rate * rc_commandf;
    if *rates_raw != 0 {
        let rc_superfactor = 1.0
            / constrainf(
                1.0 - (rc_commandf_abs * (f32::from(*rates_raw) / 100.0)),
                0.01,
                1.00,
            );
        angle_rate *= rc_superfactor;
    }

    angle_rate
}

/// C: src/main/fc/rc.c:204
pub fn apply_raceflight_rates(
    p: &ControlRateProfiles,
    axis: usize,
    rc_commandf: f32,
    rc_commandf_abs: f32,
) -> f32 {
    let Some(rc_expo) = p.rcExpo.get(axis) else {
        return 0.0;
    };
    let Some(rc_rate_raw) = p.rcRates.get(axis) else {
        return 0.0;
    };
    let Some(rates_raw) = p.rates.get(axis) else {
        return 0.0;
    };
    // -1.0 to 1.0 ranged and curved
    let rc_commandf =
        (1.0 + 0.01 * f32::from(*rc_expo) * (rc_commandf * rc_commandf - 1.0)) * rc_commandf;
    // convert to -2000 to 2000 range using acro+ modifier
    let mut angle_rate = 10.0 * f32::from(*rc_rate_raw) * rc_commandf;
    angle_rate *= 1.0 + rc_commandf_abs * f32::from(*rates_raw) * 0.01;

    angle_rate
}

/// C: src/main/fc/rc.c:215
pub fn apply_kiss_rates(
    p: &ControlRateProfiles,
    axis: usize,
    rc_commandf: f32,
    rc_commandf_abs: f32,
) -> f32 {
    let Some(rc_expo) = p.rcExpo.get(axis) else {
        return 0.0;
    };
    let Some(rc_rate_raw) = p.rcRates.get(axis) else {
        return 0.0;
    };
    let Some(rates_raw) = p.rates.get(axis) else {
        return 0.0;
    };
    let rc_curvef = f32::from(*rc_expo) / 100.0;

    let kiss_rpy_use_rates = 1.0
        / constrainf(
            1.0 - (rc_commandf_abs * (f32::from(*rates_raw) / 100.0)),
            0.01,
            1.00,
        );
    let kiss_rc_commandf = (power3(rc_commandf) * rc_curvef + rc_commandf * (1.0 - rc_curvef))
        * (f32::from(*rc_rate_raw) / 1000.0);
    constrainf(
        (2000.0 * kiss_rpy_use_rates) * kiss_rc_commandf,
        -SETPOINT_RATE_LIMIT,
        SETPOINT_RATE_LIMIT,
    )
}

/// C: src/main/fc/rc.c:226
pub fn apply_actual_rates(
    p: &ControlRateProfiles,
    axis: usize,
    rc_commandf: f32,
    rc_commandf_abs: f32,
) -> f32 {
    let Some(rc_expo) = p.rcExpo.get(axis) else {
        return 0.0;
    };
    let Some(rc_rate_raw) = p.rcRates.get(axis) else {
        return 0.0;
    };
    let Some(rates_raw) = p.rates.get(axis) else {
        return 0.0;
    };
    let mut expof = f32::from(*rc_expo) / 100.0;
    expof = rc_commandf_abs * (power5(rc_commandf) * expof + rc_commandf * (1.0 - expof));

    let center_sensitivity = f32::from(*rc_rate_raw) * 10.0;
    let stick_movement_raw = f32::from(*rates_raw) * 10.0 - center_sensitivity;
    let stick_movement = if 0.0 > stick_movement_raw {
        0.0
    } else {
        stick_movement_raw
    };
    rc_commandf * center_sensitivity + stick_movement * expof
}

/// C: src/main/fc/rc.c:238
pub fn apply_quick_rates(
    p: &ControlRateProfiles,
    axis: usize,
    rc_commandf: f32,
    rc_commandf_abs: f32,
) -> f32 {
    let Some(rc_rate_raw) = p.rcRates.get(axis) else {
        return 0.0;
    };
    let Some(rates_raw) = p.rates.get(axis) else {
        return 0.0;
    };
    let Some(rc_expo) = p.rcExpo.get(axis) else {
        return 0.0;
    };
    let rc_rate = u16::from(*rc_rate_raw) * 2;
    let max_dps = core::cmp::max(u16::from(*rates_raw) * 10, rc_rate);
    // C-FIX(F-017): `rcRate == 0` ergibt in C NaN; hier 0.
    if rc_rate == 0 {
        return 0.0;
    }
    let expof = f32::from(*rc_expo) / 100.0;
    let max_dps_f = f32::from(max_dps);
    let rc_rate_f = f32::from(rc_rate);
    let super_factor_config = (max_dps_f / rc_rate_f - 1.0) / (max_dps_f / rc_rate_f);

    if p.quickRatesRcExpo != 0 {
        let curve = power3(rc_commandf) * expof + rc_commandf * (1.0 - expof);
        let super_factor =
            1.0 / constrainf(1.0 - (rc_commandf_abs * super_factor_config), 0.01, 1.00);
        constrainf(
            curve * rc_rate_f * super_factor,
            -SETPOINT_RATE_LIMIT,
            SETPOINT_RATE_LIMIT,
        )
    } else {
        let curve = power3(rc_commandf_abs) * expof + rc_commandf_abs * (1.0 - expof);
        let super_factor = 1.0 / constrainf(1.0 - (curve * super_factor_config), 0.01, 1.00);
        constrainf(
            rc_commandf * rc_rate_f * super_factor,
            -SETPOINT_RATE_LIMIT,
            SETPOINT_RATE_LIMIT,
        )
    }
}

/// C: src/main/fc/rc.c:871 (Schaltstelle in `initRcProcessing`)
pub fn apply_rates(p: &ControlRateProfiles, axis: usize, cmd: f32, cmd_abs: f32) -> f32 {
    if axis >= 3 {
        return 0.0;
    }
    match p.rates_type {
        0 => apply_betaflight_rates(p, axis, cmd, cmd_abs),
        1 => apply_raceflight_rates(p, axis, cmd, cmd_abs),
        2 => apply_kiss_rates(p, axis, cmd, cmd_abs),
        3 => apply_actual_rates(p, axis, cmd, cmd_abs),
        4 => apply_quick_rates(p, axis, cmd, cmd_abs),
        _ => apply_betaflight_rates(p, axis, cmd, cmd_abs),
    }
}

/// C: src/main/fc/rc.c:786
fn quadratic_bezier(x: f32, p0x: f32, p1x: f32, p2x: f32, p0y: f32, p1y: f32, p2y: f32) -> f32 {
    // Solve for t such that Bezier_x(t) = x
    // Bezier_x(t) = (1-t)^2*p0x + 2*(1-t)*t*p1x + t^2*p2x
    // Rearranging into A*t^2 + B*t + C = 0, where C = p0x - x
    let a = p0x - 2.0 * p1x + p2x;
    let b = 2.0 * p1x - 2.0 * p0x;
    let c = p0x - x;
    let mut t = 0.0; // Default t

    // Solve the quadratic equation for t
    if libm::fabsf(a) < 1e-6 {
        // Linear equation case (a is close to zero)
        if libm::fabsf(b) > 1e-6 {
            t = -c / b;
        }
        // If both a and b are zero, t = 0 (degenerate case)
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc >= 0.0 {
            // Real roots exist
            let sqrt_d = libm::sqrtf(disc);
            let t1 = (-b + sqrt_d) / (2.0 * a);
            let t2 = (-b - sqrt_d) / (2.0 * a);

            // Select the root within [0, 1], preferring t1 if both are valid.
            // Replicates the original solveQuadratic logic: use t1 if valid, otherwise use t2.
            if (0.0..=1.0).contains(&t1) {
                t = t1;
            } else {
                t = t2; // Use t2 even if it's outside [0, 1] as per original logic
            }
        }
        // If disc < 0, no real roots, t = 0.
    }

    // Clamp t to the valid range [0, 1] before calculating y
    t = constrainf(t, 0.0, 1.0);

    // Calculate y using the parameter t and y-control points
    (1.0 - t) * (1.0 - t) * p0y + 2.0 * (1.0 - t) * t * p1y + t * t * p2y
}

/// C: src/main/fc/rc.c:171 (`lookupThrottleRC`)
pub struct ThrottleCurve {
    pub table: [f32; 12],
}

impl ThrottleCurve {
    /// C: src/main/fc/rc.c:811 (`initRcProcessing`)
    pub fn new(p: &ControlRateProfiles) -> Self {
        let thr_mid = f32::from(p.thrMid8) / 100.0; // normalized x coordinate for hover point
        let expo = f32::from(p.thrExpo8) / 100.0; // normalized expo (0.0 .. 1.0)
        let thr_hover = f32::from(p.thrHover8) / 100.0; // normalized y coordinate for hover point

        // control points: move between 'on the diagonal' and 'at the same height as the hover point'
        let cp1x = thr_mid * 0.5;
        let cp1y = thr_hover * 0.5 * (1.0 + expo);
        let cp2x = (1.0 + thr_mid) * 0.5;
        let cp2y = 1.0 + ((thr_hover - 1.0) * 0.5 * (1.0 + expo));

        let mut table = [0.0; 12];
        // build throttle lookup table by solving for t so that Bézier_x(t)=x
        for i in 0..12 {
            let x = i as f32 / 11.0;
            let y = if x <= thr_mid {
                // Segment 1: Control points (0,0), (cp1x, cp1y), (thrMid, thrHover)
                quadratic_bezier(x, 0.0, cp1x, thr_mid, 0.0, cp1y, thr_hover)
            } else {
                // Segment 2: Control points (thrMid, thrHover), (cp2x, cp2y), (1, 1)
                quadratic_bezier(x, thr_mid, cp2x, 1.0, thr_hover, cp2y, 1.0)
            };
            if let Some(slot) = table.get_mut(i) {
                *slot = y;
            }
        }
        Self { table }
    }

    /// C: src/main/fc/rc.c:174 (`rcLookupThrottle`)
    pub fn lookup(&self, throttle: f32) -> f32 {
        let scaled = constrainf(throttle, 0.0, 1.0) * 11.0;
        let index = core::cmp::min(scaled as i32, 10);
        let Some(v0) = self.table.get(index as usize) else {
            return 0.0;
        };
        let Some(v1) = self.table.get(index as usize + 1) else {
            return *v0;
        };
        v0 + (scaled - index as f32) * (v1 - v0)
    }
}
