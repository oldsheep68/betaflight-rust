// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_power.c
//! POWER-Menü: Spannungs- und Strommessung, Akkuprofil.

use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{
    BatteryConfig, BatteryProfiles, CurrentSensorADCConfig, CurrentSensorVirtualConfig,
    SystemConfig, VoltageSensorADCConfig,
};

use crate::menu::{flag, Ctx, Entry, Flow, Menu};

/// Kopien der Einstellungen, solange das Menü offen ist.
/// C: die statischen Variablen in `cms_menu_power.c`, sie bleiben über das Schliessen hinaus stehen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// C: `batteryConfig_voltageMeterSource` (src/main/cms/cms_menu_power.c:42)
    pub voltage_meter_source: u8,
    /// C: `batteryConfig_currentMeterSource` (src/main/cms/cms_menu_power.c:43)
    pub current_meter_source: u8,
    /// C: `cmsBatteryProfileIndex` (src/main/cms/cms_menu_power.c:45)
    pub battery_profile_index: u8,
    /// C: `batteryConfig_vbatmincellvoltage` (src/main/cms/cms_menu_power.c:46)
    pub vbatmincellvoltage: u16,
    /// C: `batteryConfig_vbatmaxcellvoltage` (src/main/cms/cms_menu_power.c:47)
    pub vbatmaxcellvoltage: u16,
    /// C: `batteryConfig_vbatwarningcellvoltage` (src/main/cms/cms_menu_power.c:48)
    pub vbatwarningcellvoltage: u16,
    /// C: `voltageSensorADCConfig_vbatscale` (src/main/cms/cms_menu_power.c:50)
    pub vbatscale: u8,
    /// C: `currentSensorADCConfig_scale` (src/main/cms/cms_menu_power.c:52)
    pub adc_scale: i16,
    /// C: `currentSensorADCConfig_offset` (src/main/cms/cms_menu_power.c:53)
    pub adc_offset: i16,
    /// C: `currentSensorVirtualConfig_scale` (src/main/cms/cms_menu_power.c:56)
    pub virt_scale: i16,
    /// C: `currentSensorVirtualConfig_offset` (src/main/cms/cms_menu_power.c:57)
    pub virt_offset: u16,
}

/// C: `cmsx_Power_onEnter` (src/main/cms/cms_menu_power.c:60)
fn enter(ctx: &mut Ctx) -> Flow {
    let copies = &mut ctx.state.power;
    copies.voltage_meter_source = ctx.config.get::<BatteryConfig>().voltageMeterSource;
    copies.current_meter_source = ctx.config.get::<BatteryConfig>().currentMeterSource;

    copies.battery_profile_index = ctx.config.get::<SystemConfig>().activeBatteryProfile;
    let profile = ctx
        .config
        .get_at::<BatteryProfiles>(copies.battery_profile_index.into());
    copies.vbatmincellvoltage = profile.vbatmincellvoltage;
    copies.vbatmaxcellvoltage = profile.vbatmaxcellvoltage;
    copies.vbatwarningcellvoltage = profile.vbatwarningcellvoltage;

    copies.vbatscale = ctx.config.get_at::<VoltageSensorADCConfig>(0).vbatscale;

    copies.adc_scale = ctx.config.get::<CurrentSensorADCConfig>().scale;
    copies.adc_offset = ctx.config.get::<CurrentSensorADCConfig>().offset;

    // C: `#ifdef USE_VIRTUAL_CURRENT_METER` (src/main/target/common_pre.h:397), in jedem Bau an.
    copies.virt_scale = ctx.config.get::<CurrentSensorVirtualConfig>().scale;
    copies.virt_offset = ctx.config.get::<CurrentSensorVirtualConfig>().offset;
    Flow::Stay
}

/// C: `cmsx_Power_onExit` (src/main/cms/cms_menu_power.c:85)
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let copies = &ctx.state.power;
    ctx.config.get_mut::<BatteryConfig>().voltageMeterSource = copies.voltage_meter_source;
    ctx.config.get_mut::<BatteryConfig>().currentMeterSource = copies.current_meter_source;

    let profile = ctx
        .config
        .get_at_mut::<BatteryProfiles>(copies.battery_profile_index.into());
    profile.vbatmincellvoltage = copies.vbatmincellvoltage;
    profile.vbatmaxcellvoltage = copies.vbatmaxcellvoltage;
    profile.vbatwarningcellvoltage = copies.vbatwarningcellvoltage;

    ctx.config.get_at_mut::<VoltageSensorADCConfig>(0).vbatscale = copies.vbatscale;

    ctx.config.get_mut::<CurrentSensorADCConfig>().scale = copies.adc_scale;
    ctx.config.get_mut::<CurrentSensorADCConfig>().offset = copies.adc_offset;

    ctx.config.get_mut::<CurrentSensorVirtualConfig>().scale = copies.virt_scale;
    ctx.config.get_mut::<CurrentSensorVirtualConfig>().offset = copies.virt_offset;
    Flow::Stay
}

/// C: `&batteryConfig_voltageMeterSource` (src/main/cms/cms_menu_power.c:114)
fn at_voltage_meter_source<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.power.voltage_meter_source
}

/// C: `&batteryConfig_currentMeterSource` (src/main/cms/cms_menu_power.c:115)
fn at_current_meter_source<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.power.current_meter_source
}

/// C: `&batteryConfig_vbatmincellvoltage` (src/main/cms/cms_menu_power.c:117)
fn at_vbatmincellvoltage<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut ctx.state.power.vbatmincellvoltage
}

/// C: `&batteryConfig_vbatmaxcellvoltage` (src/main/cms/cms_menu_power.c:118)
fn at_vbatmaxcellvoltage<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut ctx.state.power.vbatmaxcellvoltage
}

/// C: `&batteryConfig_vbatwarningcellvoltage` (src/main/cms/cms_menu_power.c:119)
fn at_vbatwarningcellvoltage<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut ctx.state.power.vbatwarningcellvoltage
}

/// C: `&voltageSensorADCConfig_vbatscale` (src/main/cms/cms_menu_power.c:121)
fn at_vbatscale<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.power.vbatscale
}

/// C: `&currentSensorADCConfig_scale` (src/main/cms/cms_menu_power.c:123)
fn at_adc_scale<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.power.adc_scale
}

/// C: `&currentSensorADCConfig_offset` (src/main/cms/cms_menu_power.c:124)
fn at_adc_offset<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.power.adc_offset
}

/// C: `&currentSensorVirtualConfig_scale` (src/main/cms/cms_menu_power.c:127)
fn at_virt_scale<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.power.virt_scale
}

/// C: `&currentSensorVirtualConfig_offset` (src/main/cms/cms_menu_power.c:128)
fn at_virt_offset<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut ctx.state.power.virt_offset
}

/// POWER. C: `cmsx_menuPower` (src/main/cms/cms_menu_power.c:135)
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("-- POWER --"),
        // C: Maximum `VOLTAGE_METER_COUNT - 1` = 2 (src/main/sensors/voltage.h:43),
        // Namen `voltageMeterSourceNames` (src/main/sensors/voltage.c:51).
        // Das ist Tabelle 16 in `LOOKUP`; die Zählung prüft der Test.
        Entry::tab("V METER", at_voltage_meter_source, 2, LOOKUP[16]).with(flag::REBOOT_REQUIRED),
        // C: Maximum `CURRENT_METER_COUNT - 1` = 4 (src/main/sensors/current.h:32),
        // Namen `currentMeterSourceNames` (src/main/sensors/current.c:45).
        // Das ist Tabelle 15 in `LOOKUP`; die Zählung prüft der Test.
        Entry::tab("I METER", at_current_meter_source, 4, LOOKUP[15]).with(flag::REBOOT_REQUIRED),
        // C: `VBAT_CELL_VOTAGE_RANGE_MIN` = 100 bis `VBAT_CELL_VOTAGE_RANGE_MAX` = 500
        // (src/main/sensors/battery.h:33-34), Schritt 1
        Entry::u16("VBAT CLMIN", at_vbatmincellvoltage, 100, 500, 1),
        Entry::u16("VBAT CLMAX", at_vbatmaxcellvoltage, 100, 500, 1),
        Entry::u16("VBAT CLWARN", at_vbatwarningcellvoltage, 100, 500, 1),
        // C: `VBAT_SCALE_MIN` = 0 bis `VBAT_SCALE_MAX` = 255
        // (src/main/sensors/voltage.h:75-76), Schritt 1
        Entry::u8("VBAT SCALE", at_vbatscale, 0, 255, 1),
        // C: -16000 bis 16000, Schritt 5 (src/main/cms/cms_menu_power.c:123)
        Entry::i16("IBAT SCALE", at_adc_scale, -16000, 16000, 5),
        // C: -32000 bis 32000, Schritt 5 (src/main/cms/cms_menu_power.c:124)
        Entry::i16("IBAT OFFSET", at_adc_offset, -32000, 32000, 5),
        // C: `#ifdef USE_VIRTUAL_CURRENT_METER` (src/main/cms/cms_menu_power.c:126); das Flag
        // steht in src/main/target/common_pre.h:397 und ist in jedem Bau an.
        Entry::i16("IBAT VIRT SCALE", at_virt_scale, -16000, 16000, 5),
        Entry::u16("IBAT VIRT OFFSET", at_virt_offset, 0, 16000, 5),
        Entry::back(),
    ],
};
