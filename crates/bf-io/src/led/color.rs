// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/colorconversion.c, src/main/io/ledstrip.c, src/main/drivers/light_ws2811strip.c
//! Rechnet die Farben der LED-Kette in das um, was über die Leitung geht: HSV nach RGB,
//! Videosenderfrequenz nach HSV und die Werte je LED unter Berücksichtigung der Helligkeit.

use super::{palette, Hsv, Strip};
use bf_common::maths::scale_range;

/// C: `VTX_SETTINGS_MIN_FREQUENCY_MHZ` (src/main/drivers/vtx_common.h:31)
const VTX_SETTINGS_MIN_FREQUENCY_MHZ: u16 = 5000;
/// C: `VTX_HUE_START_FREQ` (src/main/io/ledstrip.c:136)
const VTX_HUE_START_FREQ: u16 = 5658;
/// C: `VTX_HUE_STOP_FREQ` (src/main/io/ledstrip.c:137)
const VTX_HUE_STOP_FREQ: u16 = 5900;
/// C: `VTX_HUE_MAX` (src/main/io/ledstrip.c:138)
const VTX_HUE_MAX: i32 = 355;
/// C: `bandRange` in `getHsvFromVtxFrequency` (src/main/io/ledstrip.c:145)
const BAND_RANGE: u16 = 296;

/// Rot, grün, blau. C: src/main/common/colorconversion.c:32 (`hsvToRgb24`)
///
/// Farbtöne ab 360 kommen nicht vor; die Funktion liefert dann Schwarz, statt wie in C den
/// vorigen Wert stehen zu lassen. C-FIX(F-074)
pub fn to_rgb(c: Hsv) -> [u8; 3] {
    let val = u32::from(c.v);
    let sat = 255 - u32::from(c.s);
    let hue = u32::from(c.h);
    if hue >= 360 {
        return [0, 0, 0]; // C-FIX(F-074)
    }
    if sat == 0 {
        // Acromatic color (gray). Hue doesn't mind.
        let gray = val as u8;
        return [gray, gray, gray];
    }
    let base = ((255 - sat) * val) >> 8;
    let rest = val - base;
    let (r, g, b) = match hue / 60 {
        0 => (val, rest * hue / 60 + base, base),
        1 => (rest * (60 - hue % 60) / 60 + base, val, base),
        2 => (base, val, rest * (hue % 60) / 60 + base),
        3 => (base, rest * (60 - hue % 60) / 60 + base, val),
        4 => (rest * (hue % 60) / 60 + base, base, val),
        _ => (val, base, rest * (60 - hue % 60) / 60 + base),
    };
    [r as u8, g as u8, b as u8]
}

/// Farbe einer Videosenderfrequenz in MHz. C: src/main/io/ledstrip.c:141 (`getHsvFromVtxFrequency`)
pub fn from_vtx_frequency(freq: u16) -> Hsv {
    // assign LowBand and RaceBand Vtx channels to colors, with the same color for the same channel number in each band.
    let mut freq = freq;
    if freq < VTX_SETTINGS_MIN_FREQUENCY_MHZ {
        // Invalid channel or frequency value, e.g., user hasn't set band or channel; turn LEDs off
        return palette::BLACK;
    }
    if freq < VTX_HUE_START_FREQ - BAND_RANGE {
        // frequency too low to map; exit and show white
        return palette::WHITE;
    }
    if freq < VTX_HUE_START_FREQ {
        // fold frequencies below RaceBand up to equivalent RaceBand frequencies for Hue assignment
        freq += BAND_RANGE;
    }
    if freq > VTX_HUE_STOP_FREQ {
        // Clamp incoming frequencies to an upper limit around R8
        freq = VTX_HUE_STOP_FREQ;
    }
    // for strong colours in betaflight, S must be 0 and V must be 255
    let mut h = scale_range(
        i32::from(freq),
        i32::from(VTX_HUE_START_FREQ),
        i32::from(VTX_HUE_STOP_FREQ),
        0,
        VTX_HUE_MAX,
    );
    // scale Hue from 0 (red) to VTX_HUE_MAX, linearly across frequency range
    if h < 165 {
        // warm up the yellow, pull cyan a bit further from blue, and keep a decent green
        h = h * 9 / 10;
    }
    Hsv::new(h as u16, 0, 255)
}

/// Werte für LED `index`: `brightness` in Prozent; ab `used` schwarz.
/// C: src/main/drivers/light_ws2811strip.c:146 (Schleife in `ws2811UpdateStrip`)
pub fn transmit(strip: &Strip, used: usize, brightness: u8, index: usize) -> [u8; 3] {
    let hsv_black = Hsv::new(0, 0, 0);
    let mut scaled = match strip.get(index) {
        Some(&led) if index < used => led,
        _ => hsv_black,
    };
    // Scale the LED brightness; C rechnet in int und kürzt das Ergebnis auf uint8_t.
    scaled.v = (i32::from(scaled.v) * i32::from(brightness) / 100) as u8;
    to_rgb(scaled)
}
