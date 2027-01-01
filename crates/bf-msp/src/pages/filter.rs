// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Filter
//!
//! `USE_DYN_LPF`, `USE_DYN_NOTCH_FILTER` und `USE_RPM_FILTER` sind im Vergleichsbau
//! gesetzt (src/main/target/common_pre.h:409, shim/target.h:46-47 und
//! shim-full/platform.h:6, das das `#undef` in common_post.h:761 aufhebt), darum
//! stehen die `#ifdef`-Zweige des C-Codes hier immer.

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{DynNotchConfig, GyroConfig, PidProfiles, RpmFilterConfig, SystemConfig};
use bf_config::pg::Config;

use super::{u16_in, u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h (`MSP_FILTER_CONFIG`)
pub const MSP_FILTER_CONFIG: u16 = 92;
/// C: msp_protocol.h (`MSP_SET_FILTER_CONFIG`)
pub const MSP_SET_FILTER_CONFIG: u16 = 93;

/// C: src/main/sensors/gyro.h:40
const LPF_MAX_HZ: u16 = 1000;
/// C: src/main/sensors/gyro.h:41
const DYN_LPF_MAX_HZ: u16 = 1000;
/// C: src/main/flight/pid.h:96
const YAW_LOWPASS_HZ_MAX: u16 = 500;
/// C: src/main/flight/pid.h:95
const DTERM_LPF1_DYN_EXPO_MAX: u8 = 10;
/// C: src/main/flight/dyn_notch_filter.h:29
const DYN_NOTCH_COUNT_MAX: u8 = 7;
/// C: src/main/pg/dyn_notch.h:27
const DYN_NOTCH_Q_MIN: u16 = 1;
/// C: src/main/pg/dyn_notch.h:28
const DYN_NOTCH_Q_MAX: u16 = 1000;
/// C: src/main/pg/dyn_notch.h:29
const DYN_NOTCH_MIN_HZ_MIN: u16 = 20;
/// C: src/main/pg/dyn_notch.h:30
const DYN_NOTCH_MIN_HZ_MAX: u16 = 250;
/// C: src/main/pg/dyn_notch.h:31
const DYN_NOTCH_MAX_HZ_MIN: u16 = 200;
/// C: src/main/pg/dyn_notch.h:32
const DYN_NOTCH_MAX_HZ_MAX: u16 = 1000;
/// C: src/main/pg/rpm_filter.h:27
const RPM_FILTER_HARMONICS_MAX: u8 = 3;
/// C: src/main/pg/rpm_filter.h:28
const RPM_FILTER_MIN_HZ_MIN: u8 = 30;
/// C: src/main/pg/rpm_filter.h:29
const RPM_FILTER_MIN_HZ_MAX: u8 = 200;
/// C: src/main/pg/rpm_filter.h:30
const RPM_FILTER_Q_MIN: u16 = 250;
/// C: src/main/pg/rpm_filter.h:31
const RPM_FILTER_Q_MAX: u16 = 3000;
/// C: src/main/pg/rpm_filter.h:32
const RPM_FILTER_FADE_RANGE_HZ_MAX: u16 = 1000;
/// C: src/main/pg/rpm_filter.h:33
const RPM_FILTER_WEIGHT_MAX: u8 = 100;

/// C: `mspProcessOutCommand`, `case MSP_FILTER_CONFIG` (msp.c:1994-2075)
pub fn reply(
    cmd: u16,
    _r: &mut Reader,
    _live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        MSP_FILTER_CONFIG => {
            let gyro = cfg.get::<GyroConfig>();
            // C: `currentPidProfile` = `pidProfiles[systemConfig.pidProfileIndex]` (config.c:145)
            let pid = cfg.get_at::<PidProfiles>(cfg.get::<SystemConfig>().pidProfileIndex as usize);
            let dyn_notch = cfg.get::<DynNotchConfig>();
            let rpm = cfg.get::<RpmFilterConfig>();
            w.u8(gyro.gyro_lpf1_static_hz as u8);
            w.u16(pid.dterm_lpf1_static_hz);
            w.u16(pid.yaw_lowpass_hz);
            w.u16(gyro.gyro_soft_notch_hz_1);
            w.u16(gyro.gyro_soft_notch_cutoff_1);
            w.u16(pid.dterm_notch_hz);
            w.u16(pid.dterm_notch_cutoff);
            w.u16(gyro.gyro_soft_notch_hz_2);
            w.u16(gyro.gyro_soft_notch_cutoff_2);
            w.u8(pid.dterm_lpf1_type);
            w.u8(gyro.gyro_hardware_lpf);
            w.u8(0); // DEPRECATED: gyro_32khz_hardware_lpf
            w.u16(gyro.gyro_lpf1_static_hz);
            w.u16(gyro.gyro_lpf2_static_hz);
            w.u8(gyro.gyro_lpf1_type);
            w.u8(gyro.gyro_lpf2_type);
            w.u16(pid.dterm_lpf2_static_hz);
            // Added in MSP API 1.41
            w.u8(pid.dterm_lpf2_type);
            w.u16(gyro.gyro_lpf1_dyn_min_hz);
            w.u16(gyro.gyro_lpf1_dyn_max_hz);
            w.u16(pid.dterm_lpf1_dyn_min_hz);
            w.u16(pid.dterm_lpf1_dyn_max_hz);
            // Added in MSP API 1.42
            w.u8(0); // DEPRECATED 1.43: dyn_notch_range
            w.u8(0); // DEPRECATED 1.44: dyn_notch_width_percent
            w.u16(dyn_notch.dyn_notch_q);
            w.u16(dyn_notch.dyn_notch_min_hz);
            w.u8(rpm.rpm_filter_harmonics);
            w.u8(rpm.rpm_filter_min_hz);
            // Added in MSP API 1.43
            w.u16(dyn_notch.dyn_notch_max_hz);
            // Added in MSP API 1.44
            w.u8(pid.dterm_lpf1_dyn_expo);
            w.u8(dyn_notch.dyn_notch_count);
            // Added in MSP API 1.48
            w.u16(rpm.rpm_filter_fade_range_hz);
            w.u16(rpm.rpm_filter_q);
            for weight in rpm.rpm_filter_weights.iter() {
                w.u8(*weight);
            }
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand`, `case MSP_SET_FILTER_CONFIG` (msp.c:3517-3643)
pub fn set(cmd: u16, r: &mut Reader, live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_FILTER_CONFIG => Some(set_filter(r, live, cfg)),
        _ => None,
    }
}

/// C: `MSP_SET_FILTER_CONFIG` (msp.c:3517-3643): jeder Block prüft wie in C die
/// verbleibende Länge; was vor einem `return MSP_RESULT_ERROR` schon geschrieben
/// wurde, bleibt geschrieben.
fn set_filter(r: &mut Reader, live: &Live, cfg: &mut Config) -> MspResult {
    // C: `currentPidProfile` = `pidProfiles[systemConfig.pidProfileIndex]` (config.c:145)
    let index = cfg.get::<SystemConfig>().pidProfileIndex as usize;

    cfg.get_mut::<GyroConfig>().gyro_lpf1_static_hz = u16::from(r.u8());
    {
        let pid = cfg.get_at_mut::<PidProfiles>(index);
        pid.dterm_lpf1_static_hz = u16_in(r, 0, LPF_MAX_HZ);
        pid.yaw_lowpass_hz = u16_in(r, 0, YAW_LOWPASS_HZ_MAX);
    }
    if r.remaining() >= 8 {
        let gyro = cfg.get_mut::<GyroConfig>();
        gyro.gyro_soft_notch_hz_1 = r.u16();
        gyro.gyro_soft_notch_cutoff_1 = r.u16();
        let pid = cfg.get_at_mut::<PidProfiles>(index);
        pid.dterm_notch_hz = u16_in(r, 0, LPF_MAX_HZ);
        pid.dterm_notch_cutoff = u16_in(r, 0, LPF_MAX_HZ);
    }
    if r.remaining() >= 4 {
        let gyro = cfg.get_mut::<GyroConfig>();
        gyro.gyro_soft_notch_hz_2 = r.u16();
        gyro.gyro_soft_notch_cutoff_2 = r.u16();
    }
    if r.remaining() >= 1 {
        cfg.get_at_mut::<PidProfiles>(index).dterm_lpf1_type = r.u8();
    }
    if r.remaining() >= 10 {
        let gyro = cfg.get_mut::<GyroConfig>();
        gyro.gyro_hardware_lpf = r.u8();
        r.u8(); // DEPRECATED: gyro_32khz_hardware_lpf
        gyro.gyro_lpf1_static_hz = r.u16();
        gyro.gyro_lpf2_static_hz = r.u16();
        gyro.gyro_lpf1_type = r.u8();
        gyro.gyro_lpf2_type = r.u8();
        cfg.get_at_mut::<PidProfiles>(index).dterm_lpf2_static_hz = u16_in(r, 0, LPF_MAX_HZ);
    }
    if r.remaining() >= 9 {
        // Added in MSP API 1.41
        cfg.get_at_mut::<PidProfiles>(index).dterm_lpf2_type = r.u8();
        let gyro = cfg.get_mut::<GyroConfig>();
        gyro.gyro_lpf1_dyn_min_hz = u16_in(r, 0, DYN_LPF_MAX_HZ);
        gyro.gyro_lpf1_dyn_max_hz = u16_in(r, 0, DYN_LPF_MAX_HZ);
        let pid = cfg.get_at_mut::<PidProfiles>(index);
        pid.dterm_lpf1_dyn_min_hz = u16_in(r, 0, DYN_LPF_MAX_HZ);
        pid.dterm_lpf1_dyn_max_hz = u16_in(r, 0, DYN_LPF_MAX_HZ);
    }
    if r.remaining() >= 8 {
        // Added in MSP API 1.42
        r.u8(); // DEPRECATED 1.43: dyn_notch_range
        r.u8(); // DEPRECATED 1.44: dyn_notch_width_percent
        {
            let dyn_notch = cfg.get_mut::<DynNotchConfig>();
            dyn_notch.dyn_notch_q = u16_in(r, DYN_NOTCH_Q_MIN, DYN_NOTCH_Q_MAX);
            dyn_notch.dyn_notch_min_hz = u16_in(r, DYN_NOTCH_MIN_HZ_MIN, DYN_NOTCH_MIN_HZ_MAX);
        }
        let rpm = cfg.get_mut::<RpmFilterConfig>();
        rpm.rpm_filter_harmonics = u8_in(r, 0, RPM_FILTER_HARMONICS_MAX);
        rpm.rpm_filter_min_hz = u8_in(r, RPM_FILTER_MIN_HZ_MIN, RPM_FILTER_MIN_HZ_MAX);
    }
    if r.remaining() >= 2 {
        // Added in MSP API 1.43
        cfg.get_mut::<DynNotchConfig>().dyn_notch_max_hz =
            u16_in(r, DYN_NOTCH_MAX_HZ_MIN, DYN_NOTCH_MAX_HZ_MAX);
    }
    if r.remaining() >= 2 {
        // Added in MSP API 1.44
        cfg.get_at_mut::<PidProfiles>(index).dterm_lpf1_dyn_expo =
            u8_in(r, 0, DTERM_LPF1_DYN_EXPO_MAX);
        let i = r.u8();
        // verify dyn notch count
        if i > DYN_NOTCH_COUNT_MAX {
            return MspResult::Error;
        }
        cfg.get_mut::<DynNotchConfig>().dyn_notch_count = i;
    }
    if r.remaining() >= 7 {
        // Added in MSP API 1.48
        let fade_range_hz = r.u16();
        let q = r.u16();
        let mut weights = [0u8; RPM_FILTER_HARMONICS_MAX as usize];
        for weight in weights.iter_mut() {
            *weight = r.u8();
        }
        if !(RPM_FILTER_Q_MIN..=RPM_FILTER_Q_MAX).contains(&q)
            || fade_range_hz > RPM_FILTER_FADE_RANGE_HZ_MAX
        {
            return MspResult::Error;
        }
        if weights.iter().any(|&weight| weight > RPM_FILTER_WEIGHT_MAX) {
            return MspResult::Error;
        }
        let rpm = cfg.get_mut::<RpmFilterConfig>();
        rpm.rpm_filter_fade_range_hz = fade_range_hz;
        rpm.rpm_filter_q = q;
        rpm.rpm_filter_weights = weights;
    }

    // reinitialize the gyro filters with the new values
    bf_config::validate_gyro::validate_gyro(cfg, live.gyro_rate_hz);
    // `gyroInitFilters` und `pidInitFilters` richten nur die laufenden Filter neu
    // ein und entfallen.
    MspResult::Ack
}
