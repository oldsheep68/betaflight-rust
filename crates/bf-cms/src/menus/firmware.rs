// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_firmware.c
//! FC&FIRMWARE-Menü: Firmware-Informationen und Kalibrierung.

use bf_io::data::sensors;
use bf_io::osd::Text;

use crate::menu::{flag, Ctx, Entry, Flow, Kind, Menu, MenuScreen};

/// Statustexte der Kalibrierung. C: `CALIBRATION_STATUS_…`
/// (src/main/cms/cms_menu_firmware.c:60-63)
const STATUS_OFF: &[u8] = b" --- ";
const STATUS_NOK: &[u8] = b" NOK ";
const STATUS_WAIT: &[u8] = b"WAIT ";
const STATUS_OK: &[u8] = b"  OK ";

/// Kopien der Einstellungen, solange das Menü offen ist.
/// C: die statischen Variablen in `cms_menu_firmware.c`. Das Menü hat keine
/// Einstellungskopien; die Statustexte entstehen beim Zeichnen aus [`Info`],
/// darum ist `on_update` nicht nötig.
#[derive(Clone, Copy, Debug, Default)]
pub struct Copies {}

// --- Firmware-Infos ---

/// C: `FC_FIRMWARE_IDENTIFIER` (src/main/cms/cms_menu_firmware.c:209)
fn say_fw_id(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.firmware[0].as_bytes());
}

/// C: `FC_VERSION_STRING` (src/main/cms/cms_menu_firmware.c:210)
fn say_fw_ver(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.firmware[1].as_bytes());
}

/// C: `__REVISION__` (src/main/cms/cms_menu_firmware.c:211)
fn say_git_rev(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.firmware[2].as_bytes());
}

/// C: `__TARGET__` (src/main/cms/cms_menu_firmware.c:212)
fn say_target(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.firmware[3].as_bytes());
}

/// C: `manufacturerId` (src/main/cms/cms_menu_firmware.c:214), aus `getManufacturerId`
fn say_mfr(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.manufacturer);
}

/// C: `boardName` (src/main/cms/cms_menu_firmware.c:215), aus `getBoardName`
fn say_board(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.board);
}

// --- Kalibrierungsstatus ---

/// C: `gyroCalibrationStatus` aus `cmsx_CalibrationOnDisplayUpdate`
/// (src/main/cms/cms_menu_firmware.c:78)
fn say_gyro_status(ctx: &Ctx, out: &mut Text) {
    let s: &[u8] = if ctx.info.sensors & sensors::GYRO == 0 {
        STATUS_OFF
    } else if ctx.info.gyro_calibrated {
        STATUS_OK
    } else {
        STATUS_WAIT
    };
    out.push_bytes(s);
}

/// C: `accCalibrationStatus` aus `cmsx_CalibrationOnDisplayUpdate`
/// (src/main/cms/cms_menu_firmware.c:80)
fn say_acc_status(ctx: &Ctx, out: &mut Text) {
    let s: &[u8] = if ctx.info.sensors & sensors::ACC == 0 {
        STATUS_OFF
    } else if !ctx.info.acc_done {
        STATUS_WAIT
    } else if ctx.info.acc_calibrated {
        STATUS_OK
    } else {
        STATUS_NOK
    };
    out.push_bytes(s);
}

/// C: `baroCalibrationStatus` aus `cmsx_CalibrationOnDisplayUpdate`
/// (src/main/cms/cms_menu_firmware.c:83)
fn say_baro_status(ctx: &Ctx, out: &mut Text) {
    let s: &[u8] = if ctx.info.sensors & sensors::BARO == 0 {
        STATUS_OFF
    } else if ctx.info.baro_calibrated {
        STATUS_OK
    } else {
        STATUS_WAIT
    };
    out.push_bytes(s);
}

// --- Kalibrierungsfunktionen ---

/// C: `cmsCalibrateGyro` (src/main/cms/cms_menu_firmware.c:89)
fn calibrate_gyro(ctx: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    if ctx.info.sensors & sensors::GYRO != 0 {
        ctx.ask.calibrate_gyro = true;
    }
    Flow::Stay
}

/// C: `cmsCalibrateBaro` (src/main/cms/cms_menu_firmware.c:116)
fn calibrate_baro(ctx: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    if ctx.info.sensors & sensors::BARO != 0 {
        ctx.ask.calibrate_baro = true;
    }
    Flow::Stay
}

/// C: `cmsCalibrateAccMenu` (src/main/cms/cms_menu_firmware.c:151)
fn calibrate_acc_menu(ctx: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    if ctx.info.sensors & sensors::ACC != 0 {
        Flow::Open(&CALIBRATE_ACC)
    } else {
        Flow::Stay
    }
}

/// Startet die ACC-Kalibrierung und geht eine Ebene zurück.
/// C: `cmsCalibrateAcc` (src/main/cms/cms_menu_firmware.c:102)
pub fn calibrate_acc(ctx: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    if ctx.info.sensors & sensors::ACC != 0 {
        ctx.ask.calibrate_acc = true;
    }
    Flow::Back
}

// --- Menüs ---

/// C: `cmsx_menuCalibration` (src/main/cms/cms_menu_firmware.c:177).
/// Die Statustexte stehen in C in Puffern, die `onDisplayUpdate` bei jedem Zeichnen aus den
/// Sensorwerten füllt; hier entstehen sie beim Zeichnen aus [`Info`].
static CALIBRATION: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("--- CALIBRATE ---"),
        Entry::new("GYRO", Kind::Call(calibrate_gyro, Some(say_gyro_status))).with(flag::DYNAMIC),
        Entry::new("ACC", Kind::Call(calibrate_acc_menu, Some(say_acc_status))).with(flag::DYNAMIC),
        Entry::new("BARO", Kind::Call(calibrate_baro, Some(say_baro_status))).with(flag::DYNAMIC),
        Entry::back(),
    ],
};

/// C: `cmsx_menuCalibrateAcc` (src/main/cms/cms_menu_firmware.c:140)
pub static CALIBRATE_ACC: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("--- CALIBRATE ACC ---"),
        Entry::title("PLACE ON A LEVEL SURFACE"),
        Entry::title("MAKE SURE CRAFT IS STILL"),
        Entry::title(" "),
        Entry::call("START CALIBRATION", calibrate_acc),
        Entry::back(),
    ],
};

/// C: `cmsx_menuFirmware` (src/main/cms/cms_menu_firmware.c:223).
/// `USE_ACC`, `USE_BARO` und `USE_BOARD_INFO` sind in jedem Bau an
/// (src/main/target/common_pre.h:438, src/main/platform/SIMULATOR/target/SITL/target.h:88,97),
/// darum fehlen die `#ifdef` in C hier nicht.
pub static MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("--- INFO ---"),
        Entry::new("FWID", Kind::Str(say_fw_id)),
        Entry::new("FWVER", Kind::Str(say_fw_ver)),
        Entry::new("GITREV", Kind::Str(say_git_rev)),
        Entry::new("TARGET", Kind::Str(say_target)),
        Entry::new("MFR", Kind::Str(say_mfr)),
        Entry::new("BOARD", Kind::Str(say_board)),
        Entry::title("--- SETUP ---"),
        Entry::submenu("CALIBRATE", &CALIBRATION),
        Entry::back(),
    ],
};
