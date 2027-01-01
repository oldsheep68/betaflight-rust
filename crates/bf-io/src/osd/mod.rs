// SPDX-License-Identifier: GPL-3.0-or-later
//! Bild über dem Videobild (OSD): gemeinsame Typen aller Elemente.
//!
//! Ein Element schreibt seinen Text in [`Element`]; erst `render` bringt ihn auf den Bildschirm. Alle Werte, die in C
//! aus anderen Modulen kommen, stehen in [`Input`]. Nicht enthalten sind Elemente, die der C-Vergleichsbau nicht hat:
//! Wegpunkte, Karte, Staurohr. Laser-Abstand und Text der seriellen Schnittstelle folgen später.

pub mod attitude;
pub mod format;
pub mod labels;
pub mod link;
pub mod msp_display;
pub mod navigation;
pub mod overlay;
pub mod power;
pub mod prearm;
pub mod render;
pub mod run;
pub mod session;
pub mod stats;
pub mod warnings;

use crate::data::FlightData;
use bf_common::printf::{self, Arg};
use bf_config::gen_pg::{OsdConfig, PilotConfig};

/// Zeichen der OSD-Schrift. C: src/main/drivers/osd_symbols.h
#[rustfmt::skip]
pub mod symbol {
    pub const NONE: u8 = 0x00;
    pub const LOGO_START: u8 = 0xA0;
    pub const END_OF_FONT: u8 = 0xFF;
    pub const BLANK: u8 = 0x20;
    pub const HYPHEN: u8 = 0x2D;
    pub const BBLOG: u8 = 0x10;
    pub const HOMEFLAG: u8 = 0x11;
    pub const ROLL: u8 = 0x14;
    pub const PITCH: u8 = 0x15;
    pub const TEMPERATURE: u8 = 0x7A;
    pub const LAT: u8 = 0x89;
    pub const LON: u8 = 0x98;
    pub const ALTITUDE: u8 = 0x7F;
    pub const TOTAL_DISTANCE: u8 = 0x71;
    pub const OVER_HOME: u8 = 0x05;
    pub const RSSI: u8 = 0x01;
    pub const LINK_QUALITY: u8 = 0x7B;
    pub const THR: u8 = 0x04;
    pub const M: u8 = 0x0C;
    pub const KM: u8 = 0x7D;
    pub const C: u8 = 0x0E;
    pub const FT: u8 = 0x0F;
    pub const MILES: u8 = 0x7E;
    pub const F: u8 = 0x0D;
    pub const HEADING_N: u8 = 0x18;
    pub const HEADING_S: u8 = 0x19;
    pub const HEADING_E: u8 = 0x1A;
    pub const HEADING_W: u8 = 0x1B;
    pub const HEADING_DIVIDED_LINE: u8 = 0x1C;
    pub const HEADING_LINE: u8 = 0x1D;
    pub const AH_CENTER_LINE: u8 = 0x72;
    pub const AH_CENTER: u8 = 0x73;
    pub const AH_CENTER_LINE_RIGHT: u8 = 0x74;
    pub const AH_RIGHT: u8 = 0x02;
    pub const AH_LEFT: u8 = 0x03;
    pub const AH_DECORATION: u8 = 0x13;
    pub const SAT_L: u8 = 0x1E;
    pub const SAT_R: u8 = 0x1F;
    pub const ARROW_SOUTH: u8 = 0x60;
    pub const ARROW_2: u8 = 0x61;
    pub const ARROW_3: u8 = 0x62;
    pub const ARROW_4: u8 = 0x63;
    pub const ARROW_EAST: u8 = 0x64;
    pub const ARROW_6: u8 = 0x65;
    pub const ARROW_7: u8 = 0x66;
    pub const ARROW_8: u8 = 0x67;
    pub const ARROW_NORTH: u8 = 0x68;
    pub const ARROW_10: u8 = 0x69;
    pub const ARROW_11: u8 = 0x6A;
    pub const ARROW_12: u8 = 0x6B;
    pub const ARROW_WEST: u8 = 0x6C;
    pub const ARROW_14: u8 = 0x6D;
    pub const ARROW_15: u8 = 0x6E;
    pub const ARROW_16: u8 = 0x6F;
    pub const ARROW_SMALL_UP: u8 = 0x75;
    pub const ARROW_SMALL_DOWN: u8 = 0x76;
    pub const AH_BAR9_0: u8 = 0x80;
    pub const AH_BAR9_1: u8 = 0x81;
    pub const AH_BAR9_2: u8 = 0x82;
    pub const AH_BAR9_3: u8 = 0x83;
    pub const AH_BAR9_4: u8 = 0x84;
    pub const AH_BAR9_5: u8 = 0x85;
    pub const AH_BAR9_6: u8 = 0x86;
    pub const AH_BAR9_7: u8 = 0x87;
    pub const AH_BAR9_8: u8 = 0x88;
    pub const PB_START: u8 = 0x8A;
    pub const PB_FULL: u8 = 0x8B;
    pub const PB_HALF: u8 = 0x8C;
    pub const PB_EMPTY: u8 = 0x8D;
    pub const PB_END: u8 = 0x8E;
    pub const PB_CLOSE: u8 = 0x8F;
    pub const BATT_FULL: u8 = 0x90;
    pub const BATT_5: u8 = 0x91;
    pub const BATT_4: u8 = 0x92;
    pub const BATT_3: u8 = 0x93;
    pub const BATT_2: u8 = 0x94;
    pub const BATT_1: u8 = 0x95;
    pub const BATT_EMPTY: u8 = 0x96;
    pub const MAIN_BATT: u8 = 0x97;
    pub const VOLT: u8 = 0x06;
    pub const AMP: u8 = 0x9A;
    pub const MAH: u8 = 0x07;
    pub const WATT: u8 = 0x57;
    pub const ON_M: u8 = 0x9B;
    pub const FLY_M: u8 = 0x9C;
    pub const CHECKERED_FLAG: u8 = 0x24;
    pub const PREV_LAP_TIME: u8 = 0x79;
    pub const SPEED: u8 = 0x70;
    pub const KPH: u8 = 0x9E;
    pub const MPH: u8 = 0x9D;
    pub const MPS: u8 = 0x9F;
    pub const FTPS: u8 = 0x99;
    pub const STICK_OVERLAY_SPRITE_HIGH: u8 = 0x08;
    pub const STICK_OVERLAY_SPRITE_MID: u8 = 0x09;
    pub const STICK_OVERLAY_SPRITE_LOW: u8 = 0x0A;
    pub const STICK_OVERLAY_CENTER: u8 = 0x0B;
    pub const STICK_OVERLAY_VERTICAL: u8 = 0x16;
    pub const STICK_OVERLAY_HORIZONTAL: u8 = 0x17;
    pub const GPS_MINUTE: u8 = 0x27;
    pub const GPS_SECOND: u8 = 0x22;
    pub const GPS_DEGREE: u8 = 0x08;
    pub const CURSOR: u8 = 0x03;
}

/// Nummern der Elemente. C: src/main/osd/osd.h (`osd_items_e`)
#[rustfmt::skip]
pub mod item {
    pub const RSSI_VALUE: u8 = 0;
    pub const MAIN_BATT_VOLTAGE: u8 = 1;
    pub const CROSSHAIRS: u8 = 2;
    pub const ARTIFICIAL_HORIZON: u8 = 3;
    pub const HORIZON_SIDEBARS: u8 = 4;
    pub const ITEM_TIMER_1: u8 = 5;
    pub const ITEM_TIMER_2: u8 = 6;
    pub const FLYMODE: u8 = 7;
    pub const CRAFT_NAME: u8 = 8;
    pub const THROTTLE_POS: u8 = 9;
    pub const VTX_CHANNEL: u8 = 10;
    pub const CURRENT_DRAW: u8 = 11;
    pub const MAH_DRAWN: u8 = 12;
    pub const GPS_SPEED: u8 = 13;
    pub const GPS_SATS: u8 = 14;
    pub const ALTITUDE: u8 = 15;
    pub const ROLL_PIDS: u8 = 16;
    pub const PITCH_PIDS: u8 = 17;
    pub const YAW_PIDS: u8 = 18;
    pub const POWER: u8 = 19;
    pub const PIDRATE_PROFILE: u8 = 20;
    pub const WARNINGS: u8 = 21;
    pub const AVG_CELL_VOLTAGE: u8 = 22;
    pub const GPS_LON: u8 = 23;
    pub const GPS_LAT: u8 = 24;
    pub const DEBUG: u8 = 25;
    pub const PITCH_ANGLE: u8 = 26;
    pub const ROLL_ANGLE: u8 = 27;
    pub const MAIN_BATT_USAGE: u8 = 28;
    pub const DISARMED: u8 = 29;
    pub const HOME_DIR: u8 = 30;
    pub const HOME_DIST: u8 = 31;
    pub const NUMERICAL_HEADING: u8 = 32;
    pub const NUMERICAL_VARIO: u8 = 33;
    pub const COMPASS_BAR: u8 = 34;
    pub const ESC_TMP: u8 = 35;
    pub const ESC_RPM: u8 = 36;
    pub const REMAINING_TIME_ESTIMATE: u8 = 37;
    pub const RTC_DATETIME: u8 = 38;
    pub const ADJUSTMENT_RANGE: u8 = 39;
    pub const CORE_TEMPERATURE: u8 = 40;
    pub const ANTI_GRAVITY: u8 = 41;
    pub const G_FORCE: u8 = 42;
    pub const MOTOR_DIAG: u8 = 43;
    pub const LOG_STATUS: u8 = 44;
    pub const FLIP_ARROW: u8 = 45;
    pub const LINK_QUALITY: u8 = 46;
    pub const FLIGHT_DIST: u8 = 47;
    pub const STICK_OVERLAY_LEFT: u8 = 48;
    pub const STICK_OVERLAY_RIGHT: u8 = 49;
    pub const PILOT_NAME: u8 = 50;
    pub const ESC_RPM_FREQ: u8 = 51;
    pub const RATE_PROFILE_NAME: u8 = 52;
    pub const PID_PROFILE_NAME: u8 = 53;
    pub const PROFILE_NAME: u8 = 54;
    pub const RSSI_DBM_VALUE: u8 = 55;
    pub const RC_CHANNELS: u8 = 56;
    pub const CAMERA_FRAME: u8 = 57;
    pub const EFFICIENCY: u8 = 58;
    pub const TOTAL_FLIGHTS: u8 = 59;
    pub const UP_DOWN_REFERENCE: u8 = 60;
    pub const TX_UPLINK_POWER: u8 = 61;
    pub const WATT_HOURS_DRAWN: u8 = 62;
    pub const AUX_VALUE: u8 = 63;
    pub const READY_MODE: u8 = 64;
    pub const RSNR_VALUE: u8 = 65;
    pub const SYS_GOGGLE_VOLTAGE: u8 = 66;
    pub const SYS_VTX_VOLTAGE: u8 = 67;
    pub const SYS_BITRATE: u8 = 68;
    pub const SYS_DELAY: u8 = 69;
    pub const SYS_DISTANCE: u8 = 70;
    pub const SYS_LQ: u8 = 71;
    pub const SYS_GOGGLE_DVR: u8 = 72;
    pub const SYS_VTX_DVR: u8 = 73;
    pub const SYS_WARNINGS: u8 = 74;
    pub const SYS_VTX_TEMP: u8 = 75;
    pub const SYS_FAN_SPEED: u8 = 76;
    pub const GPS_LAP_TIME_CURRENT: u8 = 77;
    pub const GPS_LAP_TIME_PREVIOUS: u8 = 78;
    pub const GPS_LAP_TIME_BEST3: u8 = 79;
    pub const DEBUG2: u8 = 80;
    pub const CUSTOM_MSG0: u8 = 81;
    pub const CUSTOM_MSG1: u8 = 82;
    pub const CUSTOM_MSG2: u8 = 83;
    pub const CUSTOM_MSG3: u8 = 84;
    pub const LIDAR_DIST: u8 = 85;
    pub const CUSTOM_SERIAL_TEXT: u8 = 86;
    pub const BATTERY_PROFILE_NAME: u8 = 87;
    pub const POS_HOLD_READY: u8 = 88;
    pub const COUNT: usize = 89;
}

/// Bits in `enabledWarnings`. C: `osdWarningsFlags_e`
#[rustfmt::skip]
pub mod warning {
    pub const ARMING_DISABLE: u32 = 1 << 0;
    pub const BATTERY_NOT_FULL: u32 = 1 << 1;
    pub const BATTERY_WARNING: u32 = 1 << 2;
    pub const BATTERY_CRITICAL: u32 = 1 << 3;
    pub const VISUAL_BEEPER: u32 = 1 << 4;
    pub const CRASHFLIP: u32 = 1 << 5;
    pub const ESC_FAIL: u32 = 1 << 6;
    pub const CORE_TEMPERATURE: u32 = 1 << 7;
    pub const FAIL_SAFE: u32 = 1 << 8;
    pub const LAUNCH_CONTROL: u32 = 1 << 9;
    pub const GPS_RESCUE_UNAVAILABLE: u32 = 1 << 10;
    pub const GPS_RESCUE_FAILING: u32 = 1 << 11;
    pub const RSSI: u32 = 1 << 12;
    pub const LINK_QUALITY: u32 = 1 << 13;
    pub const RSSI_DBM: u32 = 1 << 14;
    pub const OVER_CAP: u32 = 1 << 15;
    pub const RSNR: u32 = 1 << 16;
    pub const LOAD: u32 = 1 << 17;
    pub const POSHOLD_FAILED: u32 = 1 << 18;
    pub const AUTOPILOT_ABORT: u32 = 1 << 19;
}

/// Werte der Statistik nach dem Flug, Bits in `enabled_stats`. C: `osd_stats_e`
#[rustfmt::skip]
pub mod stat {
    pub const RTC_DATE_TIME: u8 = 0;
    pub const TIMER_1: u8 = 1;
    pub const TIMER_2: u8 = 2;
    pub const MAX_SPEED: u8 = 3;
    pub const MAX_DISTANCE: u8 = 4;
    pub const MIN_BATTERY: u8 = 5;
    pub const END_BATTERY: u8 = 6;
    pub const BATTERY: u8 = 7;
    pub const MIN_RSSI: u8 = 8;
    pub const MAX_CURRENT: u8 = 9;
    pub const USED_MAH: u8 = 10;
    pub const MAX_ALTITUDE: u8 = 11;
    pub const BLACKBOX: u8 = 12;
    pub const BLACKBOX_NUMBER: u8 = 13;
    pub const MAX_G_FORCE: u8 = 14;
    pub const MAX_ESC_TEMP: u8 = 15;
    pub const MAX_ESC_RPM: u8 = 16;
    pub const MIN_LINK_QUALITY: u8 = 17;
    pub const FLIGHT_DISTANCE: u8 = 18;
    pub const MAX_FFT: u8 = 19;
    pub const TOTAL_FLIGHTS: u8 = 20;
    pub const TOTAL_TIME: u8 = 21;
    pub const TOTAL_DIST: u8 = 22;
    pub const MIN_RSSI_DBM: u8 = 23;
    pub const WATT_HOURS_DRAWN: u8 = 24;
    pub const MIN_RSNR: u8 = 25;
    pub const BEST_3_CONSEC_LAPS: u8 = 26;
    pub const BEST_LAP: u8 = 27;
    pub const FULL_THROTTLE_TIME: u8 = 28;
    pub const FULL_THROTTLE_COUNTER: u8 = 29;
    pub const AVG_THROTTLE: u8 = 30;
    pub const COUNT: usize = 31;

    /// Reihenfolge auf dem Bildschirm. C: src/main/osd/osd.c:196 (`osdStatsDisplayOrder`)
    pub const ORDER: [u8; COUNT] = [
        RTC_DATE_TIME, TIMER_1, TIMER_2, MAX_ALTITUDE, MAX_SPEED, MAX_DISTANCE, FLIGHT_DISTANCE, MIN_BATTERY,
        END_BATTERY, BATTERY, MIN_RSSI, MAX_CURRENT, USED_MAH, BLACKBOX, BLACKBOX_NUMBER, MAX_G_FORCE,
        MAX_ESC_TEMP, MAX_ESC_RPM, MIN_LINK_QUALITY, MAX_FFT, MIN_RSSI_DBM, MIN_RSNR, TOTAL_FLIGHTS, TOTAL_TIME,
        TOTAL_DIST, WATT_HOURS_DRAWN, BEST_3_CONSEC_LAPS, BEST_LAP, FULL_THROTTLE_TIME, FULL_THROTTLE_COUNTER,
        AVG_THROTTLE,
    ];
}

/// C: `displayPortSeverity_e`
pub mod severity {
    pub const NORMAL: u8 = 0;
    pub const INFO: u8 = 1;
    pub const WARNING: u8 = 2;
    pub const CRITICAL: u8 = 3;
}

/// Text eines Elements, höchstens [`Text::MAX`] Zeichen; was darüber hinausgeht, entfällt.
/// C: `elementBuff`, dort 32 Bytes mit abschliessender 0
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Text {
    buf: [u8; Text::MAX],
    len: u8,
}

impl Text {
    pub const MAX: usize = 31;

    pub const fn new() -> Self {
        Self {
            buf: [0; Self::MAX],
            len: 0,
        }
    }
    pub fn as_bytes(&self) -> &[u8] {
        self.buf.get(..self.len.into()).unwrap_or(&[])
    }
    pub fn len(&self) -> usize {
        self.len.into()
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn clear(&mut self) {
        self.len = 0;
    }
    /// Hängt ein Zeichen an; wie in C beendet 0 den Text und wird nicht gespeichert.
    pub fn push(&mut self, c: u8) {
        if let Some(b) = self.buf.get_mut(usize::from(self.len)) {
            if c != 0 {
                *b = c;
                self.len += 1;
            }
        }
    }
    /// Hängt die Bytes bis zur ersten 0 an.
    pub fn push_bytes(&mut self, s: &[u8]) {
        for c in s.iter().take_while(|c| **c != 0) {
            self.push(*c);
        }
    }
    /// Wie [`Text::push_bytes`], in Grossbuchstaben. C: src/main/osd/osd_elements.c:985 (`toUpperCase`)
    pub fn push_upper(&mut self, s: &[u8]) {
        for c in s.iter().take_while(|c| **c != 0) {
            self.push(c.to_ascii_uppercase());
        }
    }
    /// Hängt formatierten Text an. C: `tfp_sprintf`
    pub fn print(&mut self, fmt: &str, args: &[Arg]) {
        printf::format(&mut |c| self.push(c), fmt, args);
    }
}

impl Default for Text {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for Text {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "\"{}\"", self.as_bytes().escape_ascii())
    }
}

/// Zeichen, das ein Element direkt an eine Stelle des Bildschirms setzt
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub x: u8,
    pub y: u8,
    pub c: u8,
}

/// Bildschirm, auf den gezeichnet wird
pub trait Screen {
    /// Schreibt ab Spalte `x`, Zeile `y`; was über den Rand geht, entfällt. `attr` ist die Stufe aus
    /// [`severity`], dazu 0x80 für Blinken. C: `displayWrite`, `displayWriteChar`
    fn write(&mut self, x: u8, y: u8, attr: u8, text: &[u8]);
    /// Das Gerät zeichnet sein Element `system` (0..10) selbst. C: `displaySys`
    fn system(&mut self, x: u8, y: u8, system: u8);
    /// Das Gerät blinkt selbst. C: `useDeviceBlink`
    fn device_blink(&self) -> bool;
}

/// Gerät hinter dem Bildschirm. C: `displayPort_t`
pub trait Display: Screen {
    /// Spalten, Zeilen
    fn size(&self) -> (u8, u8);
    /// `wait`: auf das Ende warten. C: `displayClearScreen` mit `DISPLAY_CLEAR_WAIT` oder `…_NONE`
    fn clear(&mut self, wait: bool);
    /// C: `displayBeginTransaction(DISPLAY_TRANSACTION_OPT_RESET_DRAWING)`
    fn begin(&mut self);
    /// C: `displayCommitTransaction`
    fn commit(&mut self);
    /// C: `displayRedraw`
    fn redraw(&mut self);
    /// Überträgt das nächste Stück; `true`: noch nicht fertig. C: `displayDrawScreen`
    fn draw(&mut self) -> bool;
    /// C: `displayIsTransferInProgress`
    fn busy(&self) -> bool;
    /// C: `displayCheckReady`
    fn ready(&mut self) -> bool;
    /// `true`: Das Gerät musste etwas Ausserordentliches tun. C: `displayHeartbeat`
    fn heartbeat(&mut self) -> bool;
    /// Ein Menü hat den Bildschirm übernommen. C: `displayIsGrabbed`
    fn grabbed(&self) -> bool;
    /// Das Gerät zeichnet das Logo selbst; `false`: nicht möglich. C: `displayWriteLogo`
    fn logo(&mut self) -> bool {
        false
    }
}

/// Ein Element während des Zeichnens. C: `osdElementParms_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Element {
    /// Nummer aus [`item`]
    pub item: u8,
    /// Darstellung 0..3. C: `OSD_ELEMENT_TYPE_1`…`4`
    pub kind: u8,
    /// Lage aus der Konfiguration
    pub x: u8,
    pub y: u8,
    /// Versatz des Textes. C: `elemOffsetX`, `elemOffsetY`; negative Werte laufen wie dort über
    pub dx: u8,
    pub dy: u8,
    pub text: Text,
    /// `false`: Der Text wird nicht ausgegeben. C: `drawElement`
    pub draw: bool,
    /// `false`: Das Element ist nicht fertig und wird noch einmal aufgerufen. C: `rendered`
    pub rendered: bool,
    /// [`severity`]
    pub attr: u8,
    /// Blinken ein- oder ausschalten. C: `SET_BLINK`, `CLR_BLINK`
    pub blink: Option<bool>,
    /// Direkt gesetzte Zeichen. C: `osdDisplayWriteChar`
    pub cells: [Option<Cell>; 2],
}

impl Element {
    pub fn new(item: u8, kind: u8, x: u8, y: u8) -> Self {
        Self {
            item,
            kind,
            x,
            y,
            dx: 0,
            dy: 0,
            text: Text::new(),
            draw: true,
            rendered: true,
            attr: severity::NORMAL,
            blink: None,
            cells: [None; 2],
        }
    }
}

/// DShot-Telemetrie eines Reglers. C: `dshotRpm`, `getDshotSensorData`, `dshotTelemetryState`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DshotValues {
    /// Wellendrehzahl je Minute, gefiltert. C: `getDshotRpm`
    pub rpm: f32,
    /// A
    pub current: i32,
    /// 100 elektrische Umdrehungen je Minute, Rohwert
    pub erpm: i16,
    /// °C, gültig mit `has_temperature`
    pub temperature: u8,
    /// 0 oder 1: Drehzahl kommt an. C: Rückgabe von `getDshotSensorData`
    pub active: u8,
    /// 0 oder 1
    pub has_temperature: u8,
    pub _pad: [u8; 3],
}

/// Ortszeit. C: `dateTime_t` nach `dateTimeUTCToLocal`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    /// 0: Die Uhr ist nicht gestellt
    pub valid: u8,
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub _pad: u8,
}

/// Werte, die nicht in [`FlightData`] stehen. Wahrheitswerte sind 0 oder 1, Namen enden mit 0.
/// Der Aufbau entspricht `bfOsdValues_t` in `bf-oracle-fc/shim/osd.c`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Values {
    /// C: `micros()`
    pub now_us: u32,
    /// C: `osdFlyTime`, `osdLaunchTime`, `stats.armed_time`
    pub fly_time_us: u32,
    pub launch_time_us: u32,
    pub armed_time_us: u32,
    /// C: `GPS_distanceFlownInCm`
    pub distance_flown_cm: u32,
    /// C: `statsConfig()->stats_total_flights`
    pub total_flights: u32,
    /// C: `getAdjustmentsRangeValue`
    pub adjustment_value: i32,
    /// Negativ: unbekannt. C: `blackboxGetLogNumber`
    pub log_number: i32,
    /// C: `getLastDshotBeaconCommandTimeUs`
    pub beacon_time_us: u32,
    /// C: `osdGForce`
    pub g_force: f32,
    /// C: `getWhDrawn`
    pub wh_drawn: f32,
    /// Oben, in Achsen des Kopters. C: `rMat.m[NWU_U]`
    pub earth_up: [f32; 3],
    /// C: `motor[]`, `getMotorOutputLow`, `getMotorOutputHigh`, `mixerRuntime.disarmMotorOutput`
    pub motor: [f32; 8],
    pub motor_low: f32,
    pub motor_high: f32,
    pub motor_disarmed: f32,
    pub dshot: [DshotValues; 8],
    /// C: `debug[]`
    pub debug: [i16; 8],
    /// C: `getRssiDbm`, `getRsnr`
    pub rssi_dbm: i16,
    pub rsnr: i16,
    /// °C. C: `getCoreTemperatureCelsius`
    pub core_temperature: i16,
    /// C: `accelerometerConfig()->accelerometerTrims.raw[FD_PITCH]`
    pub pitch_trim: i16,
    /// C: `osdAuxValue`
    pub aux_value: u16,
    /// C: `rxGetLinkQuality`, `rxGetLinkQualityPercent`, `rxGetUplinkTxPwrMw`
    pub link_quality: u16,
    pub link_quality_percent: u16,
    pub uplink_mw: u16,
    /// 0,01 V. C: `currentBatteryProfile->vbatfullcellvoltage`
    pub vbat_full_cell: u16,
    /// C: `getActiveAntenna`
    pub antenna: i8,
    /// C: `calculateThrottlePercent`
    pub throttle_percent: i8,
    /// 0 keine, 1 CRSF, 2 Ghost, 3 MAVLink. C: `linkQualitySource`
    pub link_source: u8,
    /// C: `rxGetRfMode`
    pub rf_mode: u8,
    /// Ab 1. C: `getCurrentOsdProfileIndex`
    pub osd_profile: u8,
    /// Ab 0. C: `getCurrentPidProfileIndex` und so weiter
    pub pid_profile: u8,
    pub rate_profile: u8,
    pub battery_profile: u8,
    /// C: `useDshotTelemetry`
    pub dshot_enabled: u8,
    /// C: `areMotorsRunning`
    pub motors_running: u8,
    /// C: `pidOsdAntiGravityActive`
    pub anti_gravity: u8,
    /// C: `isCrashFlipModeActive`
    pub crash_flip: u8,
    /// C: `isUpright`
    pub upright: u8,
    /// Grad. C: `imuConfig()->small_angle`
    pub small_angle: u8,
    /// C: `posHoldReady`
    pub pos_hold_ready: u8,
    /// C: `gpsIsHealthy`
    pub gps_healthy: u8,
    /// C: `gpsRescueIsConfigured`, `gpsRescueIsAvailable`, `gpsRescueIsHeadingOK`, `gpsRescueIsOK`
    pub rescue_configured: u8,
    pub rescue_available: u8,
    pub rescue_heading_ok: u8,
    pub rescue_ok: u8,
    /// C: `gpsRescueConfig()->minSats`
    pub min_sats: u8,
    /// C: `gpsConfig()->gps_use_3d_speed`
    pub use_3d_speed: u8,
    /// C: `isLaunchControlActive`
    pub launch_control: u8,
    /// C: `currentPidProfile->launchControlThrottlePercent`
    pub launch_throttle: u8,
    /// C: `isTryingToArm`
    pub trying_to_arm: u8,
    /// C: `hasUsedMAh`
    pub used_mah: u8,
    /// C: `osdGetVisualBeeperState`
    pub visual_beeper: u8,
    /// C: `isBlackboxDeviceWorking`, `isBlackboxDeviceFull`
    pub log_working: u8,
    pub log_full: u8,
    /// C: `pidChirpIsFinished`, `pidChirpSeriesIsFinished`, `pidChirpGetRepeatTotal`, `pidChirpGetRepeatCurrent`
    pub chirp_finished: u8,
    pub chirp_series_finished: u8,
    pub chirp_repeat: u8,
    pub chirp_current: u8,
    /// 0..2. C: `pidChirpGetChirpAxis`
    pub chirp_axis: u8,
    /// C: `currentPidProfile->profileName` und so weiter; leer, wenn kein Name vergeben ist
    pub pid_name: [u8; 9],
    pub rate_name: [u8; 9],
    pub battery_name: [u8; 9],
    /// Leer: keine laufende Verstellung. C: `getAdjustmentsRangeName`
    pub adjustment_name: [u8; 28],
    pub clock: Clock,
}

/// Werte, die nur die Statistik nach dem Flug braucht; Aufbau wie `bfOsdTotals_t` in `shim/osd.c`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    /// C: `statsConfig()->stats_total_time_s`, `stats_total_dist_m`
    pub time_s: u32,
    pub distance_m: u32,
    /// C: `RcStatsGetFullThrottleTimeUs`, `RcStatsGetFullThrottleCounter`
    pub full_throttle_us: u32,
    pub full_throttle_count: u32,
    /// Hz. C: `getMaxFFT`
    pub max_fft: i32,
    /// C: `getDshotRpmAverage`
    pub dshot_rpm: f32,
    /// g. C: `acc.accMagnitude`
    pub acc_magnitude: f32,
    /// °C seit dem Einschalten. C: `dshotTelemetryState.motorState[].maxTemp`
    pub esc_max_temp: [u8; 8],
    /// 0 oder 1. C: `isDynNotchActive`
    pub notch_active: u8,
    /// C: `RcStatsGetAverageThrottle`
    pub average_throttle: i8,
    /// 0 keiner, 1 Flash, 2 SD-Karte, 3 seriell. C: `blackboxConfig()->device`
    pub log_device: u8,
    /// Belegter Speicher in Prozent. C: `osdGetBlackboxStatusString`
    pub log_used_percent: u8,
}

/// Rundenzeiten. C: `gpsLapTimerData`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LapTimer {
    pub running: bool,
    /// ms, wie `gpsSol.time`
    pub time_of_last_lap: u32,
    pub previous_lap: u32,
    pub best_lap: u32,
    pub best3: u32,
    /// Richtung und Entfernung zum Ziel: 0,01 Grad, cm
    pub dir_to_point: i32,
    pub dist_to_point_cm: u32,
}

/// Anzeigewerte des Videosenders, bereits aus der Tabelle gelesen. C: Kopf von `osdElementVtxChannel`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VtxText<'a> {
    pub band_letter: u8,
    pub channel: &'a [u8],
    pub power: &'a [u8],
    pub pit_mode: bool,
    pub locked: bool,
}

/// P, I, D, D-Maximum, F je Achse. C: `currentPidProfile`
pub type PidRow = [u16; 5];

/// Alles, was die Elemente lesen
pub struct Input<'a> {
    pub data: &'a FlightData,
    pub cfg: &'a OsdConfig,
    pub pilot: &'a PilotConfig,
    pub values: &'a Values,
    pub lap: LapTimer,
    pub vtx: VtxText<'a>,
    /// Roll, Pitch, Yaw
    pub pid: [PidRow; 3],
}

impl Input<'_> {
    /// Das Einheitensystem ist britisch-amerikanisch. C: `osdConfig()->units == UNIT_IMPERIAL`
    pub fn imperial(&self) -> bool {
        self.cfg.units == 0
    }

    /// Meilen je Stunde statt km/h. C: `UNIT_IMPERIAL` oder `UNIT_BRITISH`
    pub fn miles_per_hour(&self) -> bool {
        matches!(self.cfg.units, 0 | 2)
    }

    /// mAh, ab denen gewarnt wird; 0 = nie. C: src/main/osd/osd.c:156 (`osdGetCapacityAlarm`)
    pub fn capacity_alarm(&self) -> u16 {
        if self.data.battery.capacity > 0 {
            self.data.battery.capacity
        } else {
            self.cfg.cap_alarm
        }
    }

    /// 0..100. C: `getRssiPercent`
    pub fn rssi_percent(&self) -> u8 {
        (f32::from(self.data.rssi) * (100.0 / 1023.0)) as u8
    }

    /// Eine Warnung aus [`warning`] ist eingeschaltet. C: `osdWarnGetState`
    pub fn warns(&self, warning: u32) -> bool {
        self.cfg.enabledWarnings & warning != 0
    }

    /// C: `rcGetChannel`, -1..1
    pub fn channel(&self, channel: u8) -> f32 {
        self.data
            .rc_data
            .get(usize::from(channel))
            .copied()
            .unwrap_or(0.0)
    }
}
