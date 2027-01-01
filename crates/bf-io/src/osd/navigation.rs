// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd_elements.c
//! GPS, Höhe und Richtung: Position, Entfernung und Richtung zum Startpunkt, Geschwindigkeit,
//! Höhe, Kompass, Rundenzeiten und die beiden Zeitzähler.
//!
//! Wie in C hängt jede Funktion ihren Text an [`Element::text`] an, ohne ihn vorher zu leeren.

use super::{format, item, severity, symbol, Element, Input};
use crate::data::{sensors, state_flag};
use bf_common::printf::Arg;

/// C: src/main/io/gps.h:39 (`GPS_MIN_SAT_COUNT`)
const GPS_MIN_SAT_COUNT: u8 = 4;

/// C: src/main/osd/osd_elements.c:237 (`compassBar`)
#[rustfmt::skip]
const COMPASS_BAR: [u8; 24] = [
    symbol::HEADING_W,
    symbol::HEADING_LINE, symbol::HEADING_DIVIDED_LINE, symbol::HEADING_LINE,
    symbol::HEADING_N,
    symbol::HEADING_LINE, symbol::HEADING_DIVIDED_LINE, symbol::HEADING_LINE,
    symbol::HEADING_E,
    symbol::HEADING_LINE, symbol::HEADING_DIVIDED_LINE, symbol::HEADING_LINE,
    symbol::HEADING_S,
    symbol::HEADING_LINE, symbol::HEADING_DIVIDED_LINE, symbol::HEADING_LINE,
    symbol::HEADING_W,
    symbol::HEADING_LINE, symbol::HEADING_DIVIDED_LINE, symbol::HEADING_LINE,
    symbol::HEADING_N,
    symbol::HEADING_LINE, symbol::HEADING_DIVIDED_LINE, symbol::HEADING_LINE,
];

/// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
/// C: src/main/osd/osd_elements.c:2230 (`osdElementDrawFunction`)
pub fn draw(e: &mut Element, input: &Input) {
    match e.item {
        item::ALTITUDE => altitude(e, input),
        item::FLIGHT_DIST => flight_distance(e, input),
        item::HOME_DIR => home_direction(e, input),
        item::HOME_DIST => home_distance(e, input),
        item::GPS_LON => gps_coordinate(e, input, true),
        item::GPS_LAT => gps_coordinate(e, input, false),
        item::GPS_SATS => gps_sats(e, input),
        item::GPS_SPEED => gps_speed(e, input),
        item::NUMERICAL_HEADING => numerical_heading(e, input),
        item::NUMERICAL_VARIO => numerical_vario(e, input),
        item::COMPASS_BAR => compass_bar(e, input),
        item::GPS_LAP_TIME_CURRENT => lap_time_current(e, input),
        item::GPS_LAP_TIME_PREVIOUS => lap_time_previous(e, input),
        item::GPS_LAP_TIME_BEST3 => lap_time_best3(e, input),
        item::ITEM_TIMER_1 => timer(e, input, 0),
        item::ITEM_TIMER_2 => timer(e, input, 1),
        _ => {}
    }
}

/// C: src/main/osd/osd_elements.c:792 (`osdElementAltitude`)
fn altitude(e: &mut Element, input: &Input) {
    let have_baro = input.data.has(sensors::BARO);
    let have_gps = input.data.has(sensors::GPS) && input.data.state(state_flag::GPS_FIX);
    // C weist einem int32_t den float von `osdGetMetersToSelectedUnit(...) / 100` zu
    let alt = (format::meters(input, input.data.altitude_cm) / 100.0) as i32;

    if alt >= i32::from(input.cfg.alt_alarm) && input.data.armed() {
        e.attr = severity::CRITICAL;
    }

    if have_baro || have_gps {
        format::altitude(&mut e.text, input, input.data.altitude_cm, e.kind);
    } else {
        e.text.push(symbol::ALTITUDE);
        // We use this symbol when we don't have a valid measure
        e.text.push(symbol::HYPHEN);
    }
}

/// C: src/main/osd/osd_elements.c:1253 (`osdElementGpsFlightDistance`)
fn flight_distance(e: &mut Element, input: &Input) {
    if input.data.state(state_flag::GPS_FIX) && input.data.state(state_flag::GPS_FIX_HOME) {
        format::distance(
            &mut e.text,
            input,
            (input.values.distance_flown_cm / 100) as i32,
            symbol::TOTAL_DISTANCE,
        );
    } else {
        // We use this symbol when we don't have a FIX
        e.text.print(
            "%c%c",
            &[Arg::C(symbol::TOTAL_DISTANCE), Arg::C(symbol::HYPHEN)],
        );
    }
}

/// C: src/main/osd/osd_elements.c:1263 (`osdElementGpsHomeDirection`)
fn home_direction(e: &mut Element, input: &Input) {
    if input.data.state(state_flag::GPS_FIX) && input.data.state(state_flag::GPS_FIX_HOME) {
        if input.data.gps.distance_to_home > 0 {
            let mut direction = i32::from(input.data.gps.direction_to_home);
            // Override the "home" point to the start/finish location if the lap timer is running
            if input.lap.running {
                // Convert from centidegree to degree and round to nearest
                direction = libm::rintf(input.lap.dir_to_point as f32 * 0.1) as i32;
            }
            // C: DECIDEGREES_TO_DEGREES(direction - attitude.values.yaw)
            let heading = (direction - i32::from(input.data.attitude[2])) / 10;
            e.text.push(format::direction_symbol(heading));
        } else {
            e.text.push(symbol::OVER_HOME);
        }
    } else {
        // We use this symbol when we don't have a FIX
        e.text.push(symbol::HYPHEN);
    }
}

/// C: src/main/osd/osd_elements.c:1287 (`osdElementGpsHomeDistance`)
fn home_distance(e: &mut Element, input: &Input) {
    if input.data.state(state_flag::GPS_FIX) && input.data.state(state_flag::GPS_FIX_HOME) {
        let mut distance = i32::from(input.data.gps.distance_to_home);
        // Change the "home" point to the start/finish location if the lap timer is running
        if input.lap.running {
            // Round to nearest natural number
            distance = libm::rintf(input.lap.dist_to_point_cm as f32 * 0.01) as i32;
        }
        format::distance(&mut e.text, input, distance, symbol::HOMEFLAG);
    } else {
        e.text.push(symbol::HOMEFLAG);
        // We use this symbol when we don't have a FIX
        e.text.push(symbol::HYPHEN);
    }
}

/// C: src/main/osd/osd_elements.c:1306 (`osdElementGpsCoordinate`)
fn gps_coordinate(e: &mut Element, input: &Input, longitude: bool) {
    format::coordinate(&mut e.text, input, longitude, e.kind);
    if input.data.state(state_flag::GPS_FIX_EVER) && !input.data.state(state_flag::GPS_FIX) {
        // blink if we had a fix but have since lost it
        e.blink = Some(true);
    } else {
        e.blink = Some(false);
    }
}

/// C: src/main/osd/osd_elements.c:1317 (`osdElementGpsSats`)
fn gps_sats(e: &mut Element, input: &Input) {
    if !input.data.state(state_flag::GPS_FIX) || input.data.gps.num_sat < GPS_MIN_SAT_COUNT {
        e.attr = severity::CRITICAL;
    } else if input.data.gps.num_sat < input.values.min_sats && input.values.rescue_configured != 0
    {
        e.attr = severity::WARNING;
    } else {
        e.attr = severity::NORMAL;
    }

    if input.values.gps_healthy == 0 {
        e.text
            .print("%c%cNC", &[Arg::C(symbol::SAT_L), Arg::C(symbol::SAT_R)]);
    } else {
        e.text.print(
            "%c%c%2d",
            &[
                Arg::C(symbol::SAT_L),
                Arg::C(symbol::SAT_R),
                Arg::I(i32::from(input.data.gps.num_sat)),
            ],
        );
        // add on the GPS module PDOP estimate
        if input.cfg.gps_sats_show_pdop != 0 {
            e.text.push(b' ');
            format::float(
                &mut e.text,
                symbol::NONE,
                f32::from(input.data.gps.pdop) / 100.0,
                "",
                1,
                true,
                symbol::NONE,
            );
        }
    }
}

/// C: src/main/osd/osd_elements.c:1342 (`osdElementGpsSpeed`)
fn gps_speed(e: &mut Element, input: &Input) {
    if input.data.state(state_flag::GPS_FIX) {
        let cm_s = if input.values.use_3d_speed != 0 {
            i32::from(input.data.gps.speed_3d)
        } else {
            i32::from(input.data.gps.ground_speed)
        };
        e.text.print(
            "%c%3d%c",
            &[
                Arg::C(symbol::SPEED),
                Arg::I(format::speed(input, cm_s)),
                Arg::C(format::speed_symbol(input)),
            ],
        );
    } else {
        e.text.print(
            "%c%c%c",
            &[
                Arg::C(symbol::SPEED),
                Arg::C(symbol::HYPHEN),
                Arg::C(format::speed_symbol(input)),
            ],
        );
    }
}

/// C: src/main/osd/osd_elements.c:1767 (`osdElementNumericalHeading`)
fn numerical_heading(e: &mut Element, input: &Input) {
    // C: DECIDEGREES_TO_DEGREES(attitude.values.yaw)
    let heading = i32::from(input.data.attitude[2]) / 10;
    e.text.print(
        "%c%03d",
        &[Arg::C(format::direction_symbol(heading)), Arg::I(heading)],
    );
}

/// C: src/main/osd/osd_elements.c:1774 (`osdElementNumericalVario`)
fn numerical_vario(e: &mut Element, input: &Input) {
    let have_baro = input.data.has(sensors::BARO);
    let have_gps = input.data.has(sensors::GPS) && input.data.state(state_flag::GPS_FIX);
    if have_baro || have_gps {
        let vertical_speed = format::meters(input, i32::from(input.data.vario)) / 100.0;
        let direction_symbol = if vertical_speed < 0.0 {
            symbol::ARROW_SMALL_DOWN
        } else {
            symbol::ARROW_SMALL_UP
        };
        format::float(
            &mut e.text,
            direction_symbol,
            vertical_speed.abs(),
            "",
            1,
            true,
            format::vario_symbol(input),
        );
    } else {
        // We use this symbol when we don't have a valid measure
        e.text.push(symbol::HYPHEN);
    }
}

/// C: src/main/osd/osd_elements.c:918 (`osdElementCompassBar`)
fn compass_bar(e: &mut Element, input: &Input) {
    // C: DECIDEGREES_TO_DEGREES(attitude.values.yaw)
    let heading = i32::from(input.data.attitude[2]) / 10;
    let dir = usize::from(format::direction(heading, 16));
    // C: memcpy(element->buff, compassBar + dir, 9); dir ist höchstens 15, also immer im Puffer
    for i in 0..9 {
        if let Some(&c) = COMPASS_BAR.get(dir + i) {
            e.text.push(c);
        }
    }
}

/// C: src/main/osd/osd_elements.c:1475 (`osdFormatLapTime`)
fn format_lap_time(e: &mut Element, time_ms: u32, sym: u8) {
    let time_ms = time_ms.wrapping_add(5); // round to nearest centisecond (+/- 5ms)
    let seconds = time_ms / 1000;
    let decimals = (time_ms % 1000) / 10;
    e.text.print(
        "%c%3u.%02u",
        &[Arg::C(sym), Arg::U(seconds), Arg::U(decimals)],
    );
}

/// C: src/main/osd/osd_elements.c:1483 (`osdElementGpsLapTimeCurrent`)
fn lap_time_current(e: &mut Element, input: &Input) {
    let time_ms = if input.lap.running {
        input.data.gps.time.wrapping_sub(input.lap.time_of_last_lap)
    } else {
        0
    };
    format_lap_time(e, time_ms, symbol::TOTAL_DISTANCE);
}

/// C: src/main/osd/osd_elements.c:1491 (`osdElementGpsLapTimePrevious`)
fn lap_time_previous(e: &mut Element, input: &Input) {
    format_lap_time(e, input.lap.previous_lap, symbol::PREV_LAP_TIME);
}

/// C: src/main/osd/osd_elements.c:1496 (`osdElementGpsLapTimeBest3`)
fn lap_time_best3(e: &mut Element, input: &Input) {
    format_lap_time(e, input.lap.best3, symbol::CHECKERED_FLAG);
}

/// C: src/main/osd/osd_elements.c:1981 (`osdElementTimer`)
/// `index`: 0 für `ITEM_TIMER_1`, 1 für `ITEM_TIMER_2`. C: `element->item - OSD_ITEM_TIMER_1`
fn timer(e: &mut Element, input: &Input, index: usize) {
    for i in 0..2 {
        let Some(&timer) = input.cfg.timers.get(i) else {
            continue;
        };
        let source = (timer & 0x0F) as u8; // C: OSD_TIMER_SRC(timer)
        let time = format::timer_value(input, source);
        // C-FIX(F-077): C rechnet `OSD_TIMER_ALARM(timer) * 60000000` in 32 Bit,
        // ab 72 Minuten läuft das Produkt über. Hier in 64 Bit; die Zeit selbst
        // läuft nach 71,6 Minuten über, solche Alarme lösen deshalb nie aus.
        let alarm_time = u64::from((timer >> 8) & 0xFF) * 60_000_000;
        if alarm_time != 0 && u64::from(time) >= alarm_time {
            e.attr = severity::CRITICAL;
        }
    }

    format::timer(&mut e.text, input, true, true, index);
}
