// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_ledstrip.c
//! LED-STRIP-Menü: Einschalten, Profil, Farben und Blinkperioden.

use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{FeatureConfig, LedStripConfig};

use crate::menu::{Ctx, Entry, Flow, Menu};

/// C: `FEATURE_LED_STRIP` = 1 << 16 (src/main/config/feature.h:63)
const FEATURE_LED_STRIP: u32 = 1 << 16;

/// C: `LED_PROFILE_COUNT` = 3 (src/main/io/ledstrip.h:154-160); `USE_LED_STRIP_STATUS_MODE`
/// steht bei jedem Bau mit `USE_LED_STRIP` (src/main/target/common_pre.h:363).
const LED_PROFILE_COUNT: u8 = 3;

/// C: `COLOR_COUNT` = 14 (src/main/io/ledstrip.h:82-97)
const COLOR_COUNT: u8 = 14;

/// Kopien der Einstellungen, solange das Menü offen ist.
/// C: die statischen Variablen in `cms_menu_ledstrip.c`, sie bleiben über das Schliessen hinaus stehen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// C: `cmsx_FeatureLedstrip` (src/main/cms/cms_menu_ledstrip.c:50)
    pub feature_ledstrip: u8,
    /// C: `cmsx_ledProfile` (src/main/cms/cms_menu_ledstrip.c:51), Feld `ledstrip_profile`
    pub ledstrip_profile: u8,
    /// C: `cmsx_ledRaceColor` (src/main/cms/cms_menu_ledstrip.c:52), Feld `ledstrip_race_color`
    pub ledstrip_race_color: u8,
    /// C: `cmsx_ledBeaconColor` (src/main/cms/cms_menu_ledstrip.c:53), Feld `ledstrip_beacon_color`
    pub ledstrip_beacon_color: u8,
    /// C: `cmsx_ledBeaconPeriod` (src/main/cms/cms_menu_ledstrip.c:54), Feld `ledstrip_beacon_period_ms`
    pub ledstrip_beacon_period_ms: u16,
    /// C: `cmsx_ledBeaconOnPercent` (src/main/cms/cms_menu_ledstrip.c:55), Feld `ledstrip_beacon_percent`
    pub ledstrip_beacon_percent: u8,
    /// C: `cmsx_ledBeaconArmedOnly` (src/main/cms/cms_menu_ledstrip.c:56), Feld `ledstrip_beacon_armed_only`
    pub ledstrip_beacon_armed_only: u8,
    /// C: `cmsx_ledVisualBeeper` (src/main/cms/cms_menu_ledstrip.c:57), Feld `ledstrip_visual_beeper`
    pub ledstrip_visual_beeper: u8,
    /// C: `cmsx_ledVisualBeeperColor` (src/main/cms/cms_menu_ledstrip.c:58), Feld `ledstrip_visual_beeper_color`
    pub ledstrip_visual_beeper_color: u8,
}

/// C: `cmsx_Ledstrip_OnEnter` (src/main/cms/cms_menu_ledstrip.c:68)
fn enter(ctx: &mut Ctx) -> Flow {
    let copies = &mut ctx.state.ledstrip;
    // C: `featureIsEnabled(FEATURE_LED_STRIP)` liest die Laufzeitmaske
    // (src/main/config/feature.c:124), die beim Start aus `enabledFeatures` entsteht
    // (`featureInit`, src/main/config/config.c:784). bf-cms hat keinen Kanal für die
    // Laufzeitmaske; Rust liest die Konfiguration (Abweichung bei CLI/MSP ohne Neustart).
    copies.feature_ledstrip =
        u8::from(ctx.config.get::<FeatureConfig>().enabledFeatures & FEATURE_LED_STRIP != 0);
    let cfg = ctx.config.get::<LedStripConfig>();
    copies.ledstrip_profile = cfg.ledstrip_profile;
    copies.ledstrip_race_color = cfg.ledstrip_race_color;
    copies.ledstrip_beacon_color = cfg.ledstrip_beacon_color;
    copies.ledstrip_beacon_period_ms = cfg.ledstrip_beacon_period_ms;
    copies.ledstrip_beacon_percent = cfg.ledstrip_beacon_percent;
    copies.ledstrip_beacon_armed_only = cfg.ledstrip_beacon_armed_only;
    copies.ledstrip_visual_beeper = cfg.ledstrip_visual_beeper;
    copies.ledstrip_visual_beeper_color = cfg.ledstrip_visual_beeper_color;
    Flow::Stay
}

/// C: `cmsx_Ledstrip_OnExit` (src/main/cms/cms_menu_ledstrip.c:85)
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let copies = &ctx.state.ledstrip;
    let on = copies.feature_ledstrip != 0;
    // C: `featureEnableImmediate(FEATURE_LED_STRIP)` bzw. `featureDisableImmediate` schreiben
    // die Konfiguration sofort, nicht erst beim Speichern (src/main/config/feature.c:139-151).
    let enabled = &mut ctx.config.get_mut::<FeatureConfig>().enabledFeatures;
    if on {
        *enabled |= FEATURE_LED_STRIP;
    } else {
        *enabled &= !FEATURE_LED_STRIP;
    }
    // C: `ledStripEnable()` bzw. `ledStripDisable()`; der Aufrufer führt sie nach dem
    // Durchlauf aus.
    ctx.ask.led_strip = Some(on);
    // C: `setLedProfile` schreibt die Nummer nur, wenn sie unter `LED_PROFILE_COUNT` liegt
    // (src/main/io/ledstrip.c:1629).
    if copies.ledstrip_profile < LED_PROFILE_COUNT {
        ctx.config.get_mut::<LedStripConfig>().ledstrip_profile = copies.ledstrip_profile;
    }
    let cfg = ctx.config.get_mut::<LedStripConfig>();
    cfg.ledstrip_race_color = copies.ledstrip_race_color;
    cfg.ledstrip_beacon_color = copies.ledstrip_beacon_color;
    cfg.ledstrip_beacon_period_ms = copies.ledstrip_beacon_period_ms;
    cfg.ledstrip_beacon_percent = copies.ledstrip_beacon_percent;
    cfg.ledstrip_beacon_armed_only = copies.ledstrip_beacon_armed_only;
    cfg.ledstrip_visual_beeper = copies.ledstrip_visual_beeper;
    cfg.ledstrip_visual_beeper_color = copies.ledstrip_visual_beeper_color;
    Flow::Stay
}

/// C: `&cmsx_FeatureLedstrip` (src/main/cms/cms_menu_ledstrip.c:113)
fn at_feature_ledstrip<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.ledstrip.feature_ledstrip
}

/// C: `&cmsx_ledProfile` (src/main/cms/cms_menu_ledstrip.c:114)
fn at_ledstrip_profile<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.ledstrip.ledstrip_profile
}

/// C: `&cmsx_ledRaceColor` (src/main/cms/cms_menu_ledstrip.c:115)
fn at_ledstrip_race_color<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.ledstrip.ledstrip_race_color
}

/// C: `&cmsx_ledBeaconColor` (src/main/cms/cms_menu_ledstrip.c:116)
fn at_ledstrip_beacon_color<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.ledstrip.ledstrip_beacon_color
}

/// C: `&cmsx_ledBeaconPeriod` (src/main/cms/cms_menu_ledstrip.c:117)
fn at_ledstrip_beacon_period_ms<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut ctx.state.ledstrip.ledstrip_beacon_period_ms
}

/// C: `&cmsx_ledBeaconOnPercent` (src/main/cms/cms_menu_ledstrip.c:118)
fn at_ledstrip_beacon_percent<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.ledstrip.ledstrip_beacon_percent
}

/// C: `&cmsx_ledBeaconArmedOnly` (src/main/cms/cms_menu_ledstrip.c:119)
fn at_ledstrip_beacon_armed_only<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.ledstrip.ledstrip_beacon_armed_only
}

/// C: `&cmsx_ledVisualBeeper` (src/main/cms/cms_menu_ledstrip.c:120)
fn at_ledstrip_visual_beeper<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.ledstrip.ledstrip_visual_beeper
}

/// C: `&cmsx_ledVisualBeeperColor` (src/main/cms/cms_menu_ledstrip.c:121)
fn at_ledstrip_visual_beeper_color<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.ledstrip.ledstrip_visual_beeper_color
}

/// LED STRIP. C: `cmsx_menuLedstrip` (src/main/cms/cms_menu_ledstrip.c:126)
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("-- LED STRIP --"),
        Entry::yes_no("ENABLED", at_feature_ledstrip),
        // C: Maximum `LED_PROFILE_COUNT - 1` = 2 (src/main/io/ledstrip.h:159), Namen
        // `ledProfileNames` (src/main/cms/cms_menu_ledstrip.c:60), inhaltgleich mit
        // `lookupTableLEDProfile` (src/main/cli/settings.c:479). Das ist Tabelle 52 in
        // `LOOKUP`; die Zählung prüft der Test.
        Entry::tab(
            "PROFILE",
            at_ledstrip_profile,
            LED_PROFILE_COUNT - 1,
            LOOKUP[52],
        ),
        // C: Maximum `COLOR_COUNT - 1` = 13 (src/main/io/ledstrip.h:96), Namen
        // `lookupTableLedstripColors` (src/main/cli/settings.c:489). Das ist Tabelle 53 in
        // `LOOKUP`; die Zählung prüft der Test.
        Entry::tab(
            "RACE COLOR",
            at_ledstrip_race_color,
            COLOR_COUNT - 1,
            LOOKUP[53],
        ),
        Entry::tab(
            "BEACON COLOR",
            at_ledstrip_beacon_color,
            COLOR_COUNT - 1,
            LOOKUP[53],
        ),
        // C: 50 bis 10000, Schritt 10 (src/main/cms/cms_menu_ledstrip.c:117)
        Entry::u16("BEACON PERIOD", at_ledstrip_beacon_period_ms, 50, 10000, 10),
        // C: 0 bis 100, Schritt 1 (src/main/cms/cms_menu_ledstrip.c:118)
        Entry::u8("BEACON ON %", at_ledstrip_beacon_percent, 0, 100, 1),
        Entry::yes_no("BEACON ARMED ONLY", at_ledstrip_beacon_armed_only),
        Entry::yes_no("VISUAL BEEPER", at_ledstrip_visual_beeper),
        Entry::tab(
            "VISUAL COLOR",
            at_ledstrip_visual_beeper_color,
            COLOR_COUNT - 1,
            LOOKUP[53],
        ),
        Entry::back(),
    ],
};
