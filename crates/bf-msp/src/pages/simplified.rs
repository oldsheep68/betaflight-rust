// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Schieberegler für Regler und Filter

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{GyroConfig, PidProfiles, SystemConfig};
use bf_config::pg::Config;
use bf_config::simplified;

use super::{lookup, u16_in, u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h (`MSP_SIMPLIFIED_TUNING`)
pub const MSP_SIMPLIFIED_TUNING: u16 = 140;
/// C: msp_protocol.h (`MSP_SET_SIMPLIFIED_TUNING`)
pub const MSP_SET_SIMPLIFIED_TUNING: u16 = 141;
/// C: msp_protocol.h (`MSP_CALCULATE_SIMPLIFIED_PID`)
pub const MSP_CALCULATE_SIMPLIFIED_PID: u16 = 142;
/// C: msp_protocol.h (`MSP_CALCULATE_SIMPLIFIED_GYRO`)
pub const MSP_CALCULATE_SIMPLIFIED_GYRO: u16 = 143;
/// C: msp_protocol.h (`MSP_CALCULATE_SIMPLIFIED_DTERM`)
pub const MSP_CALCULATE_SIMPLIFIED_DTERM: u16 = 144;
/// C: msp_protocol.h (`MSP_VALIDATE_SIMPLIFIED_TUNING`)
pub const MSP_VALIDATE_SIMPLIFIED_TUNING: u16 = 145;

/// C: src/main/sensors/gyro.h:40 (`LPF_MAX_HZ`)
const LPF_MAX_HZ: i32 = 1000;
/// C: src/main/sensors/gyro.h:41 (`DYN_LPF_MAX_HZ`)
const DYN_LPF_MAX_HZ: i32 = 1000;
/// C: src/main/config/simplified_tuning.h:27 (`SIMPLIFIED_TUNING_FILTERS_MIN`)
const SIMPLIFIED_TUNING_FILTERS_MIN: u8 = 10;
/// C: src/main/config/simplified_tuning.h:28 (`SIMPLIFIED_TUNING_MAX`)
const SIMPLIFIED_TUNING_MAX: u8 = 200;
/// C: src/main/common/axis.h:35 (`FD_ROLL`)
const FD_ROLL: usize = 0;
/// C: src/main/common/axis.h:36 (`FD_PITCH`)
const FD_PITCH: usize = 1;
/// C: src/main/common/axis.h:37 (`FD_YAW`)
const FD_YAW: usize = 2;
/// C: src/main/common/axis.h:31 (`XYZ_AXIS_COUNT`)
const XYZ_AXIS_COUNT: usize = 3;
/// C: `TABLE_SIMPLIFIED_TUNING_PIDS_MODE` aus gen_cli.rs (`Mode::Lookup { table: 64 }`)
const TABLE_SIMPLIFIED_TUNING_PIDS_MODE: usize = 64;

/// P/I/D eines PID-Eintrags. C: `pidProfile->pid[i]` (pid.h:223)
fn pid_pids(p: &PidProfiles, i: usize) -> (u8, u8, u8) {
    match i {
        FD_ROLL => (p.pid_0_P, p.pid_0_I, p.pid_0_D),
        FD_PITCH => (p.pid_1_P, p.pid_1_I, p.pid_1_D),
        FD_YAW => (p.pid_2_P, p.pid_2_I, p.pid_2_D),
        _ => (p.pid_0_P, p.pid_0_I, p.pid_0_D),
    }
}

/// F-Wert eines PID-Eintrags. C: `pidProfile->pid[i].F` (pid.h:223)
fn pid_f(p: &PidProfiles, i: usize) -> u16 {
    match i {
        FD_ROLL => p.pid_0_F,
        FD_PITCH => p.pid_1_F,
        FD_YAW => p.pid_2_F,
        _ => p.pid_0_F,
    }
}

/// C: `readSimplifiedPids` (msp.c:2392-2408)
fn read_simplified_pids(r: &mut Reader, p: &mut PidProfiles) {
    p.simplified_pids_mode = lookup(r, TABLE_SIMPLIFIED_TUNING_PIDS_MODE);
    p.simplified_master_multiplier = r.u8();
    p.simplified_roll_pitch_ratio = r.u8();
    p.simplified_i_gain = r.u8();
    p.simplified_d_gain = r.u8();
    p.simplified_pi_gain = r.u8();
    p.simplified_d_max_gain = r.u8(); // USE_D_MAX
    p.simplified_feedforward_gain = r.u8();
    p.simplified_pitch_pi_gain = r.u8();
    r.u32(); // reserved for future use
    r.u32(); // reserved for future use
}

/// C: `writeSimplifiedPids` (msp.c:2411-2427)
fn write_simplified_pids(w: &mut Writer, p: &PidProfiles) {
    w.u8(p.simplified_pids_mode);
    w.u8(p.simplified_master_multiplier);
    w.u8(p.simplified_roll_pitch_ratio);
    w.u8(p.simplified_i_gain);
    w.u8(p.simplified_d_gain);
    w.u8(p.simplified_pi_gain);
    w.u8(p.simplified_d_max_gain); // USE_D_MAX
    w.u8(p.simplified_feedforward_gain);
    w.u8(p.simplified_pitch_pi_gain);
    w.u32(0); // reserved for future use
    w.u32(0); // reserved for future use
}

/// C: `readSimplifiedDtermFilters` (msp.c:2430-2447)
fn read_simplified_dterm_filters(r: &mut Reader, p: &mut PidProfiles) {
    p.simplified_dterm_filter = r.u8();
    p.simplified_dterm_filter_multiplier =
        u8_in(r, SIMPLIFIED_TUNING_FILTERS_MIN, SIMPLIFIED_TUNING_MAX);
    p.dterm_lpf1_static_hz = u16_in(r, 0, LPF_MAX_HZ as u16);
    p.dterm_lpf2_static_hz = u16_in(r, 0, LPF_MAX_HZ as u16);
    p.dterm_lpf1_dyn_min_hz = u16_in(r, 0, DYN_LPF_MAX_HZ as u16); // USE_DYN_LPF
    p.dterm_lpf1_dyn_max_hz = u16_in(r, 0, DYN_LPF_MAX_HZ as u16); // USE_DYN_LPF
    r.u32(); // reserved for future use
    r.u32(); // reserved for future use
}

/// C: `writeSimplifiedDtermFilters` (msp.c:2450-2467)
fn write_simplified_dterm_filters(w: &mut Writer, p: &PidProfiles) {
    w.u8(p.simplified_dterm_filter);
    w.u8(p.simplified_dterm_filter_multiplier);
    w.u16(p.dterm_lpf1_static_hz);
    w.u16(p.dterm_lpf2_static_hz);
    w.u16(p.dterm_lpf1_dyn_min_hz); // USE_DYN_LPF
    w.u16(p.dterm_lpf1_dyn_max_hz); // USE_DYN_LPF
    w.u32(0); // reserved for future use
    w.u32(0); // reserved for future use
}

/// C: `readSimplifiedGyroFilters` (msp.c:2470-2487)
fn read_simplified_gyro_filters(r: &mut Reader, g: &mut GyroConfig) {
    g.simplified_gyro_filter = r.u8();
    g.simplified_gyro_filter_multiplier =
        u8_in(r, SIMPLIFIED_TUNING_FILTERS_MIN, SIMPLIFIED_TUNING_MAX);
    g.gyro_lpf1_static_hz = u16_in(r, 0, LPF_MAX_HZ as u16);
    g.gyro_lpf2_static_hz = u16_in(r, 0, LPF_MAX_HZ as u16);
    g.gyro_lpf1_dyn_min_hz = u16_in(r, 0, DYN_LPF_MAX_HZ as u16); // USE_DYN_LPF
    g.gyro_lpf1_dyn_max_hz = u16_in(r, 0, DYN_LPF_MAX_HZ as u16); // USE_DYN_LPF
    r.u32(); // reserved for future use
    r.u32(); // reserved for future use
}

/// C: `writeSimplifiedGyroFilters` (msp.c:2490-2507)
fn write_simplified_gyro_filters(w: &mut Writer, g: &GyroConfig) {
    w.u8(g.simplified_gyro_filter);
    w.u8(g.simplified_gyro_filter_multiplier);
    w.u16(g.gyro_lpf1_static_hz);
    w.u16(g.gyro_lpf2_static_hz);
    w.u16(g.gyro_lpf1_dyn_min_hz); // USE_DYN_LPF
    w.u16(g.gyro_lpf1_dyn_max_hz); // USE_DYN_LPF
    w.u32(0); // reserved for future use
    w.u32(0); // reserved for future use
}

/// C: `writePidfs` (msp.c:2510-2518)
fn write_pidfs(w: &mut Writer, p: &PidProfiles) {
    for i in 0..XYZ_AXIS_COUNT {
        let (p_val, i_val, d_val) = pid_pids(p, i);
        w.u8(p_val);
        w.u8(i_val);
        w.u8(d_val);
        if let Some(dm) = p.d_max.get(i) {
            w.u8(*dm);
        }
        w.u16(pid_f(p, i));
    }
}

/// C: `mspFcProcessOutCommand` (msp.c:2665-2744)
pub fn reply(
    cmd: u16,
    r: &mut Reader,
    _live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    let system = cfg.get::<SystemConfig>();
    let pid = cfg.get_at::<PidProfiles>(system.pidProfileIndex as usize);
    let gyro = cfg.get::<GyroConfig>();

    match cmd {
        MSP_SIMPLIFIED_TUNING => {
            write_simplified_pids(w, pid);
            write_simplified_dterm_filters(w, pid);
            write_simplified_gyro_filters(w, gyro);
        }
        MSP_CALCULATE_SIMPLIFIED_PID => {
            let mut temp = *pid;
            read_simplified_pids(r, &mut temp);
            simplified::apply_pids(&mut temp);
            write_pidfs(w, &temp);
        }
        MSP_CALCULATE_SIMPLIFIED_DTERM => {
            let mut temp = *pid;
            read_simplified_dterm_filters(r, &mut temp);
            simplified::apply_dterm(&mut temp);
            write_simplified_dterm_filters(w, &temp);
        }
        MSP_CALCULATE_SIMPLIFIED_GYRO => {
            let mut temp = *gyro;
            read_simplified_gyro_filters(r, &mut temp);
            simplified::apply_gyro(&mut temp);
            write_simplified_gyro_filters(w, &temp);
        }
        MSP_VALIDATE_SIMPLIFIED_TUNING => {
            let mut temp_pid = *pid;
            simplified::apply_pids(&mut temp_pid);
            let mut result = true;
            for i in 0..XYZ_AXIS_COUNT {
                let (tp, ti, td) = pid_pids(&temp_pid, i);
                let (cp, ci, cd) = pid_pids(pid, i);
                let td_max = temp_pid.d_max.get(i).copied().unwrap_or(0);
                let cd_max = pid.d_max.get(i).copied().unwrap_or(0);
                result = result
                    && tp == cp
                    && ti == ci
                    && td == cd
                    && td_max == cd_max
                    && pid_f(&temp_pid, i) == pid_f(pid, i);
            }
            w.u8(result as u8);

            let mut temp_gyro = *gyro;
            simplified::apply_gyro(&mut temp_gyro);
            let mut result = temp_gyro.gyro_lpf1_static_hz == gyro.gyro_lpf1_static_hz
                && temp_gyro.gyro_lpf2_static_hz == gyro.gyro_lpf2_static_hz;
            // USE_DYN_LPF
            result = result
                && temp_gyro.gyro_lpf1_dyn_min_hz == gyro.gyro_lpf1_dyn_min_hz
                && temp_gyro.gyro_lpf1_dyn_max_hz == gyro.gyro_lpf1_dyn_max_hz;
            w.u8(result as u8);

            simplified::apply_dterm(&mut temp_pid);
            let mut result = temp_pid.dterm_lpf1_static_hz == pid.dterm_lpf1_static_hz
                && temp_pid.dterm_lpf2_static_hz == pid.dterm_lpf2_static_hz;
            // USE_DYN_LPF
            result = result
                && temp_pid.dterm_lpf1_dyn_min_hz == pid.dterm_lpf1_dyn_min_hz
                && temp_pid.dterm_lpf1_dyn_max_hz == pid.dterm_lpf1_dyn_max_hz;
            w.u8(result as u8);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspFcProcessInCommand` (msp.c:4134-4141)
pub fn set(cmd: u16, r: &mut Reader, _live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_SIMPLIFIED_TUNING => {
            let index = cfg.get::<SystemConfig>().pidProfileIndex as usize;
            {
                let pid = cfg.get_at_mut::<PidProfiles>(index);
                read_simplified_pids(r, pid);
                read_simplified_dterm_filters(r, pid);
            }
            {
                let gyro = cfg.get_mut::<GyroConfig>();
                read_simplified_gyro_filters(r, gyro);
            }
            // C: applySimplifiedTuning ruft applySimplifiedTuningPids,
            // applySimplifiedTuningDtermFilters und applySimplifiedTuningGyroFilters nacheinander auf.
            {
                let pid = cfg.get_at_mut::<PidProfiles>(index);
                simplified::apply_pids(pid);
                simplified::apply_dterm(pid);
            }
            {
                let gyro = cfg.get_mut::<GyroConfig>();
                simplified::apply_gyro(gyro);
            }
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}
