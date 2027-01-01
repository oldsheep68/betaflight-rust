// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! LED-Streifen

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{LedStripConfig, LedStripStatusModeConfig};
use bf_config::pg::Config;

use super::{lookup, u16_in, u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h:118 (`MSP_LED_COLORS`)
pub const MSP_LED_COLORS: u16 = 46;
/// C: msp_protocol.h:119 (`MSP_SET_LED_COLORS`)
pub const MSP_SET_LED_COLORS: u16 = 47;
/// C: msp_protocol.h:120 (`MSP_LED_STRIP_CONFIG`)
pub const MSP_LED_STRIP_CONFIG: u16 = 48;
/// C: msp_protocol.h:121 (`MSP_SET_LED_STRIP_CONFIG`)
pub const MSP_SET_LED_STRIP_CONFIG: u16 = 49;
/// C: msp_protocol.h:194 (`MSP_LED_STRIP_MODECOLOR`)
pub const MSP_LED_STRIP_MODECOLOR: u16 = 127;
/// C: msp_protocol.h:256 (`MSP_SET_LED_STRIP_MODECOLOR`)
pub const MSP_SET_LED_STRIP_MODECOLOR: u16 = 221;
/// C: msp_protocol_v2_betaflight.h:29 (`MSP2_GET_LED_STRIP_CONFIG_VALUES`)
pub const MSP2_GET_LED_STRIP_CONFIG_VALUES: u16 = 12296;
/// C: msp_protocol_v2_betaflight.h:30 (`MSP2_SET_LED_STRIP_CONFIG_VALUES`)
pub const MSP2_SET_LED_STRIP_CONFIG_VALUES: u16 = 12297;

/// C: src/main/io/ledstrip.h:33
const LED_CONFIGURABLE_COLOR_COUNT: u8 = 16;
/// C: src/main/io/ledstrip.h:34
const LED_MODE_COUNT: u8 = 6;
/// C: src/main/io/ledstrip.h:35
const LED_DIRECTION_COUNT: u8 = 6;
/// C: src/main/io/ledstrip.h:43
const LED_SPECIAL_COLOR_COUNT: u8 = 11;
/// C: src/main/target/common_pre.h:358 (ohne `USE_LED_STRIP_64`)
const LED_STRIP_MAX_LENGTH: u8 = 32;
/// C: src/main/io/ledstrip.h:38
const LED_STRIP_BRIGHTNESS_MIN: u8 = 5;
/// C: src/main/io/ledstrip.h:39
const LED_STRIP_BRIGHTNESS_MAX: u8 = 100;
/// C: src/main/io/ledstrip.h:40
const LED_STRIP_RAINBOW_FREQ_MIN: u16 = 1;
/// C: src/main/io/ledstrip.h:41
const LED_STRIP_RAINBOW_FREQ_MAX: u16 = 2000;
/// C: src/main/common/color.h:42
const HSV_HUE_MAX: u16 = 359;
/// C: src/main/io/ledstrip.h:106 (`LED_SPECIAL`)
const LED_SPECIAL: u8 = 6;
/// C: src/main/io/ledstrip.h:107 (`LED_AUX_CHANNEL`)
const LED_AUX_CHANNEL: u8 = 7;
/// C: `TABLE_LED_PROFILE`; Nummer 52 bei `ledstrip_profile` in `bf_config::gen_cli`
const TABLE_LED_PROFILE: usize = 52;

/// C: `mspProcessOutCommand` (msp.c:1846-1898, 2818-2822)
pub fn reply(
    cmd: u16,
    _r: &mut Reader,
    _live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        MSP_LED_COLORS => {
            let c = cfg.get::<LedStripStatusModeConfig>();
            for i in 0..LED_CONFIGURABLE_COLOR_COUNT {
                let (h, s, v) = color_get(c, usize::from(i));
                w.u16(h);
                w.u8(s);
                w.u8(v);
            }
        }
        MSP_LED_STRIP_CONFIG => {
            let c = cfg.get::<LedStripStatusModeConfig>();
            for i in 0..LED_STRIP_MAX_LENGTH {
                // USE_LED_STRIP_STATUS_MODE ist definiert
                w.u32(c.ledConfigs.get(usize::from(i)).copied().unwrap_or(0));
            }
            // API 1.41 - Indikator für advanced Profile und aktuelle Auswahl
            w.u8(1); // advanced ledstrip available
            w.u8(cfg.get::<LedStripConfig>().ledstrip_profile);
        }
        MSP_LED_STRIP_MODECOLOR => {
            let c = cfg.get::<LedStripStatusModeConfig>();
            for i in 0..LED_MODE_COUNT {
                let row = mode_row(c, i);
                for j in 0..LED_DIRECTION_COUNT {
                    w.u8(i);
                    w.u8(j);
                    w.u8(row.get(usize::from(j)).copied().unwrap_or(0));
                }
            }
            for j in 0..LED_SPECIAL_COLOR_COUNT {
                w.u8(LED_MODE_COUNT);
                w.u8(j);
                w.u8(c
                    .specialColors_color
                    .get(usize::from(j))
                    .copied()
                    .unwrap_or(0));
            }
            w.u8(LED_AUX_CHANNEL);
            w.u8(0);
            w.u8(c.ledstrip_aux_channel);
        }
        MSP2_GET_LED_STRIP_CONFIG_VALUES => {
            let c = cfg.get::<LedStripConfig>();
            w.u8(c.ledstrip_brightness);
            w.u16(c.ledstrip_rainbow_delta);
            w.u16(c.ledstrip_rainbow_freq);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand` (msp.c:4433-4476, 4633-4637)
pub fn set(cmd: u16, r: &mut Reader, _live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_LED_COLORS => {
            let c = cfg.get_mut::<LedStripStatusModeConfig>();
            for i in 0..LED_CONFIGURABLE_COLOR_COUNT {
                let h = u16_in(r, 0, HSV_HUE_MAX);
                let s = r.u8();
                let v = r.u8();
                color_set(c, usize::from(i), h, s, v);
            }
        }
        MSP_SET_LED_STRIP_CONFIG => {
            let size = r.remaining();
            let i = r.u8();
            if i >= LED_STRIP_MAX_LENGTH || size != 1 + 4 {
                return Some(MspResult::Error);
            }
            let value = r.u32();
            let c = cfg.get_mut::<LedStripStatusModeConfig>();
            if let Some(slot) = c.ledConfigs.get_mut(usize::from(i)) {
                *slot = value;
            }
            // `reevaluateLedConfig()` entfällt: berechnet nur laufende Werte neu
            // API 1.41 - selected ledstrip_profile
            if r.remaining() >= 1 {
                let profile = lookup(r, TABLE_LED_PROFILE);
                cfg.get_mut::<LedStripConfig>().ledstrip_profile = profile;
            }
        }
        MSP_SET_LED_STRIP_MODECOLOR => {
            let mode = r.u8();
            let fun = r.u8();
            let color = r.u8();
            if !set_mode_color(cfg.get_mut::<LedStripStatusModeConfig>(), mode, fun, color) {
                return Some(MspResult::Error);
            }
        }
        MSP2_SET_LED_STRIP_CONFIG_VALUES => {
            let c = cfg.get_mut::<LedStripConfig>();
            c.ledstrip_brightness = u8_in(r, LED_STRIP_BRIGHTNESS_MIN, LED_STRIP_BRIGHTNESS_MAX);
            c.ledstrip_rainbow_delta = u16_in(r, 0, HSV_HUE_MAX);
            c.ledstrip_rainbow_freq =
                u16_in(r, LED_STRIP_RAINBOW_FREQ_MIN, LED_STRIP_RAINBOW_FREQ_MAX);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// Einstellbare Farbe `index`. C: `ledStripStatusModeConfig()->colors[index]`
fn color_get(c: &LedStripStatusModeConfig, index: usize) -> (u16, u8, u8) {
    match index {
        0 => (c.colors_0_h, c.colors_0_s, c.colors_0_v),
        1 => (c.colors_1_h, c.colors_1_s, c.colors_1_v),
        2 => (c.colors_2_h, c.colors_2_s, c.colors_2_v),
        3 => (c.colors_3_h, c.colors_3_s, c.colors_3_v),
        4 => (c.colors_4_h, c.colors_4_s, c.colors_4_v),
        5 => (c.colors_5_h, c.colors_5_s, c.colors_5_v),
        6 => (c.colors_6_h, c.colors_6_s, c.colors_6_v),
        7 => (c.colors_7_h, c.colors_7_s, c.colors_7_v),
        8 => (c.colors_8_h, c.colors_8_s, c.colors_8_v),
        9 => (c.colors_9_h, c.colors_9_s, c.colors_9_v),
        10 => (c.colors_10_h, c.colors_10_s, c.colors_10_v),
        11 => (c.colors_11_h, c.colors_11_s, c.colors_11_v),
        12 => (c.colors_12_h, c.colors_12_s, c.colors_12_v),
        13 => (c.colors_13_h, c.colors_13_s, c.colors_13_v),
        14 => (c.colors_14_h, c.colors_14_s, c.colors_14_v),
        15 => (c.colors_15_h, c.colors_15_s, c.colors_15_v),
        _ => (0, 0, 0),
    }
}

/// Einstellbare Farbe `index` schreiben. C: `ledStripStatusModeConfigMutable()->colors[index]`
fn color_set(c: &mut LedStripStatusModeConfig, index: usize, h: u16, s: u8, v: u8) {
    match index {
        0 => {
            c.colors_0_h = h;
            c.colors_0_s = s;
            c.colors_0_v = v;
        }
        1 => {
            c.colors_1_h = h;
            c.colors_1_s = s;
            c.colors_1_v = v;
        }
        2 => {
            c.colors_2_h = h;
            c.colors_2_s = s;
            c.colors_2_v = v;
        }
        3 => {
            c.colors_3_h = h;
            c.colors_3_s = s;
            c.colors_3_v = v;
        }
        4 => {
            c.colors_4_h = h;
            c.colors_4_s = s;
            c.colors_4_v = v;
        }
        5 => {
            c.colors_5_h = h;
            c.colors_5_s = s;
            c.colors_5_v = v;
        }
        6 => {
            c.colors_6_h = h;
            c.colors_6_s = s;
            c.colors_6_v = v;
        }
        7 => {
            c.colors_7_h = h;
            c.colors_7_s = s;
            c.colors_7_v = v;
        }
        8 => {
            c.colors_8_h = h;
            c.colors_8_s = s;
            c.colors_8_v = v;
        }
        9 => {
            c.colors_9_h = h;
            c.colors_9_s = s;
            c.colors_9_v = v;
        }
        10 => {
            c.colors_10_h = h;
            c.colors_10_s = s;
            c.colors_10_v = v;
        }
        11 => {
            c.colors_11_h = h;
            c.colors_11_s = s;
            c.colors_11_v = v;
        }
        12 => {
            c.colors_12_h = h;
            c.colors_12_s = s;
            c.colors_12_v = v;
        }
        13 => {
            c.colors_13_h = h;
            c.colors_13_s = s;
            c.colors_13_v = v;
        }
        14 => {
            c.colors_14_h = h;
            c.colors_14_s = s;
            c.colors_14_v = v;
        }
        15 => {
            c.colors_15_h = h;
            c.colors_15_s = s;
            c.colors_15_v = v;
        }
        _ => {}
    }
}

/// Zeile `mode` der Betriebsarten-Farben; `mode` muss kleiner `LED_MODE_COUNT` sein.
/// C: `ledStripStatusModeConfig()->modeColors[mode]`
fn mode_row(c: &LedStripStatusModeConfig, mode: u8) -> &[u8; 6] {
    match mode {
        0 => &c.modeColors_0_color,
        1 => &c.modeColors_1_color,
        2 => &c.modeColors_2_color,
        3 => &c.modeColors_3_color,
        4 => &c.modeColors_4_color,
        _ => &c.modeColors_5_color,
    }
}

/// Zeile `mode` der Betriebsarten-Farben verändern; `mode` muss kleiner `LED_MODE_COUNT` sein.
/// C: `ledStripStatusModeConfigMutable()->modeColors[mode]`
fn mode_row_mut(c: &mut LedStripStatusModeConfig, mode: u8) -> &mut [u8; 6] {
    match mode {
        0 => &mut c.modeColors_0_color,
        1 => &mut c.modeColors_1_color,
        2 => &mut c.modeColors_2_color,
        3 => &mut c.modeColors_3_color,
        4 => &mut c.modeColors_4_color,
        _ => &mut c.modeColors_5_color,
    }
}

/// C: `setModeColor` (io/ledstrip.c:1355). `mode`, `fun` und `color` kommen als
/// `uint8_t` herein, die negativen Prüfungen des C entfallen darum.
fn set_mode_color(c: &mut LedStripStatusModeConfig, mode: u8, fun: u8, color: u8) -> bool {
    // check color
    if color >= LED_CONFIGURABLE_COLOR_COUNT {
        return false;
    }
    if mode < LED_MODE_COUNT {
        if fun >= LED_DIRECTION_COUNT {
            return false;
        }
        if let Some(slot) = mode_row_mut(c, mode).get_mut(usize::from(fun)) {
            *slot = color;
        }
        true
    } else if mode == LED_SPECIAL {
        if fun >= LED_SPECIAL_COLOR_COUNT {
            return false;
        }
        if let Some(slot) = c.specialColors_color.get_mut(usize::from(fun)) {
            *slot = color;
        }
        true
    } else if mode == LED_AUX_CHANNEL {
        if fun >= 1 {
            return false;
        }
        c.ledstrip_aux_channel = color;
        true
    } else {
        false
    }
}
