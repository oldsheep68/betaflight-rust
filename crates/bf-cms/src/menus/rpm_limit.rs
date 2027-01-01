// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_rpm_limit.c
//! RPM-LIMIT-Menü: Einschalten, Drehzahlgrenze und KV des Motors.

use bf_config::gen_pg::{MixerConfig, MotorConfig};

use crate::menu::{flag, Ctx, Entry, Exit, Flow, Kind, Menu};

/// Kopien der Einstellungen, solange das Menü offen ist.
/// C: die statischen Variablen in `cms_menu_rpm_limit.c`, sie bleiben über das Schliessen hinaus stehen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// C: `rpm_limit_value` (src/main/cms/cms_menu_rpm_limit.c:40)
    pub rpm_limit_value: u16,
    /// C: `kv` (src/main/cms/cms_menu_rpm_limit.c:41)
    pub kv: u16,
    /// C: `rpm_limit` (src/main/cms/cms_menu_rpm_limit.c:42), dort als `bool`
    pub rpm_limit: u8,
}

/// C: `cmsx_RpmLimit_onEnter` (src/main/cms/cms_menu_rpm_limit.c:44)
fn enter(ctx: &mut Ctx) -> Flow {
    let copies = &mut ctx.state.rpm_limit;
    copies.rpm_limit_value = ctx.config.get::<MixerConfig>().rpm_limit_value;
    copies.kv = ctx.config.get::<MotorConfig>().kv;
    // C: `rpm_limit = mixerConfig()->rpm_limit` weist `uint8_t` einem `bool` zu und
    // normiert dabei auf 0 oder 1; das Menü schreibt diesen Wert später zurück.
    copies.rpm_limit = u8::from(ctx.config.get::<MixerConfig>().rpm_limit != 0);
    Flow::Stay
}

/// C: `cmsx_RpmLimit_onExit` (src/main/cms/cms_menu_rpm_limit.c:55)
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let copies = &ctx.state.rpm_limit;
    ctx.config.get_mut::<MixerConfig>().rpm_limit_value = copies.rpm_limit_value;
    ctx.config.get_mut::<MotorConfig>().kv = copies.kv;
    ctx.config.get_mut::<MixerConfig>().rpm_limit = copies.rpm_limit;
    Flow::Stay
}

/// C: `&rpm_limit` (src/main/cms/cms_menu_rpm_limit.c:70)
fn at_rpm_limit<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.rpm_limit.rpm_limit
}

/// C: `&rpm_limit_value` (src/main/cms/cms_menu_rpm_limit.c:71)
fn at_rpm_limit_value<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut ctx.state.rpm_limit.rpm_limit_value
}

/// C: `&kv` (src/main/cms/cms_menu_rpm_limit.c:72)
fn at_kv<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut ctx.state.rpm_limit.kv
}

/// RPM LIMIT. C: `cmsx_menuRpmLimit` (src/main/cms/cms_menu_rpm_limit.c:79)
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("-- RPM LIMIT --"),
        Entry::yes_no("ACTIVE", at_rpm_limit).with(flag::REBOOT_REQUIRED),
        // C: 0 bis `UINT16_MAX`, Schritt 100
        Entry::u16("MAX RPM", at_rpm_limit_value, 0, u16::MAX, 100),
        // C: 0 bis `UINT16_MAX`, Schritt 1
        Entry::u16("KV", at_kv, 0, u16::MAX, 1),
        // C: `OME_OSD_Exit` mit `cmsMenuExit` und `CMS_POPUP_SAVEREBOOT`
        // (src/main/cms/cms_menu_rpm_limit.c:74)
        Entry::new("SAVE&REBOOT", Kind::Exit(Exit::PopupSaveReboot)),
        Entry::back(),
    ],
};
