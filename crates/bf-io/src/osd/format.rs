// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd.c und src/main/osd/osd_elements.c
//! Zahlen, Einheiten und Zeiten als Text: die Formatierung, auf der alle OSD-Elemente aufbauen.
//!
//! Wie die C-Funktionen in `elementBuff` schreiben, hängt jede Funktion ihren Text an [`Text`]
//! an, ohne ihn vorher zu leeren.

use super::{symbol, Input, Text};
use crate::data::state_flag;
use bf_common::maths::scale_range;
use bf_common::printf::Arg;

/// C: src/main/io/gps.h:34 (`GPS_DEGREES_DIVIDER`)
const GPS_DEGREES_DIVIDER: u32 = 10_000_000;

/// C: src/main/osd/osd_elements.c:211 (`FULL_CIRCLE`)
const FULL_CIRCLE: i32 = 360;

/// C: src/main/sensors/battery.h:105 (`BATTERY_CRITICAL`)
const BATTERY_CRITICAL: u8 = 2;

/// Schreibt `b` an Position `pos` in `mask`; was über den Puffer hinausgeht, entfällt.
fn put(mask: &mut [u8; 16], pos: usize, b: u8) {
    if let Some(slot) = mask.get_mut(pos) {
        *slot = b;
    }
}

/// Baut das Format für den Nachkommaanteil wie `tfp_sprintf(mask, ".%%0%uu", decimalPlaces)` in C,
/// zum Beispiel ".%03u" für drei Stellen. C hat dafür `char mask[7]` und läuft ab zehn Stellen
/// über; hier reicht der Puffer für jeden `u32`-Wert.
fn fraction_format(decimals: u32, mask: &mut [u8; 16]) -> &str {
    put(mask, 0, b'.');
    put(mask, 1, b'%');
    put(mask, 2, b'0');
    // Dezimalziffern von `decimals`, rückwärts in `digits`; ein u32 hat höchstens zehn
    let mut digits = [0u8; 10];
    let mut count = 0usize;
    let mut rest = decimals;
    loop {
        if let Some(d) = digits.get_mut(count) {
            *d = b'0' + (rest % 10) as u8;
        }
        count += 1;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    let mut pos = 3usize;
    for i in (0..count).rev() {
        put(mask, pos, digits.get(i).copied().unwrap_or(b'0'));
        pos += 1;
    }
    put(mask, pos, b'u');
    pos += 1;
    core::str::from_utf8(mask.get(..pos).unwrap_or(&[])).unwrap_or("%u")
}

/// Hängt eine Zahl mit Vorzeichen, Nachkommastellen und Rahmenzeichen an.
/// `lead` und `trail`: Zeichen davor und danach, 0 = keines. `fmt` leer: "%01u".
/// C: src/main/osd/osd.c:240 (`osdPrintFloat`)
pub fn float(t: &mut Text, lead: u8, value: f32, fmt: &str, decimals: u32, round: bool, trail: u8) {
    let mut multiplier: i32 = 1;
    for _ in 0..decimals {
        multiplier = multiplier.wrapping_mul(10);
    }

    let value = value * multiplier as f32;
    let scaled = if round {
        libm::rintf(value) as i32
    } else {
        value as i32
    };
    let scaled_abs = scaled.wrapping_abs();
    // `multiplier` ist 0 nur nach einem Überlauf, der in C undefiniert ist
    let integer_part = scaled_abs.checked_div(multiplier).unwrap_or(0);
    let fractional_part = scaled_abs.checked_rem(multiplier).unwrap_or(0);

    if lead != symbol::NONE {
        t.push(lead);
    }
    // Das Vorzeichen hängt am skalierten Wert und daran, dass nach dem Runden etwas übrig bleibt
    if value < 0.0 && (integer_part != 0 || fractional_part != 0) {
        t.push(b'-');
    }

    t.print(
        if fmt.is_empty() { "%01u" } else { fmt },
        &[Arg::U(integer_part as u32)],
    );
    if decimals > 0 {
        let mut mask = [0u8; 16];
        let mask = fraction_format(decimals, &mut mask);
        t.print(mask, &[Arg::U(fractional_part as u32)]);
    }

    if trail != symbol::NONE {
        t.push(trail);
    }
}

/// C: src/main/osd/osd_elements.c:345 (`osdConvertTemperatureToSelectedUnit`)
pub fn temperature(input: &Input, celsius: i32) -> i32 {
    if input.imperial() {
        libm::rintf((celsius as f32 * 9.0) / 5.0 + 32.0) as i32
    } else {
        celsius
    }
}

/// C: src/main/osd/osd_elements.c:724 (`osdGetTemperatureSymbolForSelectedUnit`)
pub fn temperature_symbol(input: &Input) -> u8 {
    if input.imperial() {
        symbol::F
    } else {
        symbol::C
    }
}

/// C: src/main/osd/osd_elements.c:355 (`osdFormatAltitudeString`)
/// `kind` 2 und 3 zeigen die GPS-Höhe statt `altitude_cm`.
pub fn altitude(t: &mut Text, input: &Input, altitude_cm: i32, kind: u8) {
    // C: variantMap, [OSD_ELEMENT_TYPE_1] = { 1, false } bis [OSD_ELEMENT_TYPE_4] = { 0, true }
    let (decimals, asl) = match kind {
        0 => (1u32, false),
        1 => (0u32, false),
        2 => (1u32, true),
        3 => (0u32, true),
        // C liest hier ausserhalb der Tabelle, das ist undefiniert
        _ => return,
    };
    // C weist einem int32_t den float von `getAltitudeAsl()` zu
    let alt = if asl {
        input.data.gps.alt_cm as f32 as i32
    } else {
        altitude_cm
    };
    float(
        t,
        symbol::ALTITUDE,
        meters(input, alt) / 100.0,
        "",
        decimals,
        true,
        meters_symbol(input),
    );
}

/// C: src/main/osd/osd_elements.c:380 (`osdFormatCoordinate`), ohne Open Location Code:
/// `kind` 3 folgt später, bis dahin wie `kind` 0. Die Groesse rechnet als u32,
/// weil der ARM-Compiler mit `abs(INT_MIN)` vorzeichenlos weiterrechnet (`umull`).
pub fn coordinate(t: &mut Text, input: &Input, longitude: bool, kind: u8) {
    let lead = if longitude { symbol::LON } else { symbol::LAT };
    // C zeigt keine Zwischenwerte, bis der erste Positionsfix da ist
    let gps_value = if input.data.state(state_flag::GPS_FIX_EVER) {
        if longitude {
            input.data.gps.lon
        } else {
            input.data.gps.lat
        }
    } else {
        0
    };

    // Grösse vorzeichenlos wie im übersetzten C-Code
    let magnitude = gps_value.wrapping_abs() as u32;
    let degrees_part = magnitude / GPS_DEGREES_DIVIDER;
    let mut fractional_part = magnitude % GPS_DEGREES_DIVIDER;

    if kind == 2 {
        // Grad, Minuten, Sekunden: ddd^mm'ss.00"W
        t.push(lead);
        let minutes = fractional_part * 60 / GPS_DEGREES_DIVIDER;
        let fractional_minutes = fractional_part * 60 % GPS_DEGREES_DIVIDER;
        let seconds = fractional_minutes * 60 / GPS_DEGREES_DIVIDER;
        let tenth_seconds =
            (fractional_minutes * 60 % GPS_DEGREES_DIVIDER) * 10 / GPS_DEGREES_DIVIDER;
        let trail = match (longitude, gps_value < 0) {
            (true, true) => b'W',
            (true, false) => b'E',
            (false, true) => b'S',
            (false, false) => b'N',
        };
        t.print(
            "%u%c%02u%c%02u.%u%c%c",
            &[
                Arg::U(degrees_part),
                Arg::C(symbol::GPS_DEGREE),
                Arg::U(minutes),
                Arg::C(symbol::GPS_MINUTE),
                Arg::U(seconds),
                Arg::U(tenth_seconds),
                Arg::C(symbol::GPS_SECOND),
                Arg::C(trail),
            ],
        );
        return;
    }

    if kind == 1 {
        fractional_part /= 1000;
    }
    t.push(lead);
    if gps_value < 0 {
        t.push(symbol::HYPHEN);
    }
    // `kind` 3 (Open Location Code) folgt später, bis dahin wie `kind` 0;
    // alle anderen Werte nehmen in C den default-Zweig mit "%u.%04u"
    let fmt = if kind == 0 || kind == 3 {
        "%u.%07u"
    } else {
        "%u.%04u"
    };
    t.print(fmt, &[Arg::U(degrees_part), Arg::U(fractional_part)]);
}

/// C: src/main/osd/osd_elements.c:465 (`osdFormatDistanceString`)
pub fn distance(t: &mut Text, input: &Input, meters: i32, lead: u8) {
    let converted = self::meters(input, meters);
    let (transition, unit, extended) = if input.imperial() {
        (5280.0f32, symbol::FT, symbol::MILES)
    } else {
        (1000.0f32, symbol::M, symbol::KM)
    };
    let (decimals, display, display_symbol) = if converted < transition {
        (0u32, converted, unit)
    } else {
        let display = converted / transition;
        // Ab 10 Meilen oder km eine Nachkommastelle, darunter zwei
        let decimals = if display >= 10.0 { 1u32 } else { 2u32 };
        (decimals, display, extended)
    };
    float(t, lead, display, "", decimals, false, display_symbol);
}

/// `precision`: 0 Sekunden, 1 Hundertstel, 2 Zehntel.
/// C: src/main/osd/osd_elements.c:544 (`osdFormatTime`)
pub fn time(t: &mut Text, precision: u8, time_us: u32) {
    // C rechnet `time / 1000000` ohne Vorzeichen und weist erst danach einem int zu
    let seconds = (time_us / 1_000_000) as i32;
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    match precision {
        1 => {
            let hundredths = ((time_us / 10_000) % 100) as i32;
            t.print(
                "%02d:%02d.%02d",
                &[Arg::I(minutes), Arg::I(seconds), Arg::I(hundredths)],
            );
        }
        2 => {
            let tenths = ((time_us / 100_000) % 10) as i32;
            t.print(
                "%02d:%02d.%01d",
                &[Arg::I(minutes), Arg::I(seconds), Arg::I(tenths)],
            );
        }
        // C: `case OSD_TIMER_PREC_SECOND: default:`
        _ => {
            t.print("%02d:%02d", &[Arg::I(minutes), Arg::I(seconds)]);
        }
    }
}

/// C: src/main/osd/osd_elements.c:587 (`osdGetTimerValue`)
pub fn timer_value(input: &Input, source: u8) -> u32 {
    match source {
        // OSD_TIMER_SRC_ON: micros()
        0 => input.values.now_us,
        // OSD_TIMER_SRC_TOTAL_ARMED: osdFlyTime
        1 => input.values.fly_time_us,
        // OSD_TIMER_SRC_LAST_ARMED: stats->armed_time
        2 => input.values.armed_time_us,
        // OSD_TIMER_SRC_ON_OR_ARMED
        3 => {
            if input.data.armed() {
                input.values.fly_time_us
            } else {
                input.values.now_us
            }
        }
        // OSD_TIMER_SRC_LAUNCH_TIME: osdLaunchTime
        4 => input.values.launch_time_us,
        _ => 0,
    }
}

/// C: src/main/osd/osd_elements.c:570 (`osdGetTimerSymbol`)
fn timer_symbol(input: &Input, source: u8) -> u8 {
    match source {
        0 => symbol::ON_M,
        1 | 2 => symbol::FLY_M,
        3 => {
            if input.data.armed() {
                symbol::FLY_M
            } else {
                symbol::ON_M
            }
        }
        4 => b'L',
        _ => b' ',
    }
}

/// `index` 0 oder 1. C: src/main/osd/osd_elements.c:607 (`osdFormatTimer`)
pub fn timer(t: &mut Text, input: &Input, show_symbol: bool, use_precision: bool, index: usize) {
    let Some(&timer) = input.cfg.timers.get(index) else {
        // C liest hier ausserhalb des Feldes, das ist undefiniert
        return;
    };
    let source = (timer & 0x0F) as u8; // C: OSD_TIMER_SRC(timer)
    if show_symbol {
        t.push(timer_symbol(input, source));
    }
    let precision = if use_precision {
        ((timer >> 4) & 0x0F) as u8 // C: OSD_TIMER_PRECISION(timer)
    } else {
        0 // OSD_TIMER_PREC_SECOND
    };
    time(t, precision, timer_value(input, source));
}

/// C: src/main/osd/osd_elements.c:619 (`osdGetBatterySymbol`)
pub fn battery_symbol(input: &Input, cell_voltage: i32) -> u8 {
    if input.data.battery.state == BATTERY_CRITICAL {
        return symbol::MAIN_BATT;
    }
    // Symbol aus der Zellspannung über den vollen Zellspannungsbereich
    let offset = scale_range(
        cell_voltage,
        i32::from(input.data.battery.vbat_min_cell),
        i32::from(input.data.battery.vbat_max_cell),
        0,
        8,
    );
    symbol::BATT_EMPTY - (offset.clamp(0, 6) as u8)
}

/// C: src/main/osd/osd_elements.c:630 (`osdGetHeadingIntoDiscreteDirections`)
pub fn direction(heading: i32, directions: u32) -> u8 {
    // Sorgt für einen positiven Wert
    let heading = heading.wrapping_add(FULL_CIRCLE);
    // Die Sektoren sind um ein halbes Sektor versetzt, damit Sektor 0 um Richtung 0 zentriert ist.
    // C multipliziert mit `unsigned directions`, also ohne Vorzeichen: negative Richtungen
    // unter -360 kommen deshalb anders heraus als mit i32. Die Multiplikation bewahrt die
    // Genauigkeit der Division, jeder Sektor ist so FULL_CIRCLE lang.
    let scaled = (heading as u32)
        .wrapping_mul(directions)
        .wrapping_add((FULL_CIRCLE / 2) as u32);
    // Skalieren mit Rundung
    let direction = scaled / (FULL_CIRCLE as u32);
    // Normalisieren; 0 Richtungen sind in C undefiniert (Division durch 0)
    (direction.checked_rem(directions).unwrap_or(0)) as u8
}

/// C: src/main/osd/osd_elements.c:644 (`osdGetDirectionSymbolFromHeading`)
pub fn direction_symbol(heading: i32) -> u8 {
    // Jetzt zeigt heading mit Oben=0, Rechts=4, Unten=8 und Links=12.
    // Die Symbole zählen Unten=0, Rechts=4, Oben=8 und Links=12; es gibt 16 Pfeile.
    let heading = i32::from(direction(heading, 16));
    let heading = 16 - heading;
    let heading = (heading + 8) % 16;
    symbol::ARROW_SOUTH.wrapping_add(heading as u8)
}

/// C: src/main/osd/osd_elements.c:661 (`osdGetMetersToSelectedUnit`)
pub fn meters(input: &Input, meters: i32) -> f32 {
    if input.imperial() {
        meters as f32 * 3.28084 // in Fuss
    } else {
        meters as f32
    }
}

/// C: src/main/osd/osd_elements.c:674 (`osdGetMetersToSelectedUnitSymbol`)
pub fn meters_symbol(input: &Input) -> u8 {
    if input.imperial() {
        symbol::FT
    } else {
        symbol::M
    }
}

/// cm/s. C: src/main/osd/osd_elements.c:688 (`osdGetSpeedToSelectedUnit`)
pub fn speed(input: &Input, cm_s: i32) -> i32 {
    if input.miles_per_hour() {
        // C: CM_S_TO_MPH (value * 10000 / 5080 / 88)
        cm_s.wrapping_mul(10_000) / 5080 / 88
    } else {
        // C: CM_S_TO_KM_H (value * 36 / 1000)
        cm_s.wrapping_mul(36) / 1000
    }
}

/// C: src/main/osd/osd_elements.c:702 (`osdGetSpeedToSelectedUnitSymbol`)
pub fn speed_symbol(input: &Input) -> u8 {
    if input.miles_per_hour() {
        symbol::MPH
    } else {
        symbol::KPH
    }
}

/// C: src/main/osd/osd_elements.c:713 (`osdGetVarioToSelectedUnitSymbol`)
pub fn vario_symbol(input: &Input) -> u8 {
    if input.imperial() {
        symbol::FTPS
    } else {
        symbol::MPS
    }
}
