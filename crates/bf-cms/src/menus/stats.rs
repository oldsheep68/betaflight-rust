// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_persistent_stats.c
//! PERSISTENT STATS-Menü: Gesamtzahlen über alle Flüge und die Einstellungen dazu.

use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::StatsConfig;

use crate::menu::{Ctx, Entry, Flow, Menu, MenuScreen};

/// C: `STATS_OFF` (src/main/pg/stats.h:26)
const STATS_OFF: i8 = -1;

/// Kopien der Einstellungen, solange das Menü offen ist.
/// C: die statischen Variablen in `cms_menu_persistent_stats.c`, sie bleiben über das Schliessen hinaus stehen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// C: `stats_total_flights` (src/main/cms/cms_menu_persistent_stats.c:40)
    pub stats_total_flights: u32,
    /// C: `stats_total_time_s` (src/main/cms/cms_menu_persistent_stats.c:41)
    pub stats_total_time_s: u32,
    /// C: `stats_total_dist_m` (src/main/cms/cms_menu_persistent_stats.c:42)
    pub stats_total_dist_m: u32,
    /// C: `stats_min_armed_time_s` (src/main/cms/cms_menu_persistent_stats.c:43)
    pub stats_min_armed_time_s: i8,
    /// C: `statsEnabled` (src/main/cms/cms_menu_persistent_stats.c:44)
    pub stats_enabled: u8,
}

/// C: `cmsx_PersistentStats_onEnter` (src/main/cms/cms_menu_persistent_stats.c:46)
fn enter(ctx: &mut Ctx) -> Flow {
    let cfg = ctx.config.get::<StatsConfig>();
    let copies = &mut ctx.state.stats;
    copies.stats_total_flights = cfg.stats_total_flights;
    copies.stats_total_time_s = cfg.stats_total_time_s;
    copies.stats_total_dist_m = cfg.stats_total_dist_m;
    copies.stats_enabled = u8::from(cfg.stats_min_armed_time_s != STATS_OFF);
    copies.stats_min_armed_time_s = if copies.stats_enabled != 0 {
        cfg.stats_min_armed_time_s
    } else {
        0
    };
    Flow::Stay
}

/// C: `cmsx_PersistentStats_onExit` (src/main/cms/cms_menu_persistent_stats.c:59)
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let copies = &ctx.state.stats;
    let cfg = ctx.config.get_mut::<StatsConfig>();
    cfg.stats_total_flights = copies.stats_total_flights;
    cfg.stats_total_time_s = copies.stats_total_time_s;
    cfg.stats_total_dist_m = copies.stats_total_dist_m;
    cfg.stats_min_armed_time_s = if copies.stats_enabled != 0 {
        copies.stats_min_armed_time_s
    } else {
        STATS_OFF
    };
    Flow::Stay
}

/// C: `cmsx_ResetStats` (src/main/cms/cms_menu_persistent_stats.c:72)
fn reset(ctx: &mut Ctx, screen: &mut dyn MenuScreen) -> Flow {
    let copies = &mut ctx.state.stats;
    copies.stats_total_flights = 0;
    copies.stats_total_time_s = 0;
    copies.stats_total_dist_m = 0;
    ctx.clear(screen);
    screen.redraw();
    Flow::Stay
}

/// C: `&stats_total_flights` (src/main/cms/cms_menu_persistent_stats.c:89)
fn at_stats_total_flights<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u32 {
    &mut ctx.state.stats.stats_total_flights
}

/// C: `&stats_total_time_s` (src/main/cms/cms_menu_persistent_stats.c:90)
fn at_stats_total_time_s<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u32 {
    &mut ctx.state.stats.stats_total_time_s
}

/// C: `&stats_total_dist_m` (src/main/cms/cms_menu_persistent_stats.c:91)
fn at_stats_total_dist_m<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u32 {
    &mut ctx.state.stats.stats_total_dist_m
}

/// C: `&statsEnabled` (src/main/cms/cms_menu_persistent_stats.c:94)
fn at_stats_enabled<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.stats.stats_enabled
}

/// C: `&stats_min_armed_time_s` (src/main/cms/cms_menu_persistent_stats.c:95)
fn at_stats_min_armed_time_s<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i8 {
    &mut ctx.state.stats.stats_min_armed_time_s
}

/// PERSISTENT STATS. C: `cmsx_menuPersistentStats` (src/main/cms/cms_menu_persistent_stats.c:101)
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("-- PERSISTENT STATS --"),
        // C: 0 bis `UINT32_MAX`, Schritt 1 (src/main/cms/cms_menu_persistent_stats.c:89)
        Entry::u32("FLIGHTS", at_stats_total_flights, 0, u32::MAX, 1),
        // C: 0 bis `UINT32_MAX`, Schritt 1 (src/main/cms/cms_menu_persistent_stats.c:90)
        Entry::u32("TIME(sec)", at_stats_total_time_s, 0, u32::MAX, 1),
        // C: 0 bis `UINT32_MAX`, Schritt 1 (src/main/cms/cms_menu_persistent_stats.c:91)
        Entry::u32("DIST(m)", at_stats_total_dist_m, 0, u32::MAX, 1),
        Entry::call("RESET STATS", reset),
        Entry::title("--- SETTINGS ---"),
        // C: Maximum 1, Namen `lookupTableOffOn` (src/main/cli/settings.c:161).
        // Das ist Tabelle 0 in `LOOKUP`; die Zählung prüft der Test.
        Entry::tab("ENABLED", at_stats_enabled, 1, LOOKUP[0]),
        // C: 0 bis `INT8_MAX`, Schritt 1 (src/main/cms/cms_menu_persistent_stats.c:95)
        Entry::i8(
            "MIN ARMED TIME(sec)",
            at_stats_min_armed_time_s,
            0,
            i8::MAX,
            1,
        ),
        Entry::back(),
    ],
};
