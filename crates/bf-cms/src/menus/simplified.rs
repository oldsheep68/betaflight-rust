// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Das Menü `SIMPLIFIED TUNING`: die vereinfachten Regler für PIDs und Filter.
//! C: `cmsx_menuSimplifiedTuning` mit `cmsx_menuSimplifiedTuningEntries`
//! (src/main/cms/cms_menu_imu.c:336-374, `#ifdef USE_SIMPLIFIED_TUNING`, hier immer).

use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{GyroConfig, PidProfiles};

use crate::menu::{Ctx, Entry, Flow, Menu};
use crate::menus::{active_pid, active_pid_mut};

/// Kopien der Einstellungen, solange das Menü offen ist. C: die statischen Variablen
/// `cmsx_simplified_*` (src/main/cms/cms_menu_imu.c:240-255). Die Felder heissen wie die
/// der Konfiguration (`PidProfiles`, `GyroConfig`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    pub simplified_pids_mode: u8,
    pub simplified_master_multiplier: u8,
    pub simplified_roll_pitch_ratio: u8,
    pub simplified_i_gain: u8,
    pub simplified_d_gain: u8,
    pub simplified_pi_gain: u8,
    pub simplified_d_max_gain: u8,
    pub simplified_feedforward_gain: u8,
    pub simplified_pitch_pi_gain: u8,
    pub simplified_dterm_filter: u8,
    pub simplified_dterm_filter_multiplier: u8,
    pub simplified_gyro_filter: u8,
    pub simplified_gyro_filter_multiplier: u8,
}

/// C: `cmsx_simplifiedTuningOnEnter` (src/main/cms/cms_menu_imu.c:263-287). Liest
/// `pidProfiles(pidProfileIndex)`, also das Profil `state.imu.pid`, und `gyroConfig()`.
fn enter(ctx: &mut Ctx) -> Flow {
    let p = ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into());
    let g = ctx.config.get::<GyroConfig>();
    let c = &mut ctx.state.simplified;
    c.simplified_pids_mode = p.simplified_pids_mode;
    c.simplified_master_multiplier = p.simplified_master_multiplier;
    c.simplified_roll_pitch_ratio = p.simplified_roll_pitch_ratio;
    c.simplified_i_gain = p.simplified_i_gain;
    c.simplified_d_gain = p.simplified_d_gain;
    c.simplified_pi_gain = p.simplified_pi_gain;
    c.simplified_d_max_gain = p.simplified_d_max_gain;
    c.simplified_feedforward_gain = p.simplified_feedforward_gain;
    c.simplified_pitch_pi_gain = p.simplified_pitch_pi_gain;
    c.simplified_dterm_filter = p.simplified_dterm_filter;
    c.simplified_dterm_filter_multiplier = p.simplified_dterm_filter_multiplier;
    c.simplified_gyro_filter = g.simplified_gyro_filter;
    c.simplified_gyro_filter_multiplier = g.simplified_gyro_filter_multiplier;
    Flow::Stay
}

/// C: `cmsx_simplifiedTuningOnExit` (src/main/cms/cms_menu_imu.c:289-334). Schreib nur bei
/// einer Änderung in `currentPidProfile` (`active_pid_mut`) und `gyroConfigMutable()`, dann
/// `applySimplifiedTuning(currentPidProfile, gyroConfigMutable())`. Da beide Gruppen in
/// `config` liegen, wird das Profil kopiert, gerechnet und zurückgeschrieben.
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.simplified;
    let changed = {
        let p = active_pid(ctx.config);
        let g = ctx.config.get::<GyroConfig>();
        p.simplified_pids_mode != c.simplified_pids_mode
            || p.simplified_master_multiplier != c.simplified_master_multiplier
            || p.simplified_roll_pitch_ratio != c.simplified_roll_pitch_ratio
            || p.simplified_i_gain != c.simplified_i_gain
            || p.simplified_d_gain != c.simplified_d_gain
            || p.simplified_pi_gain != c.simplified_pi_gain
            || p.simplified_d_max_gain != c.simplified_d_max_gain
            || p.simplified_feedforward_gain != c.simplified_feedforward_gain
            || p.simplified_pitch_pi_gain != c.simplified_pitch_pi_gain
            || p.simplified_dterm_filter != c.simplified_dterm_filter
            || p.simplified_dterm_filter_multiplier != c.simplified_dterm_filter_multiplier
            || g.simplified_gyro_filter != c.simplified_gyro_filter
            || g.simplified_gyro_filter_multiplier != c.simplified_gyro_filter_multiplier
    };
    if changed {
        let mut p = *active_pid(ctx.config);
        p.simplified_pids_mode = c.simplified_pids_mode;
        p.simplified_master_multiplier = c.simplified_master_multiplier;
        p.simplified_roll_pitch_ratio = c.simplified_roll_pitch_ratio;
        p.simplified_i_gain = c.simplified_i_gain;
        p.simplified_d_gain = c.simplified_d_gain;
        p.simplified_pi_gain = c.simplified_pi_gain;
        p.simplified_d_max_gain = c.simplified_d_max_gain;
        p.simplified_feedforward_gain = c.simplified_feedforward_gain;
        p.simplified_pitch_pi_gain = c.simplified_pitch_pi_gain;
        p.simplified_dterm_filter = c.simplified_dterm_filter;
        p.simplified_dterm_filter_multiplier = c.simplified_dterm_filter_multiplier;
        let mut g = *ctx.config.get::<GyroConfig>();
        g.simplified_gyro_filter = c.simplified_gyro_filter;
        g.simplified_gyro_filter_multiplier = c.simplified_gyro_filter_multiplier;
        bf_config::simplified::apply(&mut p, &mut g);
        *active_pid_mut(ctx.config) = p;
        *ctx.config.get_mut::<GyroConfig>() = g;
    }
    Flow::Stay
}

/// C: `cmsx_menuSimplifiedTuning` mit `cmsx_menuSimplifiedTuningEntries`
/// (src/main/cms/cms_menu_imu.c:336-374). Eine Zeile je Zeile in C, `OME_END` entfällt.
/// `D MAX` steht in C hinter `#ifdef USE_D_MAX`; das ist hier immer gesetzt.
#[rustfmt::skip]
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("-- SIMPLIFIED PID --"),
        Entry::tab("PID TUNING", |c| &mut c.state.simplified.simplified_pids_mode, 2, LOOKUP[64]), // PID_SIMPLIFIED_TUNING_MODE_COUNT - 1, lookupTableSimplifiedTuningPidsMode
        Entry::title("-- BASIC --"),
        Entry::float("D GAINS", |c| &mut c.state.simplified.simplified_d_gain, [0, 200, 5], 10), // SIMPLIFIED_TUNING_PIDS_MIN .. SIMPLIFIED_TUNING_MAX
        Entry::float("P&I GAINS", |c| &mut c.state.simplified.simplified_pi_gain, [0, 200, 5], 10), // SIMPLIFIED_TUNING_PIDS_MIN .. SIMPLIFIED_TUNING_MAX
        Entry::float("FF GAINS", |c| &mut c.state.simplified.simplified_feedforward_gain, [0, 200, 5], 10), // SIMPLIFIED_TUNING_PIDS_MIN .. SIMPLIFIED_TUNING_MAX
        Entry::title("-- EXPERT --"),
        Entry::float("D MAX", |c| &mut c.state.simplified.simplified_d_max_gain, [0, 200, 5], 10), // SIMPLIFIED_TUNING_PIDS_MIN .. SIMPLIFIED_TUNING_MAX, #ifdef USE_D_MAX
        Entry::float("I GAINS", |c| &mut c.state.simplified.simplified_i_gain, [0, 200, 5], 10), // SIMPLIFIED_TUNING_PIDS_MIN .. SIMPLIFIED_TUNING_MAX
        Entry::float("PITCH:ROLL D", |c| &mut c.state.simplified.simplified_roll_pitch_ratio, [0, 200, 5], 10), // SIMPLIFIED_TUNING_PIDS_MIN .. SIMPLIFIED_TUNING_MAX
        Entry::float("PITCH:ROLL P,I&FF", |c| &mut c.state.simplified.simplified_pitch_pi_gain, [0, 200, 5], 10), // SIMPLIFIED_TUNING_PIDS_MIN .. SIMPLIFIED_TUNING_MAX
        Entry::float("MASTER MULT", |c| &mut c.state.simplified.simplified_master_multiplier, [0, 200, 5], 10), // SIMPLIFIED_TUNING_PIDS_MIN .. SIMPLIFIED_TUNING_MAX
        Entry::title("-- SIMPLIFIED FILTER --"),
        Entry::tab("GYRO TUNING", |c| &mut c.state.simplified.simplified_gyro_filter, 1, LOOKUP[0]), // lookupTableOffOn
        Entry::float("GYRO MULT", |c| &mut c.state.simplified.simplified_gyro_filter_multiplier, [10, 200, 5], 10), // SIMPLIFIED_TUNING_FILTERS_MIN .. SIMPLIFIED_TUNING_MAX
        Entry::tab("DTERM TUNING", |c| &mut c.state.simplified.simplified_dterm_filter, 1, LOOKUP[0]), // lookupTableOffOn
        Entry::float("DTERM MULT", |c| &mut c.state.simplified.simplified_dterm_filter_multiplier, [10, 200, 5], 10), // SIMPLIFIED_TUNING_FILTERS_MIN .. SIMPLIFIED_TUNING_MAX
        Entry::back(),
    ],
};
