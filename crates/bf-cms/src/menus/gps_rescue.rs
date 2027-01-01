// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_gps_rescue_multirotor.c
//! Einstellungen der GPS-Rückkehr, Multikopter (`#ifndef USE_WING` in C).
//! C-FIX(F-103): In C fehlt das Menü in jedem Bau, weil `common_post.h` `USE_CMS_GPS_RESCUE_MENU`
//! entfernt, bevor `USE_GPS_RESCUE` aus `USE_GPS` abgeleitet wird; hier steht es immer.

use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{AutopilotConfig, GpsRescueConfig};

use crate::menu::{flag, Ctx, Entry, Flow, Menu};

/// Kopien der Einstellungen, solange das Menü offen ist. C: die statischen Variablen
/// `gpsRescueConfig_*` und `autopilotConfig_*` (src/main/cms/cms_menu_gps_rescue_multirotor.c:47-68).
/// Die Felder heissen wie die der Konfiguration (`GpsRescueConfig`, `AutopilotConfig`).
#[allow(non_snake_case)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    pub minStartDistM: u16,
    pub altitudeMode: u8,
    pub initialClimbM: u16,
    pub ascendRate: u16,
    pub returnAltitudeM: u16,
    pub groundSpeedCmS: u16,
    pub descentDistanceM: u16,
    pub descendRate: u16,
    pub minSats: u8,
    pub allowArmingWithoutFix: u8,
    pub maxAngle: u8,
    pub landingAltitudeM: u8,
    pub throttleMin: u16,
    pub throttleMax: u16,
    pub hoverThrottle: u16,
    pub altitudeP: u8,
    pub altitudeI: u8,
    pub altitudeD: u8,
    pub altitudeA: u8,
    pub altitudeF: u8,
    pub positionP: u8,
    pub positionI: u8,
    pub positionD: u8,
    pub positionCutoff: u8,
}

/// C: `cms_menuGpsRescuePidOnEnter` (src/main/cms/cms_menu_gps_rescue_multirotor.c:71)
fn pid_enter(ctx: &mut Ctx) -> Flow {
    let ap = ctx.config.get::<AutopilotConfig>();
    let c = &mut ctx.state.gps_rescue;
    c.altitudeP = ap.altitudeP;
    c.altitudeI = ap.altitudeI;
    c.altitudeD = ap.altitudeD;
    c.altitudeA = ap.altitudeA;
    c.altitudeF = ap.altitudeF;
    c.positionP = ap.positionP;
    c.positionI = ap.positionI;
    c.positionD = ap.positionD;
    c.positionCutoff = ap.positionCutoff;
    Flow::Stay
}

/// C: `cms_menuGpsRescuePidOnExit` (src/main/cms/cms_menu_gps_rescue_multirotor.c:90)
fn pid_exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.gps_rescue;
    let ap = ctx.config.get_mut::<AutopilotConfig>();
    ap.altitudeP = c.altitudeP;
    ap.altitudeI = c.altitudeI;
    ap.altitudeD = c.altitudeD;
    ap.altitudeA = c.altitudeA;
    ap.altitudeF = c.altitudeF;
    ap.positionP = c.positionP;
    ap.positionI = c.positionI;
    ap.positionD = c.positionD;
    ap.positionCutoff = c.positionCutoff;
    Flow::Stay
}

/// C: `cms_menuGpsRescuePid` mit `cms_menuGpsRescuePidEntries`
/// (src/main/cms/cms_menu_gps_rescue_multirotor.c:110-138). Eine Zeile je Zeile in C.
#[rustfmt::skip]
pub static PID: Menu = Menu {
    on_enter: Some(pid_enter),
    on_exit: Some(pid_exit),
    on_update: None,
    entries: &[
        Entry::title("--- GPS RESCUE PID---"),
        Entry::u8("ALTITUDE P", |c| &mut c.state.gps_rescue.altitudeP, 0, 200, 1).with(flag::REBOOT_REQUIRED), // 0 .. AUTOPILOT_PID_GAIN_MAX
        Entry::u8("ALTITUDE I", |c| &mut c.state.gps_rescue.altitudeI, 0, 200, 1).with(flag::REBOOT_REQUIRED), // 0 .. AUTOPILOT_PID_GAIN_MAX
        Entry::u8("ALTITUDE D", |c| &mut c.state.gps_rescue.altitudeD, 0, 200, 1).with(flag::REBOOT_REQUIRED), // 0 .. AUTOPILOT_PID_GAIN_MAX
        Entry::u8("ALTITUDE A", |c| &mut c.state.gps_rescue.altitudeA, 0, 200, 1).with(flag::REBOOT_REQUIRED), // 0 .. 200 steht so in C
        Entry::u8("ALTITUDE F", |c| &mut c.state.gps_rescue.altitudeF, 0, 200, 1).with(flag::REBOOT_REQUIRED), // 0 .. 200 steht so in C
        Entry::u8("POSITION P", |c| &mut c.state.gps_rescue.positionP, 0, 200, 1).with(flag::REBOOT_REQUIRED), // 0 .. AUTOPILOT_PID_GAIN_MAX
        Entry::u8("POSITION I", |c| &mut c.state.gps_rescue.positionI, 0, 200, 1).with(flag::REBOOT_REQUIRED), // 0 .. AUTOPILOT_PID_GAIN_MAX
        Entry::u8("POSITION D", |c| &mut c.state.gps_rescue.positionD, 0, 200, 1).with(flag::REBOOT_REQUIRED), // 0 .. AUTOPILOT_PID_GAIN_MAX
        Entry::u8("SMOOTHING", |c| &mut c.state.gps_rescue.positionCutoff, 10, 255, 1).with(flag::REBOOT_REQUIRED), // 10 .. 255 steht so in C
        Entry::back(),
    ],
};

/// C: `cmsx_menuGpsRescueOnEnter` (src/main/cms/cms_menu_gps_rescue_multirotor.c:141)
fn enter(ctx: &mut Ctx) -> Flow {
    let gps = ctx.config.get::<GpsRescueConfig>();
    let ap = ctx.config.get::<AutopilotConfig>();
    let c = &mut ctx.state.gps_rescue;
    c.minStartDistM = gps.minStartDistM;
    c.altitudeMode = gps.altitudeMode;
    c.initialClimbM = gps.initialClimbM;
    c.ascendRate = gps.ascendRate;
    c.returnAltitudeM = gps.returnAltitudeM;
    c.groundSpeedCmS = gps.groundSpeedCmS;
    c.maxAngle = ap.maxAngle;
    c.descentDistanceM = gps.descentDistanceM;
    c.descendRate = gps.descendRate;
    c.landingAltitudeM = ap.landingAltitudeM;
    c.throttleMin = ap.throttleMin;
    c.throttleMax = ap.throttleMax;
    c.hoverThrottle = ap.hoverThrottle;
    c.minSats = gps.minSats;
    c.allowArmingWithoutFix = gps.allowArmingWithoutFix;
    Flow::Stay
}

/// C: `cmsx_menuGpsRescueOnExit` (src/main/cms/cms_menu_gps_rescue_multirotor.c:168)
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.gps_rescue;
    let gps = ctx.config.get_mut::<GpsRescueConfig>();
    gps.minStartDistM = c.minStartDistM;
    gps.altitudeMode = c.altitudeMode;
    gps.initialClimbM = c.initialClimbM;
    gps.ascendRate = c.ascendRate;
    gps.returnAltitudeM = c.returnAltitudeM;
    gps.groundSpeedCmS = c.groundSpeedCmS;
    gps.descentDistanceM = c.descentDistanceM;
    gps.descendRate = c.descendRate;
    gps.minSats = c.minSats;
    gps.allowArmingWithoutFix = c.allowArmingWithoutFix;
    let ap = ctx.config.get_mut::<AutopilotConfig>();
    ap.maxAngle = c.maxAngle;
    ap.landingAltitudeM = c.landingAltitudeM;
    ap.throttleMin = c.throttleMin;
    ap.throttleMax = c.throttleMax;
    ap.hoverThrottle = c.hoverThrottle;
    Flow::Stay
}

/// C: `cmsx_menuGpsRescue` mit `cmsx_menuGpsRescueEntries`
/// (src/main/cms/cms_menu_gps_rescue_multirotor.c:196-234). Eine Zeile je Zeile in C.
#[rustfmt::skip]
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("--- GPS RESCUE ---"),
        Entry::u16("MIN START DIST  M", |c| &mut c.state.gps_rescue.minStartDistM, 5, 30, 1).with(flag::REBOOT_REQUIRED), // GPS_RESCUE_MIN_START_DIST_MIN_M .. GPS_RESCUE_MIN_START_DIST_MAX_M (ohne USE_WING)
        Entry::tab("ALTITUDE MODE", |c| &mut c.state.gps_rescue.altitudeMode, 2, LOOKUP[11]).with(flag::REBOOT_REQUIRED), // lookupTableRescueAltitudeMode
        Entry::u16("INITAL CLIMB    M", |c| &mut c.state.gps_rescue.initialClimbM, 0, 100, 1).with(flag::REBOOT_REQUIRED), // 0 .. GPS_RESCUE_INITIAL_CLIMB_MAX_M
        Entry::u16("ASCEND RATE  CM/S", |c| &mut c.state.gps_rescue.ascendRate, 50, 2500, 1).with(flag::REBOOT_REQUIRED), // GPS_RESCUE_ASCEND_RATE_MIN .. GPS_RESCUE_ASCEND_RATE_MAX
        Entry::u16("RETURN ALT      M", |c| &mut c.state.gps_rescue.returnAltitudeM, 5, 1000, 1).with(flag::REBOOT_REQUIRED), // GPS_RESCUE_RETURN_ALT_MIN_M .. GPS_RESCUE_RETURN_ALT_MAX_M
        Entry::u16("RETURN SPEED CM/S", |c| &mut c.state.gps_rescue.groundSpeedCmS, 200, 3000, 1).with(flag::REBOOT_REQUIRED), // 200 .. GPS_RESCUE_GROUND_SPEED_MAX
        Entry::u8("PITCH ANGLE MAX", |c| &mut c.state.gps_rescue.maxAngle, 10, 70, 1).with(flag::REBOOT_REQUIRED), // AUTOPILOT_MAX_ANGLE_MIN .. AUTOPILOT_MAX_ANGLE_MAX
        Entry::u16("DESCENT DIST    M", |c| &mut c.state.gps_rescue.descentDistanceM, 5, 500, 1).with(flag::REBOOT_REQUIRED), // GPS_RESCUE_DESCENT_DIST_MIN_M .. GPS_RESCUE_DESCENT_DIST_MAX_M
        Entry::u16("DESCENT RATE CM/S", |c| &mut c.state.gps_rescue.descendRate, 25, 500, 1).with(flag::REBOOT_REQUIRED), // GPS_RESCUE_DESCEND_RATE_MIN .. GPS_RESCUE_DESCEND_RATE_MAX
        Entry::u8("LANDING ALT     M", |c| &mut c.state.gps_rescue.landingAltitudeM, 5, 15, 1).with(flag::REBOOT_REQUIRED), // 5 .. 15 steht so in C
        Entry::u16("THROTTLE MIN", |c| &mut c.state.gps_rescue.throttleMin, 1050, 1400, 1).with(flag::REBOOT_REQUIRED), // AUTOPILOT_THROTTLE_MIN_MIN .. AUTOPILOT_THROTTLE_MIN_MAX
        Entry::u16("THROTTLE MAX", |c| &mut c.state.gps_rescue.throttleMax, 1400, 2000, 1).with(flag::REBOOT_REQUIRED), // AUTOPILOT_THROTTLE_MAX_MIN .. AUTOPILOT_THROTTLE_MAX_MAX
        Entry::u16("THROTTLE HOV", |c| &mut c.state.gps_rescue.hoverThrottle, 1100, 1700, 1).with(flag::REBOOT_REQUIRED), // 1100 .. AUTOPILOT_HOVER_THROTTLE_MAX
        Entry::u8("SATS REQUIRED", |c| &mut c.state.gps_rescue.minSats, 5, 50, 1).with(flag::REBOOT_REQUIRED), // GPS_RESCUE_MIN_SATS_MIN .. GPS_RESCUE_MIN_SATS_MAX
        Entry::yes_no("ARM WITHOUT FIX", |c| &mut c.state.gps_rescue.allowArmingWithoutFix).with(flag::REBOOT_REQUIRED),
        Entry::submenu("GPS RESCUE PID", &PID),
        Entry::back(),
    ],
};
