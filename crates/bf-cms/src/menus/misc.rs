// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_misc.c
//! MISC-Menü mit Leerlauf, Kamerawinkel und Crashflip sowie die Kanalanzeige (RC PREV).

use bf_config::gen_pg::{MixerConfig, MotorConfig, RxConfig};

use crate::menu::{flag, Ctx, Entry, Flow, Menu};

/// Kopien der Einstellungen, solange das Menü offen ist, und der angezeigten Kanalwerte.
/// C: die statischen Variablen in `cms_menu_misc.c`, sie bleiben über das Schliessen hinaus stehen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// C: `motorConfig_motorIdle` = `motorConfig()->motorIdle / 10`
    pub motor_idle: u8,
    /// C: `rxConfig_fpvCamAngleDegrees`
    pub fpv_cam_angle_degrees: u8,
    /// C: `mixerConfig_crashflip_rate`
    pub crashflip_rate: u8,
    /// C: `rcDataInt` in µs, Index wie `rcData`: Roll, Nick, Gier, Gas, AUX1 bis AUX4
    /// (src/main/fc/rc_controls.h:29)
    pub rc_data_int: [i16; 8],
}

/// C: `cmsx_menuRcOnEnter` (src/main/cms/cms_menu_misc.c:64)
fn enter_rc(ctx: &mut Ctx) -> Flow {
    // C: `inhibitSaveMenu()`
    ctx.no_save = true;
    Flow::Stay
}

/// C: `cmsx_menuRcConfirmBack` (src/main/cms/cms_menu_misc.c:73)
fn exit_rc(_ctx: &mut Ctx, back: bool) -> Flow {
    // C: BACK gewählt: `return NULL` (zurückgehen), sonst `MENU_CHAIN_BACK` (Menü bleibt offen)
    if back {
        Flow::Stay
    } else {
        Flow::Back
    }
}

/// C: `cmsx_menuRcOnDisplayUpdate` (src/main/cms/cms_menu_misc.c:86)
fn update_rc(ctx: &mut Ctx) -> Flow {
    let rc = ctx.info.rc;
    for (slot, &channel) in ctx.state.misc.rc_data_int.iter_mut().zip(rc.iter()) {
        // C: `lrintf(rcNormToUs(rcGetChannel(i)))` mit `rcNormToUs(x) = x * 500.0f + 1500.0f`
        // (src/main/rx/rx.h:101), rundet zur geraden Zahl
        *slot = libm::rintf(500.0 * channel + 1500.0) as i16;
    }
    Flow::Stay
}

/// C: `&rcDataInt[ROLL]` (src/main/cms/cms_menu_misc.c:105), ROLL = 0
fn at_rc_roll<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.misc.rc_data_int[0]
}

/// C: `&rcDataInt[PITCH]` (src/main/cms/cms_menu_misc.c:106), PITCH = 1
fn at_rc_pitch<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.misc.rc_data_int[1]
}

/// C: `&rcDataInt[THROTTLE]` (src/main/cms/cms_menu_misc.c:107), THROTTLE = 3
fn at_rc_throttle<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.misc.rc_data_int[3]
}

/// C: `&rcDataInt[YAW]` (src/main/cms/cms_menu_misc.c:108), YAW = 2
fn at_rc_yaw<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.misc.rc_data_int[2]
}

/// C: `&rcDataInt[AUX1]` (src/main/cms/cms_menu_misc.c:110), AUX1 = 4
fn at_rc_aux1<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.misc.rc_data_int[4]
}

/// C: `&rcDataInt[AUX2]` (src/main/cms/cms_menu_misc.c:111), AUX2 = 5
fn at_rc_aux2<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.misc.rc_data_int[5]
}

/// C: `&rcDataInt[AUX3]` (src/main/cms/cms_menu_misc.c:112), AUX3 = 6
fn at_rc_aux3<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.misc.rc_data_int[6]
}

/// C: `&rcDataInt[AUX4]` (src/main/cms/cms_menu_misc.c:113), AUX4 = 7
fn at_rc_aux4<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i16 {
    &mut ctx.state.misc.rc_data_int[7]
}

/// Kanalanzeige. C: `cmsx_menuRcPreview` (src/main/cms/cms_menu_misc.c:119)
pub static RC: Menu = Menu {
    on_enter: Some(enter_rc),
    on_exit: Some(exit_rc),
    on_update: Some(update_rc),
    entries: &[
        Entry::title("-- RC PREV --"),
        Entry::i16("ROLL", at_rc_roll, 1, 2500, 0).with(flag::DYNAMIC),
        Entry::i16("PITCH", at_rc_pitch, 1, 2500, 0).with(flag::DYNAMIC),
        Entry::i16("THR", at_rc_throttle, 1, 2500, 0).with(flag::DYNAMIC),
        Entry::i16("YAW", at_rc_yaw, 1, 2500, 0).with(flag::DYNAMIC),
        Entry::i16("AUX1", at_rc_aux1, 1, 2500, 0).with(flag::DYNAMIC),
        Entry::i16("AUX2", at_rc_aux2, 1, 2500, 0).with(flag::DYNAMIC),
        Entry::i16("AUX3", at_rc_aux3, 1, 2500, 0).with(flag::DYNAMIC),
        Entry::i16("AUX4", at_rc_aux4, 1, 2500, 0).with(flag::DYNAMIC),
        Entry::back(),
    ],
};

/// C: `cmsx_menuMiscOnEnter` (src/main/cms/cms_menu_misc.c:134)
fn enter_misc(ctx: &mut Ctx) -> Flow {
    let copies = &mut ctx.state.misc;
    copies.motor_idle = (ctx.config.get::<MotorConfig>().motorIdle / 10) as u8;
    copies.fpv_cam_angle_degrees = ctx.config.get::<RxConfig>().fpvCamAngleDegrees;
    copies.crashflip_rate = ctx.config.get::<MixerConfig>().crashflip_rate;
    Flow::Stay
}

/// C: `cmsx_menuMiscOnExit` (src/main/cms/cms_menu_misc.c:145)
fn exit_misc(ctx: &mut Ctx, _back: bool) -> Flow {
    let copies = &ctx.state.misc;
    ctx.config.get_mut::<MotorConfig>().motorIdle = 10 * u16::from(copies.motor_idle);
    ctx.config.get_mut::<RxConfig>().fpvCamAngleDegrees = copies.fpv_cam_angle_degrees;
    ctx.config.get_mut::<MixerConfig>().crashflip_rate = copies.crashflip_rate;
    Flow::Stay
}

/// C: `&motorConfig_motorIdle` (src/main/cms/cms_menu_misc.c:161)
fn at_motor_idle<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.misc.motor_idle
}

/// C: `&rxConfig_fpvCamAngleDegrees` (src/main/cms/cms_menu_misc.c:162)
fn at_fpv_cam_angle_degrees<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.misc.fpv_cam_angle_degrees
}

/// C: `&mixerConfig_crashflip_rate` (src/main/cms/cms_menu_misc.c:163)
fn at_crashflip_rate<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.state.misc.crashflip_rate
}

/// MISC. C: `cmsx_menuMisc` (src/main/cms/cms_menu_misc.c:173); `GPS LAP TIMER` entfällt,
/// `USE_GPS_LAP_TIMER` ist auf keinem Board an.
pub static MENU: Menu = Menu {
    on_enter: Some(enter_misc),
    on_exit: Some(exit_misc),
    on_update: None,
    entries: &[
        Entry::title("-- MISC --"),
        // C: Maximum `MOTOR_IDLE_MAX / 10` = 2000 / 10 (src/main/pg/motor.h:26)
        Entry::u8("IDLE OFFSET", at_motor_idle, 0, 200, 1).with(flag::REBOOT_REQUIRED),
        Entry::u8("FPV CAM ANGLE", at_fpv_cam_angle_degrees, 0, 90, 1),
        Entry::u8("CRASHFLIP RATE", at_crashflip_rate, 0, 100, 1).with(flag::REBOOT_REQUIRED),
        Entry::submenu("RC PREV", &RC),
        Entry::back(),
    ],
};
