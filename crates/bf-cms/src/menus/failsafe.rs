// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_failsafe.c
//! FAILSAFE-Menü: Verfahren, Guard-Zeit, Landezeit und Gas in Stufe 2.

use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::FailsafeConfig;

use crate::menu::{flag, Ctx, Entry, Flow, Menu};
use crate::menus::gps_rescue;

/// Kopien der Einstellungen, solange das Menü offen ist.
/// C: die statischen Variablen in `cms_menu_failsafe.c`, sie bleiben über das Schliessen hinaus stehen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// C: `failsafeConfig_failsafe_procedure` (src/main/cms/cms_menu_failsafe.c:46)
    pub failsafe_procedure: u8,
    /// C: `failsafeConfig_failsafe_delay` (src/main/cms/cms_menu_failsafe.c:47)
    pub failsafe_delay: u8,
    /// C: `failsafeConfig_failsafe_landing_time` (src/main/cms/cms_menu_failsafe.c:48)
    pub failsafe_landing_time: u8,
    /// C: `failsafeConfig_failsafe_throttle` (src/main/cms/cms_menu_failsafe.c:49)
    pub failsafe_throttle: u16,
}

/// C: `cmsx_Failsafe_onEnter` (src/main/cms/cms_menu_failsafe.c:51)
fn enter(ctx: &mut Ctx) -> Flow {
    let cfg = ctx.config.get::<FailsafeConfig>();
    let copies = &mut ctx.state.failsafe;
    copies.failsafe_procedure = cfg.failsafe_procedure;
    copies.failsafe_delay = cfg.failsafe_delay;
    copies.failsafe_landing_time = cfg.failsafe_landing_time;
    copies.failsafe_throttle = cfg.failsafe_throttle;
    Flow::Stay
}

/// C: `cmsx_Failsafe_onExit` (src/main/cms/cms_menu_failsafe.c:63)
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let copies = &ctx.state.failsafe;
    let cfg = ctx.config.get_mut::<FailsafeConfig>();
    cfg.failsafe_procedure = copies.failsafe_procedure;
    cfg.failsafe_delay = copies.failsafe_delay;
    cfg.failsafe_landing_time = copies.failsafe_landing_time;
    cfg.failsafe_throttle = copies.failsafe_throttle;
    Flow::Stay
}

/// C: `&failsafeConfig_failsafe_procedure` (src/main/cms/cms_menu_failsafe.c:80)
fn at_procedure<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.failsafe.failsafe_procedure
}

/// C: `&failsafeConfig_failsafe_delay` (src/main/cms/cms_menu_failsafe.c:81)
fn at_delay<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.failsafe.failsafe_delay
}

/// C: `&failsafeConfig_failsafe_landing_time` (src/main/cms/cms_menu_failsafe.c:82)
fn at_landing_time<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.failsafe.failsafe_landing_time
}

/// C: `&failsafeConfig_failsafe_throttle` (src/main/cms/cms_menu_failsafe.c:83)
fn at_throttle<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut ctx.state.failsafe.failsafe_throttle
}

/// FAILSAFE. C: `cmsx_menuFailsafe` (src/main/cms/cms_menu_failsafe.c:91)
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("-- FAILSAFE --"),
        // C: Maximum `FAILSAFE_PROCEDURE_COUNT - 1` = 2 mit `USE_GPS_RESCUE`
        // (src/main/flight/failsafe.h:67), Namen `failsafeProcedureNames`
        // (src/main/flight/failsafe.c:97). Das ist Tabelle 29 in `LOOKUP`; die Zählung
        // prüft der Test.
        Entry::tab("PROCEDURE", at_procedure, 2, LOOKUP[29]).with(flag::REBOOT_REQUIRED),
        // C: Minimum `PERIOD_RXDATA_RECOVERY / MILLIS_PER_TENTH_SECOND` = 100 / 100 = 1
        // (src/main/flight/failsafe.h:32 und :26), Maximum 200, Schritt 1, Faktor 100
        Entry::float("GUARD TIME", at_delay, [1, 200, 1], 100).with(flag::REBOOT_REQUIRED),
        // C: Maximum `FAILSAFE_LANDING_TIME_MAX` = 250 (src/main/flight/failsafe.h:36)
        Entry::u8("LANDING_TIME", at_landing_time, 0, 250, 1).with(flag::REBOOT_REQUIRED),
        // C: `PWM_PULSE_MIN` = 750 bis `PWM_PULSE_MAX` = 2250 (src/main/rx/rx.h:42)
        Entry::u16("STAGE 2 THROTTLE", at_throttle, 750, 2250, 1).with(flag::REBOOT_REQUIRED),
        // C: `#ifdef USE_CMS_GPS_RESCUE_MENU` (src/main/cms/cms_menu_failsafe.c:84); nach
        // C-FIX(F-103) ist das Menü in jedem Bau da. Das Menü selbst folgt in T-1590.
        Entry::submenu("GPS RESCUE", &gps_rescue::MENU),
        Entry::back(),
    ],
};
