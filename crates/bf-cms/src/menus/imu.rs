// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Das Menü `-- PROFILE --`: Wahl des PID- und Ratenprofils und der Weg in alle
//! Untermenüs. C: `cmsx_menuImu` mit `cmsx_menuImuEntries`
//! (src/main/cms/cms_menu_imu.c:1045-1082). Alle Zeilen stehen hier immer: im
//! Vergleichsbau sind USE_DYN_LPF, USE_PROFILE_NAMES und USE_SIMPLIFIED_TUNING gesetzt
//! (src/main/target/common_pre.h:409-461) sowie USE_EXTENDED_CMS_MENUS (ebd. 499);
//! USE_DYN_NOTCH_FILTER ist dort undefiniert (src/main/target/common_post.h:759-762),
//! die Zeile DYN FILT steht über USE_DYN_LPF.

use bf_config::gen_pg::{ControlRateProfiles, PidProfiles, SystemConfig};
use bf_io::osd::Text;

use crate::menu::{Ctx, Entry, Flow, Kind, Menu, MenuScreen, Names};
use crate::menus::{filters, pids, profile_misc, profile_name, rates, simplified};

/// Zahl der PID-Profile. C: `PID_PROFILE_COUNT` (src/main/target/common_pre.h:377)
const PID_PROFILE_COUNT: u8 = 4;
/// Zahl der Ratenprofile. C: `CONTROL_RATE_PROFILE_COUNT` (src/main/target/common_pre.h:379)
const CONTROL_RATE_PROFILE_COUNT: u8 = 4;

/// Gewählte Profile. Die anderen Menüs lesen `pid` und `rate`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// In der Zeile gezeigte Nummer. C: `tmpPidProfileIndex`, `tmpRateProfileIndex`
    pub pid_shown: u8,
    pub rate_shown: u8,
    /// C: `pidProfileIndex`, `rateProfileIndex`
    pub pid: u8,
    pub rate: u8,
    /// Profilnamen beim Öffnen gelesen. C: `pidProfiles(i)->profileName` in
    /// `cmsx_menuImu_onEnter` (src/main/cms/cms_menu_imu.c:112-115), das die Namen in
    /// `pidProfileNames` puffert. Wie in C bleiben die gepufferten Namen stehen, auch
    /// wenn ein Untermenü (etwa COPY PROF) sie in der Konfiguration ändert.
    pub pid_names: [[u8; 9]; 4],
    /// C: `controlRateProfilesMutable(i)->profileName` in `cmsx_menuImu_onEnter`
    /// (ebd. 120-123), gepuffert in `rateProfileNames`.
    pub rate_names: [[u8; 9]; 4],
}

/// Name eines PID-Profils für die Auswahlzeile. Liest den beim Öffnen gepufferten
/// Namen, wie C die Puffer `pidProfileNames[i]` benutzt, die `cmsx_menuImu_onEnter`
/// mit `setProfileIndexString` gefüllt hat (src/main/cms/cms_menu_imu.c:112-115).
fn pid_name(ctx: &Ctx, index: u8, out: &mut Text) {
    let i = usize::from(index).min(PID_PROFILE_COUNT as usize - 1);
    profile_name(index, &ctx.state.imu.pid_names[i], out);
}

/// Name eines Ratenprofils für die Auswahlzeile. Wie [`pid_name`], aber aus
/// `rate_names`. C: `rateProfileNames[i]` (ebd. 120-123).
fn rate_name(ctx: &Ctx, index: u8, out: &mut Text) {
    let i = usize::from(index).min(CONTROL_RATE_PROFILE_COUNT as usize - 1);
    profile_name(index, &ctx.state.imu.rate_names[i], out);
}

/// C: `cmsx_menuImu_onEnter` (src/main/cms/cms_menu_imu.c:108-129). Liest die aktiven
/// Profile aus `systemConfig()`: `getCurrentPidProfileIndex()` ist
/// `systemConfig()->pidProfileIndex`, `getCurrentControlRateProfileIndex()` ist
/// `systemConfig()->activeRateProfile`. Wie in C werden die Profilnamen aller Profile
/// in Puffer kopiert (`pidProfileNames`, `rateProfileNames`); die Anzeige benutzt
/// diese Puffer, nicht die Konfiguration.
fn enter(ctx: &mut Ctx) -> Flow {
    let s = ctx.config.get::<SystemConfig>();
    let c = &mut ctx.state.imu;
    c.pid = s.pidProfileIndex;
    c.pid_shown = s.pidProfileIndex;
    c.rate = s.activeRateProfile;
    c.rate_shown = s.activeRateProfile;
    for i in 0..PID_PROFILE_COUNT as usize {
        c.pid_names[i] = ctx.config.get_at::<PidProfiles>(i).profileName;
    }
    for i in 0..CONTROL_RATE_PROFILE_COUNT as usize {
        c.rate_names[i] = ctx.config.get_at::<ControlRateProfiles>(i).profileName;
    }
    Flow::Stay
}

/// Profilwechsel wie C: `changePidProfile` (src/main/config/config.c:893-908) schreibt
/// `systemConfigMutable()->pidProfileIndex` nur bei `index < PID_PROFILE_COUNT` und
/// richtet danach Regler, Mischer und Raten neu ein. Rust schreibt die Nummer und
/// meldet den Wechsel als `ask.pid_profile`; der Aufrufer richtet neu ein.
fn switch_pid(ctx: &mut Ctx, index: u8) {
    if index < PID_PROFILE_COUNT {
        ctx.config.get_mut::<SystemConfig>().pidProfileIndex = index;
    }
    ctx.ask.pid_profile = Some(index);
}

/// Wie [`switch_pid`] für Raten. C: `changeControlRateProfile`
/// (src/main/fc/controlrate_profile.c:83-91).
fn switch_rate(ctx: &mut Ctx, index: u8) {
    if index < CONTROL_RATE_PROFILE_COUNT {
        ctx.config.get_mut::<SystemConfig>().activeRateProfile = index;
    }
    ctx.ask.rate_profile = Some(index);
}

/// C: `cmsx_menuImu_onExit` (src/main/cms/cms_menu_imu.c:131-140). Ruft
/// `changePidProfile(pidProfileIndex)` und `changeControlRateProfile(rateProfileIndex)`
/// mit den übernommenen Nummern auf, nicht mit den in der Zeile gezeigten.
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let (pid, rate) = (ctx.state.imu.pid, ctx.state.imu.rate);
    switch_pid(ctx, pid);
    switch_rate(ctx, rate);
    Flow::Stay
}

/// C: `cmsx_profileIndexOnChange` (src/main/cms/cms_menu_imu.c:142-151). Übernimmt die
/// in der Zeile gezeigte Nummer und wechselt das Profil.
fn pid_changed(ctx: &mut Ctx, _screen: &mut dyn MenuScreen) {
    let shown = ctx.state.imu.pid_shown;
    ctx.state.imu.pid = shown;
    switch_pid(ctx, shown);
}

/// C: `cmsx_rateProfileIndexOnChange` (src/main/cms/cms_menu_imu.c:153-162).
fn rate_changed(ctx: &mut Ctx, _screen: &mut dyn MenuScreen) {
    let shown = ctx.state.imu.rate_shown;
    ctx.state.imu.rate = shown;
    switch_rate(ctx, shown);
}

/// C: `cmsx_menuImu` mit `cmsx_menuImuEntries`
/// (src/main/cms/cms_menu_imu.c:1045-1082). Eine Zeile je Zeile in C, `OME_END`
/// entfällt. Die Auswahlzeilen zählen 0 bis `PID_PROFILE_COUNT - 1` beziehungsweise
/// `CONTROL_RATE_PROFILE_COUNT - 1`; die Namen kommen aus den beim Öffnen gepufferten
/// Kopien (`Names::Run`).
#[rustfmt::skip]
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("-- PROFILE --"),
        Entry::new("PID PROF", Kind::Tab {
            at: |c| &mut c.state.imu.pid_shown,
            max: PID_PROFILE_COUNT - 1,
            names: Names::Run(pid_name),
        }).on_change(pid_changed),
        Entry::submenu("PID", &pids::MENU),
        Entry::submenu("SIMPLIFIED TUNING", &simplified::MENU),
        Entry::submenu("MISC PP", &profile_misc::MENU),
        Entry::submenu("FILT PP", &filters::PROFILE),
        Entry::new("RATE PROF", Kind::Tab {
            at: |c| &mut c.state.imu.rate_shown,
            max: CONTROL_RATE_PROFILE_COUNT - 1,
            names: Names::Run(rate_name),
        }).on_change(rate_changed),
        Entry::submenu("RATE", &rates::MENU),
        Entry::submenu("FILT GLB", &filters::GLOBAL),
        Entry::submenu("DYN FILT", &filters::DYNAMIC),
        Entry::submenu("COPY PROF", &filters::COPY),
        Entry::back(),
    ],
};
