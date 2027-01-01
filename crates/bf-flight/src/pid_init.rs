// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pid_init.c, src/main/flight/pid.h

use crate::shared::rc_us_span_to_norm;
use bf_common::filter::{
    filter_get_notch_q, pt1_filter_gain, pt2_filter_gain, pt3_filter_gain, Pt1Filter, Pt2Filter,
    Pt3Filter, SvfLowpass, SvfNotch,
};
use bf_config::gen_pg::PidProfiles;

/// C: src/main/flight/pid.h:38
pub const PTERM_SCALE: f32 = 0.032029;
/// C: src/main/flight/pid.h:39
pub const ITERM_SCALE: f32 = 0.244381;
/// C: src/main/flight/pid.h:40
pub const DTERM_SCALE: f32 = 0.000529;
/// C: src/main/flight/pid.h:41
pub const FEEDFORWARD_SCALE: f32 = 0.013754;
/// C: src/main/flight/pid_init.c:52
pub const D_MAX_RANGE_HZ: f32 = 85.0;
/// C: src/main/flight/pid_init.c:53
pub const D_MAX_LOWPASS_HZ: f32 = 35.0;
/// C: src/main/flight/pid_init.c:54
pub const D_MAX_GYRO_GAIN_FACTOR: f32 = 0.00008;
/// C: src/main/flight/pid_init.c:55
pub const D_MAX_SETPOINT_GAIN_FACTOR: f32 = 0.00008;
/// C: src/main/flight/pid_init.c:58
pub const ATTITUDE_CUTOFF_HZ: f32 = 50.0;
/// C: src/main/flight/pid.h:55
pub const ANTIGRAVITY_KP: f32 = 0.0034;
/// C: src/main/flight/pid.h:56
pub const ANTIGRAVITY_KI: f32 = 0.34;

fn constrainf(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// Achsen-Filter: Typ 0 = PT1, 1 = SVF, 2 = PT2, 3 = PT3 (LowpassFilterType).
/// C: src/main/flight/pid_init.c:202 (Dterm-Lowpass 1), :265 (Dterm-Lowpass 2)
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum AxisFilter {
    #[default]
    None,
    Pt1(Pt1Filter),
    Svf(SvfLowpass),
    Pt2(Pt2Filter),
    Pt3(Pt3Filter),
}

impl AxisFilter {
    /// C: src/main/flight/pid_init.c:202
    /// `nyquist` ist die 95%-Nyquistfrequenz wie in `pidInitFilters`.
    pub fn new(kind: u8, hz: u16, dt: f32, nyquist: u32) -> Self {
        if hz == 0 {
            return AxisFilter::None;
        }
        match kind {
            0 => AxisFilter::Pt1(Pt1Filter::new(pt1_filter_gain(hz as f32, dt))),
            1 => {
                if (hz as u32) < nyquist {
                    AxisFilter::Svf(SvfLowpass::new(hz as f32, dt))
                } else {
                    AxisFilter::None
                }
            }
            2 => AxisFilter::Pt2(Pt2Filter::new(pt2_filter_gain(hz as f32, dt))),
            3 => AxisFilter::Pt3(Pt3Filter::new(pt3_filter_gain(hz as f32, dt))),
            _ => AxisFilter::None,
        }
    }

    /// C: src/main/common/filter.c (nullFilterApply / pt1FilterApply / …)
    pub fn apply(&mut self, x: f32) -> f32 {
        match self {
            AxisFilter::None => x,
            AxisFilter::Pt1(f) => f.apply(x),
            AxisFilter::Svf(f) => f.apply(x),
            AxisFilter::Pt2(f) => f.apply(x),
            AxisFilter::Pt3(f) => f.apply(x),
        }
    }
}

/// C: src/main/flight/pid.h:375 (pidCoefficient_t)
#[derive(Clone, Copy, Debug, Default)]
pub struct Gains {
    pub kp: f32,
    pub ki: f32,
    pub kd: f32,
    pub kf: f32,
}

/// C: src/main/flight/pid.h:509 (USE_FEEDFORWARD)
#[derive(Clone, Copy, Debug, Default)]
pub struct FfParams {
    pub averaging: u8,
    pub smooth_factor: f32,
    pub jitter_factor_inv: f32,
    pub boost_factor: f32,
    pub transition: f32,
    pub transition_inv: f32,
    pub max_rate_limit: u8,
    pub yaw_hold_gain: f32,
    pub yaw_hold_time: f32,
    pub interpolate: bool,
}

/// Achsen 0..4: (P, I, D, F) aus dem Profil.
/// C: src/main/flight/pid_init.c:407 (pidInitConfig)
fn coef(p: &PidProfiles, axis: usize) -> (u8, u8, u8, u16) {
    match axis {
        0 => (p.pid_0_P, p.pid_0_I, p.pid_0_D, p.pid_0_F),
        1 => (p.pid_1_P, p.pid_1_I, p.pid_1_D, p.pid_1_F),
        2 => (p.pid_2_P, p.pid_2_I, p.pid_2_D, p.pid_2_F),
        3 => (p.pid_3_P, p.pid_3_I, p.pid_3_D, p.pid_3_F),
        _ => (p.pid_4_P, p.pid_4_I, p.pid_4_D, p.pid_4_F),
    }
}

/// C: src/main/flight/pid.h:412 (pidRuntime_t)
#[derive(Default)]
pub struct PidRuntime {
    pub dt: f32,
    pub pid_frequency: f32,
    pub pid_stabilisation_enabled: bool,
    pub previous_pid_setpoint: [f32; 3],
    pub dterm_notch: [SvfNotch; 3],
    pub dterm_notch_enabled: bool,
    pub dterm_lowpass: [AxisFilter; 3],
    pub dterm_lowpass2: [AxisFilter; 3],
    pub pterm_yaw_lowpass: Pt1Filter,
    pub anti_gravity_enabled: bool,
    pub anti_gravity_lpf: Pt2Filter,
    pub anti_gravity_osd_cutoff: f32,
    pub anti_gravity_throttle_d: f32,
    pub iterm_accelerator: f32,
    pub anti_gravity_gain: u8,
    pub anti_gravity_p_gain: f32,
    pub gains: [Gains; 3],
    pub angle_gain: f32,
    pub angle_feedforward_gain: f32,
    pub horizon_gain: f32,
    pub horizon_limit_sticks: f32,
    pub horizon_limit_sticks_inv: f32,
    pub horizon_limit_degrees: f32,
    pub horizon_limit_degrees_inv: f32,
    pub horizon_ignore_sticks: f32,
    pub max_velocity: [f32; 3],
    pub in_crash_recovery_mode: bool,
    pub crash_detected_at_us: u32,
    pub crash_time_limit_us: i32,
    pub crash_time_delay_us: i32,
    pub crash_recovery_angle_deci_degrees: i32,
    pub crash_recovery_rate: f32,
    pub crash_gyro_threshold: f32,
    pub crash_dterm_threshold: f32,
    pub crash_setpoint_threshold: f32,
    pub crash_limit_yaw: f32,
    pub iterm_limit: f32,
    pub iterm_limit_yaw: f32,
    pub iterm_rotation: bool,
    pub zero_throttle_iterm_reset: bool,
    pub level_race_mode: bool,
    pub tpa_factor: f32,
    pub tpa_breakpoint: f32,
    pub tpa_multiplier: f32,
    pub tpa_low_breakpoint: f32,
    pub tpa_low_multiplier: f32,
    pub tpa_low_always: bool,
    pub use_ez_disarm: bool,
    pub landing_disarm_threshold: f32,
    pub windup_lpf: [Pt1Filter; 3],
    pub iterm_relax: u8,
    pub iterm_relax_type: u8,
    pub iterm_relax_cutoff: u8,
    pub d_max_range: [Pt2Filter; 3],
    pub d_max_lowpass: [Pt2Filter; 3],
    pub d_max_percent: [f32; 3],
    pub d_max_gyro_gain: f32,
    pub d_max_setpoint_gain: f32,
    pub dyn_lpf_filter: u8,
    pub dyn_lpf_min: u16,
    pub dyn_lpf_max: u16,
    pub dyn_lpf_curve_expo: u8,
    pub launch_control_mode: u8,
    pub launch_control_angle_limit: u8,
    pub launch_control_ki: f32,
    pub thrust_linearization: f32,
    pub ff: FfParams,
    pub angle_feedforward_pt3: [Pt3Filter; 2],
    pub attitude_filter: [Pt3Filter; 2],
    pub horizon_smoothing_pt1: Pt1Filter,
    pub horizon_delay_ms: u16,
    pub angle_yaw_setpoint: f32,
    pub angle_earth_ref: f32,
    pub angle_target: [f32; 2],
    pub axis_in_angle_mode: [bool; 3],
    pub throttle_boost: f32,
    pub throttle_lpf: Pt1Filter,
}

impl PidRuntime {
    /// C: src/main/flight/pid_init.c:390 (pidInit)
    /// `looptime_us` 0 zählt als 1 (F-005). Die Filter-Initialisierung
    /// benutzt `iterm_relax`/`iterm_relax_cutoff` direkt aus dem Profil.
    pub fn new(p: &PidProfiles, looptime_us: u32, has_acc: bool, serialrx_provider: u8) -> Self {
        let looptime = if looptime_us == 0 { 1 } else { looptime_us };
        let dt = looptime as f32 * 1e-6;
        let mut rt = Self {
            dt,
            pid_frequency: 1.0 / dt,
            iterm_relax: p.iterm_relax,
            iterm_relax_cutoff: p.iterm_relax_cutoff,
            ..Self::default()
        };
        rt.init_filters(p, has_acc);
        rt.set_config(p, has_acc, serialrx_provider);
        rt
    }

    /// C: src/main/flight/pid_init.c:136 (pidInitFilters)
    fn init_filters(&mut self, p: &PidProfiles, has_acc: bool) {
        let nyquist = ((self.pid_frequency / 2.0) * 0.95) as u32;
        let d_notch_hz: u16 = if (p.dterm_notch_hz as u32) <= nyquist {
            p.dterm_notch_hz
        } else if (p.dterm_notch_cutoff as u32) < nyquist {
            nyquist as u16
        } else {
            0
        };
        if d_notch_hz != 0 && p.dterm_notch_cutoff != 0 {
            let notch_q = filter_get_notch_q(d_notch_hz as f32, p.dterm_notch_cutoff as f32);
            for slot in self.dterm_notch.iter_mut() {
                *slot = SvfNotch::new(d_notch_hz as f32, self.dt, notch_q);
            }
            self.dterm_notch_enabled = true;
        } else {
            self.dterm_notch_enabled = false;
        }

        let mut lpf1_hz = p.dterm_lpf1_static_hz;
        if p.dterm_lpf1_dyn_min_hz != 0 {
            lpf1_hz = p.dterm_lpf1_dyn_min_hz;
        }
        for slot in self.dterm_lowpass.iter_mut() {
            *slot = AxisFilter::new(p.dterm_lpf1_type, lpf1_hz, self.dt, nyquist);
        }
        for slot in self.dterm_lowpass2.iter_mut() {
            *slot = AxisFilter::new(p.dterm_lpf2_type, p.dterm_lpf2_static_hz, self.dt, nyquist);
        }

        if p.yaw_lowpass_hz != 0 {
            self.pterm_yaw_lowpass =
                Pt1Filter::new(pt1_filter_gain(p.yaw_lowpass_hz as f32, self.dt));
        }
        self.throttle_lpf =
            Pt1Filter::new(pt1_filter_gain(p.throttle_boost_cutoff as f32, self.dt));

        if self.iterm_relax != 0 {
            let k = pt1_filter_gain(self.iterm_relax_cutoff as f32, self.dt);
            for slot in self.windup_lpf.iter_mut() {
                *slot = Pt1Filter::new(k);
            }
        }

        for slot in self.d_max_range.iter_mut() {
            *slot = Pt2Filter::new(pt2_filter_gain(D_MAX_RANGE_HZ, self.dt));
        }
        for slot in self.d_max_lowpass.iter_mut() {
            *slot = Pt2Filter::new(pt2_filter_gain(D_MAX_LOWPASS_HZ, self.dt));
        }

        if has_acc {
            let k = pt3_filter_gain(ATTITUDE_CUTOFF_HZ, self.dt);
            let angle_cutoff_hz =
                1000.0 / (2.0 * core::f32::consts::PI * p.angle_feedforward_smoothing_ms as f32);
            let k2 = pt3_filter_gain(angle_cutoff_hz, self.dt);
            self.horizon_delay_ms = p.horizon_delay_ms;
            if self.horizon_delay_ms != 0 {
                let horizon_smoothing_hz =
                    1e3 / (2.0 * core::f32::consts::PI * p.horizon_delay_ms as f32);
                self.horizon_smoothing_pt1 =
                    Pt1Filter::new(pt1_filter_gain(horizon_smoothing_hz, self.dt));
            }
            for slot in self.attitude_filter.iter_mut() {
                *slot = Pt3Filter::new(k);
            }
            for slot in self.angle_feedforward_pt3.iter_mut() {
                *slot = Pt3Filter::new(k2);
            }
            self.angle_yaw_setpoint = 0.0;
        }

        self.anti_gravity_lpf =
            Pt2Filter::new(pt2_filter_gain(p.anti_gravity_cutoff_hz as f32, self.dt));
    }

    /// C: src/main/flight/pid_init.c:404 (pidInitConfig)
    /// In-flight: nur `pidInitConfig`; Filterzustände bleiben erhalten.
    pub fn set_config(&mut self, p: &PidProfiles, has_acc: bool, serialrx_provider: u8) {
        for (axis, g) in self.gains.iter_mut().enumerate() {
            let (pp, ii, dd, ff) = coef(p, axis);
            *g = Gains {
                kp: PTERM_SCALE * pp as f32,
                ki: ITERM_SCALE * ii as f32,
                kd: DTERM_SCALE * dd as f32,
                kf: FEEDFORWARD_SCALE * (ff as f32 * 0.01),
            };
        }
        self.gains[2].ki *= 2.5;
        let (lvl_p, lvl_i, lvl_d, lvl_f) = coef(p, 3);
        self.angle_gain = lvl_p as f32 / 10.0;
        self.angle_feedforward_gain = lvl_f as f32 / 100.0;
        if has_acc {
            self.angle_earth_ref = p.angle_earth_ref as f32 / 100.0;
        }
        self.horizon_gain = (lvl_i as f32 / 100.0).min(1.0);
        self.horizon_ignore_sticks = if p.horizon_ignore_sticks != 0 {
            1.0
        } else {
            0.0
        };
        self.horizon_limit_sticks = lvl_d as f32 / 100.0;
        self.horizon_limit_sticks_inv = if lvl_d != 0 {
            1.0 / self.horizon_limit_sticks
        } else {
            1.0
        };
        self.horizon_limit_degrees = p.horizon_limit_degrees as f32;
        self.horizon_limit_degrees_inv = if p.horizon_limit_degrees != 0 {
            1.0 / self.horizon_limit_degrees
        } else {
            1.0
        };
        if has_acc {
            self.horizon_delay_ms = p.horizon_delay_ms;
        }

        self.max_velocity[0] = (p.rateAccelLimit as i32 * 100) as f32 * self.dt;
        self.max_velocity[1] = (p.rateAccelLimit as i32 * 100) as f32 * self.dt;
        self.max_velocity[2] = (p.yawRateAccelLimit as i32 * 100) as f32 * self.dt;
        self.anti_gravity_gain = p.anti_gravity_gain;
        self.crash_time_limit_us = p.crash_time as i32 * 1000;
        self.crash_time_delay_us = p.crash_delay as i32 * 1000;
        self.crash_recovery_angle_deci_degrees = p.crash_recovery_angle as i32 * 10;
        self.crash_recovery_rate = p.crash_recovery_rate as f32;
        self.crash_gyro_threshold = p.crash_gthreshold as f32;
        self.crash_dterm_threshold = p.crash_dthreshold as f32 * 1000.0;
        self.crash_setpoint_threshold = p.crash_setpoint_threshold as f32;
        self.crash_limit_yaw = p.crash_limit_yaw as f32;
        self.iterm_limit = 0.01 * p.itermWindup as f32 * p.pidSumLimit as f32;
        self.iterm_limit_yaw = 0.01 * p.itermWindup as f32 * p.pidSumLimitYaw as f32;
        self.throttle_boost = p.throttle_boost as f32 * 0.1;
        self.iterm_rotation = p.iterm_rotation != 0;

        self.anti_gravity_osd_cutoff = (self.anti_gravity_gain as f32 / 10.0) * 0.25;
        self.anti_gravity_p_gain = (p.anti_gravity_p_gain as f32 / 100.0) * ANTIGRAVITY_KP;

        self.iterm_relax = p.iterm_relax;
        self.iterm_relax_type = p.iterm_relax_type;
        self.iterm_relax_cutoff = p.iterm_relax_cutoff;

        if p.dterm_lpf1_dyn_min_hz != 0 {
            self.dyn_lpf_filter = match p.dterm_lpf1_type {
                0 => 1, // DYN_LPF_PT1
                1 => 2, // DYN_LPF_SVF
                2 => 3, // DYN_LPF_PT2
                3 => 4, // DYN_LPF_PT3
                _ => 0, // DYN_LPF_NONE
            };
        } else {
            self.dyn_lpf_filter = 0;
        }
        self.dyn_lpf_min = p.dterm_lpf1_dyn_min_hz;
        self.dyn_lpf_max = p.dterm_lpf1_dyn_max_hz;
        self.dyn_lpf_curve_expo = p.dterm_lpf1_dyn_expo;

        self.launch_control_mode = p.launchControlMode;
        self.launch_control_angle_limit = if has_acc {
            p.launchControlAngleLimit
        } else {
            0
        };
        self.launch_control_ki = ITERM_SCALE * p.launchControlGain as f32;

        self.thrust_linearization = p.thrustLinearization as f32 / 100.0;

        for axis in 0..3 {
            let d = coef(p, axis).2;
            self.d_max_percent[axis] = if d > 0 && p.d_max[axis] > d {
                p.d_max[axis] as f32 / d as f32
            } else {
                1.0
            };
        }
        let dmax_lpf_inv = 1.0 / D_MAX_LOWPASS_HZ;
        self.d_max_gyro_gain = D_MAX_GYRO_GAIN_FACTOR * p.d_max_gain as f32 * dmax_lpf_inv;
        self.d_max_setpoint_gain =
            D_MAX_SETPOINT_GAIN_FACTOR * p.d_max_advance as f32 * dmax_lpf_inv;

        self.ff.transition = p.feedforward_transition as f32 / 100.0;
        self.ff.transition_inv = if p.feedforward_transition == 0 {
            0.0
        } else {
            100.0 / p.feedforward_transition as f32
        };
        self.ff.averaging = p.feedforward_averaging;
        let scaled_smooth_factor = 0.01 * p.feedforward_smooth_factor as f32;
        let rx_dt = 1.0 / 250.0;
        self.ff.smooth_factor = (rx_dt * scaled_smooth_factor) / (1.0 - scaled_smooth_factor);
        self.ff.jitter_factor_inv =
            1.0 / rc_us_span_to_norm(1.0 + p.feedforward_jitter_factor as f32);
        self.ff.boost_factor = 0.001 * p.feedforward_boost as f32;
        self.ff.max_rate_limit = p.feedforward_max_rate_limit;
        self.ff.interpolate = serialrx_provider != 9; // SERIALRX_CRSF
        self.ff.yaw_hold_time = 0.001 * p.feedforward_yaw_hold_time as f32;
        self.ff.yaw_hold_gain = p.feedforward_yaw_hold_gain as f32;
        if p.feedforward_yaw_hold_time < 100 {
            self.ff.yaw_hold_gain *= 150.0 / (p.feedforward_yaw_hold_time as f32 + 50.0);
        }

        self.level_race_mode = p.level_race_mode != 0;
        self.tpa_breakpoint = constrainf((p.tpa_breakpoint as f32 - 1000.0) / 1000.0, 0.0, 0.99);
        self.tpa_multiplier = (p.tpa_rate as f32 / 100.0) / (1.0 - self.tpa_breakpoint);
        self.tpa_low_breakpoint =
            constrainf((p.tpa_low_breakpoint as f32 - 1000.0) / 1000.0, 0.01, 1.0);
        self.tpa_low_breakpoint = self.tpa_low_breakpoint.min(self.tpa_breakpoint);
        self.tpa_low_multiplier = p.tpa_low_rate as f32 / (100.0 * self.tpa_low_breakpoint);
        self.tpa_low_always = p.tpa_low_always != 0;
        self.use_ez_disarm = p.landing_disarm_threshold > 0;
        self.landing_disarm_threshold = p.landing_disarm_threshold as f32 * 10.0;
    }
}
