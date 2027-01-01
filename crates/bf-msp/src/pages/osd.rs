// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Bildschirmanzeige

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{OsdConfig, OsdElementConfig, SystemConfig, VcdProfile};
use bf_config::pg::Config;

use super::{i16_in, lookup, u16_in, u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h:152 (`MSP_OSD_CONFIG`)
pub const MSP_OSD_CONFIG: u16 = 84;
/// C: msp_protocol.h:153 (`MSP_SET_OSD_CONFIG`)
pub const MSP_SET_OSD_CONFIG: u16 = 85;
/// C: msp_protocol.h:234 (`MSP_SET_OSD_CANVAS`)
pub const MSP_SET_OSD_CANVAS: u16 = 188;
/// C: msp_protocol.h:235 (`MSP_OSD_CANVAS`)
pub const MSP_OSD_CANVAS: u16 = 189;

/// C: src/main/osd/osd.h:246 (`OSD_ITEM_COUNT`): 88 Elemente plus `OSD_POS_HOLD_READY`
/// (`USE_POSITION_HOLD` ist im Build aktiv); `legacyLayout` ist hier immer falsch.
const OSD_ITEM_COUNT: u8 = 89;
/// C: src/main/osd/osd.h:298 (`OSD_STAT_COUNT`)
const OSD_STAT_COUNT: u8 = 31;
/// C: src/main/osd/osd.h:307 (`OSD_TIMER_COUNT`)
const OSD_TIMER_COUNT: u8 = 2;
/// C: src/main/osd/osd.h:347 (`OSD_WARNING_COUNT`)
const OSD_WARNING_COUNT: u8 = 20;
/// C: src/main/osd/osd.h:40 (`OSD_PROFILE_COUNT` mit `USE_OSD_PROFILES`)
const OSD_PROFILE_COUNT: u8 = 3;
/// C: src/main/osd/osd.h:100 (`OSD_HD_COLS`)
const OSD_HD_COLS: u8 = 53;
/// C: src/main/osd/osd.h:101 (`OSD_HD_ROWS`)
const OSD_HD_ROWS: u8 = 20;
/// C: src/main/osd/osd.h:96 (`OSD_SD_COLS` = `VIDEO_COLUMNS_SD`, drivers/display.h:28)
const OSD_SD_COLS: u8 = 30;
/// C: src/main/drivers/display.h:29 (`VIDEO_LINES_NTSC`)
const VIDEO_LINES_NTSC: u8 = 13;
/// C: src/main/drivers/display.h:30 (`VIDEO_LINES_PAL`)
const VIDEO_LINES_PAL: u8 = 16;
/// C: src/main/osd/osd.h:103 (`OSD_CANVAS_COLS_MAX`)
const OSD_CANVAS_COLS_MAX: u8 = 63;
/// C: src/main/osd/osd.h:104 (`OSD_CANVAS_ROWS_MAX`)
const OSD_CANVAS_ROWS_MAX: u8 = 31;
/// C: src/main/osd/osd.h:106 (`OSD_RSSI_ALARM_MAX`)
const OSD_RSSI_ALARM_MAX: u8 = 100;
/// C: src/main/osd/osd.h:107 (`OSD_LINK_QUALITY_ALARM_MAX`)
const OSD_LINK_QUALITY_ALARM_MAX: u16 = 100;
/// C: src/main/osd/osd.h:108 (`OSD_CAP_ALARM_MAX`)
const OSD_CAP_ALARM_MAX: u16 = 20000;
/// C: src/main/osd/osd.h:109 (`OSD_ALT_ALARM_MAX`)
const OSD_ALT_ALARM_MAX: u16 = 10000;
/// C: src/main/osd/osd.h:110 (`OSD_STICK_OVERLAY_RADIO_MODE_MIN`)
const OSD_STICK_OVERLAY_RADIO_MODE_MIN: u8 = 1;
/// C: src/main/osd/osd.h:111 (`OSD_STICK_OVERLAY_RADIO_MODE_MAX`)
const OSD_STICK_OVERLAY_RADIO_MODE_MAX: u8 = 4;
/// C: src/main/drivers/osd.h:47 (`VIDEO_SYSTEM_HD`)
const VIDEO_SYSTEM_HD: u8 = 3;
/// C: src/main/drivers/osd.h:46 (`VIDEO_SYSTEM_NTSC`)
const VIDEO_SYSTEM_NTSC: u8 = 2;
/// C: src/main/osd/osd.h:352 (`OSD_DISPLAYPORT_DEVICE_AUTO`)
const OSD_DISPLAYPORT_DEVICE_AUTO: u8 = 1;
/// C: src/main/osd/osd.h:354 (`OSD_DISPLAYPORT_DEVICE_MSP`)
const OSD_DISPLAYPORT_DEVICE_MSP: u8 = 3;
/// C: src/main/rx/crsf.h:57 (`CRSF_RSSI_MIN`)
const CRSF_RSSI_MIN: i16 = -130;
/// C: src/main/rx/crsf.h:58 (`CRSF_RSSI_MAX`)
const CRSF_RSSI_MAX: i16 = 0;
/// C: src/main/osd/osd.h:316 (`OSD_TIMER_SRC_COUNT`)
const OSD_TIMER_SRC_COUNT: u16 = 5;
/// C: src/main/osd/osd.h:323 (`OSD_TIMER_PREC_COUNT`)
const OSD_TIMER_PREC_COUNT: u16 = 3;
/// C: src/main/osd/osd.c:346 (`osdTimerDefault`): `OSD_TIMER(SRC_ON, PREC_SECOND, 10)` und
/// `OSD_TIMER(SRC_TOTAL_ARMED, PREC_SECOND, 10)`
const OSD_TIMER_DEFAULT: [u16; 2] = [10 << 8, (10 << 8) | 1];
/// C: src/main/config/config.h:30 (`CONFIGURATION_STATE_CONFIGURED`)
const CONFIGURATION_STATE_CONFIGURED: u8 = 1;
/// C: src/main/cli/settings.h (`TABLE_UNIT`), Nummer aus `Mode::Lookup` der Einstellung `osd_units`
const TABLE_UNIT: usize = 1;
/// C: src/main/cli/settings.h (`TABLE_VIDEO_SYSTEM`), Nummer aus `Mode::Lookup` der Einstellung
/// `vcd_video_system`
const TABLE_VIDEO_SYSTEM: usize = 43;

/// C: `mspCommonProcessOutCommand` (msp.c:1029-1168, 1172-1177)
pub fn reply(
    cmd: u16,
    _r: &mut Reader,
    live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        MSP_OSD_CONFIG => {
            let c = cfg.get::<OsdConfig>();
            w.u8(live.osd_flags);
            // USE_OSD_SD: Videosystem mitschicken
            w.u8(cfg.get::<VcdProfile>().video_system);
            w.u8(c.units);
            // Alarme
            w.u8(c.rssi_alarm);
            w.u16(c.cap_alarm);
            // Alter Timer-Alarm (U16) wird als OSD_ITEM_COUNT wiederverwendet
            w.u8(0);
            w.u8(OSD_ITEM_COUNT);
            w.u16(c.alt_alarm);
            // Elementposition und Sichtbarkeit
            for pos in cfg
                .get::<OsdElementConfig>()
                .item_pos
                .iter()
                .take(OSD_ITEM_COUNT as usize)
            {
                w.u16(*pos);
            }
            // Statistik nach dem Flug, C: `osdStatGetState` (osd.c:284)
            w.u8(OSD_STAT_COUNT);
            for i in 0..OSD_STAT_COUNT {
                w.u8((c.enabled_stats & (1u32 << i) != 0) as u8);
            }
            // Timer
            w.u8(OSD_TIMER_COUNT);
            for timer in c.timers.iter().take(OSD_TIMER_COUNT as usize) {
                w.u16(*timer);
            }
            // Aktivierte Warnungen, niedriges Wort zuerst (API < 1.41)
            w.u16((c.enabledWarnings & 0xFFFF) as u16);
            w.u8(OSD_WARNING_COUNT);
            w.u32(c.enabledWarnings);
            // USE_OSD_PROFILES: verfügbare und gewählte Profile
            w.u8(OSD_PROFILE_COUNT);
            w.u8(c.osdProfileIndex);
            // USE_OSD_STICK_OVERLAY
            w.u8(c.overlay_radio_mode);
            // API >= 1.43: Breite und Höhe des Kamera-Rahmens
            w.u8(c.camera_frame_width);
            w.u8(c.camera_frame_height);
            // API >= 1.46
            w.u16(c.link_quality_alarm);
            // API >= 1.47, nur ohne legacyLayout
            w.u16(c.rssi_dbm_alarm as u16);
        }
        MSP_OSD_CANVAS => {
            let c = cfg.get::<OsdConfig>();
            w.u8(c.canvas_cols);
            w.u8(c.canvas_rows);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspCommonProcessInCommand` (msp.c:4871-4993, 5036-5053)
pub fn set(cmd: u16, r: &mut Reader, _live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_OSD_CONFIG => return Some(set_osd_config(r, cfg)),
        MSP_SET_OSD_CANVAS => set_osd_canvas(r, cfg),
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `MSP_SET_OSD_CONFIG` (msp.c:4871-4993)
fn set_osd_config(r: &mut Reader, cfg: &mut Config) -> MspResult {
    let addr = r.u8();
    if addr as i8 == -1 {
        set_osd_general(r, cfg);
    } else if addr as i8 == -2 {
        // Timer
        let index = r.u8();
        if index >= OSD_TIMER_COUNT {
            return MspResult::Error;
        }
        let value = r.u16();
        if let Some(timer) = cfg.get_mut::<OsdConfig>().timers.get_mut(index as usize) {
            *timer = value;
        }
    } else {
        let value = r.u16();
        // 0 sind die Statistiken nach dem Flug, 1 und höher die Seiten im Flug
        let screen = if r.remaining() >= 1 { r.u8() } else { 1 };
        if screen == 0 && addr < OSD_STAT_COUNT {
            // C: `osdStatSetState` (osd.c:275)
            let c = cfg.get_mut::<OsdConfig>();
            if value != 0 {
                c.enabled_stats |= 1u32 << addr;
            } else {
                c.enabled_stats &= !(1u32 << addr);
            }
        } else if addr < OSD_ITEM_COUNT {
            // Elementpositionen; das folgende `osdAnalyzeActiveElements` richtet nur die
            // laufende Anzeige neu ein und entfällt hier.
            if let Some(pos) = cfg
                .get_mut::<OsdElementConfig>()
                .item_pos
                .get_mut(addr as usize)
            {
                *pos = value;
            }
        } else {
            return MspResult::Error;
        }
    }
    MspResult::Ack
}

/// C: allgemeiner Zweig von `MSP_SET_OSD_CONFIG` (msp.c:4875-4965)
fn set_osd_general(r: &mut Reader, cfg: &mut Config) {
    // USE_VIDEO_SYSTEM ist im Build aktiv
    let video_system = lookup(r, TABLE_VIDEO_SYSTEM);
    let old_system = cfg.get::<VcdProfile>().video_system;
    if video_system == VIDEO_SYSTEM_HD && old_system != VIDEO_SYSTEM_HD {
        // USE_OSD_HD: Canvas auf die HD-Vorgabe erhöhen und MSP-Displayport erzwingen
        let c = cfg.get_mut::<OsdConfig>();
        c.canvas_cols = OSD_HD_COLS;
        c.canvas_rows = OSD_HD_ROWS;
        c.displayPortDevice = OSD_DISPLAYPORT_DEVICE_MSP;
    } else if video_system != VIDEO_SYSTEM_HD && old_system == VIDEO_SYSTEM_HD {
        // USE_OSD_SD: Canvas auf SD-Grösse setzen und Displayport automatisch wählen
        let c = cfg.get_mut::<OsdConfig>();
        c.canvas_cols = OSD_SD_COLS;
        c.canvas_rows = if video_system == VIDEO_SYSTEM_NTSC {
            VIDEO_LINES_NTSC
        } else {
            VIDEO_LINES_PAL
        };
        c.displayPortDevice = OSD_DISPLAYPORT_DEVICE_AUTO;
    }
    cfg.get_mut::<VcdProfile>().video_system = video_system;

    let c = cfg.get_mut::<OsdConfig>();
    c.units = lookup(r, TABLE_UNIT);
    // Alarme
    c.rssi_alarm = u8_in(r, 0, OSD_RSSI_ALARM_MAX);
    c.cap_alarm = u16_in(r, 0, OSD_CAP_ALARM_MAX);
    r.u16(); // unbenutzt (früher Fly-Timer)
    c.alt_alarm = u16_in(r, 0, OSD_ALT_ALARM_MAX);
    if r.remaining() >= 2 {
        // API < 1.41 kennt nur die niedrigen 16 Bit
        c.enabledWarnings = u32::from(r.u16());
    }
    if r.remaining() >= 4 {
        // 32-Bit-Version der Warnungen (API >= 1.41)
        c.enabledWarnings = r.u32();
    }
    if r.remaining() >= 1 {
        // Gewähltes OSD-Profil; C: `changeOsdProfileIndex` (osd.c:323) übernimmt 0 bis
        // OSD_PROFILE_COUNT, der Rest (`setOsdProfile`, `osdAnalyzeActiveElements`) betrifft
        // nur die laufende Anzeige.
        let profile = r.u8();
        if profile <= OSD_PROFILE_COUNT {
            c.osdProfileIndex = profile;
        }
    }
    if r.remaining() >= 1 {
        // API >= 1.41: OSD-Stick-Overlay-Modus
        c.overlay_radio_mode = u8_in(
            r,
            OSD_STICK_OVERLAY_RADIO_MODE_MIN,
            OSD_STICK_OVERLAY_RADIO_MODE_MAX,
        );
    }
    if r.remaining() >= 2 {
        // API >= 1.43: Breite und Höhe des Kamera-Rahmens
        c.camera_frame_width = r.u8();
        c.camera_frame_height = r.u8();
    }
    if r.remaining() >= 2 {
        // API >= 1.46
        c.link_quality_alarm = u16_in(r, 0, OSD_LINK_QUALITY_ALARM_MAX);
    }
    if r.remaining() >= 2 {
        // API >= 1.47
        c.rssi_dbm_alarm = i16_in(r, CRSF_RSSI_MIN, CRSF_RSSI_MAX);
    }
}

/// C: `MSP_SET_OSD_CANVAS` (msp.c:5036-5053)
fn set_osd_canvas(r: &mut Reader, cfg: &mut Config) {
    {
        let c = cfg.get_mut::<OsdConfig>();
        c.canvas_cols = u8_in(r, 0, OSD_CANVAS_COLS_MAX);
        c.canvas_rows = u8_in(r, 0, OSD_CANVAS_ROWS_MAX);
    }
    if cfg.get::<VcdProfile>().video_system != VIDEO_SYSTEM_HD
        || cfg.get::<OsdConfig>().displayPortDevice != OSD_DISPLAYPORT_DEVICE_MSP
    {
        // Ein HD-VTX hat seine Canvas-Grösse gemeldet, also HD-Modus und MSP-Displayport
        cfg.get_mut::<VcdProfile>().video_system = VIDEO_SYSTEM_HD;
        cfg.get_mut::<OsdConfig>().displayPortDevice = OSD_DISPLAYPORT_DEVICE_MSP;
        // C: `writeEEPROM` (config.c:807) speichert und setzt dabei den Konfigurationszustand;
        // `validateAndFixConfig` (config.c:217) läuft mit. Von dessen Prüfungen kann hier nur
        // die der OSD-Timer ausgelöst worden sein, die `MSP_SET_OSD_CONFIG` beliebig setzt
        // (config.c:541-548); alle anderen prüfen Gruppen, die diese Seite nicht ändert.
        // Das folgende `systemReset` hat im Vergleichstest keine Wirkung.
        cfg.get_mut::<SystemConfig>().configurationState = CONFIGURATION_STATE_CONFIGURED;
        let c = cfg.get_mut::<OsdConfig>();
        for (i, default) in OSD_TIMER_DEFAULT.iter().enumerate() {
            if let Some(timer) = c.timers.get_mut(i) {
                // C: `OSD_TIMER_SRC` und `OSD_TIMER_PRECISION` (osd.h:116-117)
                if (*timer & 0x0F) >= OSD_TIMER_SRC_COUNT
                    || ((*timer >> 4) & 0x0F) >= OSD_TIMER_PREC_COUNT
                {
                    *timer = *default;
                }
            }
        }
    }
}
