// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Die Menüs `RATE` (Raten, Expo, Gasgrenze) und `LAUNCH CONTROL` (Startrampe).
//! C: `cmsx_menuRateProfile` mit `cmsx_menuRateProfileEntries`
//! (src/main/cms/cms_menu_imu.c:408-444) und `cmsx_menuLaunchControl` mit
//! `cmsx_menuLaunchControlEntries` (src/main/cms/cms_menu_imu.c:484-506,
//! `#ifdef USE_LAUNCH_CONTROL`, hier immer wie in `simplified.rs`).

use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{ControlRateProfiles, PidProfiles};
use bf_io::osd::Text;

use crate::menu::{Ctx, Entry, Flow, Kind, Menu};
use crate::menus::profile_name;

/// Kopien der Einstellungen, solange das Menü offen ist. C: `rateProfile`
/// (src/main/cms/cms_menu_imu.c:77) und `cmsx_launchControl*` (ebd. 447-451).
/// Die Felder heissen wie die der Konfiguration (`ControlRateProfiles`, `PidProfiles`).
/// Das Ratenmenü kopiert das ganze Profil wie das `memcpy` über `sizeof(controlRateConfig_t)`
/// in C (ohne das Füllbyte `_pad31`, das auf beiden Seiten unverändert bleibt), die
/// Startrampe nur die fünf Felder ihrer Zeilen.
#[allow(non_snake_case)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// Überschrift, beim Öffnen eingefroren. C: `rateProfileIndexString`
    /// (src/main/cms/cms_menu_imu.c:76), `MAX_RATE_PROFILE_NAME_LENGTH + 5` = 13 Byte inklusive 0.
    pub heading: [u8; 13],
    pub thrMid8: u8,
    pub thrExpo8: u8,
    pub rates_type: u8,
    pub rcRates: [u8; 3],
    pub rcExpo: [u8; 3],
    pub rates: [u8; 3],
    pub throttle_limit_type: u8,
    pub throttle_limit_percent: u8,
    pub rate_limit: [u16; 3],
    pub profileName: [u8; 9],
    pub quickRatesRcExpo: u8,
    pub thrHover8: u8,
    pub launchControlMode: u8,
    pub launchControlAllowTriggerReset: u8,
    pub launchControlThrottlePercent: u8,
    pub launchControlAngleLimit: u8,
    pub launchControlGain: u8,
}

/// Überschrift mit Profilnummer und -name aus [`Copies::heading`], das `enter` einfriert.
/// C: `setProfileIndexString(rateProfileIndexString, rateProfileIndex,
/// controlRateProfilesMutable(rateProfileIndex)->profileName)` in `cmsx_RateProfileOnEnter`
/// (src/main/cms/cms_menu_imu.c:398-406, `setProfileIndexString` ebd. 79-95): Nummer und Name
/// kommen beide aus dem Profil `state.imu.rate`. Wie in C bleibt der String stehen, bis das
/// Menü neu geöffnet wird; eine spätere Änderung des Namens von aussen ändert die Anzeige
/// nicht.
fn heading(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(&ctx.state.rates.heading);
}

/// C: `cmsx_RateProfileOnEnter` mit `cmsx_RateProfileRead`
/// (src/main/cms/cms_menu_imu.c:381-406). Friert die Überschrift ein und liest
/// `controlRateProfiles(rateProfileIndex)`, also das ganze Profil `state.imu.rate`.
fn enter(ctx: &mut Ctx) -> Flow {
    let p = ctx
        .config
        .get_at::<ControlRateProfiles>(ctx.state.imu.rate.into());
    let mut text = Text::new();
    profile_name(ctx.state.imu.rate, &p.profileName, &mut text);
    let c = &mut ctx.state.rates;
    c.heading = [0; 13];
    let bytes = text.as_bytes();
    let n = bytes.len().min(c.heading.len());
    c.heading[..n].copy_from_slice(&bytes[..n]);
    c.thrMid8 = p.thrMid8;
    c.thrExpo8 = p.thrExpo8;
    c.rates_type = p.rates_type;
    c.rcRates = p.rcRates;
    c.rcExpo = p.rcExpo;
    c.rates = p.rates;
    c.throttle_limit_type = p.throttle_limit_type;
    c.throttle_limit_percent = p.throttle_limit_percent;
    c.rate_limit = p.rate_limit;
    c.profileName = p.profileName;
    c.quickRatesRcExpo = p.quickRatesRcExpo;
    c.thrHover8 = p.thrHover8;
    Flow::Stay
}

/// C: `cmsx_RateProfileWriteback` (src/main/cms/cms_menu_imu.c:388-396). Schreibt das ganze
/// Profil zurück, in `controlRateProfilesMutable(rateProfileIndex)`, also in das Profil
/// `state.imu.rate`.
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.rates;
    let p = ctx
        .config
        .get_at_mut::<ControlRateProfiles>(ctx.state.imu.rate.into());
    p.thrMid8 = c.thrMid8;
    p.thrExpo8 = c.thrExpo8;
    p.rates_type = c.rates_type;
    p.rcRates = c.rcRates;
    p.rcExpo = c.rcExpo;
    p.rates = c.rates;
    p.throttle_limit_type = c.throttle_limit_type;
    p.throttle_limit_percent = c.throttle_limit_percent;
    p.rate_limit = c.rate_limit;
    p.profileName = c.profileName;
    p.quickRatesRcExpo = c.quickRatesRcExpo;
    p.thrHover8 = c.thrHover8;
    Flow::Stay
}

/// C: `cmsx_menuRateProfile` mit `cmsx_menuRateProfileEntries`
/// (src/main/cms/cms_menu_imu.c:408-444). Eine Zeile je Zeile in C, `OME_END` entfällt.
/// Grenzwerte aus src/main/fc/rc_controls.h:86-100.
#[rustfmt::skip]
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::new("-- RATE --", Kind::Label(Some(heading))), // Daten: rateProfileIndexString
        Entry::float("RC R RATE", |c| &mut c.state.rates.rcRates[0], [1, 255, 1], 10), // 1 .. CONTROL_RATE_CONFIG_RC_RATES_MAX
        Entry::float("RC P RATE", |c| &mut c.state.rates.rcRates[1], [1, 255, 1], 10), // 1 .. CONTROL_RATE_CONFIG_RC_RATES_MAX
        Entry::float("RC Y RATE", |c| &mut c.state.rates.rcRates[2], [1, 255, 1], 10), // 1 .. CONTROL_RATE_CONFIG_RC_RATES_MAX
        Entry::float("ROLL SUPER", |c| &mut c.state.rates.rates[0], [0, 255, 1], 10), // 0 .. CONTROL_RATE_CONFIG_RATE_MAX
        Entry::float("PITCH SUPER", |c| &mut c.state.rates.rates[1], [0, 255, 1], 10), // 0 .. CONTROL_RATE_CONFIG_RATE_MAX
        Entry::float("YAW SUPER", |c| &mut c.state.rates.rates[2], [0, 255, 1], 10), // 0 .. CONTROL_RATE_CONFIG_RATE_MAX
        Entry::float("RC R EXPO", |c| &mut c.state.rates.rcExpo[0], [0, 100, 1], 10),
        Entry::float("RC P EXPO", |c| &mut c.state.rates.rcExpo[1], [0, 100, 1], 10),
        Entry::float("RC Y EXPO", |c| &mut c.state.rates.rcExpo[2], [0, 100, 1], 10),
        Entry::u8("THR MID", |c| &mut c.state.rates.thrMid8, 0, 100, 1), // 0 .. CONTROL_RATE_CONFIG_THR_MID_MAX
        Entry::u8("THR EXPO", |c| &mut c.state.rates.thrExpo8, 0, 100, 1), // 0 .. CONTROL_RATE_CONFIG_THR_EXPO_MAX
        Entry::u8("THR HOVER", |c| &mut c.state.rates.thrHover8, 0, 100, 1), // 0 .. CONTROL_RATE_CONFIG_THR_HOVER_MAX
        Entry::tab("THR LIM TYPE", |c| &mut c.state.rates.throttle_limit_type, 2, LOOKUP[42]), // THROTTLE_LIMIT_TYPE_COUNT - 1, lookupTableThrottleLimitType
        Entry::u8("THR LIM %", |c| &mut c.state.rates.throttle_limit_percent, 25, 100, 1), // CONTROL_RATE_CONFIG_THROTTLE_LIMIT_PERCENT_MIN .. …_MAX
        Entry::back(),
    ],
};

/// C: `cmsx_launchControlOnEnter` (src/main/cms/cms_menu_imu.c:453-466). Liest
/// `pidProfiles(pidProfileIndex)`, also das Profil `state.imu.pid`, nicht das aktive.
fn launch_enter(ctx: &mut Ctx) -> Flow {
    let p = ctx.config.get_at::<PidProfiles>(ctx.state.imu.pid.into());
    let c = &mut ctx.state.rates;
    c.launchControlMode = p.launchControlMode;
    c.launchControlAllowTriggerReset = p.launchControlAllowTriggerReset;
    c.launchControlThrottlePercent = p.launchControlThrottlePercent;
    c.launchControlAngleLimit = p.launchControlAngleLimit;
    c.launchControlGain = p.launchControlGain;
    Flow::Stay
}

/// C: `cmsx_launchControlOnExit` (src/main/cms/cms_menu_imu.c:468-482). Schreibt in
/// `pidProfilesMutable(pidProfileIndex)`, also in das Profil `state.imu.pid`, nicht in das
/// aktive. Anders als das PID-Menü ruft C hier kein `pidInitConfig` auf.
fn launch_exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.rates;
    let p = ctx
        .config
        .get_at_mut::<PidProfiles>(ctx.state.imu.pid.into());
    p.launchControlMode = c.launchControlMode;
    p.launchControlAllowTriggerReset = c.launchControlAllowTriggerReset;
    p.launchControlThrottlePercent = c.launchControlThrottlePercent;
    p.launchControlAngleLimit = c.launchControlAngleLimit;
    p.launchControlGain = c.launchControlGain;
    Flow::Stay
}

/// C: `cmsx_menuLaunchControl` mit `cmsx_menuLaunchControlEntries`
/// (src/main/cms/cms_menu_imu.c:484-506, `#ifdef USE_LAUNCH_CONTROL`, hier immer).
/// Eine Zeile je Zeile in C, `OME_END` entfällt. Die Überschrift trägt in C
/// `pidProfileIndexString` als Daten; `cmsx_launchControlOnEnter` setzt diesen Puffer nie,
/// darum bleibt er beim direkten Öffnen leer und zeigt sonst einen alten Stand (C-Fund).
/// `LAUNCH_CONTROL_THROTTLE_TRIGGER_MAX` = 90 (src/main/fc/core.h:63).
#[rustfmt::skip]
pub static LAUNCH: Menu = Menu {
    on_enter: Some(launch_enter),
    on_exit: Some(launch_exit),
    on_update: None,
    entries: &[
        Entry::title("-- LAUNCH CONTROL --"), // Daten: pidProfileIndexString, von diesem Menü nie gesetzt
        Entry::tab("MODE", |c| &mut c.state.rates.launchControlMode, 2, LOOKUP[49]), // LAUNCH_CONTROL_MODE_COUNT - 1, osdLaunchControlModeNames
        Entry::yes_no("ALLOW RESET", |c| &mut c.state.rates.launchControlAllowTriggerReset),
        Entry::u8("TRIGGER THROTTLE", |c| &mut c.state.rates.launchControlThrottlePercent, 0, 90, 1), // 0 .. LAUNCH_CONTROL_THROTTLE_TRIGGER_MAX
        Entry::u8("ANGLE LIMIT", |c| &mut c.state.rates.launchControlAngleLimit, 0, 80, 1),
        Entry::u8("ITERM GAIN", |c| &mut c.state.rates.launchControlGain, 0, 200, 1),
        Entry::back(),
    ],
};
