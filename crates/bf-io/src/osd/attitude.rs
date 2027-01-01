// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd_elements.c
//! Horizont und Lage: künstlicher Horizont, Winkel, Zenit und Nadir, der Pfeil nach einem
//! Überschlag, die Beschleunigung und das Fadenkreuz.
//!
//! Wie in C hängt jede Funktion ihren Text an [`Element::text`] an, ohne ihn vorher zu leeren.

use super::{format, item, severity, symbol, Element, Input};
use bf_common::maths::scale_rangef;
use bf_common::printf::Arg;
use core::f32::consts::PI;

/// C: src/main/osd/osd_elements.c:201 (`AH_SYMBOL_COUNT`)
const AH_SYMBOL_COUNT: i32 = 9;

/// C: src/main/osd/osd_elements.c:219 (`SINE_25_DEG` = 0.422618261740699f, gekürzt bitgleich)
const SINE_25_DEG: f32 = 0.422_618_27;

/// Merkt sich die Spalte des Horizonts. C: `static int x` in osdElementArtificialHorizon
pub struct Attitude {
    /// Spalte -4 bis 4; nach Spalte 4 beginnt ein neues Bild.
    /// C: `static int x` in `osdElementArtificialHorizon` (src/main/osd/osd_elements.c:836)
    horizon_column: i32,
}

impl Attitude {
    pub fn new() -> Self {
        Self { horizon_column: -4 }
    }

    /// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
    /// C: src/main/osd/osd_elements.c:2230 (`osdElementDrawFunction`)
    pub fn draw(&mut self, e: &mut Element, input: &Input) {
        match e.item {
            item::PITCH_ANGLE | item::ROLL_ANGLE => angle_roll_pitch(e, input),
            item::ARTIFICIAL_HORIZON => artificial_horizon(e, input, &mut self.horizon_column),
            item::UP_DOWN_REFERENCE => up_down_reference(e, input),
            item::FLIP_ARROW => crash_flip_arrow(e, input),
            item::G_FORCE => g_force(e, input),
            item::CROSSHAIRS => crosshairs(e),
            item::ANTI_GRAVITY => anti_gravity(e, input),
            _ => {}
        }
    }
}

impl Default for Attitude {
    fn default() -> Self {
        Self::new()
    }
}

/// C: src/main/osd/osd_elements.c:818 (`osdElementAngleRollPitch`)
fn angle_roll_pitch(e: &mut Element, input: &Input) {
    let pitch = e.item == item::PITCH_ANGLE;
    // C: `attitude.values.pitch` ist `attitude.raw[1]`, `attitude.values.roll` ist `raw[0]`
    let raw = if pitch {
        input.data.attitude[1]
    } else {
        input.data.attitude[0]
    };
    let angle = f32::from(raw) / 10.0;
    let lead = if pitch { symbol::PITCH } else { symbol::ROLL };
    let fmt = if angle < 0.0 { "-%02u" } else { " %02u" };
    format::float(&mut e.text, lead, angle.abs(), fmt, 1, true, symbol::NONE);
}

/// C: src/main/osd/osd_elements.c:834 (`osdElementArtificialHorizon`)
/// `x` ist die Spalte, die in C eine statische Variable in der Funktion ist.
fn artificial_horizon(e: &mut Element, input: &Input, x: &mut i32) {
    // Pitch- und Roll-Grenzen in Zehntelgrad
    let max_pitch = i32::from(input.cfg.ahMaxPitch) * 10;
    let max_roll = i32::from(input.cfg.ahMaxRoll) * 10;
    let ah_sign = if input.cfg.ahInvert != 0 { -1 } else { 1 };
    let roll_angle = (i32::from(input.data.attitude[0]) * ah_sign).clamp(-max_roll, max_roll);
    let mut pitch_angle =
        (i32::from(input.data.attitude[1]) * ah_sign).clamp(-max_pitch, max_pitch);
    // pitchAngle in einen y-Ausgleich umrechnen. Der Teiler (maxPitch / 25) entspricht den
    // früheren festen Werten Teiler 8 und maximalem AHI-Pitch von 20,0 Grad.
    if max_pitch > 0 {
        pitch_angle = (pitch_angle * 25) / max_pitch;
    }
    pitch_angle -= 41; // 41 = 4 * AH_SYMBOL_COUNT + 5

    let y = ((-roll_angle * *x) / 64) - pitch_angle;
    if (0..=81).contains(&y) {
        e.dx = *x as u8;
        e.dy = (y / AH_SYMBOL_COUNT) as u8;
        e.text.print(
            "%c",
            &[Arg::C(symbol::AH_BAR9_0 + (y % AH_SYMBOL_COUNT) as u8)],
        );
    } else {
        e.draw = false; // Element muss nicht dargestellt werden
    }

    if *x == 4 {
        // Darstellung ist fertig, also von vorne beginnen
        *x = -4;
    } else {
        // Darstellung noch nicht fertig
        e.rendered = false;
        *x += 1;
    }
}

/// C: src/main/osd/osd_elements.c:870 (`osdElementUpDownReference`)
fn up_down_reference(e: &mut Element, input: &Input) {
    // Up/Down reference zeigt Referenzpunkte auf dem OSD bei Zenit und Nadir.
    // Die Erde-Oben-Zeile (NWU_U) von rMat ist Erde-Oben je Körperachse; negiert zeigt sie nach unten.
    let down = input.values.earth_up.map(|v| -v);

    if down[2].abs() < SINE_25_DEG && down[1].abs() < SINE_25_DEG {
        // C: `attitude.values.pitch > 0.0f` vergleicht den Ganzzahlwert als float; für
        // Zehntelgrad ist das dasselbe wie `> 0`.
        // C: `char *symbol[2] = {"U", "D"}` mit `enum {UP, DOWN}` (osd_elements.c:285)
        // C-FIX(F-094): C ruft `tfp_sprintf(buff, "%c", symbol[direction])`
        // mit `symbol` als `char *[2]` auf; `%c` liest einen int, also gibt C das niederwertige
        // Byte der String-Adresse aus statt 'U'/'D' — ein Build-Artefakt, kein Verhalten.
        // Rust zeigt das beabsichtigte Zeichen.
        let (theta_b, psi_b, c) = if input.data.attitude[1] > 0 {
            // Nase unten: Winkel zum Nadir (Kleinstwinkel-Näherung für den Sinus)
            (-down[2], -down[1], b'D')
        } else {
            // Nase oben: Winkel zum Zenit
            (down[2], down[1], b'U')
        };
        // C weist den long von `lrintf` einem uint8_t zu; der Versatz läuft über.
        e.dx = (libm::rintf(scale_rangef(psi_b, -PI / 4.0, PI / 4.0, -14.0, 14.0)) as i32) as u8;
        e.dy = (libm::rintf(scale_rangef(theta_b, -PI / 4.0, PI / 4.0, -8.0, 8.0)) as i32) as u8;
        e.text.print("%c", &[Arg::C(c)]);
    }
}

/// C: src/main/osd/osd_elements.c:1004 (`osdElementCrashFlipArrow`)
fn crash_flip_arrow(e: &mut Element, input: &Input) {
    let mut roll_angle = i32::from(input.data.attitude[0]) / 10;
    let pitch_angle = i32::from(input.data.attitude[1]) / 10;
    if roll_angle.abs() > 90 {
        roll_angle = (if roll_angle < 0 { -180 } else { 180 }) - roll_angle;
    }

    let upright = input.values.upright != 0;
    if (input.values.crash_flip != 0 || (!input.data.armed() && !upright))
        && !((input.values.small_angle < 180 && upright) || (roll_angle == 0 && pitch_angle == 0))
    {
        e.attr = severity::INFO;
        let abs_roll = roll_angle.abs();
        let abs_pitch = pitch_angle.abs();
        let c = if abs_pitch < 2 * abs_roll && abs_roll < 2 * abs_pitch {
            if pitch_angle > 0 {
                if roll_angle > 0 {
                    symbol::ARROW_WEST + 2
                } else {
                    symbol::ARROW_EAST - 2
                }
            } else if roll_angle > 0 {
                symbol::ARROW_WEST - 2
            } else {
                symbol::ARROW_EAST + 2
            }
        } else if abs_pitch > abs_roll {
            if pitch_angle > 0 {
                symbol::ARROW_SOUTH
            } else {
                symbol::ARROW_NORTH
            }
        } else if roll_angle > 0 {
            symbol::ARROW_WEST
        } else {
            symbol::ARROW_EAST
        };
        e.text.push(c);
    }
}

/// C: src/main/osd/osd_elements.c:1048 (`osdElementCrosshairs`)
fn crosshairs(e: &mut Element) {
    e.text.push(symbol::AH_CENTER_LINE);
    e.text.push(symbol::AH_CENTER);
    e.text.push(symbol::AH_CENTER_LINE_RIGHT);
}

/// C: src/main/osd/osd_elements.c:1246 (`osdElementGForce`)
fn g_force(e: &mut Element, input: &Input) {
    format::float(
        &mut e.text,
        symbol::NONE,
        input.values.g_force,
        "",
        1,
        true,
        b'G',
    );
}

/// C: src/main/osd/osd_elements.c:825 (`osdElementAntiGravity`)
fn anti_gravity(e: &mut Element, input: &Input) {
    if input.values.anti_gravity != 0 {
        e.text.push_bytes(b"AG");
    }
}
