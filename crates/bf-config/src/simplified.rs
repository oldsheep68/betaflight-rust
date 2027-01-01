// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/config/simplified_tuning.c

use crate::gen_pg::{GyroConfig, PidProfiles};
use crate::pg::Config;

// C: `PID_SIMPLIFIED_TUNING_OFF` in src/main/flight/pid.h
const PID_SIMPLIFIED_TUNING_OFF: u8 = 0;
// C: `PID_GAIN_MAX` / `F_GAIN_MAX` in src/main/flight/pid.h
const PID_GAIN_MAX: i32 = 250;
const F_GAIN_MAX: i32 = 1000;
// C: `DTERM_LPF1_DYN_MIN_HZ_DEFAULT` / `DTERM_LPF1_DYN_MAX_HZ_DEFAULT` /
// `DTERM_LPF2_HZ_DEFAULT` in src/main/flight/pid.h
const DTERM_LPF1_DYN_MIN_HZ_DEFAULT: i32 = 75;
const DTERM_LPF1_DYN_MAX_HZ_DEFAULT: i32 = 150;
const DTERM_LPF2_HZ_DEFAULT: i32 = 150;
// C: `GYRO_LPF1_DYN_MIN_HZ_DEFAULT` / `GYRO_LPF1_DYN_MAX_HZ_DEFAULT` /
// `GYRO_LPF2_HZ_DEFAULT` in src/main/sensors/gyro.h
const GYRO_LPF1_DYN_MIN_HZ_DEFAULT: i32 = 250;
const GYRO_LPF1_DYN_MAX_HZ_DEFAULT: i32 = 500;
const GYRO_LPF2_HZ_DEFAULT: i32 = 500;
// C: `DYN_LPF_MAX_HZ` / `LPF_MAX_HZ` in src/main/common/maths.h /
// src/main/flight/pid.h
const DYN_LPF_MAX_HZ: i32 = 1000;
const LPF_MAX_HZ: i32 = 1000;

// C: `PID_ROLL_DEFAULT` / `PID_PITCH_DEFAULT` / `PID_YAW_DEFAULT` in
// src/main/flight/pid.h, Felder in der Reihenfolge P, I, D, F.
const PID_DEFAULTS: [(u8, u8, u8, u16); 3] =
    [(45, 80, 30, 120), (47, 84, 34, 125), (45, 80, 0, 120)];
// C: `D_MAX_DEFAULT` in src/main/flight/pid.h
const D_MAX_DEFAULTS: [i32; 3] = [40, 46, 0];

// C: `constrain(int, int, int)` in src/main/common/maths.h: Die `f32`-
// Rechnung wird vorher zur Null hin abgeschnitten (`as i32`), dann
// begrenzt. Die Multiplikationsreihenfolge bleibt wie im C-Original.
fn constrain_float(value: f32, low: i32, high: i32) -> i32 {
    let amount = value as i32;
    if amount < low {
        low
    } else if amount > high {
        high
    } else {
        amount
    }
}

// C: `constrain` mit Ganzzahlarithmetik (Filterwerte).
fn constrain_int(amount: i32, low: i32, high: i32) -> i32 {
    if amount < low {
        low
    } else if amount > high {
        high
    } else {
        amount
    }
}

// C: `calculateNewPidValues` in src/main/config/simplified_tuning.c:31.
// `simplified_pids_mode` ist die letzte Achse (1 = Roll/Pitch,
// 2 = mit Yaw); Werte über 2 werden als 2 behandelt, sonst liest
// das C-Original `pidDefaults` und `pid` ausserhalb des Arrays.
fn calculate_new_pid_values(profile: &mut PidProfiles) {
    let master_multiplier = profile.simplified_master_multiplier as f32 / 100.0;
    let pi_gain = profile.simplified_pi_gain as f32 / 100.0;
    let i_gain = profile.simplified_i_gain as f32 / 100.0;
    let d_gain = profile.simplified_d_gain as f32 / 100.0;
    let d_max_gain_value = profile.simplified_d_max_gain as f32 / 100.0;
    let feedforward_gain = profile.simplified_feedforward_gain as f32 / 100.0;
    let roll_pitch_ratio = profile.simplified_roll_pitch_ratio as f32 / 100.0;
    let pitch_pi_gain_value = profile.simplified_pitch_pi_gain as f32 / 100.0;
    let last_axis = (profile.simplified_pids_mode as usize).min(2);

    for axis in 0..=last_axis {
        let pitch_d_gain = if axis == 1 { roll_pitch_ratio } else { 1.0 };
        let pitch_pi_gain = if axis == 1 { pitch_pi_gain_value } else { 1.0 };
        let (default_p, default_i, default_d, default_f) = PID_DEFAULTS[axis];
        let d_max_default = D_MAX_DEFAULTS[axis];

        let p = constrain_float(
            default_p as f32 * master_multiplier * pi_gain * pitch_pi_gain,
            0,
            PID_GAIN_MAX,
        ) as u8;
        let i = constrain_float(
            default_i as f32 * master_multiplier * pi_gain * i_gain * pitch_pi_gain,
            0,
            PID_GAIN_MAX,
        ) as u8;
        let d = constrain_float(
            default_d as f32 * master_multiplier * d_gain * pitch_d_gain,
            0,
            PID_GAIN_MAX,
        ) as u8;
        let f = constrain_float(
            default_f as f32 * master_multiplier * pitch_pi_gain * feedforward_gain,
            0,
            F_GAIN_MAX,
        ) as u16;

        let d_max_gain = if d_max_default > 0 {
            d_max_gain_value + (1.0 - d_max_gain_value) * default_d as f32 / d_max_default as f32
        } else {
            1.0
        };
        let d_max = constrain_float(
            d_max_default as f32 * master_multiplier * d_gain * pitch_d_gain * d_max_gain,
            0,
            PID_GAIN_MAX,
        ) as u8;

        match axis {
            0 => {
                profile.pid_0_P = p;
                profile.pid_0_I = i;
                profile.pid_0_D = d;
                profile.pid_0_F = f;
            }
            1 => {
                profile.pid_1_P = p;
                profile.pid_1_I = i;
                profile.pid_1_D = d;
                profile.pid_1_F = f;
            }
            _ => {
                profile.pid_2_P = p;
                profile.pid_2_I = i;
                profile.pid_2_D = d;
                profile.pid_2_F = f;
            }
        }
        if let Some(slot) = profile.d_max.get_mut(axis) {
            *slot = d_max;
        }
    }
}

// C: `calculateNewDTermFilterValues` in src/main/config/simplified_tuning.c:65.
// Ganzzahlige Rechnung wie im C-Original: `DEFAULT * multiplier / 100`
// in `int`, dann `constrain`. Der statische Wert nutzt die
// DYN_MIN-Vorgabe, wie im C-Original.
fn calculate_new_dterm_filter_values(profile: &mut PidProfiles) {
    let multiplier = profile.simplified_dterm_filter_multiplier as i32;
    if profile.dterm_lpf1_dyn_min_hz != 0 {
        profile.dterm_lpf1_dyn_min_hz = constrain_int(
            DTERM_LPF1_DYN_MIN_HZ_DEFAULT * multiplier / 100,
            0,
            DYN_LPF_MAX_HZ,
        ) as u16;
        profile.dterm_lpf1_dyn_max_hz = constrain_int(
            DTERM_LPF1_DYN_MAX_HZ_DEFAULT * multiplier / 100,
            0,
            DYN_LPF_MAX_HZ,
        ) as u16;
    }
    if profile.dterm_lpf1_static_hz != 0 {
        profile.dterm_lpf1_static_hz = constrain_int(
            DTERM_LPF1_DYN_MIN_HZ_DEFAULT * multiplier / 100,
            0,
            LPF_MAX_HZ,
        ) as u16;
    }
    if profile.dterm_lpf2_static_hz != 0 {
        profile.dterm_lpf2_static_hz =
            constrain_int(DTERM_LPF2_HZ_DEFAULT * multiplier / 100, 0, LPF_MAX_HZ) as u16;
    }
}

// C: `calculateNewGyroFilterValues` in src/main/config/simplified_tuning.c:81.
// Ganzzahlige Rechnung wie im C-Original, wie bei den DTerm-Filtern.
fn calculate_new_gyro_filter_values(gyro: &mut GyroConfig) {
    let multiplier = gyro.simplified_gyro_filter_multiplier as i32;
    if gyro.gyro_lpf1_dyn_min_hz != 0 {
        gyro.gyro_lpf1_dyn_min_hz = constrain_int(
            GYRO_LPF1_DYN_MIN_HZ_DEFAULT * multiplier / 100,
            0,
            DYN_LPF_MAX_HZ,
        ) as u16;
        gyro.gyro_lpf1_dyn_max_hz = constrain_int(
            GYRO_LPF1_DYN_MAX_HZ_DEFAULT * multiplier / 100,
            0,
            DYN_LPF_MAX_HZ,
        ) as u16;
    }
    if gyro.gyro_lpf1_static_hz != 0 {
        gyro.gyro_lpf1_static_hz = constrain_int(
            GYRO_LPF1_DYN_MIN_HZ_DEFAULT * multiplier / 100,
            0,
            LPF_MAX_HZ,
        ) as u16;
    }
    if gyro.gyro_lpf2_static_hz != 0 {
        gyro.gyro_lpf2_static_hz =
            constrain_int(GYRO_LPF2_HZ_DEFAULT * multiplier / 100, 0, LPF_MAX_HZ) as u16;
    }
}

/// C: `applySimplifiedTuningPids` in src/main/config/simplified_tuning.c:97.
/// Ohne Wirkung, wenn `simplified_pids_mode` aus ist.
pub fn apply_pids(profile: &mut PidProfiles) {
    if profile.simplified_pids_mode != PID_SIMPLIFIED_TUNING_OFF {
        calculate_new_pid_values(profile);
    }
}

/// C: `applySimplifiedTuningDtermFilters` in src/main/config/simplified_tuning.c:104.
/// Ohne Wirkung, wenn der DTerm-Schieberegler aus ist.
pub fn apply_dterm(profile: &mut PidProfiles) {
    if profile.simplified_dterm_filter != 0 {
        calculate_new_dterm_filter_values(profile);
    }
}

/// C: `applySimplifiedTuningGyroFilters` in src/main/config/simplified_tuning.c:111.
/// Ohne Wirkung, wenn der Gyro-Schieberegler aus ist.
pub fn apply_gyro(gyro: &mut GyroConfig) {
    if gyro.simplified_gyro_filter != 0 {
        calculate_new_gyro_filter_values(gyro);
    }
}

/// C: `applySimplifiedTuning` in src/main/config/simplified_tuning.c:118.
pub fn apply(profile: &mut PidProfiles, gyro: &mut GyroConfig) {
    apply_pids(profile);
    apply_dterm(profile);
    apply_gyro(gyro);
}

/// C: `disableSimplifiedTuning` in src/main/config/simplified_tuning.c:125.
/// Schaltet alle drei Schieberegler aus; die berechneten Werte bleiben.
pub fn disable(profile: &mut PidProfiles, gyro: &mut GyroConfig) {
    profile.simplified_pids_mode = PID_SIMPLIFIED_TUNING_OFF;
    profile.simplified_dterm_filter = 0;
    gyro.simplified_gyro_filter = 0;
}

/// C: `applySimplifiedTuningAllProfiles` in src/main/cli/cli.c:3975.
/// Ruft `apply` fuer jedes PID-Profil mit derselben Gyrogruppe.
/// Die Ausleihe je Profil und je Gyrogruppe wird getrennt gehalten,
/// die Reihenfolge (PIDs, DTerm, Gyro je Profil) bleibt wie im C.
pub fn apply_all(cfg: &mut Config) {
    let count = cfg.count::<PidProfiles>();
    for index in 0..count {
        apply_pids(cfg.get_at_mut::<PidProfiles>(index));
        apply_dterm(cfg.get_at_mut::<PidProfiles>(index));
        apply_gyro(cfg.get_mut::<GyroConfig>());
    }
}
