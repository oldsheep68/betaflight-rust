// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/ledstrip.c
//! Grundfarben der LED-Kette: feste Farbe, Betriebsart, Scharfzustand, Akku, Empfang,
//! Satelliten und Höhe. Blinken, Lauflicht und Warnungen kommen in eigenen Schichten dazu.

use super::layout::Layout;
use super::{
    color as config_color, function, mode_color, overlay, palette, special, special_color, Hsv,
    Led, LedInput, Strip,
};
use crate::data::{flight_mode, sensors};
use bf_common::maths::{scale_range, scale_rangef};

/// C: `HSV_HUE_MAX` (src/main/common/color.h:42)
const HSV_HUE_MAX: i32 = 359;
/// C: `NORMALISED_RANGE_MIN` (src/main/rx/rx.h:38)
const NORMALISED_RANGE_MIN: f32 = -1.0;
/// C: `NORMALISED_RANGE_MAX` (src/main/rx/rx.h:39)
const NORMALISED_RANGE_MAX: f32 = 1.0;
/// C: `LED_DIRECTION_COUNT` (src/main/io/ledstrip.h:35)
const LED_DIRECTION_COUNT: u8 = 6;

/// Betriebsart auf die Farben der Betriebsart, in Reihenfolge der Priorität.
/// Maske 0 ist immer aktiv. C: `flightModeToLed` (src/main/io/ledstrip.c:598)
const FLIGHT_MODE_TO_LED: &[(u16, usize)] = &[
    (flight_mode::HEADFREE, 1), // LED_MODE_HEADFREE
    (flight_mode::MAG, 4),      // LED_MODE_MAG
    (flight_mode::HORIZON, 2),  // LED_MODE_HORIZON
    (flight_mode::ANGLE, 3),    // LED_MODE_ANGLE
    (0, 0),                     // LED_MODE_ORIENTATION
];

/// `float` nach `uint16_t`/`uint8_t` wie auf dem Chip: `vcvt.u32.f32` macht aus negativen Werten 0,
/// danach bleiben beim Speichern die niedrigen Bits stehen. Negativ wird der Wert im Betrieb, wenn der
/// Kanal über 100 % hinausgeht. Der Vergleichsbau auf dem PC rechnet dort anders (in C undefiniert).
/// C: Zuweisungen an `color.h/s/v` (src/main/io/ledstrip.c:632-638)
fn to_unsigned(f: f32) -> u32 {
    f as u32
}

/// Farbe der Betriebsart in der ersten gesetzten Richtung der LED; ohne gesetzte Richtung
/// `None`, dann bleibt die Hintergrundfarbe stehen. C: getDirectionalModeColor (src/main/io/ledstrip.c:582)
fn directional_mode_color(input: &LedInput, led: Led, mode: usize) -> Option<Hsv> {
    for i in 0..LED_DIRECTION_COUNT {
        if led.directions() & (1 << i) != 0 {
            return Some(mode_color(input.cfg, mode, usize::from(i)));
        }
    }
    None
}

/// Gibt jeder LED ihre Grundfarbe. C: applyLedFixedLayers (src/main/io/ledstrip.c:611)
pub fn apply(strip: &mut Strip, layout: &Layout, input: &LedInput) {
    // C: uint8_t ledBarCounters[LED_BAR_COUNT] = {0}; Index 0 ist GPS, 1 der Akku (ledBarIds)
    let mut bar_counters = [0u8; 2];
    let background = special_color(input.cfg, special::BACKGROUND);
    let percentage = input.data.battery.percentage_remaining();
    let aux_channel = input.cfg.ledstrip_aux_channel;

    for (index, slot) in strip.iter_mut().enumerate().take(layout.count) {
        let led = input.led(index);
        let base_function = led.function();
        let mut color = background;
        // C: int hOffset = HSV_HUE_MAX + 1;
        let mut h_offset = HSV_HUE_MAX + 1;

        match base_function {
            function::COLOR => {
                color = config_color(input.cfg, led.color());
                let next = config_color(input.cfg, led.color().wrapping_add(1));
                let previous = config_color(input.cfg, led.color().wrapping_add(15));
                if led.has(overlay::THROTTLE) {
                    // smooth fade with selected Aux channel of all HSV values from
                    // previousColor through color to nextColor
                    let aux = input.channel(aux_channel);
                    let base = color;
                    if aux < 0.0 {
                        color.h = to_unsigned(scale_rangef(
                            aux,
                            NORMALISED_RANGE_MIN,
                            0.0,
                            f32::from(previous.h),
                            f32::from(base.h),
                        )) as u16;
                        color.s = to_unsigned(scale_rangef(
                            aux,
                            NORMALISED_RANGE_MIN,
                            0.0,
                            f32::from(previous.s),
                            f32::from(base.s),
                        )) as u8;
                        color.v = to_unsigned(scale_rangef(
                            aux,
                            NORMALISED_RANGE_MIN,
                            0.0,
                            f32::from(previous.v),
                            f32::from(base.v),
                        )) as u8;
                    } else {
                        color.h = to_unsigned(scale_rangef(
                            aux,
                            0.0,
                            NORMALISED_RANGE_MAX,
                            f32::from(base.h),
                            f32::from(next.h),
                        )) as u16;
                        color.s = to_unsigned(scale_rangef(
                            aux,
                            0.0,
                            NORMALISED_RANGE_MAX,
                            f32::from(base.s),
                            f32::from(next.s),
                        )) as u8;
                        color.v = to_unsigned(scale_rangef(
                            aux,
                            0.0,
                            NORMALISED_RANGE_MAX,
                            f32::from(base.v),
                            f32::from(next.v),
                        )) as u8;
                    }
                }
            }
            function::FLIGHT_MODE => {
                for &(mask, mode) in FLIGHT_MODE_TO_LED {
                    if mask == 0 || input.data.mode(mask) {
                        if let Some(directional) = directional_mode_color(input, led, mode) {
                            color = directional;
                        }
                        break; // stop on first match
                    }
                }
            }
            function::ARM_STATE => {
                color = if input.data.armed() {
                    special_color(input.cfg, special::ARMED)
                } else {
                    special_color(input.cfg, special::DISARMED)
                };
            }
            function::BATTERY | function::BATTERY_BAR => {
                color = palette::RED;
                h_offset += scale_range(i32::from(percentage), 0, 100, -30, 120).max(0);
            }
            function::GPS_BAR => {
                let num_sat = input.data.gps.num_sat;
                if num_sat == 0 || !input.data.has(sensors::GPS) {
                    color = palette::RED;
                } else if num_sat >= input.min_sats {
                    color = palette::GREEN;
                } else {
                    color = palette::RED;
                    h_offset +=
                        scale_range(i32::from(num_sat), 0, i32::from(input.min_sats), -30, 120)
                            .max(0);
                }
            }
            function::ALTITUDE => {
                color = config_color(input.cfg, led.color());
                h_offset += scale_range(input.data.altitude_cm, 0, 500, -30, 120).max(0);
            }
            function::RSSI => {
                color = palette::RED;
                h_offset += scale_range(i32::from(input.rssi_percent()), 0, 100, -30, 120).max(0);
            }
            _ => {}
        }

        if base_function != function::COLOR && led.has(overlay::THROTTLE) {
            let aux = input.channel(aux_channel);
            h_offset = (h_offset as f32
                + scale_rangef(
                    aux,
                    NORMALISED_RANGE_MIN,
                    NORMALISED_RANGE_MAX,
                    0.0,
                    (HSV_HUE_MAX + 1) as f32,
                )) as i32;
        }
        // C rechnet in int; hOffset beginnt bei 360, deshalb wird nichts negativ.
        color.h = ((i32::from(color.h) + h_offset) % (HSV_HUE_MAX + 1)) as u16;

        match base_function {
            function::GPS_BAR => {
                let counter = bar_counters[0];
                if counter < input.data.gps.num_sat || counter == 0 {
                    bar_counters[0] = counter.wrapping_add(1);
                    *slot = color;
                } else {
                    *slot = background;
                }
            }
            function::BATTERY_BAR => {
                let counter = bar_counters[1];
                let lit = (i32::from(percentage) * i32::from(layout.battery_bar)) / 100;
                if i32::from(counter) < lit || counter == 0 {
                    bar_counters[1] = counter.wrapping_add(1);
                    *slot = color;
                } else {
                    *slot = background;
                }
            }
            _ => *slot = color,
        }
    }
}
