// SPDX-License-Identifier: GPL-3.0-or-later
//! Die einzelnen Menüs. Jedes Modul entspricht einer Datei `cms_menu_*.c` oder einem Teil davon.

use bf_config::gen_pg::{PidProfiles, SystemConfig};
use bf_config::pg::Config;
use bf_io::osd::Text;

pub mod blackbox;
pub mod failsafe;
pub mod filters;
pub mod firmware;
pub mod gps_rescue;
pub mod imu;
pub mod ledstrip;
pub mod main;
pub mod misc;
pub mod osd;
pub mod pids;
pub mod power;
pub mod profile_misc;
pub mod quick;
pub mod rates;
pub mod rpm_limit;
pub mod save_exit;
pub mod simplified;
pub mod stats;
pub mod vtx;

/// Kopien aller Menüs. C: die statischen Variablen, sie bleiben über das Schliessen hinaus stehen.
#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    pub blackbox: blackbox::Copies,
    pub failsafe: failsafe::Copies,
    pub filters: filters::Copies,
    pub firmware: firmware::Copies,
    pub gps_rescue: gps_rescue::Copies,
    pub imu: imu::Copies,
    pub ledstrip: ledstrip::Copies,
    pub main: main::Copies,
    pub misc: misc::Copies,
    pub osd: osd::Copies,
    pub pids: pids::Copies,
    pub power: power::Copies,
    pub profile_misc: profile_misc::Copies,
    pub quick: quick::Copies,
    pub rates: rates::Copies,
    pub rpm_limit: rpm_limit::Copies,
    pub simplified: simplified::Copies,
    pub stats: stats::Copies,
}

/// Aktives PID-Profil. C: `currentPidProfile`
pub fn active_pid(config: &Config) -> &PidProfiles {
    config.get_at(config.get::<SystemConfig>().pidProfileIndex.into())
}

/// C: `currentPidProfile` zum Schreiben
pub fn active_pid_mut(config: &mut Config) -> &mut PidProfiles {
    let index = config.get::<SystemConfig>().pidProfileIndex;
    config.get_at_mut(index.into())
}

/// `2 (NAME)`, ohne Namen nur `2`; `index` zählt ab 0. C: src/main/cms/cms_menu_imu.c `setProfileIndexString`
pub fn profile_name(index: u8, name: &[u8], out: &mut Text) {
    out.push(b'1'.wrapping_add(index));
    if name.first().is_some_and(|c| *c != 0) {
        out.push_bytes(b" (");
        out.push_upper(name);
        out.push(b')');
    }
}
