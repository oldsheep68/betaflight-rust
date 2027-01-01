// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd.c
//! Statistik nach dem Flug: Höchst- und Tiefstwerte, die während des Fluges
//! gesammelt werden, und die Zeilen, die daraus nach dem Entschärfen entstehen.
//!
//! Wie in C hängt jede Funktion ihren Text an [`Text`] an, ohne ihn vorher zu leeren.

use super::{format, labels, stat, symbol, Input, Text, Totals};
use crate::data::{sensors, state_flag};
use bf_common::printf::Arg;

/// C: src/main/config/feature.h (`FEATURE_GPS`)
const FEATURE_GPS: u32 = 1 << 7;
/// C: src/main/config/feature.h (`FEATURE_ESC_SENSOR`)
const FEATURE_ESC_SENSOR: u32 = 1 << 27;

/// C: src/main/rx/rx.h:210 (`LQ_SOURCE_NONE`)
const LQ_SOURCE_NONE: u8 = 0;
/// C: src/main/rx/crsf.h:58 (`CRSF_RSSI_MAX`)
const CRSF_RSSI_MAX: i16 = 0;
/// C: src/main/rx/crsf.h:60 (`CRSF_SNR_MAX`)
const CRSF_SNR_MAX: i16 = 20;

/// C: src/main/osd/osd.c:114 (`osdTimerSourceNames`)
const TIMER_SOURCE_NAMES: [&str; 5] = [
    "ON TIME  ",
    "TOTAL ARM",
    "LAST ARM ",
    "ON/ARM   ",
    "LAUNCH TIME",
];

/// Höchst- und Tiefstwerte eines Fluges. C: `statistic_t` (src/main/osd/osd.h:435)
///
/// Gegenüber C sind `max_distance` als `u16` (C-FIX(F-078)) und `max_current`
/// sowie `max_speed` und `min_voltage` als `i32` (C-FIX(F-081)) weiter gefasst;
/// innerhalb der C-Grenzen stimmen die Werte überein.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// C: `armed_time`; wird nicht hier, sondern im Ablauf fortgeschrieben
    pub armed_time_us: u32,
    pub max_speed: i32,
    pub min_voltage: i32,
    pub end_voltage: u16,
    pub max_current: i32,
    pub min_rssi: u8,
    pub max_altitude: i32,
    pub max_distance: u16,
    pub max_g_force: f32,
    /// Motor ab 1, 0 = unbekannt
    pub max_esc_temp_ix: i16,
    pub max_esc_temp: i16,
    pub max_esc_rpm: i32,
    pub min_link_quality: u16,
    pub min_rssi_dbm: i16,
    pub min_rsnr: i16,
}

impl Stats {
    /// Setzt die Werte auf den Flugbeginn. `link_source` ist `Values::link_source`.
    /// C: src/main/osd/osd.c:632 (`osdResetStats`)
    pub fn reset(&mut self, link_source: u8) {
        self.max_current = 0;
        self.max_speed = 0;
        self.min_voltage = 5000;
        self.end_voltage = 0;
        self.min_rssi = 99; // percent
        self.max_altitude = 0;
        self.max_distance = 0;
        self.armed_time_us = 0;
        self.max_g_force = 0.0;
        self.max_esc_temp_ix = 0;
        self.max_esc_temp = 0;
        self.max_esc_rpm = 0;
        self.min_link_quality = if link_source == LQ_SOURCE_NONE {
            99
        } else {
            100
        }; // percent
        self.min_rssi_dbm = CRSF_RSSI_MAX;
        self.min_rsnr = CRSF_SNR_MAX;
    }

    /// Ein Takt im Flug; `g_force` ist der zuletzt berechnete Wert (`osdGForce`).
    /// C: src/main/osd/osd.c:673 (`osdUpdateStats`)
    pub fn update(&mut self, input: &Input, totals: &Totals, g_force: f32) {
        // C rechnet hier mit einer int16_t-Variable; die Eingaben der Tests
        // bleiben in deren Grenzen, daher vergleichen die Felder direkt.
        let speed = if input.values.use_3d_speed != 0 {
            input.data.gps.speed_3d
        } else {
            input.data.gps.ground_speed
        };
        if self.max_speed < i32::from(speed) {
            self.max_speed = i32::from(speed);
        }

        let volts = i32::from(voltage(input));
        if self.min_voltage > volts {
            self.min_voltage = volts;
        }

        // C-FIX(F-081): der Strom bleibt in i32 erhalten statt in int16_t überzulaufen
        let amperage = input.data.battery.amperage;
        if self.max_current < amperage {
            self.max_current = amperage;
        }

        let rssi = input.rssi_percent();
        if self.min_rssi > rssi {
            self.min_rssi = rssi;
        }

        let altitude = input.data.altitude_cm;
        if self.max_altitude < altitude {
            self.max_altitude = altitude;
        }

        if self.max_g_force < g_force {
            self.max_g_force = g_force;
        }

        let link = input.values.link_quality_percent;
        if self.min_link_quality > link {
            self.min_link_quality = link;
        }

        if self.min_rssi_dbm > input.values.rssi_dbm {
            self.min_rssi_dbm = input.values.rssi_dbm;
        }

        if self.min_rsnr > input.values.rsnr {
            self.min_rsnr = input.values.rsnr;
        }

        // C-FIX(F-078): die Entfernung bleibt in u16 erhalten statt negativ zu werden
        if input.data.state(state_flag::GPS_FIX) && input.data.state(state_flag::GPS_FIX_HOME) {
            let distance = input.data.gps.distance_to_home;
            if self.max_distance < distance {
                self.max_distance = distance;
            }
        }

        if input.data.feature(FEATURE_ESC_SENSOR) {
            let temp = i16::from(input.data.esc.combined.temperature);
            if self.max_esc_temp < temp {
                self.max_esc_temp = temp;
            }
        } else {
            // Höchsttemperatur aus der DShot-Telemetrie je Motor
            for k in 0..input.data.motor_count {
                let Some(&max) = totals.esc_max_temp.get(usize::from(k)) else {
                    break;
                };
                let temp = i16::from(max);
                if temp > self.max_esc_temp {
                    self.max_esc_temp_ix = i16::from(k) + 1;
                    self.max_esc_temp = temp;
                }
            }
        }

        let rpm = average_esc_rpm(input, totals);
        if self.max_esc_rpm < rpm {
            self.max_esc_rpm = rpm;
        }
    }
}

/// Akku- oder Zellenspannung je nach Einstellung.
/// C: src/main/osd/osd.c:668 (`getStatsVoltage`)
pub fn voltage(input: &Input) -> u16 {
    if input.cfg.stat_show_cell_value != 0 {
        input.data.battery.average_cell_voltage()
    } else {
        input.data.battery.voltage
    }
}

/// Mittlere Drehzahl der Regler.
/// C: src/main/osd/osd.c:652 (`getAverageEscRpm`)
fn average_esc_rpm(input: &Input, totals: &Totals) -> i32 {
    if input.data.feature(FEATURE_ESC_SENSOR) {
        return libm::rintf(input.data.esc.rpm(&input.data.esc.combined)) as i32;
    }
    if input.values.dshot_enabled != 0 {
        return libm::rintf(totals.dshot_rpm) as i32;
    }
    0
}

/// Eine Zeile der Statistik: Beschriftung und Wert.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub label: &'static str,
    pub value: Text,
}

/// Wert und Beschriftung einer Timer-Zeile; die Quelle steht in `timers[index]`.
/// C: src/main/osd/osd.c:859 (`osdDisplayStat`, Fälle `OSD_STAT_TIMER_1` und `OSD_STAT_TIMER_2`)
fn timer_line(t: &mut Text, input: &Input, index: usize) -> &'static str {
    // C: OSD_TIMER_SRC(timer) = timer & 0x0F
    let source = input
        .cfg
        .timers
        .get(index)
        .map_or(0, |timer| (timer & 0x0F) as u8);
    // C übergibt usePrecision = false nur für OSD_TIMER_SRC_ON (0)
    format::timer(t, input, false, source != 0, index);
    // C liest bei einer Quelle über 4 hinter die Tabelle, das ist undefiniert
    TIMER_SOURCE_NAMES
        .get(usize::from(source))
        .copied()
        .unwrap_or("")
}

/// Rundenzeit in Millisekunden als Text; ohne Wert `"  -.--"`.
/// C: src/main/osd/osd.c:620 (`printLapTime`)
fn lap_time(t: &mut Text, time_ms: u32) {
    if time_ms == 0 {
        t.push_bytes(b"  -.--");
        return;
    }
    // C rundet mit +5 ms und rechnet ohne Vorzeichen weiter
    let rounded = time_ms.wrapping_add(5);
    t.print(
        "%3u.%02u",
        &[Arg::U(rounded / 1000), Arg::U((rounded % 1000) / 10)],
    );
}

/// Zeile zu `stat` aus [`stat`]; `None`: die Zeile entfällt. Beim Datum ist `label` leer.
/// C: src/main/osd/osd.c:839 (`osdDisplayStat`)
pub fn line(stat: u8, stats: &Stats, input: &Input, totals: &Totals) -> Option<Line> {
    let mut value = Text::new();
    let label = match stat {
        stat::RTC_DATE_TIME => {
            // C-FIX(F-080): das Datum hängt in C von der Darstellung des zuletzt
            // gezeichneten Elements ab; hier ist es immer die Darstellung 0
            if !labels::clock(&mut value, &input.values.clock, 0) {
                value.push_bytes(b"NO RTC");
            }
            ""
        }
        stat::TIMER_1 => timer_line(&mut value, input, 0),
        stat::TIMER_2 => timer_line(&mut value, input, 1),
        stat::MAX_ALTITUDE => {
            format::float(
                &mut value,
                symbol::NONE,
                format::meters(input, stats.max_altitude) / 100.0,
                "",
                1,
                true,
                format::meters_symbol(input),
            );
            "MAX ALTITUDE"
        }
        stat::MAX_SPEED => {
            if !input.data.feature(FEATURE_GPS) {
                return None;
            }
            value.print(
                "%d%c",
                &[
                    Arg::I(format::speed(input, stats.max_speed)),
                    Arg::C(format::speed_symbol(input)),
                ],
            );
            "MAX SPEED"
        }
        stat::MAX_DISTANCE => {
            if !input.data.feature(FEATURE_GPS) {
                return None;
            }
            // C-FIX(F-078): die Entfernung ist hier immer positiv
            format::distance(
                &mut value,
                input,
                i32::from(stats.max_distance),
                symbol::NONE,
            );
            "MAX DISTANCE"
        }
        stat::FLIGHT_DISTANCE => {
            if !input.data.feature(FEATURE_GPS) {
                return None;
            }
            // C weist den uint32_t nach der Division einem int zu
            let flown = (input.values.distance_flown_cm / 100) as i32;
            format::distance(&mut value, input, flown, symbol::NONE);
            "FLIGHT DISTANCE"
        }
        stat::MIN_BATTERY => {
            format::float(
                &mut value,
                symbol::NONE,
                stats.min_voltage as f32 / 100.0,
                "",
                2,
                true,
                symbol::VOLT,
            );
            if input.cfg.stat_show_cell_value != 0 {
                "MIN AVG CELL"
            } else {
                "MIN BATTERY"
            }
        }
        stat::END_BATTERY => {
            format::float(
                &mut value,
                symbol::NONE,
                f32::from(stats.end_voltage) / 100.0,
                "",
                2,
                true,
                symbol::VOLT,
            );
            if input.cfg.stat_show_cell_value != 0 {
                "END AVG CELL"
            } else {
                "END BATTERY"
            }
        }
        stat::BATTERY => {
            format::float(
                &mut value,
                symbol::NONE,
                f32::from(voltage(input)) / 100.0,
                "",
                2,
                true,
                symbol::VOLT,
            );
            if input.cfg.stat_show_cell_value != 0 {
                "AVG BATT CELL"
            } else {
                "BATTERY"
            }
        }
        stat::MIN_RSSI => {
            value.print("%d%%", &[Arg::I(i32::from(stats.min_rssi))]);
            "MIN RSSI"
        }
        stat::MAX_CURRENT => {
            if input.data.battery.amperage_configured == 0 {
                return None;
            }
            format::float(
                &mut value,
                symbol::NONE,
                stats.max_current as f32 / 100.0,
                "",
                2,
                false,
                symbol::AMP,
            );
            "MAX CURRENT"
        }
        stat::USED_MAH => {
            if input.data.battery.amperage_configured == 0 {
                return None;
            }
            value.print(
                "%d%c",
                &[Arg::I(input.data.battery.mah_drawn), Arg::C(symbol::MAH)],
            );
            "USED MAH"
        }
        stat::WATT_HOURS_DRAWN => {
            if input.data.battery.amperage_configured == 0 {
                return None;
            }
            format::float(
                &mut value,
                symbol::NONE,
                input.values.wh_drawn,
                "",
                2,
                true,
                symbol::NONE,
            );
            "USED WATT HOURS"
        }
        stat::BLACKBOX => {
            // C: device ungleich 0 und ungleich BLACKBOX_DEVICE_SERIAL (3)
            if !matches!(totals.log_device, 1 | 2) {
                return None;
            }
            if input.values.log_working == 0 {
                value.push_bytes(b"FAULT");
            } else {
                value.print("%d%%", &[Arg::I(i32::from(totals.log_used_percent))]);
            }
            "BLACKBOX"
        }
        stat::BLACKBOX_NUMBER => {
            if input.values.log_number < 0 {
                return None;
            }
            value.print("%d", &[Arg::I(input.values.log_number)]);
            "BB LOG NUM"
        }
        stat::MAX_G_FORCE => {
            if !input.data.has(sensors::ACC) {
                return None;
            }
            format::float(
                &mut value,
                symbol::NONE,
                stats.max_g_force,
                "",
                1,
                true,
                b'G',
            );
            "MAX G-FORCE"
        }
        stat::MAX_ESC_TEMP => {
            if stats.max_esc_temp_ix > 0 {
                value.print("%d ", &[Arg::I(i32::from(stats.max_esc_temp_ix))]);
            }
            value.print(
                "%d%c",
                &[
                    Arg::I(format::temperature(input, i32::from(stats.max_esc_temp))),
                    Arg::C(format::temperature_symbol(input)),
                ],
            );
            "MAX ESC TEMP"
        }
        stat::MAX_ESC_RPM => {
            value.print("%d", &[Arg::I(stats.max_esc_rpm)]);
            "MAX ESC RPM"
        }
        stat::MIN_LINK_QUALITY => {
            value.print("%d%%", &[Arg::I(i32::from(stats.min_link_quality))]);
            "MIN LINK"
        }
        stat::MAX_FFT => {
            if totals.notch_active == 0 {
                return None;
            }
            if totals.max_fft > 0 {
                value.print("%dHZ", &[Arg::I(totals.max_fft)]);
            } else {
                value.push_bytes(b"THRT<20%");
            }
            "PEAK FFT"
        }
        stat::MIN_RSSI_DBM => {
            value.print("%3d", &[Arg::I(i32::from(stats.min_rssi_dbm))]);
            "MIN RSSI DBM"
        }
        stat::MIN_RSNR => {
            value.print("%3d", &[Arg::I(i32::from(stats.min_rsnr))]);
            "MIN RSNR"
        }
        stat::BEST_3_CONSEC_LAPS => {
            lap_time(&mut value, input.lap.best3);
            "BEST 3 CON"
        }
        stat::BEST_LAP => {
            lap_time(&mut value, input.lap.best_lap);
            "BEST LAP"
        }
        stat::TOTAL_FLIGHTS => {
            // C weist den uint32_t einem int zu
            value.print("%d", &[Arg::I(input.values.total_flights as i32)]);
            "TOTAL FLIGHTS"
        }
        stat::TOTAL_TIME => {
            let minutes = (totals.time_s / 60) as i32;
            value.print("%d:%02dH", &[Arg::I(minutes / 60), Arg::I(minutes % 60)]);
            "TOTAL FLIGHT TIME"
        }
        stat::TOTAL_DIST => {
            // C: METERS_PER_MILE 1609, METERS_PER_KILOMETER 1000
            let (distance, unit) = if input.imperial() {
                (totals.distance_m / 1609, symbol::MILES)
            } else {
                (totals.distance_m / 1000, symbol::KM)
            };
            value.print("%d%c", &[Arg::I(distance as i32), Arg::C(unit)]);
            "TOTAL DISTANCE"
        }
        stat::FULL_THROTTLE_TIME => {
            let seconds = (totals.full_throttle_us / 1_000_000) as i32;
            value.print("%02d:%02d", &[Arg::I(seconds / 60), Arg::I(seconds % 60)]);
            "100% THRT TIME"
        }
        stat::FULL_THROTTLE_COUNTER => {
            value.print("%d", &[Arg::I(totals.full_throttle_count as i32)]);
            "100% THRT COUNT"
        }
        stat::AVG_THROTTLE => {
            value.print("%d", &[Arg::I(i32::from(totals.average_throttle))]);
            "AVG THROTTLE"
        }
        _ => return None,
    };
    Some(Line { label, value })
}
