// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd_elements.c
//! Akku, Strom und Regler: Spannung, Strom, Verbrauch, Restzeit, Leistung und die Reglerwerte.
//!
//! Wie in C hängt jede Funktion ihren Text an [`Element::text`] an, ohne ihn vorher zu leeren.

use super::{format, item, severity, symbol, Element, Input};
use crate::data::{sensors, state_flag};
use bf_common::filter::{pt1_filter_gain, Pt1Filter};
use bf_common::maths::scale_range;
use bf_common::printf::Arg;

/// C: src/main/config/feature.h (`FEATURE_ESC_SENSOR`)
const FEATURE_ESC_SENSOR: u32 = 1 << 27;

/// C: src/main/sensors/battery.h (`batteryState_e`)
const BATTERY_WARNING: u8 = 1;
const BATTERY_CRITICAL: u8 = 2;
const BATTERY_NOT_PRESENT: u8 = 3;

/// C: src/main/osd/osd_elements.c:212 (`EFFICIENCY_MINIMUM_SPEED_CM_S`)
const EFFICIENCY_MINIMUM_SPEED_CM_S: u16 = 100;

/// C: src/main/osd/osd_elements.c:213 (`EFFICIENCY_CUTOFF_HZ`)
const EFFICIENCY_CUTOFF_HZ: f32 = 0.5;

/// C: src/main/osd/osd_elements.c:217 (`MOTOR_STOPPED_THRESHOLD_RPM`)
const MOTOR_STOPPED_THRESHOLD_RPM: i32 = 1000;

/// C: src/main/osd/osd_elements.c:1635 (`MAIN_BATT_USAGE_STEPS`)
/// Ungerade Zahl, damit der Balken mittig liegen kann.
const MAIN_BATT_USAGE_STEPS: i32 = 11;

/// Merkt sich, was in C statische Variablen sind.
pub struct Power {
    /// C: `motor` in `renderOsdEscRpmOrFreq` (src/main/osd/osd_elements.c:331),
    /// gemeinsam für `ESC_RPM` und `ESC_RPM_FREQ`
    motor: u8,
    /// C: `batteryEfficiencyFilt` (src/main/osd/osd_elements.c:215)
    efficiency: Pt1Filter,
}

impl Power {
    /// `framerate_hz` aus den Einstellungen. C: pt1FilterInit in osdElementsInit
    /// (src/main/osd/osd_elements.c:2770)
    pub fn new(framerate_hz: u16) -> Self {
        Self {
            motor: 0,
            efficiency: Pt1Filter::new(pt1_filter_gain(
                EFFICIENCY_CUTOFF_HZ,
                1.0f32 / f32::from(framerate_hz),
            )),
        }
    }

    /// Zeichnet das Element `e.item`; andere Nummern bleiben unverändert.
    /// C: src/main/osd/osd_elements.c:2230 (`osdElementDrawFunction`)
    pub fn draw(&mut self, e: &mut Element, input: &Input) {
        match e.item {
            item::AVG_CELL_VOLTAGE => average_cell_voltage(e, input),
            item::CURRENT_DRAW => current_draw(e, input),
            item::MAH_DRAWN => mah_drawn(e, input),
            item::WATT_HOURS_DRAWN => watt_hours_drawn(e, input),
            item::MAIN_BATT_USAGE => main_battery_usage(e, input),
            item::MAIN_BATT_VOLTAGE => main_battery_voltage(e, input),
            item::POWER => power(e, input),
            item::REMAINING_TIME_ESTIMATE => remaining_time_estimate(e, input),
            item::ESC_TMP => esc_temperature(e, input),
            item::ESC_RPM => render_esc_rpm_or_freq(e, input, &mut self.motor, false),
            item::ESC_RPM_FREQ => render_esc_rpm_or_freq(e, input, &mut self.motor, true),
            item::EFFICIENCY => efficiency(e, input, &mut self.efficiency),
            item::MOTOR_DIAG => motor_diagnostics(e, input),
            _ => {}
        }
    }
}

/// C: src/main/osd/osd_elements.c:899 (`osdElementAverageCellVoltage`)
fn average_cell_voltage(e: &mut Element, input: &Input) {
    let cell_v = i32::from(input.data.battery.average_cell_voltage());
    match input.data.battery.state {
        BATTERY_WARNING => e.attr = severity::WARNING,
        BATTERY_CRITICAL => e.attr = severity::CRITICAL,
        _ => {}
    }
    let lead = format::battery_symbol(input, cell_v);
    format::float(
        &mut e.text,
        lead,
        cell_v as f32 / 100.0,
        "",
        2,
        false,
        symbol::VOLT,
    );
}

/// C: src/main/osd/osd_elements.c:1056 (`osdElementCurrentDraw`)
fn current_draw(e: &mut Element, input: &Input) {
    let amperage = input.data.battery.amperage;
    let fmt = if amperage < 0 {
        if amperage > -1000 {
            " -%u"
        } else {
            "-%2u"
        }
    } else {
        "%3u"
    };
    format::float(
        &mut e.text,
        symbol::NONE,
        amperage.wrapping_abs() as f32 / 100.0,
        fmt,
        2,
        false,
        symbol::AMP,
    );
}

/// C: src/main/osd/osd_elements.c:1600 (`osdElementMahDrawn`)
fn mah_drawn(e: &mut Element, input: &Input) {
    let mah = input.data.battery.mah_drawn;
    let alarm = input.capacity_alarm();
    if alarm > 0 && mah >= i32::from(alarm) {
        e.attr = severity::CRITICAL;
    }
    e.text.print("%4d%c", &[Arg::I(mah), Arg::C(symbol::MAH)]);
}

/// C: src/main/osd/osd_elements.c:1612 (`osdElementWattHoursDrawn`)
fn watt_hours_drawn(e: &mut Element, input: &Input) {
    let mah = input.data.battery.mah_drawn;
    let drawn = input.values.wh_drawn;
    let alarm = input.capacity_alarm();
    if alarm > 0 && mah >= i32::from(alarm) {
        e.attr = severity::CRITICAL;
    }
    if drawn < 1.0 {
        e.text
            .print("%3dMWH", &[Arg::I(libm::rintf(drawn * 1000.0) as i32)]);
    } else {
        let whole = drawn as i32;
        let decimal = ((drawn - whole as f32) * 100.0) as i32;
        let fmt = if decimal >= 10 {
            "%3d.%2dWH"
        } else {
            "%3d.0%1dWH"
        };
        e.text.print(fmt, &[Arg::I(whole), Arg::I(decimal)]);
    }
}

/// C: src/main/osd/osd_elements.c:1632 (`osdElementMainBatteryUsage`)
fn main_battery_usage(e: &mut Element, input: &Input) {
    let mah = input.data.battery.mah_drawn;
    let capacity = i32::from(input.data.battery.capacity);
    let alarm = input.capacity_alarm();
    // C: `displayBasis = usedCapacity`
    let mut display_basis = mah;

    if alarm > 0 {
        if mah >= i32::from(alarm) {
            e.attr = severity::CRITICAL;
        }
    } else if input.data.battery.state == BATTERY_CRITICAL {
        e.attr = severity::CRITICAL;
    } else if input.data.battery.state == BATTERY_WARNING {
        e.attr = severity::WARNING;
    }

    match e.kind {
        // OSD_ELEMENT_TYPE_3: mAh remaining percentage, fällt durch in den Prozentzweig
        2 => {
            display_basis = capacity.wrapping_sub(mah).clamp(0, capacity);
            usage_percent(e, input, display_basis, capacity, false);
        }
        // OSD_ELEMENT_TYPE_4: mAh used percentage
        3 => usage_percent(e, input, display_basis, capacity, true),
        // OSD_ELEMENT_TYPE_2: mAh used graphical progress bar, fällt durch in den Balkenzweig
        1 => {
            display_basis = capacity.wrapping_sub(mah).clamp(0, capacity);
            usage_bar(e, input, display_basis, capacity, true);
        }
        // OSD_ELEMENT_TYPE_1 und default: mAh remaining graphical progress bar
        _ => usage_bar(e, input, display_basis, capacity, false),
    }
}

/// Prozentzweig von `osdElementMainBatteryUsage`. C: src/main/osd/osd_elements.c:1657
/// `invert`: C prüft `element->type == OSD_ELEMENT_TYPE_4` (Kind 3).
/// `OSD_BATTERY_PERCENT_WITH_SYMBOL` ist aus.
fn usage_percent(e: &mut Element, input: &Input, display_basis: i32, capacity: i32, invert: bool) {
    let display_percent = if capacity != 0 {
        (libm::rintf(100.0f32 * display_basis as f32 / capacity as f32) as i32).clamp(0, 100)
    } else if input.data.battery.state != BATTERY_NOT_PRESENT {
        let mut voltage_percent = input.data.battery.percentage_remaining();
        if invert {
            voltage_percent = 100u8.wrapping_sub(voltage_percent);
        }
        i32::from(voltage_percent)
    } else {
        0
    };
    e.text
        .print("%c%d%%", &[Arg::C(symbol::MAH), Arg::I(display_percent)]);
}

/// Balkenzweig von `osdElementMainBatteryUsage`. C: src/main/osd/osd_elements.c:1683
/// `invert`: C prüft `element->type == OSD_ELEMENT_TYPE_2` (Kind 1).
fn usage_bar(e: &mut Element, input: &Input, display_basis: i32, capacity: i32, invert: bool) {
    // Resolution is half a cell, so SYM_PB_HALF can mark the partially filled cell
    let mut half_steps = 0i32;
    if capacity > 0 {
        let remaining = capacity.wrapping_sub(display_basis).clamp(0, capacity);
        // integer ceil
        half_steps = (remaining * MAIN_BATT_USAGE_STEPS * 2 + capacity - 1) / capacity;
    } else if input.data.battery.state != BATTERY_NOT_PRESENT {
        let mut voltage_percent = input.data.battery.percentage_remaining();
        if invert {
            voltage_percent = 100u8.wrapping_sub(voltage_percent);
        }
        // integer ceil
        half_steps = (i32::from(voltage_percent) * MAIN_BATT_USAGE_STEPS * 2 + 99) / 100;
    }
    half_steps = half_steps.min(MAIN_BATT_USAGE_STEPS * 2);

    let full_bars = half_steps / 2;
    let half_bar = (half_steps & 1) != 0;

    // Create empty battery indicator bar
    let mut bar = [0u8; (MAIN_BATT_USAGE_STEPS + 2) as usize];
    put(&mut bar, 0, symbol::PB_START);
    for i in 1..=MAIN_BATT_USAGE_STEPS {
        put(
            &mut bar,
            i as usize,
            if i <= full_bars {
                symbol::PB_FULL
            } else {
                symbol::PB_EMPTY
            },
        );
    }
    put(
        &mut bar,
        (MAIN_BATT_USAGE_STEPS + 1) as usize,
        symbol::PB_CLOSE,
    );
    if half_bar {
        put(&mut bar, (1 + full_bars) as usize, symbol::PB_HALF);
    } else if full_bars > 0 && full_bars < MAIN_BATT_USAGE_STEPS {
        put(&mut bar, (1 + full_bars) as usize, symbol::PB_END);
    }
    e.text.push_bytes(&bar);
}

/// Schreibt `b` an Position `pos`; was über den Puffer hinausgeht, entfällt.
fn put(buf: &mut [u8], pos: usize, b: u8) {
    if let Some(slot) = buf.get_mut(pos) {
        *slot = b;
    }
}

/// C: src/main/osd/osd_elements.c:1722 (`osdElementMainBatteryVoltage`)
fn main_battery_voltage(e: &mut Element, input: &Input) {
    let voltage = f32::from(input.data.battery.voltage) / 100.0;
    match input.data.battery.state {
        BATTERY_WARNING => e.attr = severity::WARNING,
        BATTERY_CRITICAL => e.attr = severity::CRITICAL,
        _ => {}
    }
    // if voltage is 10v or more then display only 1 decimal place
    let decimals = if voltage >= 10.0 { 1 } else { 2 };
    let lead = format::battery_symbol(input, i32::from(input.data.battery.average_cell_voltage()));
    format::float(&mut e.text, lead, voltage, "", decimals, true, symbol::VOLT);
}

/// C: src/main/osd/osd_elements.c:1816 (`osdElementPower`)
fn power(e: &mut Element, input: &Input) {
    let watts = input
        .data
        .battery
        .amperage
        .wrapping_mul(i32::from(input.data.battery.voltage))
        / 10000;
    e.text.print("%4dW", &[Arg::I(watts)]);
}

/// C: src/main/osd/osd_elements.c:1840 (`osdElementRemainingTimeEstimate`)
fn remaining_time_estimate(e: &mut Element, input: &Input) {
    let mah = input.data.battery.mah_drawn;
    let alarm = input.capacity_alarm();
    if alarm > 0 && mah >= i32::from(alarm) {
        e.attr = severity::CRITICAL;
    }
    if alarm == 0 || mah as f32 <= 0.1f32 * f32::from(alarm) {
        // also handles the mAhDrawn == 0 condition
        e.text.push_bytes(b"--:--");
    } else if mah > i32::from(alarm) {
        e.text.push_bytes(b"00:00");
    } else {
        // C: `(int)` aus float läuft bei Überlauf über (dort undefiniert), Rust sättigt;
        // angezeigt wird in beiden Fällen 35:47.
        let remaining = ((i32::from(alarm).wrapping_sub(mah)) as f32
            * input.values.fly_time_us as f32
            / mah as f32) as i32;
        // OSD_TIMER_PREC_SECOND
        format::time(&mut e.text, 0, remaining as u32);
    }
}

/// C: src/main/osd/osd_elements.c:1135 (`osdElementEscTemperature`)
fn esc_temperature(e: &mut Element, input: &Input) {
    let unit = format::temperature_symbol(input);
    if input.data.feature(FEATURE_ESC_SENSOR) {
        let celsius = i32::from(input.data.esc.combined.temperature);
        e.text.print(
            "E%c%3d%c",
            &[
                Arg::C(symbol::TEMPERATURE),
                Arg::I(format::temperature(input, celsius)),
                Arg::C(unit),
            ],
        );
    } else {
        e.text.print("E%c", &[Arg::C(symbol::TEMPERATURE)]);
        // C-FIX(F-076): Bei acht Motoren schreibt C 34 Zeichen in den 32-Byte-Puffer;
        // hier endet der Text nach 31 Zeichen.
        for k in 0..input.data.motor_count {
            let Some(dshot) = input.values.dshot.get(usize::from(k)) else {
                break;
            };
            if dshot.has_temperature != 0 {
                e.text.print(
                    "%3d%c",
                    &[
                        Arg::I(format::temperature(input, i32::from(dshot.temperature))),
                        Arg::C(unit),
                    ],
                );
            } else {
                e.text.print("  0%c", &[Arg::C(unit)]);
            }
        }
    }
}

/// C: src/main/osd/osd_elements.c:309 (`getEscRpm`)
fn esc_rpm(input: &Input, i: u8) -> i32 {
    if input.values.dshot_enabled != 0 {
        return input
            .values
            .dshot
            .get(usize::from(i))
            .map_or(0, |d| libm::rintf(d.rpm) as i32);
    }
    if input.data.feature(FEATURE_ESC_SENSOR) {
        return input
            .data
            .esc
            .motors
            .get(usize::from(i))
            .map_or(0, |r| libm::rintf(input.data.esc.rpm(r)) as i32);
    }
    0
}

/// C: src/main/osd/osd_elements.c:329 (`renderOsdEscRpmOrFreq`)
/// `freq`: C ruft hier `getEscRpmFreq` statt `getEscRpm` (src/main/osd/osd_elements.c:324).
fn render_esc_rpm_or_freq(e: &mut Element, input: &Input, motor: &mut u8, freq: bool) {
    let rpm = esc_rpm(input, *motor);
    let rpm = (if freq { rpm / 60 } else { rpm }).min(99999);
    e.text.print("%d", &[Arg::I(rpm)]);
    e.dy = *motor;

    *motor = motor.wrapping_add(1);
    if *motor == input.data.motor_count {
        *motor = 0;
    } else {
        e.rendered = false;
    }
}

/// C: src/main/osd/osd_elements.c:1351 (`osdElementEfficiency`)
fn efficiency(e: &mut Element, input: &Input, filter: &mut Pt1Filter) {
    let mut value = 0i32;
    if input.data.has(sensors::GPS)
        && input.data.armed()
        && input.data.state(state_flag::GPS_FIX)
        && input.data.gps.ground_speed >= EFFICIENCY_MINIMUM_SPEED_CM_S
    {
        let speed = format::speed(input, i32::from(input.data.gps.ground_speed)) as f32;
        // Current in mA
        let m_amperage = input.data.battery.amperage as f32 * 10.0;
        value = libm::rintf(filter.apply(m_amperage / speed)) as i32;
    }

    let unit = if input.imperial() {
        symbol::MILES
    } else {
        symbol::KM
    };
    if value > 0 && value <= 9999 {
        e.text.print(
            "%4d%c/%c",
            &[Arg::I(value), Arg::C(symbol::MAH), Arg::C(unit)],
        );
    } else {
        e.text
            .print("----%c/%c", &[Arg::C(symbol::MAH), Arg::C(unit)]);
    }
}

/// C: src/main/osd/osd_elements.c:1747 (`osdElementMotorDiagnostics`)
fn motor_diagnostics(e: &mut Element, input: &Input) {
    let motors_running = input.values.motors_running != 0;
    for i in 0..input.data.motor_count {
        let c = if motors_running {
            // C übergibt die float-Werte als int an scaleRange
            let motor = input
                .values
                .motor
                .get(usize::from(i))
                .copied()
                .unwrap_or(0.0);
            let scaled = scale_range(
                motor as i32,
                input.values.motor_low as i32,
                input.values.motor_high as i32,
                0,
                8,
            );
            let mut c = i32::from(symbol::AH_BAR9_8).wrapping_sub(scaled) as u8;
            if esc_rpm(input, i) < MOTOR_STOPPED_THRESHOLD_RPM {
                // Motor is not spinning properly. Mark as Stopped
                c = b'S';
            }
            c
        } else {
            symbol::AH_BAR9_8
        };
        e.text.push(c);
    }
}
