// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c und src/main/io/ledstrip.c

use crate::print::{print, Out};
use crate::section::{atoi, count_error, next_arg, parse_error, printf_line, range_error, Dump};
use bf_config::gen_pg::LedStripStatusModeConfig;
use bf_config::pg::Config;

/// C: `src/main/target/common_pre.h:358` – `USE_LED_STRIP_64` ist im
/// Oracle-Shim (`crates/bf-oracle-fc/shim/target.h`) nicht definiert.
pub const LED_STRIP_MAX_LENGTH: usize = 32;

/// C: `src/main/io/ledstrip.h:33-43`
pub const LED_CONFIGURABLE_COLOR_COUNT: usize = 16;
pub const LED_MODE_COUNT: usize = 6;
pub const LED_DIRECTION_COUNT: usize = 6;
pub const LED_BASEFUNCTION_COUNT: usize = 10;
pub const LED_OVERLAY_COUNT: usize = 7;
pub const LED_SPECIAL_COLOR_COUNT: usize = 11;

/// C: `src/main/io/ledstrip.h:99-108` (`ledModeIndex_e`)
pub const LED_SPECIAL: i32 = 6;
pub const LED_AUX_CHANNEL: i32 = 7;

/// C: `src/main/io/ledstrip.c:407-437` (`directionCodes`, `baseFunctionCodes`,
/// `overlayCodes`)
const DIRECTION_CODES: [char; LED_DIRECTION_COUNT] = ['N', 'E', 'S', 'W', 'U', 'D'];
const BASE_FUNCTION_CODES: [char; LED_BASEFUNCTION_COUNT] =
    ['C', 'F', 'A', 'L', 'S', 'G', 'R', 'P', 'E', 'U'];
const OVERLAY_CODES: [char; LED_OVERLAY_COUNT] = ['T', 'Y', 'O', 'B', 'V', 'I', 'W'];

// C: `src/main/io/ledstrip.h:52-64` (`LED_*_OFFSET` / `LED_*_BITCNT`)
const LED_POS_OFFSET: u32 = 0;
const LED_FUNCTION_OFFSET: u32 = 8;
const LED_OVERLAY_OFFSET: u32 = 12;
const LED_COLOR_OFFSET: u32 = 22;
const LED_DIRECTION_OFFSET: u32 = 26;

fn led_bit_mask(len: u32) -> u32 {
    (1 << len) - 1
}

/// C: `src/main/io/ledstrip.h:214-220` (`ledGetX` / `ledGetY` / `ledGetFunction` /
/// `ledGetOverlay` / `ledGetColor` / `ledGetDirection`)
fn led_get_x(value: u32) -> u32 {
    (value >> (LED_POS_OFFSET + 4)) & 0x0F
}
fn led_get_y(value: u32) -> u32 {
    (value >> LED_POS_OFFSET) & 0x0F
}
fn led_get_function(value: u32) -> u32 {
    (value >> LED_FUNCTION_OFFSET) & led_bit_mask(4)
}
fn led_get_overlay(value: u32) -> u32 {
    (value >> LED_OVERLAY_OFFSET) & led_bit_mask(10)
}
fn led_get_color(value: u32) -> u32 {
    (value >> LED_COLOR_OFFSET) & led_bit_mask(4)
}
fn led_get_direction(value: u32) -> u32 {
    (value >> LED_DIRECTION_OFFSET) & led_bit_mask(6)
}

fn led_get_overlay_bit(value: u32, id: u32) -> bool {
    ((led_get_overlay(value) >> id) & 1) != 0
}
fn led_get_direction_bit(value: u32, id: u32) -> bool {
    ((led_get_direction(value) >> id) & 1) != 0
}

/// C: `src/main/io/ledstrip.h:212` (`DEFINE_LED`) mit
/// `CALCULATE_LED_XY` (`src/main/io/ledstrip.h:71`).
fn define_led(x: i32, y: i32, color: i32, direction: i32, function: i32, overlay: i32) -> u32 {
    let pos = (((x & 0x0F) as u32) << 4) | ((y & 0x0F) as u32);
    (pos << LED_POS_OFFSET)
        | ((color as u32) << LED_COLOR_OFFSET)
        | ((direction as u32) << LED_DIRECTION_OFFSET)
        | ((function as u32) << LED_FUNCTION_OFFSET)
        | ((overlay as u32) << LED_OVERLAY_OFFSET)
}

fn push_decimal(buf: &mut [u8; 32], len: &mut usize, value: u32) {
    if value >= 10 {
        push_decimal(buf, len, value / 10);
    }
    buf[*len] = b'0' + (value % 10) as u8;
    *len += 1;
}

/// C: `src/main/io/ledstrip.c:525` (`generateLedConfig`), Format
/// `"%u,%u:%s:%s:%u"`. Der C-Code schreibt mit `tfp_sprintf` unbegrenzt
/// in einen 20-Byte-Puffer; hier wird der vollständige Text erzeugt.
fn led_text(value: u32) -> ([u8; 32], usize) {
    let mut buf = [0u8; 32];
    let mut len = 0usize;
    push_decimal(&mut buf, &mut len, led_get_x(value));
    buf[len] = b',';
    len += 1;
    push_decimal(&mut buf, &mut len, led_get_y(value));
    buf[len] = b':';
    len += 1;
    for (dir, code) in DIRECTION_CODES.iter().enumerate() {
        if led_get_direction_bit(value, dir as u32) {
            buf[len] = *code as u8;
            len += 1;
        }
    }
    buf[len] = b':';
    len += 1;
    // C: `baseFunctionCodes[ledGetFunction]` – gültige Werte sind 0..9;
    // außerhalb ist das C-Verhalten undefiniert, hier `?` als Fallback.
    buf[len] = BASE_FUNCTION_CODES
        .get(led_get_function(value) as usize)
        .copied()
        .unwrap_or('?') as u8;
    len += 1;
    for (ol, code) in OVERLAY_CODES.iter().enumerate() {
        if led_get_overlay_bit(value, ol as u32) {
            buf[len] = *code as u8;
            len += 1;
        }
    }
    buf[len] = b':';
    len += 1;
    push_decimal(&mut buf, &mut len, led_get_color(value));
    (buf, len)
}

/// `ledConfig` als Text ausgeben, C: `generateLedConfig` (`src/main/io/ledstrip.c:525`).
pub fn write_led(value: u32, out: &mut dyn Out) {
    let (buf, len) = led_text(value);
    print(out, core::str::from_utf8(&buf[..len]).unwrap_or(""));
}

/// C: `src/main/io/ledstrip.c:436` (`parseLedStripConfig`). Rein: gibt den
/// gepackten Wert zurück oder `None` bei fehlendem Trennzeichen bzw.
/// abgeschnittenem Chunk (`CHUNK_BUFFER_SIZE` 11 inkl. Terminator, also
/// höchstens 10 Zeichen pro Chunk). Unbekannte Buchstaben werden
/// übersprungen, ein Ring-Farbindex `>= LED_CONFIGURABLE_COLOR_COUNT`
/// wird zu 0. Der C-Code setzt `ledConfigs[ledIndex]` vorher auf 0 und
/// ruft danach `reevaluateLedConfig()` – das Nullsetzen übernimmt
/// `cmd_led` bei `None`, die LED-Ansteuerung ist hier nicht enthalten.
pub fn parse_led(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    let separators: [u8; 5] = [b',', b':', b':', b':', 0];
    let mut pos = 0usize;
    let mut x = 0i32;
    let mut y = 0i32;
    let mut color = 0i32;
    let mut base_function = 0i32;
    let mut overlay_flags = 0i32;
    let mut direction_flags = 0i32;

    for (state, &separator) in separators.iter().enumerate() {
        let start = pos;
        let mut count = 0usize;
        while pos < bytes.len() && bytes[pos] != separator && count < 10 {
            pos += 1;
            count += 1;
        }
        let chunk = text.get(start..pos).unwrap_or("");
        if separator == 0 && pos >= bytes.len() {
            // C: `*config` ist `'\0'` und entspricht dem Trennzeichen.
        } else if pos < bytes.len() && bytes[pos] == separator {
            pos += 1;
        } else {
            return None;
        }
        match state {
            0 => x = atoi(chunk),
            1 => y = atoi(chunk),
            2 => {
                for byte in chunk.as_bytes() {
                    for (dir, code) in DIRECTION_CODES.iter().enumerate() {
                        if *code as u8 == *byte {
                            direction_flags |= 1 << dir;
                            break;
                        }
                    }
                }
            }
            3 => {
                for byte in chunk.as_bytes() {
                    for (f, code) in BASE_FUNCTION_CODES.iter().enumerate() {
                        if *code as u8 == *byte {
                            base_function = f as i32;
                            break;
                        }
                    }
                    for (ol, code) in OVERLAY_CODES.iter().enumerate() {
                        if *code as u8 == *byte {
                            overlay_flags |= 1 << ol;
                            break;
                        }
                    }
                }
            }
            4 => {
                color = atoi(chunk);
                if color >= LED_CONFIGURABLE_COLOR_COUNT as i32 {
                    color = 0;
                }
            }
            _ => {}
        }
    }
    Some(define_led(
        x,
        y,
        color,
        direction_flags,
        base_function,
        overlay_flags,
    ))
}

fn color_get(cfg: &LedStripStatusModeConfig, index: usize) -> (u16, u8, u8) {
    match index {
        0 => (cfg.colors_0_h, cfg.colors_0_s, cfg.colors_0_v),
        1 => (cfg.colors_1_h, cfg.colors_1_s, cfg.colors_1_v),
        2 => (cfg.colors_2_h, cfg.colors_2_s, cfg.colors_2_v),
        3 => (cfg.colors_3_h, cfg.colors_3_s, cfg.colors_3_v),
        4 => (cfg.colors_4_h, cfg.colors_4_s, cfg.colors_4_v),
        5 => (cfg.colors_5_h, cfg.colors_5_s, cfg.colors_5_v),
        6 => (cfg.colors_6_h, cfg.colors_6_s, cfg.colors_6_v),
        7 => (cfg.colors_7_h, cfg.colors_7_s, cfg.colors_7_v),
        8 => (cfg.colors_8_h, cfg.colors_8_s, cfg.colors_8_v),
        9 => (cfg.colors_9_h, cfg.colors_9_s, cfg.colors_9_v),
        10 => (cfg.colors_10_h, cfg.colors_10_s, cfg.colors_10_v),
        11 => (cfg.colors_11_h, cfg.colors_11_s, cfg.colors_11_v),
        12 => (cfg.colors_12_h, cfg.colors_12_s, cfg.colors_12_v),
        13 => (cfg.colors_13_h, cfg.colors_13_s, cfg.colors_13_v),
        14 => (cfg.colors_14_h, cfg.colors_14_s, cfg.colors_14_v),
        15 => (cfg.colors_15_h, cfg.colors_15_s, cfg.colors_15_v),
        _ => (0, 0, 0),
    }
}

fn color_set(cfg: &mut LedStripStatusModeConfig, index: usize, h: u16, s: u8, v: u8) {
    match index {
        0 => {
            cfg.colors_0_h = h;
            cfg.colors_0_s = s;
            cfg.colors_0_v = v;
        }
        1 => {
            cfg.colors_1_h = h;
            cfg.colors_1_s = s;
            cfg.colors_1_v = v;
        }
        2 => {
            cfg.colors_2_h = h;
            cfg.colors_2_s = s;
            cfg.colors_2_v = v;
        }
        3 => {
            cfg.colors_3_h = h;
            cfg.colors_3_s = s;
            cfg.colors_3_v = v;
        }
        4 => {
            cfg.colors_4_h = h;
            cfg.colors_4_s = s;
            cfg.colors_4_v = v;
        }
        5 => {
            cfg.colors_5_h = h;
            cfg.colors_5_s = s;
            cfg.colors_5_v = v;
        }
        6 => {
            cfg.colors_6_h = h;
            cfg.colors_6_s = s;
            cfg.colors_6_v = v;
        }
        7 => {
            cfg.colors_7_h = h;
            cfg.colors_7_s = s;
            cfg.colors_7_v = v;
        }
        8 => {
            cfg.colors_8_h = h;
            cfg.colors_8_s = s;
            cfg.colors_8_v = v;
        }
        9 => {
            cfg.colors_9_h = h;
            cfg.colors_9_s = s;
            cfg.colors_9_v = v;
        }
        10 => {
            cfg.colors_10_h = h;
            cfg.colors_10_s = s;
            cfg.colors_10_v = v;
        }
        11 => {
            cfg.colors_11_h = h;
            cfg.colors_11_s = s;
            cfg.colors_11_v = v;
        }
        12 => {
            cfg.colors_12_h = h;
            cfg.colors_12_s = s;
            cfg.colors_12_v = v;
        }
        13 => {
            cfg.colors_13_h = h;
            cfg.colors_13_s = s;
            cfg.colors_13_v = v;
        }
        14 => {
            cfg.colors_14_h = h;
            cfg.colors_14_s = s;
            cfg.colors_14_v = v;
        }
        15 => {
            cfg.colors_15_h = h;
            cfg.colors_15_s = s;
            cfg.colors_15_v = v;
        }
        _ => {}
    }
}

/// C: `src/main/io/ledstrip.c:1306` (`parseColor`). Setzt die Farbe im
/// `Config` und gibt `false` zurück, wenn ein Wert über dem Limit liegt
/// oder vor der letzten Komponente kein Komma folgt; dann wird die Farbe
/// auf 0 gesetzt. Negative Werte durchlaufen die Limits und werden in
/// die Felder gewrappt, wie im C.
fn parse_color(cfg: &mut Config, index: usize, text: &str) -> bool {
    // C: `HSV_HUE_MAX` 359, `HSV_SATURATION_MAX` 255, `HSV_VALUE_MAX` 255
    // (`src/main/common/color.h:48-50`)
    let limits: [i32; 3] = [359, 255, 255];
    let mut remaining = text;
    let mut result = true;
    let mut h = 0u16;
    let mut s = 0u8;
    let mut v = 0u8;
    for (component, &limit) in limits.iter().enumerate() {
        if !result {
            break;
        }
        let val = atoi(remaining);
        if val > limit {
            result = false;
            break;
        }
        match component {
            0 => h = val as u16,
            1 => s = val as u8,
            _ => v = val as u8,
        }
        match remaining.find(',') {
            Some(at) => remaining = &remaining[at + 1..],
            None => {
                if component < 2 {
                    result = false;
                }
            }
        }
    }
    if result {
        color_set(cfg.get_mut::<LedStripStatusModeConfig>(), index, h, s, v);
    } else {
        color_set(cfg.get_mut::<LedStripStatusModeConfig>(), index, 0, 0, 0);
    }
    result
}

/// C: `src/main/io/ledstrip.c:1355` (`setModeColor`).
fn set_mode_color(cfg: &mut Config, mode: i32, index: i32, color: i32) -> bool {
    if color < 0 || color >= LED_CONFIGURABLE_COLOR_COUNT as i32 {
        return false;
    }
    let led = cfg.get_mut::<LedStripStatusModeConfig>();
    if mode >= 0 && mode < LED_MODE_COUNT as i32 {
        if index < 0 || index >= LED_DIRECTION_COUNT as i32 {
            return false;
        }
        let arr = match mode {
            0 => &mut led.modeColors_0_color,
            1 => &mut led.modeColors_1_color,
            2 => &mut led.modeColors_2_color,
            3 => &mut led.modeColors_3_color,
            4 => &mut led.modeColors_4_color,
            _ => &mut led.modeColors_5_color,
        };
        arr[index as usize] = color as u8;
    } else if mode == LED_SPECIAL {
        if index < 0 || index >= LED_SPECIAL_COLOR_COUNT as i32 {
            return false;
        }
        led.specialColors_color[index as usize] = color as u8;
    } else if mode == LED_AUX_CHANNEL {
        if !(0..1).contains(&index) {
            return false;
        }
        led.ledstrip_aux_channel = color as u8;
    } else {
        return false;
    }
    true
}

pub type H = Option<&'static str>;

/// C: `src/main/cli/cli.c:2218` (`printLed`), Überschrift `"led"`.
#[inline(never)]
pub fn print_led(d: &mut Dump, cfg: &Config, h: H) {
    let mut h = d.heading(h, false);
    let default = d.default_of::<LedStripStatusModeConfig>(cfg, 0);
    for i in 0..LED_STRIP_MAX_LENGTH {
        let value = cfg.get::<LedStripStatusModeConfig>().ledConfigs[i];
        let (buf, len) = led_text(value);
        let text = core::str::from_utf8(&buf[..len]).unwrap_or("");
        let mut equal = true;
        if let Some(def) = default {
            equal = value == def.ledConfigs[i];
            h = d.heading(h, !equal);
            let (dbuf, dlen) = led_text(def.ledConfigs[i]);
            let dtext = core::str::from_utf8(&dbuf[..dlen]).unwrap_or("");
            d.default_line(equal, format_args!("led {i} {dtext}"));
        }
        d.line(equal, format_args!("led {i} {text}"));
    }
}

/// C: `src/main/cli/cli.c:2239` (`cliLed`).
#[inline(never)]
pub fn cmd_led(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        let mut d = Dump::command(out);
        print_led(&mut d, cfg, None);
        return;
    }
    let i = atoi(args);
    if i >= 0 && i < LED_STRIP_MAX_LENGTH as i32 {
        let Some(ptr) = next_arg(args) else {
            count_error(out, name);
            return;
        };
        match parse_led(ptr) {
            Some(value) => {
                cfg.get_mut::<LedStripStatusModeConfig>().ledConfigs[i as usize] = value;
                let (buf, len) =
                    led_text(cfg.get::<LedStripStatusModeConfig>().ledConfigs[i as usize]);
                let text = core::str::from_utf8(&buf[..len]).unwrap_or("");
                printf_line(out, format_args!("led {i} {text}"));
            }
            None => {
                // C: `parseLedStripConfig` setzt den Eintrag vor dem Parsen auf 0.
                cfg.get_mut::<LedStripStatusModeConfig>().ledConfigs[i as usize] = 0;
                parse_error(out, name);
            }
        }
    } else {
        range_error(out, name, "INDEX", 0, LED_STRIP_MAX_LENGTH as i32 - 1);
    }
}

/// C: `src/main/cli/cli.c:2267` (`printColor`), Überschrift `"color"`.
#[inline(never)]
pub fn print_color(d: &mut Dump, cfg: &Config, h: H) {
    let mut h = d.heading(h, false);
    let default = d.default_of::<LedStripStatusModeConfig>(cfg, 0);
    for i in 0..LED_CONFIGURABLE_COLOR_COUNT {
        let (h_val, s, v) = color_get(cfg.get::<LedStripStatusModeConfig>(), i);
        let mut equal = true;
        if let Some(def) = default {
            let (dh, ds, dv) = color_get(&def, i);
            equal = (h_val, s, v) == (dh, ds, dv);
            h = d.heading(h, !equal);
            d.default_line(equal, format_args!("color {i} {dh},{ds},{dv}"));
        }
        d.line(equal, format_args!("color {i} {h_val},{s},{v}"));
    }
}

/// C: `src/main/cli/cli.c:2284` (`cliColor`).
#[inline(never)]
pub fn cmd_color(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        let mut d = Dump::command(out);
        print_color(&mut d, cfg, None);
        return;
    }
    let i = atoi(args);
    if i >= 0 && i < LED_CONFIGURABLE_COLOR_COUNT as i32 {
        let Some(ptr) = next_arg(args) else {
            count_error(out, name);
            return;
        };
        if parse_color(cfg, i as usize, ptr) {
            let (h, s, v) = color_get(cfg.get::<LedStripStatusModeConfig>(), i as usize);
            printf_line(out, format_args!("color {i} {h},{s},{v}"));
        } else {
            parse_error(out, name);
        }
    } else {
        range_error(
            out,
            name,
            "INDEX",
            0,
            LED_CONFIGURABLE_COLOR_COUNT as i32 - 1,
        );
    }
}

/// C: `src/main/cli/cli.c:2308` (`printModeColor`), Überschrift `"mode_color"`.
#[inline(never)]
pub fn print_mode_color(d: &mut Dump, cfg: &Config, h: H) {
    let mut h = d.heading(h, false);
    let default = d.default_of::<LedStripStatusModeConfig>(cfg, 0);
    let led = cfg.get::<LedStripStatusModeConfig>();
    fn mode_arr(cfg: &LedStripStatusModeConfig, i: usize) -> &[u8; LED_DIRECTION_COUNT] {
        match i {
            0 => &cfg.modeColors_0_color,
            1 => &cfg.modeColors_1_color,
            2 => &cfg.modeColors_2_color,
            3 => &cfg.modeColors_3_color,
            4 => &cfg.modeColors_4_color,
            _ => &cfg.modeColors_5_color,
        }
    }
    for i in 0..LED_MODE_COUNT {
        for j in 0..LED_DIRECTION_COUNT {
            let color = mode_arr(led, i)[j];
            let mut equal = true;
            if let Some(def) = default {
                equal = color == mode_arr(&def, i)[j];
                h = d.heading(h, !equal);
                d.default_line(
                    equal,
                    format_args!("mode_color {i} {j} {}", mode_arr(&def, i)[j]),
                );
            }
            d.line(equal, format_args!("mode_color {i} {j} {color}"));
        }
    }
    for j in 0..LED_SPECIAL_COLOR_COUNT {
        let color = led.specialColors_color[j];
        let mut equal = true;
        if let Some(def) = default {
            equal = color == def.specialColors_color[j];
            h = d.heading(h, !equal);
            d.default_line(
                equal,
                format_args!(
                    "mode_color {LED_SPECIAL} {j} {}",
                    def.specialColors_color[j]
                ),
            );
        }
        d.line(equal, format_args!("mode_color {LED_SPECIAL} {j} {color}"));
    }
    let color = led.ledstrip_aux_channel;
    let mut equal = true;
    if let Some(def) = default {
        equal = color == def.ledstrip_aux_channel;
        d.heading(h, !equal);
        d.default_line(
            equal,
            format_args!(
                "mode_color {LED_AUX_CHANNEL} 0 {}",
                def.ledstrip_aux_channel
            ),
        );
    }
    d.line(
        equal,
        format_args!("mode_color {LED_AUX_CHANNEL} 0 {color}"),
    );
}

/// C: `src/main/cli/cli.c:2349` (`cliModeColor`): genau drei Argumente
/// durch `strtok_r` auf Leerzeichen, sonst `cliShowInvalidArgumentCountError`.
#[inline(never)]
pub fn cmd_mode_color(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        let mut d = Dump::command(out);
        print_mode_color(&mut d, cfg, None);
        return;
    }
    let mut tokens: [Option<&str>; 3] = [None; 3];
    let mut count = 0usize;
    for token in args.split(' ').filter(|t| !t.is_empty()) {
        if count < 3 {
            tokens[count] = Some(token);
        }
        count += 1;
    }
    if count != 3 {
        count_error(out, name);
        return;
    }
    let mode = atoi(tokens[0].unwrap_or(""));
    let function = atoi(tokens[1].unwrap_or(""));
    let color = atoi(tokens[2].unwrap_or(""));
    if set_mode_color(cfg, mode, function, color) {
        printf_line(out, format_args!("mode_color {mode} {function} {color}"));
    } else {
        parse_error(out, name);
    }
}
