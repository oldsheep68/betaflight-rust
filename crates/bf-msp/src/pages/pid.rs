// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Regler und Knüppelkurven

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{ControlRateProfiles, PidProfiles, SystemConfig};
use bf_config::pg::Config;

use super::{i8_in, lookup, u16_in, u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h (`MSP_PID_ADVANCED`)
pub const MSP_PID_ADVANCED: u16 = 94;
/// C: msp_protocol.h (`MSP_RC_TUNING`)
pub const MSP_RC_TUNING: u16 = 111;
/// C: msp_protocol.h (`MSP_PID`)
pub const MSP_PID: u16 = 112;
/// C: msp_protocol.h (`MSP_PIDNAMES`)
pub const MSP_PIDNAMES: u16 = 117;
/// C: msp_protocol.h (`MSP_SET_PID_ADVANCED`)
pub const MSP_SET_PID_ADVANCED: u16 = 95;
/// C: msp_protocol.h (`MSP_SET_PID`)
pub const MSP_SET_PID: u16 = 202;
/// C: msp_protocol.h (`MSP_SET_RC_TUNING`)
pub const MSP_SET_RC_TUNING: u16 = 204;
/// C: msp_protocol.h (`MSP_SELECT_SETTING`)
pub const MSP_SELECT_SETTING: u16 = 210;
/// C: msp_protocol.h (`MSP_SET_RESET_CURR_PID`)
pub const MSP_SET_RESET_CURR_PID: u16 = 219;
/// C: msp_protocol.h (`MSP_COPY_PROFILE`)
pub const MSP_COPY_PROFILE: u16 = 183;

/// C: src/main/flight/pid.h:42 (`PID_GAIN_MAX`)
const PID_GAIN_MAX: u8 = 250;
/// C: src/main/flight/pid.h:43 (`F_GAIN_MAX`)
const F_GAIN_MAX: u16 = 1000;
/// C: src/main/flight/pid.h:45 (`ANGLE_LIMIT_MIN`)
const ANGLE_LIMIT_MIN: u8 = 10;
/// C: src/main/flight/pid.h:46 (`ANGLE_LIMIT_MAX`)
const ANGLE_LIMIT_MAX: u8 = 80;
/// C: src/main/flight/pid.h:47 (`ANGLE_P_GAIN_MAX`)
const ANGLE_P_GAIN_MAX: u8 = 200;
/// C: src/main/flight/pid.h:48 (`HORIZON_LEVEL_STRENGTH_MAX`)
const HORIZON_LEVEL_STRENGTH_MAX: u8 = 100;
/// C: src/main/flight/pid.h:49 (`HORIZON_LIMIT_STICKS_MIN`)
const HORIZON_LIMIT_STICKS_MIN: u8 = 10;
/// C: src/main/flight/pid.h:50 (`HORIZON_LIMIT_STICKS_MAX`)
const HORIZON_LIMIT_STICKS_MAX: u8 = 200;
/// C: src/main/flight/pid.h:68 (`ANTI_GRAVITY_GAIN_OFF`)
const ANTI_GRAVITY_GAIN_OFF: u16 = 0;
/// C: src/main/flight/pid.h:69 (`ANTI_GRAVITY_GAIN_MAX`)
const ANTI_GRAVITY_GAIN_MAX: u16 = 250;
/// C: src/main/flight/pid.h:70 (`ITERM_RELAX_CUTOFF_MIN`)
const ITERM_RELAX_CUTOFF_MIN: u8 = 1;
/// C: src/main/flight/pid.h:71 (`ITERM_RELAX_CUTOFF_MAX`)
const ITERM_RELAX_CUTOFF_MAX: u8 = 50;
/// C: src/main/flight/pid.h:72 (`RATE_ACCEL_LIMIT_MAX`)
const RATE_ACCEL_LIMIT_MAX: u16 = 500;
/// C: src/main/flight/pid.h:73 (`THROTTLE_BOOST_MAX`)
const THROTTLE_BOOST_MAX: u8 = 100;
/// C: src/main/flight/pid.h:76 (`D_MAX_GAIN_MAX`)
const D_MAX_GAIN_MAX: u8 = 100;
/// C: src/main/flight/pid.h:77 (`D_MAX_ADVANCE_MAX`)
const D_MAX_ADVANCE_MAX: u8 = 200;
/// C: src/main/flight/pid.h:78 (`THRUST_LINEARIZATION_MAX`)
const THRUST_LINEARIZATION_MAX: u8 = 150;
/// C: src/main/flight/pid.h:79 (`VBAT_SAG_COMPENSATION_MAX`)
const VBAT_SAG_COMPENSATION_MAX: u8 = 150;
/// C: src/main/flight/pid.h:80 (`DYN_IDLE_MIN_RPM_MAX`)
const DYN_IDLE_MIN_RPM_MAX: u8 = 200;
/// C: src/main/flight/pid.h:81 (`FEEDFORWARD_TRANSITION_MAX`)
const FEEDFORWARD_TRANSITION_MAX: u8 = 100;
/// C: src/main/flight/pid.h:82 (`FEEDFORWARD_SMOOTH_FACTOR_MAX`)
const FEEDFORWARD_SMOOTH_FACTOR_MAX: u8 = 95;
/// C: src/main/flight/pid.h:83 (`FEEDFORWARD_JITTER_FACTOR_MAX`)
const FEEDFORWARD_JITTER_FACTOR_MAX: u8 = 20;
/// C: src/main/flight/pid.h:84 (`FEEDFORWARD_BOOST_MAX`)
const FEEDFORWARD_BOOST_MAX: u8 = 50;
/// C: src/main/flight/pid.h:85 (`FEEDFORWARD_MAX_RATE_LIMIT_MAX`)
const FEEDFORWARD_MAX_RATE_LIMIT_MAX: u8 = 200;
/// C: src/main/flight/pid.h:98 (`TPA_MAX`)
const TPA_MAX: u8 = 100;
/// C: src/main/drivers/motor_types.h:28 (`MOTOR_OUTPUT_LIMIT_PERCENT_MIN`)
const MOTOR_OUTPUT_LIMIT_PERCENT_MIN: u8 = 1;
/// C: src/main/drivers/motor_types.h:29 (`MOTOR_OUTPUT_LIMIT_PERCENT_MAX`)
const MOTOR_OUTPUT_LIMIT_PERCENT_MAX: u8 = 100;
/// C: src/main/sensors/battery.h:47 (`AUTO_PROFILE_CELL_COUNT_CHANGE`)
const AUTO_PROFILE_CELL_COUNT_CHANGE: i8 = -1;
/// C: src/main/sensors/battery.h:41 (`MAX_AUTO_DETECT_CELL_COUNT`)
const MAX_AUTO_DETECT_CELL_COUNT: i8 = 8;
/// C: src/main/fc/rc_controls.h:76 (`CONTROL_RATE_CONFIG_RC_EXPO_MAX`)
const CONTROL_RATE_CONFIG_RC_EXPO_MAX: u8 = 100;
/// C: src/main/fc/rc_controls.h:86 (`CONTROL_RATE_CONFIG_THR_MID_MAX`)
const CONTROL_RATE_CONFIG_THR_MID_MAX: u8 = 100;
/// C: src/main/fc/rc_controls.h:87 (`CONTROL_RATE_CONFIG_THR_EXPO_MAX`)
const CONTROL_RATE_CONFIG_THR_EXPO_MAX: u8 = 100;
/// C: src/main/fc/rc_controls.h:88 (`CONTROL_RATE_CONFIG_THR_HOVER_MAX`)
const CONTROL_RATE_CONFIG_THR_HOVER_MAX: u8 = 100;
/// C: src/main/fc/rc_controls.h:90 (`CONTROL_RATE_CONFIG_THROTTLE_LIMIT_PERCENT_MIN`)
const CONTROL_RATE_CONFIG_THROTTLE_LIMIT_PERCENT_MIN: u8 = 25;
/// C: src/main/fc/rc_controls.h:91 (`CONTROL_RATE_CONFIG_THROTTLE_LIMIT_PERCENT_MAX`)
const CONTROL_RATE_CONFIG_THROTTLE_LIMIT_PERCENT_MAX: u8 = 100;
/// C: src/main/fc/rc_controls.h:93 (`CONTROL_RATE_CONFIG_RC_RATES_MIN`)
const CONTROL_RATE_CONFIG_RC_RATES_MIN: u8 = 1;
/// C: src/main/fc/rc_controls.h:96 (`CONTROL_RATE_CONFIG_RATE_LIMIT_MIN`)
const CONTROL_RATE_CONFIG_RATE_LIMIT_MIN: u16 = 200;
/// C: src/main/fc/rc_controls.h:97 (`CONTROL_RATE_CONFIG_RATE_LIMIT_MAX`)
const CONTROL_RATE_CONFIG_RATE_LIMIT_MAX: u16 = 1998;
/// C: src/main/target/common_pre.h:377 (`PID_PROFILE_COUNT`)
const PID_PROFILE_COUNT: u8 = 4;
/// C: src/main/target/common_pre.h:379 (`CONTROL_RATE_PROFILE_COUNT`)
const CONTROL_RATE_PROFILE_COUNT: u8 = 4;
/// C: src/main/target/common_pre.h:381 (`BATTERY_PROFILE_COUNT`)
const BATTERY_PROFILE_COUNT: u8 = 3;
/// C: src/main/msp/msp.c:214 (`RATEPROFILE_MASK`)
const RATEPROFILE_MASK: u8 = 1 << 7;
/// C: src/main/msp/msp.c:215 (`BATTERYPROFILE_MASK`)
const BATTERYPROFILE_MASK: u8 = 1 << 6;
/// C: src/main/flight/pid.h:147 (`PID_ITEM_COUNT`)
const PID_ITEM_COUNT: usize = 5;
/// C: src/main/flight/pid.h:142 (`PID_ROLL`)
const PID_ROLL: usize = 0;
/// C: src/main/flight/pid.h:143 (`PID_PITCH`)
const PID_PITCH: usize = 1;
/// C: src/main/flight/pid.h:144 (`PID_YAW`)
const PID_YAW: usize = 2;
/// C: src/main/flight/pid.h:145 (`PID_LEVEL`)
const PID_LEVEL: usize = 3;
/// C: src/main/common/axis.h:35 (`FD_ROLL`)
const FD_ROLL: usize = 0;
/// C: src/main/common/axis.h:36 (`FD_PITCH`)
const FD_PITCH: usize = 1;
/// C: src/main/common/axis.h:37 (`FD_YAW`)
const FD_YAW: usize = 2;
/// C: src/main/flight/pid.c:75 (`pidNames`)
const PID_NAMES: &[u8] = b"ROLL;PITCH;YAW;LEVEL;MAG;";

/// Lookup-Tabellen-Nummern aus `bf_config::gen_cli::CLI_VALUES` (`Mode::Lookup { table }`).
/// C: `TABLE_RATES_TYPE` (settings.h:107)
const TABLE_RATES_TYPE: usize = 39;
/// C: `TABLE_ITERM_RELAX` (settings.h:119)
const TABLE_ITERM_RELAX: usize = 44;
/// C: `TABLE_ITERM_RELAX_TYPE` (settings.h:120)
const TABLE_ITERM_RELAX_TYPE: usize = 45;
/// C: `TABLE_TPA_MODE` (settings.h:137)
const TABLE_TPA_MODE: usize = 50;
/// C: `TABLE_FEEDFORWARD_AVERAGING` (settings.h:146)
const TABLE_FEEDFORWARD_AVERAGING: usize = 57;

/// P/I/D eines PID-Eintrags zurueckgeben. C: `currentPidProfile->pid[i]` (pid.h:223)
fn pid_pids(p: &PidProfiles, i: usize) -> (u8, u8, u8) {
    match i {
        PID_ROLL => (p.pid_0_P, p.pid_0_I, p.pid_0_D),
        PID_PITCH => (p.pid_1_P, p.pid_1_I, p.pid_1_D),
        PID_YAW => (p.pid_2_P, p.pid_2_I, p.pid_2_D),
        PID_LEVEL => (p.pid_3_P, p.pid_3_I, p.pid_3_D),
        _ => (p.pid_4_P, p.pid_4_I, p.pid_4_D),
    }
}

/// P/I/D eines PID-Eintrags veraendern. C: `currentPidProfile->pid[i]` (pid.h:223)
fn pid_pids_mut(p: &mut PidProfiles, i: usize) -> (&mut u8, &mut u8, &mut u8) {
    match i {
        PID_ROLL => (&mut p.pid_0_P, &mut p.pid_0_I, &mut p.pid_0_D),
        PID_PITCH => (&mut p.pid_1_P, &mut p.pid_1_I, &mut p.pid_1_D),
        PID_YAW => (&mut p.pid_2_P, &mut p.pid_2_I, &mut p.pid_2_D),
        PID_LEVEL => (&mut p.pid_3_P, &mut p.pid_3_I, &mut p.pid_3_D),
        _ => (&mut p.pid_4_P, &mut p.pid_4_I, &mut p.pid_4_D),
    }
}

/// F-Wert eines PID-Eintrags. C: `currentPidProfile->pid[i].F` (pid.h:223)
fn pid_f(p: &PidProfiles, i: usize) -> u16 {
    match i {
        PID_ROLL => p.pid_0_F,
        PID_PITCH => p.pid_1_F,
        PID_YAW => p.pid_2_F,
        _ => p.pid_0_F,
    }
}

/// F-Wert eines PID-Eintrags veraendern. C: `currentPidProfile->pid[i].F` (pid.h:223)
fn pid_f_mut(p: &mut PidProfiles, i: usize) -> &mut u16 {
    match i {
        PID_ROLL => &mut p.pid_0_F,
        PID_PITCH => &mut p.pid_1_F,
        PID_YAW => &mut p.pid_2_F,
        _ => &mut p.pid_0_F,
    }
}

/// C: `mspProcessOutCommand` (msp.c:1479-1523, 2077-2179)
pub fn reply(
    cmd: u16,
    _r: &mut Reader,
    _live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    let system = cfg.get::<SystemConfig>();
    let pid = cfg.get_at::<PidProfiles>(system.pidProfileIndex as usize);
    let rate = cfg.get_at::<ControlRateProfiles>(system.activeRateProfile as usize);

    match cmd {
        MSP_PID => {
            // C: msp.c:1511-1517
            for i in 0..PID_ITEM_COUNT {
                let (p, i_val, d) = pid_pids(pid, i);
                w.u8(p);
                w.u8(i_val);
                w.u8(d);
            }
        }
        MSP_PIDNAMES => {
            // C: msp.c:1519-1523, pidNames aus pid.c:75
            w.data(PID_NAMES);
        }
        MSP_PID_ADVANCED => {
            // C: msp.c:2077-2179
            w.u16(0);
            w.u16(0);
            w.u16(0); // was pidProfile.yaw_p_limit
            w.u8(0); // reserved
            w.u8(0); // was vbatPidCompensation
            w.u8(pid.feedforward_transition); // USE_FEEDFORWARD
            w.u8(0); // was low byte of dtermSetpointWeight
            w.u8(0); // reserved
            w.u8(0); // reserved
            w.u8(0); // reserved
            w.u16(pid.rateAccelLimit);
            w.u16(pid.yawRateAccelLimit);
            w.u8(pid.angle_limit);
            w.u8(0); // was pidProfile.levelSensitivity
            w.u16(0); // was itermThrottleThreshold
            w.u16(pid.anti_gravity_gain as u16);
            w.u16(0); // was dtermSetpointWeight
            w.u8(pid.iterm_rotation);
            w.u8(0); // was smart_feedforward
            w.u8(pid.iterm_relax); // USE_ITERM_RELAX
            w.u8(pid.iterm_relax_type); // USE_ITERM_RELAX
            w.u8(0); // was abs_control_gain
            w.u8(pid.throttle_boost); // USE_THROTTLE_BOOST
            w.u8(0); // USE_ACRO_TRAINER nicht definiert
            w.u16(pid_f(pid, PID_ROLL));
            w.u16(pid_f(pid, PID_PITCH));
            w.u16(pid_f(pid, PID_YAW));
            w.u8(0); // was antiGravityMode
                     // USE_D_MAX
            if let Some(v) = pid.d_max.get(PID_ROLL) {
                w.u8(*v);
            }
            if let Some(v) = pid.d_max.get(PID_PITCH) {
                w.u8(*v);
            }
            if let Some(v) = pid.d_max.get(PID_YAW) {
                w.u8(*v);
            }
            w.u8(pid.d_max_gain);
            w.u8(pid.d_max_advance);
            w.u8(0); // was use_integrated_yaw
            w.u8(0); // was integrated_yaw_relax
            w.u8(pid.iterm_relax_cutoff); // USE_ITERM_RELAX, API 1.42
                                          // API 1.43
            w.u8(pid.motor_output_limit);
            w.u8(pid.auto_profile_cell_count as u8);
            w.u8(pid.dyn_idle_min_rpm); // USE_DYN_IDLE
                                        // API 1.44, USE_FEEDFORWARD
            w.u8(pid.feedforward_averaging);
            w.u8(pid.feedforward_smooth_factor);
            w.u8(pid.feedforward_boost);
            w.u8(pid.feedforward_max_rate_limit);
            w.u8(pid.feedforward_jitter_factor);
            w.u8(pid.vbat_sag_compensation); // USE_BATTERY_VOLTAGE_SAG_COMPENSATION
            w.u8(pid.thrustLinearization); // USE_THRUST_LINEARIZATION
            w.u8(pid.tpa_mode);
            w.u8(pid.tpa_rate);
            w.u16(pid.tpa_breakpoint);
        }
        MSP_RC_TUNING => {
            // C: msp.c:1479-1509
            if let Some(v) = rate.rcRates.get(FD_ROLL) {
                w.u8(*v);
            }
            if let Some(v) = rate.rcExpo.get(FD_ROLL) {
                w.u8(*v);
            }
            for i in 0..3 {
                if let Some(v) = rate.rates.get(i) {
                    w.u8(*v);
                }
            }
            w.u8(0); // was tpa_rate
            w.u8(rate.thrMid8);
            w.u8(rate.thrExpo8);
            w.u16(0); // was tpa_breakpoint
            if let Some(v) = rate.rcExpo.get(FD_YAW) {
                w.u8(*v);
            }
            if let Some(v) = rate.rcRates.get(FD_YAW) {
                w.u8(*v);
            }
            if let Some(v) = rate.rcRates.get(FD_PITCH) {
                w.u8(*v);
            }
            if let Some(v) = rate.rcExpo.get(FD_PITCH) {
                w.u8(*v);
            }
            // added in 1.41
            w.u8(rate.throttle_limit_type);
            w.u8(rate.throttle_limit_percent);
            // added in 1.42
            if let Some(v) = rate.rate_limit.get(FD_ROLL) {
                w.u16(*v);
            }
            if let Some(v) = rate.rate_limit.get(FD_PITCH) {
                w.u16(*v);
            }
            if let Some(v) = rate.rate_limit.get(FD_YAW) {
                w.u16(*v);
            }
            // added in 1.43
            w.u8(rate.rates_type);
            // added in 1.47
            w.u8(rate.thrHover8);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand` (msp.c:3063-3098, 3137-3153, 3215-3281, 3452-3454, 3645-3779)
pub fn set(cmd: u16, r: &mut Reader, live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_PID => {
            // C: msp.c:3137-3153
            let index = cfg.get::<SystemConfig>().pidProfileIndex as usize;
            let pid = cfg.get_at_mut::<PidProfiles>(index);
            for i in 0..PID_ITEM_COUNT {
                let p_gain = r.u8();
                let i_gain = r.u8();
                let d_gain = r.u8();
                let (p, i_val, d) = pid_pids_mut(pid, i);
                if i == PID_LEVEL {
                    *p = p_gain.min(ANGLE_P_GAIN_MAX);
                    *i_val = i_gain.min(HORIZON_LEVEL_STRENGTH_MAX);
                    *d = d_gain.clamp(HORIZON_LIMIT_STICKS_MIN, HORIZON_LIMIT_STICKS_MAX);
                } else {
                    *p = p_gain.min(PID_GAIN_MAX);
                    *i_val = i_gain.min(PID_GAIN_MAX);
                    *d = d_gain.min(PID_GAIN_MAX);
                }
            }
            // pidInitConfig entfaellt (nur Laufzeit-Neuberechnung)
        }
        MSP_SET_PID_ADVANCED => return Some(set_pid_advanced(r, cfg)),
        MSP_SET_RC_TUNING => return Some(set_rc_tuning(r, cfg)),
        MSP_SET_RESET_CURR_PID => {
            // C: msp.c:3452-3454, resetPidProfile (pid.c:131)
            let index = cfg.get::<SystemConfig>().pidProfileIndex as usize;
            if let Some(default) = cfg.default_at::<PidProfiles>(index) {
                *cfg.get_at_mut::<PidProfiles>(index) = default;
            }
        }
        MSP_SELECT_SETTING => {
            // C: msp.c:3063-3086
            let value = r.u8();
            if value & BATTERYPROFILE_MASK != 0 {
                let mut v = value & !BATTERYPROFILE_MASK;
                if v >= BATTERY_PROFILE_COUNT {
                    v = 0;
                }
                // changeBatteryProfile: nur systemConfig.activeBatteryProfile setzen
                if v < BATTERY_PROFILE_COUNT {
                    cfg.get_mut::<SystemConfig>().activeBatteryProfile = v;
                }
            } else if (value & RATEPROFILE_MASK) == 0 {
                if !live.armed {
                    let mut v = value;
                    if v >= PID_PROFILE_COUNT {
                        v = 0;
                    }
                    // changePidProfile: nur systemConfig.pidProfileIndex setzen
                    if v < PID_PROFILE_COUNT {
                        cfg.get_mut::<SystemConfig>().pidProfileIndex = v;
                    }
                }
            } else {
                let mut v = value & !RATEPROFILE_MASK;
                if v >= CONTROL_RATE_PROFILE_COUNT {
                    v = 0;
                }
                // changeControlRateProfile: nur systemConfig.activeRateProfile setzen
                if v < CONTROL_RATE_PROFILE_COUNT {
                    cfg.get_mut::<SystemConfig>().activeRateProfile = v;
                }
            }
        }
        MSP_COPY_PROFILE => {
            // C: msp.c:3088-3098
            let value = r.u8(); // 0 = pid profile, 1 = control rate profile
            let dst = r.u8();
            let src = r.u8();
            if value == 0 {
                // pidCopyProfile (pid_init.c:583)
                if dst < PID_PROFILE_COUNT && src < PID_PROFILE_COUNT && dst != src {
                    let src_profile = *cfg.get_at::<PidProfiles>(src as usize);
                    *cfg.get_at_mut::<PidProfiles>(dst as usize) = src_profile;
                }
            } else if value == 1 {
                // copyControlRateProfile (controlrate_profile.c:93)
                if dst < CONTROL_RATE_PROFILE_COUNT
                    && src < CONTROL_RATE_PROFILE_COUNT
                    && dst != src
                {
                    let src_profile = *cfg.get_at::<ControlRateProfiles>(src as usize);
                    *cfg.get_at_mut::<ControlRateProfiles>(dst as usize) = src_profile;
                }
            }
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `MSP_SET_PID_ADVANCED` (msp.c:3645-3779)
fn set_pid_advanced(r: &mut Reader, cfg: &mut Config) -> MspResult {
    let index = cfg.get::<SystemConfig>().pidProfileIndex as usize;
    let pid = cfg.get_at_mut::<PidProfiles>(index);

    r.u16();
    r.u16();
    r.u16(); // was pidProfile.yaw_p_limit
    r.u8(); // reserved
    r.u8(); // was vbatPidCompensation
            // USE_FEEDFORWARD
    pid.feedforward_transition = u8_in(r, 0, FEEDFORWARD_TRANSITION_MAX);
    r.u8(); // was low byte of dtermSetpointWeight
    r.u8(); // reserved
    r.u8(); // reserved
    r.u8(); // reserved
    pid.rateAccelLimit = u16_in(r, 0, RATE_ACCEL_LIMIT_MAX);
    pid.yawRateAccelLimit = u16_in(r, 0, RATE_ACCEL_LIMIT_MAX);
    if r.remaining() >= 2 {
        pid.angle_limit = u8_in(r, ANGLE_LIMIT_MIN, ANGLE_LIMIT_MAX);
        r.u8(); // was pidProfile.levelSensitivity
    }
    if r.remaining() >= 4 {
        r.u16(); // was itermThrottleThreshold
        pid.anti_gravity_gain = u16_in(r, ANTI_GRAVITY_GAIN_OFF, ANTI_GRAVITY_GAIN_MAX) as u8;
    }
    if r.remaining() >= 2 {
        r.u16(); // was dtermSetpointWeight
    }
    if r.remaining() >= 14 {
        // Added in MSP API 1.40
        pid.iterm_rotation = u8::from(r.u8() != 0);
        r.u8(); // was smart_feedforward
                // USE_ITERM_RELAX
        pid.iterm_relax = lookup(r, TABLE_ITERM_RELAX);
        pid.iterm_relax_type = lookup(r, TABLE_ITERM_RELAX_TYPE);
        r.u8(); // was abs_control_gain
                // USE_THROTTLE_BOOST
        pid.throttle_boost = u8_in(r, 0, THROTTLE_BOOST_MAX);
        // USE_ACRO_TRAINER nicht definiert: nur lesen
        r.u8();
        // PID controller feedforward terms
        *pid_f_mut(pid, PID_ROLL) = u16_in(r, 0, F_GAIN_MAX);
        *pid_f_mut(pid, PID_PITCH) = u16_in(r, 0, F_GAIN_MAX);
        *pid_f_mut(pid, PID_YAW) = u16_in(r, 0, F_GAIN_MAX);
        r.u8(); // was antiGravityMode
    }
    if r.remaining() >= 7 {
        // Added in MSP API 1.41, USE_D_MAX
        if let Some(v) = pid.d_max.get_mut(PID_ROLL) {
            *v = u8_in(r, 0, PID_GAIN_MAX);
        }
        if let Some(v) = pid.d_max.get_mut(PID_PITCH) {
            *v = u8_in(r, 0, PID_GAIN_MAX);
        }
        if let Some(v) = pid.d_max.get_mut(PID_YAW) {
            *v = u8_in(r, 0, PID_GAIN_MAX);
        }
        pid.d_max_gain = u8_in(r, 0, D_MAX_GAIN_MAX);
        pid.d_max_advance = u8_in(r, 0, D_MAX_ADVANCE_MAX);
        r.u8(); // was use_integrated_yaw
        r.u8(); // was integrated_yaw_relax
    }
    if r.remaining() >= 1 {
        // Added in MSP API 1.42, USE_ITERM_RELAX
        pid.iterm_relax_cutoff = u8_in(r, ITERM_RELAX_CUTOFF_MIN, ITERM_RELAX_CUTOFF_MAX);
    }
    if r.remaining() >= 3 {
        // Added in MSP API 1.43
        pid.motor_output_limit = u8_in(
            r,
            MOTOR_OUTPUT_LIMIT_PERCENT_MIN,
            MOTOR_OUTPUT_LIMIT_PERCENT_MAX,
        );
        pid.auto_profile_cell_count = i8_in(
            r,
            AUTO_PROFILE_CELL_COUNT_CHANGE,
            MAX_AUTO_DETECT_CELL_COUNT,
        );
        // USE_DYN_IDLE
        pid.dyn_idle_min_rpm = u8_in(r, 0, DYN_IDLE_MIN_RPM_MAX);
    }
    if r.remaining() >= 7 {
        // Added in MSP API 1.44, USE_FEEDFORWARD
        let averaging = r.u8();
        let count = bf_config::gen_cli::LOOKUP
            .get(TABLE_FEEDFORWARD_AVERAGING)
            .map_or(0, |t| t.len());
        if averaging as usize >= count {
            return MspResult::Error;
        }
        pid.feedforward_averaging = averaging;
        pid.feedforward_smooth_factor = u8_in(r, 0, FEEDFORWARD_SMOOTH_FACTOR_MAX);
        pid.feedforward_boost = u8_in(r, 0, FEEDFORWARD_BOOST_MAX);
        pid.feedforward_max_rate_limit = u8_in(r, 0, FEEDFORWARD_MAX_RATE_LIMIT_MAX);
        pid.feedforward_jitter_factor = u8_in(r, 0, FEEDFORWARD_JITTER_FACTOR_MAX);
        // USE_BATTERY_VOLTAGE_SAG_COMPENSATION
        pid.vbat_sag_compensation = u8_in(r, 0, VBAT_SAG_COMPENSATION_MAX);
        // USE_THRUST_LINEARIZATION
        pid.thrustLinearization = u8_in(r, 0, THRUST_LINEARIZATION_MAX);
    }
    if r.remaining() >= 4 {
        // Added in API 1.45
        pid.tpa_mode = lookup(r, TABLE_TPA_MODE);
        pid.tpa_rate = u8_in(r, 0, TPA_MAX);
        pid.tpa_breakpoint = r.u16();
    }
    // pidInitConfig, initEscEndpoints, mixerInitProfile entfallen (nur Laufzeit)
    MspResult::Ack
}

/// C: `MSP_SET_RC_TUNING` (msp.c:3215-3281)
fn set_rc_tuning(r: &mut Reader, cfg: &mut Config) -> MspResult {
    if r.remaining() < 10 {
        return MspResult::Error;
    }
    let index = cfg.get::<SystemConfig>().activeRateProfile as usize;
    let rate = cfg.get_at_mut::<ControlRateProfiles>(index);

    let value = u8_in(r, CONTROL_RATE_CONFIG_RC_RATES_MIN, u8::MAX);
    if rate.rcRates.get(FD_PITCH) == rate.rcRates.get(FD_ROLL) {
        if let Some(v) = rate.rcRates.get_mut(FD_PITCH) {
            *v = value;
        }
    }
    if let Some(v) = rate.rcRates.get_mut(FD_ROLL) {
        *v = value;
    }

    let value = u8_in(r, 0, CONTROL_RATE_CONFIG_RC_EXPO_MAX);
    if rate.rcExpo.get(FD_PITCH) == rate.rcExpo.get(FD_ROLL) {
        if let Some(v) = rate.rcExpo.get_mut(FD_PITCH) {
            *v = value;
        }
    }
    if let Some(v) = rate.rcExpo.get_mut(FD_ROLL) {
        *v = value;
    }

    for i in 0..3 {
        let v = r.u8();
        if let Some(slot) = rate.rates.get_mut(i) {
            *slot = v;
        }
    }

    r.u8(); // tpa_rate is moved to PID profile
    rate.thrMid8 = u8_in(r, 0, CONTROL_RATE_CONFIG_THR_MID_MAX);
    rate.thrExpo8 = u8_in(r, 0, CONTROL_RATE_CONFIG_THR_EXPO_MAX);
    r.u16(); // tpa_breakpoint is moved to PID profile

    if r.remaining() >= 1 {
        if let Some(v) = rate.rcExpo.get_mut(FD_YAW) {
            *v = u8_in(r, 0, CONTROL_RATE_CONFIG_RC_EXPO_MAX);
        }
    }
    if r.remaining() >= 1 {
        if let Some(v) = rate.rcRates.get_mut(FD_YAW) {
            *v = u8_in(r, CONTROL_RATE_CONFIG_RC_RATES_MIN, u8::MAX);
        }
    }
    if r.remaining() >= 1 {
        if let Some(v) = rate.rcRates.get_mut(FD_PITCH) {
            *v = u8_in(r, CONTROL_RATE_CONFIG_RC_RATES_MIN, u8::MAX);
        }
    }
    if r.remaining() >= 1 {
        if let Some(v) = rate.rcExpo.get_mut(FD_PITCH) {
            *v = u8_in(r, 0, CONTROL_RATE_CONFIG_RC_EXPO_MAX);
        }
    }
    // version 1.41
    if r.remaining() >= 2 {
        rate.throttle_limit_type = r.u8();
        rate.throttle_limit_percent = u8_in(
            r,
            CONTROL_RATE_CONFIG_THROTTLE_LIMIT_PERCENT_MIN,
            CONTROL_RATE_CONFIG_THROTTLE_LIMIT_PERCENT_MAX,
        );
    }
    // version 1.42
    if r.remaining() >= 6 {
        if let Some(v) = rate.rate_limit.get_mut(FD_ROLL) {
            *v = u16_in(
                r,
                CONTROL_RATE_CONFIG_RATE_LIMIT_MIN,
                CONTROL_RATE_CONFIG_RATE_LIMIT_MAX,
            );
        }
        if let Some(v) = rate.rate_limit.get_mut(FD_PITCH) {
            *v = u16_in(
                r,
                CONTROL_RATE_CONFIG_RATE_LIMIT_MIN,
                CONTROL_RATE_CONFIG_RATE_LIMIT_MAX,
            );
        }
        if let Some(v) = rate.rate_limit.get_mut(FD_YAW) {
            *v = u16_in(
                r,
                CONTROL_RATE_CONFIG_RATE_LIMIT_MIN,
                CONTROL_RATE_CONFIG_RATE_LIMIT_MAX,
            );
        }
    }
    // version 1.43
    if r.remaining() >= 1 {
        rate.rates_type = lookup(r, TABLE_RATES_TYPE);
    }
    // version 1.47
    if r.remaining() >= 1 {
        rate.thrHover8 = u8_in(r, 0, CONTROL_RATE_CONFIG_THR_HOVER_MAX);
    }
    // initRcProcessing entfaellt (nur Laufzeit-Neuberechnung)
    MspResult::Ack
}
