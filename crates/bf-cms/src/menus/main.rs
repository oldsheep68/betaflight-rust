// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_main.c
//! Hauptmenü `-- MAIN --`, das Menü `-- FEATURES --` und das Hinweis-Menü
//! `-- SETUP MENU --`, das C beim Öffnen des Hauptmenüs baut, wenn eine Kalibrierung
//! aussteht oder verbrauchte mAh zu übernehmen sind
//! (src/main/cms/cms_menu_main.c:86-245).

use bf_common::printf::Arg;
use bf_config::gen_pg::StatsConfig;
use bf_io::data::sensors;
use bf_io::osd::Text;

use crate::menu::{flag, Ctx, Entry, Exit, Flow, Kind, Menu, MenuScreen};
use crate::menus::{
    blackbox, failsafe, firmware, imu, ledstrip, misc, osd, power, save_exit, stats, vtx,
};

/// Merker für die Zeilen des Hinweis-Menüs. C baut die Zeilen in `setupPopupMenuBuild`
/// beim Öffnen des Hauptmenüs (src/main/cms/cms_menu_main.c:154-178); hier stehen feste
/// Zeilen, die `only_if` auf diesen Merkern filtert. [`MENU`]`::on_enter` setzt sie; wie
/// in C bleiben die Zeilen danach stehen, auch wenn die Kalibrierung fertig ist.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {
    /// Zeile CALIBRATE ACC. C: `sensors(SENSOR_ACC) && (getArmingDisableFlags() &
    /// ARMING_DISABLED_ACC_CALIBRATION)` (src/main/cms/cms_menu_main.c:162-165)
    pub acc_needed: bool,
    /// Zeile RESTORE … MAH. C: `hasUsedMAh()` (src/main/cms/cms_menu_main.c:168-171)
    pub used_mah: bool,
}

/// Zustand der ACC-Kalibrierung in der Zeile CALIBRATE ACC. C: `accCalibrationStatus`
/// aus `setupPopupMenuOnDisplayUpdate` (src/main/cms/cms_menu_main.c:180-196) mit
/// `CALIBRATION_STATUS_REQUIRED`, `"  ACTIVE"`, `CALIBRATION_STATUS_COMPLETE`
/// (ebd. 70-74). Achtung: das ist ein eigener Puffer des Hauptmenüs, nicht der
/// Statustext des Firmware-Menüs.
fn say_acc_status(ctx: &Ctx, out: &mut Text) {
    let s: &[u8] = if !ctx.info.acc_done {
        b"  ACTIVE"
    } else if ctx.info.acc_calibrated {
        b"COMPLETE"
    } else {
        b"REQUIRED"
    };
    out.push_bytes(s);
}

/// Text der Zeile RESTORE. C: `batteryContinueAmount` aus `setupPopupMenuOnDisplayUpdate`
/// (src/main/cms/cms_menu_main.c:189-192): `tfp_sprintf(batteryContinueAmount,
/// "RESTORE %5d MAH", statsConfig()->stats_mah_used)`.
fn say_restore_mah(ctx: &Ctx, out: &mut Text) {
    let used = ctx.config.get::<StatsConfig>().stats_mah_used;
    out.print("RESTORE %5d MAH", &[Arg::I(used as i32)]);
}

/// C: `cmsRestoreMah` (src/main/cms/cms_menu_main.c:141-152). Übernimmt die verbrauchten
/// mAh (`setMAhDrawn`), setzt den Zähler auf 0 und verlässt das Menü mit `CMS_EXIT`.
fn restore_mah(ctx: &mut Ctx, _screen: &mut dyn MenuScreen) -> Flow {
    let used = ctx.config.get::<StatsConfig>().stats_mah_used;
    ctx.ask.restore_mah = Some(used);
    ctx.config.get_mut::<StatsConfig>().stats_mah_used = 0;
    Flow::Exit(Exit::Leave)
}

/// C: `cmsCalibrateAccMenu` (src/main/cms/cms_menu_firmware.c:151-160), von der Zeile
/// CALIBRATE ACC aufgerufen. Öffnet das Kalibrierungs-Menü des ACC, wenn einer eingebaut
/// ist.
fn calibrate_acc_menu(ctx: &mut Ctx, _screen: &mut dyn MenuScreen) -> Flow {
    if ctx.info.sensors & sensors::ACC != 0 {
        Flow::Open(&firmware::CALIBRATE_ACC)
    } else {
        Flow::Stay
    }
}

/// C: `cmsx_SaveExitMenu` (src/main/cms/cms_menu_main.c:123-130). Öffnet das passende
/// SAVE/EXIT-Menü und bleibt sonst nichts.
fn open_save_exit(ctx: &mut Ctx, _screen: &mut dyn MenuScreen) -> Flow {
    Flow::Open(save_exit::choose(ctx))
}

/// C: `mainMenuOnEnter` (src/main/cms/cms_menu_main.c:210-217) mit `setupPopupMenuBuild`
/// (ebd. 154-178). Setzt die Merker für das Hinweis-Menü und öffnet es, wenn einer
/// steht; C wechselt mit `cmsMenuChange` dorthin, das Hauptmenü kommt auf den Stapel.
fn enter(ctx: &mut Ctx) -> Flow {
    let c = &mut ctx.state.main;
    c.acc_needed = ctx.info.acc_needed && ctx.info.sensors & sensors::ACC != 0;
    c.used_mah = ctx.info.used_mah;
    if c.acc_needed || c.used_mah {
        Flow::Open(&POPUP)
    } else {
        Flow::Stay
    }
}

/// C: `cmsx_menuSetupPopup` mit den von `setupPopupMenuBuild` gebauten Zeilen
/// (src/main/cms/cms_menu_main.c:198-208 und 154-178). Feste Zeilen mit `only_if` auf
/// den Merkern in [`Copies`]; `onDisplayUpdate` entfällt, die Texte entstehen beim
/// Zeichnen aus [`Info`] und der Konfiguration. Die EXIT-Zeile trägt in C die Marke
/// `DYNAMIC`, die bei `OME_Back` ohne Wirkung bleibt.
#[rustfmt::skip]
pub static POPUP: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("-- SETUP MENU --"),
        Entry::new("CALIBRATE ACC", Kind::Call(calibrate_acc_menu, Some(say_acc_status)))
            .with(flag::DYNAMIC)
            .only_if(|ctx| ctx.state.main.acc_needed),
        Entry {
            label: Some(say_restore_mah),
            ..Entry::new("", Kind::Call(restore_mah, None))
        }
            .with(flag::DYNAMIC)
            .only_if(|ctx| ctx.state.main.used_mah),
        Entry::new("EXIT", Kind::Back).with(flag::DYNAMIC),
    ],
};

/// C: `cmsx_menuFeatures` mit `menuFeaturesEntries`
/// (src/main/cms/cms_menu_main.c:86-121). Alle `#ifdef` der Zeilen (USE_BLACKBOX,
/// USE_VTX_CONTROL mit Sendern, USE_LED_STRIP, USE_CMS_FAILSAFE_MENU,
/// USE_PERSISTENT_STATS) sind im Vergleichsbau gesetzt, darum stehen alle Zeilen hier
/// immer. Eine Zeile je Zeile in C, `OME_END` entfällt.
#[rustfmt::skip]
pub static FEATURES: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("--- FEATURES ---"),
        Entry::submenu("BLACKBOX", &blackbox::MENU),
        Entry::call("VTX", vtx::select),
        Entry::submenu("LED STRIP", &ledstrip::MENU),
        Entry::submenu("POWER", &power::MENU),
        Entry::submenu("FAILSAFE", &failsafe::MENU),
        Entry::submenu("PERSISTENT STATS", &stats::MENU),
        Entry::back(),
    ],
};

/// C: `cmsx_menuMain` mit `menuMainEntries` (src/main/cms/cms_menu_main.c:219-245).
/// `USE_OSD` ist im Vergleichsbau gesetzt, darum steht die OSD-Zeile immer. Eine Zeile
/// je Zeile in C, `OME_END` entfällt; wie in C gibt es keine BACK-Zeile.
#[rustfmt::skip]
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("-- MAIN --"),
        Entry::submenu("PROFILE", &imu::MENU),
        Entry::submenu("FEATURES", &FEATURES),
        Entry::submenu("OSD", &osd::MENU),
        Entry::submenu("FC&FIRMWARE", &firmware::MENU),
        Entry::submenu("MISC", &misc::MENU),
        Entry::call("SAVE/EXIT", open_save_exit),
    ],
};
