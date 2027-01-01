// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/ledstrip.c
//! Bewegte Muster über den Grundfarben: Regenbogen, Lauflicht, Blinken, Richtungsanzeige
//! und drehender Ring. Jede Schicht hält die statischen Variablen ihrer C-Funktion als
//! Felder; weitergezählt wird nur bei `update`, gezeichnet bei jedem Aufruf.

use super::layout::{quadrant, Layout};
use super::{
    color as config_color, function, overlay, palette, special, special_color, Hsv, LedInput, Strip,
};
use bf_common::maths::scale_rangef;

/// C: `LED_OVERLAY_RAINBOW_RATE_HZ` (src/main/io/ledstrip.c:96)
const LED_OVERLAY_RAINBOW_RATE_HZ: i32 = 60;
/// C: `LED_OVERLAY_LARSON_RATE_HZ` (src/main/io/ledstrip.c:97)
const LED_OVERLAY_LARSON_RATE_HZ: i32 = 60;
/// C: `LED_OVERLAY_BLINK_RATE_HZ` (src/main/io/ledstrip.c:98)
const LED_OVERLAY_BLINK_RATE_HZ: i32 = 10;
/// C: `LED_OVERLAY_INDICATOR_RATE_HZ` (src/main/io/ledstrip.c:100)
const LED_OVERLAY_INDICATOR_RATE_HZ: i32 = 5;
/// C: `HSV_HUE_MAX` (src/main/common/color.h:42)
const HSV_HUE_MAX: i32 = 359;
/// C: `HSV_VALUE_MAX` (src/main/common/color.h:44)
const HSV_VALUE_MAX: u8 = 255;
/// C: `NORMALISED_RANGE_MIN` (src/main/rx/rx.h:38)
const NORMALISED_RANGE_MIN: f32 = -1.0;
/// C: `NORMALISED_RANGE_MAX` (src/main/rx/rx.h:39)
const NORMALISED_RANGE_MAX: f32 = 1.0;
/// C: `INDICATOR_DEADBAND` (src/main/io/ledstrip.c:989)
const INDICATOR_DEADBAND: f32 = 0.05;
/// C: `ROTATION_SEQUENCE_LED_WIDTH` (src/main/io/ledstrip.c:283)
const ROTATION_SEQUENCE_LED_WIDTH: i32 = 2;
/// C: `ROLL`, `PITCH`, `THROTTLE` (src/main/fc/rc_controls.h:30-33)
const ROLL: usize = 0;
const PITCH: usize = 1;
const THROTTLE: u8 = 3;

/// C: `HZ_TO_US(hz)` (src/main/io/ledstrip.c:89). Alle Aufrufer hier übergeben ganze Hz;
/// bei `hz` 0 wäre die Division in C undefiniert, hier entfällt der Schritt.
fn hz_to_us(hz: i32) -> i32 {
    1_000_000i32.checked_div(hz).unwrap_or(0)
}

/// C: `rcCommand[axis]`
fn rc_command(input: &LedInput, axis: usize) -> f32 {
    input.data.rc_command.get(axis).copied().unwrap_or(0.0)
}

/// Regenbogen über alle LED mit dem Zusatz `RAINBOW`.
/// C: `applyRainbowLayer` (src/main/io/ledstrip.c:1067)
#[derive(Default)]
pub struct Rainbow {
    /// C: `offset` (src/main/io/ledstrip.c:1070)
    offset: i32,
}

impl Rainbow {
    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    /// C: applyRainbowLayer (src/main/io/ledstrip.c:1067)
    pub fn apply(
        &mut self,
        update: bool,
        timer: &mut u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        if update {
            // C-FIX(F-074): C lässt `offset` überlaufen, der Farbton wird dabei negativ und
            // ungültig. Modulo 360*60 lässt jede Farbe unverändert (spec/c-findings.md).
            self.offset = (self.offset + i32::from(input.strip.ledstrip_rainbow_freq)) % (360 * 60);
            *timer = timer.wrapping_add(hz_to_us(LED_OVERLAY_RAINBOW_RATE_HZ) as u32);
        }
        let mut rainbow_led_index = 0u8;
        for (i, slot) in strip.iter_mut().enumerate().take(layout.count) {
            if input.led(i).has(overlay::RAINBOW) {
                // C rechnet in int; ein negatives Ergebnis würde wie in C beim Speichern
                // in uint16_t umbrechen.
                let h = (self.offset / LED_OVERLAY_RAINBOW_RATE_HZ
                    + i32::from(rainbow_led_index) * i32::from(input.strip.ledstrip_rainbow_delta))
                    % (HSV_HUE_MAX + 1);
                *slot = Hsv::new(h as u16, 0, HSV_VALUE_MAX);
                rainbow_led_index = rainbow_led_index.wrapping_add(1);
            }
        }
    }
}

/// Lauflicht über alle LED mit dem Zusatz `LARSON_SCANNER`.
/// C: `larsonParameters_t` (src/main/io/ledstrip.c:1091)
pub struct Larson {
    /// C: `currentBrightness`
    current_brightness: u8,
    /// C: `currentIndex`
    current_index: i8,
    /// C: `direction`
    direction: i8,
}

impl Larson {
    /// C startet bei `{ 0, 0, 1 }` (src/main/io/ledstrip.c:1131), nicht bei lauter Null.
    pub fn new() -> Self {
        Self {
            current_brightness: 0,
            current_index: 0,
            direction: 1,
        }
    }

    /// C: brightnessForLarsonIndex (src/main/io/ledstrip.c:1097)
    fn brightness_for_index(&self, larson_index: u8) -> i32 {
        let offset = i32::from(larson_index) - i32::from(self.current_index);
        // C: static const int larsonLowValue = 8
        if offset.abs() > 1 {
            return 8;
        }
        if offset == 0 {
            return i32::from(self.current_brightness);
        }
        if i32::from(self.direction) == offset {
            return i32::from(self.current_brightness) - 127;
        }
        255 - i32::from(self.current_brightness)
    }

    /// C: larsonScannerNextStep (src/main/io/ledstrip.c:1116)
    fn next_step(&mut self, delta: i32, larson_count: u8) {
        if i32::from(self.current_brightness) > 255 - delta {
            self.current_brightness = 127;
            if i32::from(self.current_index) >= i32::from(larson_count) || self.current_index < 0 {
                self.direction = self.direction.wrapping_neg();
            }
            self.current_index = self.current_index.wrapping_add(self.direction);
        } else {
            self.current_brightness = self.current_brightness.wrapping_add(delta as u8);
        }
    }

    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    /// C: applyLarsonScannerLayer (src/main/io/ledstrip.c:1129)
    pub fn apply(
        &mut self,
        update: bool,
        timer: &mut u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        if update {
            self.next_step(15, layout.larson);
            *timer = timer.wrapping_add(hz_to_us(LED_OVERLAY_LARSON_RATE_HZ) as u32);
        }
        let mut scanner_led_index = 0u8;
        for (i, slot) in strip.iter_mut().enumerate().take(layout.count) {
            if input.led(i).has(overlay::LARSON_SCANNER) {
                // C weist das int-Ergebnis einem uint8_t zu: die niedrigen 8 Bit bleiben stehen.
                slot.v = self.brightness_for_index(scanner_led_index) as u8;
                scanner_led_index = scanner_led_index.wrapping_add(1);
            }
        }
    }
}

impl Default for Larson {
    fn default() -> Self {
        Self::new()
    }
}

/// Blinken: zweimal blitzen, dann warten. C: `applyLedBlinkLayer` (src/main/io/ledstrip.c:1154)
#[derive(Default)]
pub struct Blink {
    /// C: `blinkMask` (src/main/io/ledstrip.c:1157)
    blink_mask: u16,
}

impl Blink {
    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    /// C: applyLedBlinkLayer (src/main/io/ledstrip.c:1154)
    pub fn apply(
        &mut self,
        update: bool,
        timer: &mut u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        // C: const uint16_t blinkPattern = 0x8005; // 0b1000000000000101
        const BLINK_PATTERN: u16 = 0x8005;
        if update {
            self.blink_mask >>= 1;
            if self.blink_mask <= 1 {
                self.blink_mask = BLINK_PATTERN;
            }
            *timer = timer.wrapping_add(hz_to_us(LED_OVERLAY_BLINK_RATE_HZ) as u32);
        }
        // C: bool ledOn = (blinkMask & 1); ist die LED an, bleibt ihre Farbe stehen.
        if (self.blink_mask & 1) == 0 {
            let background = special_color(input.cfg, special::BLINK_BACKGROUND);
            for (i, slot) in strip.iter_mut().enumerate().take(layout.count) {
                if input.led(i).has(overlay::BLINK) {
                    *slot = background;
                }
            }
        }
    }
}

/// Richtungsanzeige: blinkt orange in die Richtung der Roll- und Nick-Knüppel.
/// C: `applyLedIndicatorLayer` (src/main/io/ledstrip.c:991)
#[derive(Default)]
pub struct Indicator {
    /// C: `flash` (src/main/io/ledstrip.c:994)
    flash: bool,
}

impl Indicator {
    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    /// C: applyLedIndicatorLayer (src/main/io/ledstrip.c:991)
    pub fn apply(
        &mut self,
        update: bool,
        timer: &mut u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        if update {
            if input.receiving {
                let roll = rc_command(input, ROLL).abs();
                let pitch = rc_command(input, PITCH).abs();
                // C: MAX(a, b) ist `a > b ? a : b`, nicht f32::max (NaN-Verhalten).
                let deflection = if roll > pitch { roll } else { pitch };
                // C rechnet in float und schneidet bei der Zuweisung an int gegen Null ab;
                // mit Knüppeln in der Mitte wird der Wert negativ.
                let scale = (45.0f32 * (deflection - INDICATOR_DEADBAND)
                    / (NORMALISED_RANGE_MAX - INDICATOR_DEADBAND))
                    as i32;
                *timer = timer.wrapping_add(hz_to_us(5i32.wrapping_add(scale)) as u32);
                self.flash = !self.flash;
            } else {
                *timer = timer.wrapping_add(hz_to_us(LED_OVERLAY_INDICATOR_RATE_HZ) as u32);
            }
        }
        if !self.flash {
            return;
        }
        // C: &HSV(ORANGE), TODO in C: Benutzerfarbe
        let flash_color = palette::ORANGE;
        let mut quadrants = 0u8;
        let roll = rc_command(input, ROLL);
        if roll > INDICATOR_DEADBAND {
            quadrants |= quadrant::EAST;
        } else if roll < -INDICATOR_DEADBAND {
            quadrants |= quadrant::WEST;
        }
        let pitch = rc_command(input, PITCH);
        if pitch > INDICATOR_DEADBAND {
            quadrants |= quadrant::NORTH;
        } else if pitch < -INDICATOR_DEADBAND {
            quadrants |= quadrant::SOUTH;
        }
        for (i, slot) in strip.iter_mut().enumerate().take(layout.count) {
            let led = input.led(i);
            if led.has(overlay::INDICATOR) && (layout.quadrant(led) & quadrants) != 0 {
                *slot = flash_color;
            }
        }
    }
}

/// Drehender Ring über alle LED der Grundfunktion `THRUST_RING`.
/// C: `applyLedThrustRingLayer` (src/main/io/ledstrip.c:1034)
#[derive(Default)]
pub struct Ring {
    /// C: `rotationPhase` (src/main/io/ledstrip.c:1037)
    rotation_phase: u8,
}

impl Ring {
    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    /// C: applyLedThrustRingLayer (src/main/io/ledstrip.c:1034)
    pub fn apply(
        &mut self,
        update: bool,
        timer: &mut u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        if update {
            self.rotation_phase = if self.rotation_phase > 0 {
                self.rotation_phase - 1
            } else {
                layout.ring_seq_len.wrapping_sub(1)
            };
            // C: scaleRangef liefert float, die Zuweisung an `const int` schneidet gegen Null ab.
            let scaled_throttle = if input.data.armed() {
                scale_rangef(
                    input.channel(THROTTLE),
                    NORMALISED_RANGE_MIN,
                    NORMALISED_RANGE_MAX,
                    0.0,
                    100.0,
                ) as i32
            } else {
                0
            };
            *timer = timer.wrapping_add(hz_to_us(
                5i32.wrapping_add(45i32.wrapping_mul(scaled_throttle) / 100),
            ) as u32);
        }
        let armed = input.data.armed();
        let mut led_ring_index = 0i32;
        for (i, slot) in strip.iter_mut().enumerate().take(layout.count) {
            let led = input.led(i);
            if led.function() == function::THRUST_RING {
                let apply_color = if armed {
                    // `ring_seq_len` ist nie 0 (Layout::new); checked_rem verhindert
                    // trotzdem einen Panic, wo C durch null teilte.
                    (led_ring_index + i32::from(self.rotation_phase))
                        .checked_rem(i32::from(layout.ring_seq_len))
                        .unwrap_or(0)
                        < ROTATION_SEQUENCE_LED_WIDTH
                } else {
                    // C: !(ledRingIndex % 2), wechselndes Muster
                    led_ring_index % 2 == 0
                };
                if apply_color {
                    *slot = config_color(input.cfg, led.color());
                }
                led_ring_index += 1;
            }
        }
    }
}
