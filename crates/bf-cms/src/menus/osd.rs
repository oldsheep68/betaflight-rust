// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_osd.c
//! Die Menüs `OSD`, `ACTIV ELEM`, `TIMERS` und `ALARMS`: welche Elemente das OSD zeigt,
//! Timer und Alarme.
//!
//! Zeilen, die in C hinter `#ifdef` stehen und der Vergleichsbau nicht enthält, fehlen hier
//! ebenfalls: `WP …` (`ENABLE_FLIGHT_PLAN`), `LAP TIME …` (`USE_GPS_LAP_TIMER`) und
//! `SERIAL TEXT` (`ENABLE_OSD_CUSTOM_TEXT`, im Vergleichsbau 0, im Test mit `b.c_row()`
//! geprüft). `CORE TEMPERATURE` steht hinter `has_core_sensor`, `INVERT`, `BRT BLACK` und
//! `BRT WHITE` hinter `has_max7456`.

use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{BatteryConfig, DisplayPortProfileMax7456, OsdConfig, OsdElementConfig};
use bf_io::osd::item;

use crate::menu::{flag, Ctx, Entry, Flow, Kind, Menu, MenuScreen};

/// C: `OSD_TIMER_COUNT` (src/main/osd/osd.h:307)
const TIMER_COUNT: usize = 2;
/// C: `OSD_TIMER_1` (src/main/osd/osd.h:305)
const TIMER_1: usize = 0;
/// C: `OSD_TIMER_2` (src/main/osd/osd.h:306)
const TIMER_2: usize = 1;

/// C: `osdTimerSourceNames` (src/main/osd/osd.c:114), mit den Leerzeichen am Ende
static TIMER_SOURCE_NAMES: &[&str] = &[
    "ON TIME  ",
    "TOTAL ARM",
    "LAST ARM ",
    "ON/ARM   ",
    "LAUNCH TIME",
];
/// C: `osdTimerPrecisionNames` (src/main/cms/cms_menu_osd.c:314)
static TIMER_PRECISION_NAMES: &[&str] = &["SCND", "HDTH", "TNTH"];

/// Kopien der Einstellungen, solange das Menü offen ist. C: die statischen Variablen in
/// src/main/cms/cms_menu_osd.c (`osdConfig_item_pos`, `osdConfig_*_alarm`, `timerSource`,
/// `timerPrecision`, `timerAlarm`, `displayPortProfileMax7456_*`, `osdConfig_osdProfileIndex`,
/// `osdMenuBackgroundType`). Die Felder heissen wie die der Konfiguration (`OsdConfig`,
/// `OsdElementConfig`, `BatteryConfig`, `DisplayPortProfileMax7456`); die Timer heißen wie die
/// statischen Variablen in C, es gibt kein gleichnamiges Konfigurationsfeld.
#[allow(non_snake_case)]
#[derive(Clone, Copy, Debug)]
pub struct Copies {
    /// C: `osdConfig_item_pos` (Zeile 57), Kopie von `OsdElementConfig::item_pos`
    pub item_pos: [u16; item::COUNT],
    /// C: `osdConfig_rssi_alarm` (Zeile 212)
    pub rssi_alarm: u8,
    /// C: `osdConfig_link_quality_alarm` (Zeile 213)
    pub link_quality_alarm: u16,
    /// C: `osdConfig_rssi_dbm_alarm` (Zeile 214)
    pub rssi_dbm_alarm: i16,
    /// C: `osdConfig_rsnr_alarm` (Zeile 215)
    pub rsnr_alarm: i16,
    /// C: `osdConfig_cap_alarm` (Zeile 216)
    pub cap_alarm: u16,
    /// C: `osdConfig_alt_alarm` (Zeile 217)
    pub alt_alarm: u16,
    /// C: `osdConfig_distance_alarm` (Zeile 218)
    pub distance_alarm: u16,
    /// C: `batteryConfig_vbatDurationForWarning` (Zeile 219)
    pub vbatDurationForWarning: u8,
    /// C: `batteryConfig_vbatDurationForCritical` (Zeile 220)
    pub vbatDurationForCritical: u8,
    /// C: `timerSource` (Zeile 284), die ersten 4 Bit von `OsdConfig::timers`
    pub timer_source: [u8; TIMER_COUNT],
    /// C: `timerPrecision` (Zeile 285), die Bits 4 bis 7 von `OsdConfig::timers`
    pub timer_precision: [u8; TIMER_COUNT],
    /// C: `timerAlarm` (Zeile 286), die oberen 8 Bit von `OsdConfig::timers`
    pub timer_alarm: [u8; TIMER_COUNT],
    /// C: `osdConfig_osdProfileIndex` (Zeile 349)
    pub osdProfileIndex: u8,
    /// C: `displayPortProfileMax7456_invert` (Zeile 343)
    pub invert: u8,
    /// C: `displayPortProfileMax7456_blackBrightness` (Zeile 344)
    pub blackBrightness: u8,
    /// C: `displayPortProfileMax7456_whiteBrightness` (Zeile 345)
    pub whiteBrightness: u8,
    /// C: `osdMenuBackgroundType` (Zeile 352)
    pub cms_background_type: u8,
}

impl Default for Copies {
    /// Von Hand, weil `[u16; item::COUNT]` kein `Default` ableitet.
    fn default() -> Self {
        Self {
            item_pos: [0; item::COUNT],
            rssi_alarm: 0,
            link_quality_alarm: 0,
            rssi_dbm_alarm: 0,
            rsnr_alarm: 0,
            cap_alarm: 0,
            alt_alarm: 0,
            distance_alarm: 0,
            vbatDurationForWarning: 0,
            vbatDurationForCritical: 0,
            timer_source: [0; TIMER_COUNT],
            timer_precision: [0; TIMER_COUNT],
            timer_alarm: [0; TIMER_COUNT],
            osdProfileIndex: 0,
            invert: 0,
            blackBrightness: 0,
            whiteBrightness: 0,
            cms_background_type: 0,
        }
    }
}

/// Die Zeile gibt es nur auf Boards mit MAX7456. C: `#ifdef USE_MAX7456`
fn has_max7456(ctx: &Ctx) -> bool {
    ctx.info.has_max7456
}

/// Die Zeile gibt es nur mit internem ADC. C: `#ifdef USE_ADC_INTERNAL`
fn has_core_sensor(ctx: &Ctx) -> bool {
    ctx.info.has_core_sensor
}

/// C: `menuOsdActiveElemsOnEnter` (src/main/cms/cms_menu_osd.c:59)
fn active_enter(ctx: &mut Ctx) -> Flow {
    ctx.state
        .osd
        .item_pos
        .copy_from_slice(&ctx.config.get::<OsdElementConfig>().item_pos);
    Flow::Stay
}

/// C: `menuOsdActiveElemsOnExit` (src/main/cms/cms_menu_osd.c:67)
fn active_exit(ctx: &mut Ctx, _back: bool) -> Flow {
    ctx.config
        .get_mut::<OsdElementConfig>()
        .item_pos
        .copy_from_slice(&ctx.state.osd.item_pos);
    // C: `osdAnalyzeActiveElements()`
    ctx.ask.osd_elements = true;
    Flow::Stay
}

/// C: `menuOsdActiveElems` mit `menuOsdActiveElemsEntries`
/// (src/main/cms/cms_menu_osd.c:77-210). Eine Zeile je Zeile in C, in derselben Reihenfolge.
/// `SERIAL TEXT` (`ENABLE_OSD_CUSTOM_TEXT`, Zeile 195) fehlt: Der Vergleichsbau hat die Zeile
/// nicht (`ENABLE_OSD_CUSTOM_TEXT` ist dort 0), der Test prüft das mit `b.c_row()`.
#[rustfmt::skip]
pub static ACTIVE: Menu = Menu {
    on_enter: Some(active_enter),
    on_exit: Some(active_exit),
    on_update: None,
    entries: &[
        Entry::title("--- ACTIV ELEM ---"),
        Entry::new("RSSI", Kind::Visible(|c| &mut c.state.osd.item_pos[item::RSSI_VALUE as usize])).with(flag::DYNAMIC),
        Entry::new("RSSI DBM", Kind::Visible(|c| &mut c.state.osd.item_pos[item::RSSI_DBM_VALUE as usize])).with(flag::DYNAMIC),
        Entry::new("RSNR", Kind::Visible(|c| &mut c.state.osd.item_pos[item::RSNR_VALUE as usize])).with(flag::DYNAMIC),
        Entry::new("BATTERY VOLTAGE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::MAIN_BATT_VOLTAGE as usize])).with(flag::DYNAMIC),
        Entry::new("BATTERY USAGE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::MAIN_BATT_USAGE as usize])).with(flag::DYNAMIC),
        Entry::new("AVG CELL VOLTAGE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::AVG_CELL_VOLTAGE as usize])).with(flag::DYNAMIC),
        Entry::new("BATTERY EFFICIENCY", Kind::Visible(|c| &mut c.state.osd.item_pos[item::EFFICIENCY as usize])).with(flag::DYNAMIC),
        Entry::new("CROSSHAIRS", Kind::Visible(|c| &mut c.state.osd.item_pos[item::CROSSHAIRS as usize])).with(flag::DYNAMIC),
        Entry::new("HORIZON", Kind::Visible(|c| &mut c.state.osd.item_pos[item::ARTIFICIAL_HORIZON as usize])).with(flag::DYNAMIC),
        Entry::new("HORIZON SIDEBARS", Kind::Visible(|c| &mut c.state.osd.item_pos[item::HORIZON_SIDEBARS as usize])).with(flag::DYNAMIC),
        Entry::new("UP/DOWN REFERENCE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::UP_DOWN_REFERENCE as usize])).with(flag::DYNAMIC),
        Entry::new("TIMER 1", Kind::Visible(|c| &mut c.state.osd.item_pos[item::ITEM_TIMER_1 as usize])).with(flag::DYNAMIC),
        Entry::new("TIMER 2", Kind::Visible(|c| &mut c.state.osd.item_pos[item::ITEM_TIMER_2 as usize])).with(flag::DYNAMIC),
        Entry::new("REMAINING TIME ESTIMATE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::REMAINING_TIME_ESTIMATE as usize])).with(flag::DYNAMIC),
        Entry::new("RTC DATETIME", Kind::Visible(|c| &mut c.state.osd.item_pos[item::RTC_DATETIME as usize])).with(flag::DYNAMIC),
        Entry::new("ADJUSTMENT RANGE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::ADJUSTMENT_RANGE as usize])).with(flag::DYNAMIC),
        Entry::new("CORE TEMPERATURE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::CORE_TEMPERATURE as usize])).with(flag::DYNAMIC).only_if(has_core_sensor),
        Entry::new("ANTI GRAVITY", Kind::Visible(|c| &mut c.state.osd.item_pos[item::ANTI_GRAVITY as usize])).with(flag::DYNAMIC),
        Entry::new("FLY MODE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::FLYMODE as usize])).with(flag::DYNAMIC),
        Entry::new("CRAFT NAME", Kind::Visible(|c| &mut c.state.osd.item_pos[item::CRAFT_NAME as usize])).with(flag::DYNAMIC),
        Entry::new("THROTTLE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::THROTTLE_POS as usize])).with(flag::DYNAMIC),
        Entry::new("VTX CHAN", Kind::Visible(|c| &mut c.state.osd.item_pos[item::VTX_CHANNEL as usize])).with(flag::DYNAMIC),
        Entry::new("CURRENT (A)", Kind::Visible(|c| &mut c.state.osd.item_pos[item::CURRENT_DRAW as usize])).with(flag::DYNAMIC),
        Entry::new("USED MAH", Kind::Visible(|c| &mut c.state.osd.item_pos[item::MAH_DRAWN as usize])).with(flag::DYNAMIC),
        Entry::new("GPS SPEED", Kind::Visible(|c| &mut c.state.osd.item_pos[item::GPS_SPEED as usize])).with(flag::DYNAMIC),
        Entry::new("GPS SATS", Kind::Visible(|c| &mut c.state.osd.item_pos[item::GPS_SATS as usize])).with(flag::DYNAMIC),
        Entry::new("GPS LAT", Kind::Visible(|c| &mut c.state.osd.item_pos[item::GPS_LAT as usize])).with(flag::DYNAMIC),
        Entry::new("GPS LON", Kind::Visible(|c| &mut c.state.osd.item_pos[item::GPS_LON as usize])).with(flag::DYNAMIC),
        Entry::new("HOME DIR", Kind::Visible(|c| &mut c.state.osd.item_pos[item::HOME_DIR as usize])).with(flag::DYNAMIC),
        Entry::new("HOME DIST", Kind::Visible(|c| &mut c.state.osd.item_pos[item::HOME_DIST as usize])).with(flag::DYNAMIC),
        Entry::new("FLIGHT DIST", Kind::Visible(|c| &mut c.state.osd.item_pos[item::FLIGHT_DIST as usize])).with(flag::DYNAMIC),
        Entry::new("COMPASS BAR", Kind::Visible(|c| &mut c.state.osd.item_pos[item::COMPASS_BAR as usize])).with(flag::DYNAMIC),
        Entry::new("ESC TEMPERATURE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::ESC_TMP as usize])).with(flag::DYNAMIC),
        Entry::new("ESC RPM", Kind::Visible(|c| &mut c.state.osd.item_pos[item::ESC_RPM as usize])).with(flag::DYNAMIC),
        Entry::new("ALTITUDE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::ALTITUDE as usize])).with(flag::DYNAMIC),
        Entry::new("POWER", Kind::Visible(|c| &mut c.state.osd.item_pos[item::POWER as usize])).with(flag::DYNAMIC),
        Entry::new("ROLL PID", Kind::Visible(|c| &mut c.state.osd.item_pos[item::ROLL_PIDS as usize])).with(flag::DYNAMIC),
        Entry::new("PITCH PID", Kind::Visible(|c| &mut c.state.osd.item_pos[item::PITCH_PIDS as usize])).with(flag::DYNAMIC),
        Entry::new("YAW PID", Kind::Visible(|c| &mut c.state.osd.item_pos[item::YAW_PIDS as usize])).with(flag::DYNAMIC),
        Entry::new("PROFILES", Kind::Visible(|c| &mut c.state.osd.item_pos[item::PIDRATE_PROFILE as usize])).with(flag::DYNAMIC),
        Entry::new("PID PROFILE NAME", Kind::Visible(|c| &mut c.state.osd.item_pos[item::PID_PROFILE_NAME as usize])).with(flag::DYNAMIC),
        Entry::new("RATE PROFILE NAME", Kind::Visible(|c| &mut c.state.osd.item_pos[item::RATE_PROFILE_NAME as usize])).with(flag::DYNAMIC),
        Entry::new("OSD PROFILE NAME", Kind::Visible(|c| &mut c.state.osd.item_pos[item::PROFILE_NAME as usize])).with(flag::DYNAMIC),
        Entry::new("DEBUG", Kind::Visible(|c| &mut c.state.osd.item_pos[item::DEBUG as usize])).with(flag::DYNAMIC),
        Entry::new("DEBUG2", Kind::Visible(|c| &mut c.state.osd.item_pos[item::DEBUG2 as usize])).with(flag::DYNAMIC),
        Entry::new("WARNINGS", Kind::Visible(|c| &mut c.state.osd.item_pos[item::WARNINGS as usize])).with(flag::DYNAMIC),
        Entry::new("DISARMED", Kind::Visible(|c| &mut c.state.osd.item_pos[item::DISARMED as usize])).with(flag::DYNAMIC),
        Entry::new("PIT ANG", Kind::Visible(|c| &mut c.state.osd.item_pos[item::PITCH_ANGLE as usize])).with(flag::DYNAMIC),
        Entry::new("ROL ANG", Kind::Visible(|c| &mut c.state.osd.item_pos[item::ROLL_ANGLE as usize])).with(flag::DYNAMIC),
        Entry::new("HEADING", Kind::Visible(|c| &mut c.state.osd.item_pos[item::NUMERICAL_HEADING as usize])).with(flag::DYNAMIC),
        Entry::new("POS HOLD READY", Kind::Visible(|c| &mut c.state.osd.item_pos[item::POS_HOLD_READY as usize])).with(flag::DYNAMIC),
        Entry::new("VARIO", Kind::Visible(|c| &mut c.state.osd.item_pos[item::NUMERICAL_VARIO as usize])).with(flag::DYNAMIC),
        Entry::new("G-FORCE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::G_FORCE as usize])).with(flag::DYNAMIC),
        Entry::new("MOTOR DIAGNOSTIC", Kind::Visible(|c| &mut c.state.osd.item_pos[item::MOTOR_DIAG as usize])).with(flag::DYNAMIC),
        Entry::new("LOG STATUS", Kind::Visible(|c| &mut c.state.osd.item_pos[item::LOG_STATUS as usize])).with(flag::DYNAMIC),
        Entry::new("FLIP ARROW", Kind::Visible(|c| &mut c.state.osd.item_pos[item::FLIP_ARROW as usize])).with(flag::DYNAMIC),
        Entry::new("LINK QUALITY", Kind::Visible(|c| &mut c.state.osd.item_pos[item::LINK_QUALITY as usize])).with(flag::DYNAMIC),
        Entry::new("STICK OVERLAY LEFT", Kind::Visible(|c| &mut c.state.osd.item_pos[item::STICK_OVERLAY_LEFT as usize])).with(flag::DYNAMIC),
        Entry::new("STICK OVERLAY RIGHT", Kind::Visible(|c| &mut c.state.osd.item_pos[item::STICK_OVERLAY_RIGHT as usize])).with(flag::DYNAMIC),
        Entry::new("PILOT NAME", Kind::Visible(|c| &mut c.state.osd.item_pos[item::PILOT_NAME as usize])).with(flag::DYNAMIC),
        Entry::new("RC CHANNELS", Kind::Visible(|c| &mut c.state.osd.item_pos[item::RC_CHANNELS as usize])).with(flag::DYNAMIC),
        Entry::new("CAMERA FRAME", Kind::Visible(|c| &mut c.state.osd.item_pos[item::CAMERA_FRAME as usize])).with(flag::DYNAMIC),
        Entry::new("TOTAL FLIGHTS", Kind::Visible(|c| &mut c.state.osd.item_pos[item::TOTAL_FLIGHTS as usize])).with(flag::DYNAMIC),
        Entry::new("AUX VALUE", Kind::Visible(|c| &mut c.state.osd.item_pos[item::AUX_VALUE as usize])).with(flag::DYNAMIC),
        Entry::new("LIDAR DIST", Kind::Visible(|c| &mut c.state.osd.item_pos[item::LIDAR_DIST as usize])).with(flag::DYNAMIC),
        Entry::back(),
    ],
};

/// C: `menuAlarmsOnEnter` (src/main/cms/cms_menu_osd.c:222)
fn alarms_enter(ctx: &mut Ctx) -> Flow {
    let osd = ctx.config.get::<OsdConfig>();
    let bat = ctx.config.get::<BatteryConfig>();
    let c = &mut ctx.state.osd;
    c.rssi_alarm = osd.rssi_alarm;
    c.link_quality_alarm = osd.link_quality_alarm;
    c.rssi_dbm_alarm = osd.rssi_dbm_alarm;
    c.rsnr_alarm = osd.rsnr_alarm;
    c.cap_alarm = osd.cap_alarm;
    c.alt_alarm = osd.alt_alarm;
    c.distance_alarm = osd.distance_alarm;
    c.vbatDurationForWarning = bat.vbatDurationForWarning;
    c.vbatDurationForCritical = bat.vbatDurationForCritical;
    Flow::Stay
}

/// C: `menuAlarmsOnExit` (src/main/cms/cms_menu_osd.c:239)
fn alarms_exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = ctx.state.osd;
    let osd = ctx.config.get_mut::<OsdConfig>();
    osd.rssi_alarm = c.rssi_alarm;
    osd.link_quality_alarm = c.link_quality_alarm;
    osd.rssi_dbm_alarm = c.rssi_dbm_alarm;
    osd.rsnr_alarm = c.rsnr_alarm;
    osd.cap_alarm = c.cap_alarm;
    osd.alt_alarm = c.alt_alarm;
    osd.distance_alarm = c.distance_alarm;
    let bat = ctx.config.get_mut::<BatteryConfig>();
    bat.vbatDurationForWarning = c.vbatDurationForWarning;
    bat.vbatDurationForCritical = c.vbatDurationForCritical;
    Flow::Stay
}

/// C: `menuAlarms` mit `menuAlarmsEntries` (src/main/cms/cms_menu_osd.c:257-282).
/// Eine Zeile je Zeile in C. Die Grenzen stehen in C als Konstanten:
/// `CRSF_RSSI_MIN` −130, `CRSF_SNR_MIN` −30, `CRSF_SNR_MAX` 20 (src/main/rx/crsf.h:57-60).
#[rustfmt::skip]
pub static ALARMS: Menu = Menu {
    on_enter: Some(alarms_enter),
    on_exit: Some(alarms_exit),
    on_update: None,
    entries: &[
        Entry::title("--- ALARMS ---"),
        Entry::u8("RSSI", |c| &mut c.state.osd.rssi_alarm, 5, 90, 5),
        Entry::u16("LINK QUALITY", |c| &mut c.state.osd.link_quality_alarm, 5, 300, 5),
        // C-Fund: C nimmt hier `CRSF_SNR_MAX` (20) als obere Grenze statt `CRSF_RSSI_MAX` (0);
        // übernommen wie in C (src/main/cms/cms_menu_osd.c:261).
        Entry::i16("RSSI DBM", |c| &mut c.state.osd.rssi_dbm_alarm, -130, 20, 5),
        Entry::i16("RSNR", |c| &mut c.state.osd.rsnr_alarm, -30, 20, 5),
        Entry::u16("MAIN BAT", |c| &mut c.state.osd.cap_alarm, 50, 30000, 50),
        Entry::u16("MAX ALT", |c| &mut c.state.osd.alt_alarm, 1, 200, 1),
        Entry::u16("MAX DISTANCE", |c| &mut c.state.osd.distance_alarm, 0, 65535, 10), // 0 .. UINT16_MAX
        Entry::u8("VBAT WARN DUR", |c| &mut c.state.osd.vbatDurationForWarning, 0, 200, 1),
        Entry::u8("VBAT CRIT DUR", |c| &mut c.state.osd.vbatDurationForCritical, 0, 200, 1),
        Entry::back(),
    ],
};

/// C: `menuTimersOnEnter` (src/main/cms/cms_menu_osd.c:288). Die Bitfelder: `OSD_TIMER_SRC`
/// Bits 0..3, `OSD_TIMER_PRECISION` Bits 4..7, `OSD_TIMER_ALARM` Bits 8..15
/// (src/main/osd/osd.h:116-118).
fn timers_enter(ctx: &mut Ctx) -> Flow {
    let timers = ctx.config.get::<OsdConfig>().timers;
    let c = &mut ctx.state.osd;
    for (((t, src), prec), alarm) in timers
        .iter()
        .zip(c.timer_source.iter_mut())
        .zip(c.timer_precision.iter_mut())
        .zip(c.timer_alarm.iter_mut())
    {
        *src = (*t & 0x0F) as u8;
        *prec = ((*t >> 4) & 0x0F) as u8;
        *alarm = (*t >> 8) as u8;
    }
    Flow::Stay
}

/// C: `menuTimersOnExit` (src/main/cms/cms_menu_osd.c:302) mit `OSD_TIMER`
/// (src/main/osd/osd.h:115).
fn timers_exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let c = &ctx.state.osd;
    let mut timers = [0u16; TIMER_COUNT];
    for (((t, src), prec), alarm) in timers
        .iter_mut()
        .zip(c.timer_source.iter())
        .zip(c.timer_precision.iter())
        .zip(c.timer_alarm.iter())
    {
        *t = u16::from(*src & 0x0F) | (u16::from(*prec & 0x0F) << 4) | (u16::from(*alarm) << 8);
    }
    ctx.config.get_mut::<OsdConfig>().timers = timers;
    Flow::Stay
}

/// C: `menuTimers` mit `menuTimersEntries` (src/main/cms/cms_menu_osd.c:317-339).
/// Eine Zeile je Zeile in C. `OSD_TIMER_SRC_COUNT - 1` ist 4, `OSD_TIMER_PREC_COUNT - 1` ist 2
/// (src/main/osd/osd.h:311-323).
#[rustfmt::skip]
pub static TIMERS: Menu = Menu {
    on_enter: Some(timers_enter),
    on_exit: Some(timers_exit),
    on_update: None,
    entries: &[
        Entry::title("--- TIMERS ---"),
        Entry::tab("1 SRC", |c| &mut c.state.osd.timer_source[TIMER_1], 4, TIMER_SOURCE_NAMES),
        Entry::tab("1 PREC", |c| &mut c.state.osd.timer_precision[TIMER_1], 2, TIMER_PRECISION_NAMES),
        Entry::u8("1 ALARM", |c| &mut c.state.osd.timer_alarm[TIMER_1], 0, 255, 1),
        Entry::tab("2 SRC", |c| &mut c.state.osd.timer_source[TIMER_2], 4, TIMER_SOURCE_NAMES),
        Entry::tab("2 PREC", |c| &mut c.state.osd.timer_precision[TIMER_2], 2, TIMER_PRECISION_NAMES),
        Entry::u8("2 ALARM", |c| &mut c.state.osd.timer_alarm[TIMER_2], 0, 255, 1),
        Entry::back(),
    ],
};

/// C: `cmsx_menuOsdOnEnter` (src/main/cms/cms_menu_osd.c:354). C-FIX(F-102): der Hintergrund
/// wird immer geladen, in C steht das Laden in `#ifdef USE_MAX7456`.
fn enter(ctx: &mut Ctx) -> Flow {
    let osd = ctx.config.get::<OsdConfig>();
    let c = &mut ctx.state.osd;
    c.osdProfileIndex = osd.osdProfileIndex;
    c.cms_background_type = osd.cms_background_type;
    if ctx.info.has_max7456 {
        let m = ctx.config.get::<DisplayPortProfileMax7456>();
        c.invert = m.invert;
        c.blackBrightness = m.blackBrightness;
        c.whiteBrightness = m.whiteBrightness;
    }
    Flow::Stay
}

/// C: `cmsx_menuOsdOnExit` (src/main/cms/cms_menu_osd.c:372) mit `changeOsdProfileIndex`
/// (src/main/osd/osd.c:323): schreiben, wenn die Nummer höchstens `OSD_PROFILE_COUNT` (3,
/// src/main/osd/osd.h:40) ist.
fn exit(ctx: &mut Ctx, _back: bool) -> Flow {
    let index = ctx.state.osd.osdProfileIndex;
    if index <= 3 {
        ctx.config.get_mut::<OsdConfig>().osdProfileIndex = index;
        ctx.ask.osd_profile = Some(index);
    }
    Flow::Stay
}

/// C: `cmsx_max7456Update` (src/main/cms/cms_menu_osd.c:385): alle drei Werte schreiben und den
/// Bildschirm löschen.
fn max7456_update(ctx: &mut Ctx, screen: &mut dyn MenuScreen) {
    let c = ctx.state.osd;
    let m = ctx.config.get_mut::<DisplayPortProfileMax7456>();
    m.invert = c.invert;
    m.blackBrightness = c.blackBrightness;
    m.whiteBrightness = c.whiteBrightness;
    ctx.clear(screen);
}

/// C: `cmsx_osdBackgroundUpdate` (src/main/cms/cms_menu_osd.c:399): sofort in die Konfiguration
/// schreiben und am Bildschirm setzen.
fn background_update(ctx: &mut Ctx, screen: &mut dyn MenuScreen) {
    let bg = ctx.state.osd.cms_background_type;
    ctx.config.get_mut::<OsdConfig>().cms_background_type = bg;
    screen.background(bg);
}

/// C: `cmsx_menuOsd` mit `cmsx_menuOsdEntries` (src/main/cms/cms_menu_osd.c:407-437).
/// Eine Zeile je Zeile in C. `DISPLAY_BACKGROUND_COUNT - 1` ist 3, die Namen stehen in
/// `LOOKUP[65]` (`lookupTableCMSMenuBackgroundType`, src/main/cli/settings.c:558).
#[rustfmt::skip]
pub static MENU: Menu = Menu {
    on_enter: Some(enter),
    on_exit: Some(exit),
    on_update: None,
    entries: &[
        Entry::title("---OSD---"),
        Entry::u8("OSD PROFILE", |c| &mut c.state.osd.osdProfileIndex, 1, 3, 1), // 1 .. OSD_PROFILE_COUNT
        Entry::submenu("ACTIVE ELEM", &ACTIVE),
        Entry::submenu("TIMERS", &TIMERS),
        Entry::submenu("ALARMS", &ALARMS),
        Entry::yes_no("INVERT", |c| &mut c.state.osd.invert).only_if(has_max7456).on_change(max7456_update),
        Entry::u8("BRT BLACK", |c| &mut c.state.osd.blackBrightness, 0, 3, 1).only_if(has_max7456).on_change(max7456_update),
        Entry::u8("BRT WHITE", |c| &mut c.state.osd.whiteBrightness, 0, 3, 1).only_if(has_max7456).on_change(max7456_update),
        Entry::tab("BACKGROUND", |c| &mut c.state.osd.cms_background_type, 3, LOOKUP[65]).on_change(background_update),
        Entry::back(),
    ],
};
