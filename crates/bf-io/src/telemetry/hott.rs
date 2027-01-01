// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/hott.c

//! Telemetrie für Graupner-Empfänger (HoTT): antwortet auf die Anfragen nach
//! Elektro- und GPS-Modul. Das Öffnen, Teilen und Schliessen der Schnittstelle
//! (`checkHoTTTelemetryState`, `configureHoTTTelemetryPort`,
//! `freeHoTTTelemetryPort`) liegt beim Aufrufer, der nach jedem [`Hott::process`]
//! auch die Richtung der Einzelleitung nach [`Hott::direction`] umstellt.
//!
//! Die Textanzeige (`USE_HOTT_TEXTMODE`) folgt in einer späteren Aufgabe:
//! Anfragen mit 0x7F werden verworfen, die Zeiten bleiben 4000 µs und 3000 µs.

use crate::data::{sensors, state_flag, FlightData};
use bf_config::gen_pg::TelemetryConfig;
use bf_hal_api::serial::Serial;

/// C: `HOTT_MESSAGE_PREPARATION_FREQUENCY_5_HZ` in telemetry/hott.c:99
const HOTT_MESSAGE_PREPARATION_FREQUENCY_5_HZ: u32 = (1000 * 1000) / 5;
/// C: `HOTT_RX_SCHEDULE` in telemetry/hott.c:100 (Textmodus: 5000)
const HOTT_RX_SCHEDULE: u32 = 4000;
/// C: `HOTT_TX_DELAY_US` in telemetry/hott.c:101 (Textmodus: 1000)
const HOTT_TX_DELAY_US: u32 = 3000;
/// C: `MILLISECONDS_IN_A_SECOND` in telemetry/hott.c:102
const MILLISECONDS_IN_A_SECOND: u32 = 1000;

/// C: `HOTT_EAM_OFFSET_HEIGHT` in telemetry/hott.h:46
const HOTT_EAM_OFFSET_HEIGHT: i32 = 500;
/// C: `HOTT_GPS_ALTITUDE_OFFSET` in telemetry/hott.h:51
const HOTT_GPS_ALTITUDE_OFFSET: i32 = 500;

/// C: `HOTT_BINARY_MODE_REQUEST_ID` in telemetry/hott.h:82
const HOTT_BINARY_MODE_REQUEST_ID: u8 = 0x80;
/// C: `HOTT_TELEMETRY_NO_SENSOR_ID` in telemetry/hott.h:87
const HOTT_TELEMETRY_NO_SENSOR_ID: u8 = 0x80;
/// C: `HOTT_TELEMETRY_GPS_SENSOR_ID` in telemetry/hott.h:93
const HOTT_TELEMETRY_GPS_SENSOR_ID: u8 = 0x8A;
/// C: `HOTT_TELEMETRY_EAM_SENSOR_ID` in telemetry/hott.h:102
const HOTT_TELEMETRY_EAM_SENSOR_ID: u8 = 0x8E;
/// C: `HOTT_EAM_SENSOR_TEXT_ID` in telemetry/hott.h:104
const HOTT_EAM_SENSOR_TEXT_ID: u8 = 0xE0;
/// C: `HOTT_GPS_SENSOR_TEXT_ID` in telemetry/hott.h:105
const HOTT_GPS_SENSOR_TEXT_ID: u8 = 0xA0;

/// C: `HOTT_EAM_ALARM1_FLAG_NONE` in telemetry/hott.h:54
const HOTT_EAM_ALARM1_FLAG_NONE: u8 = 0;
/// C: `HOTT_EAM_ALARM1_FLAG_MAH` in telemetry/hott.h:55
const HOTT_EAM_ALARM1_FLAG_MAH: u8 = 1 << 0;
/// C: `HOTT_EAM_ALARM1_FLAG_BATTERY_1` in telemetry/hott.h:56
const HOTT_EAM_ALARM1_FLAG_BATTERY_1: u8 = 1 << 1;

/// C: `BATTERY_WARNING` in sensors/battery.h:104
const BATTERY_WARNING: u8 = 1;
/// C: `BATTERY_CRITICAL` in sensors/battery.h:105
const BATTERY_CRITICAL: u8 = 2;

/// C: `GPS_DEGREES_DIVIDER` in io/gps.h:34
const GPS_DEGREES_DIVIDER: i32 = 10_000_000;
/// C: `GPS_MIN_SAT_COUNT` in io/gps.h:39
const GPS_MIN_SAT_COUNT: u8 = 4;

/// C: `GPS_FIX_CHAR_NONE` in telemetry/hott.c:156
const GPS_FIX_CHAR_NONE: u8 = b'-';
/// C: `GPS_FIX_CHAR_2D` in telemetry/hott.c:157
const GPS_FIX_CHAR_2D: u8 = b'2';
/// C: `GPS_FIX_CHAR_3D` in telemetry/hott.c:158
const GPS_FIX_CHAR_3D: u8 = b'3';

/// Länge der Rahmen EAM und GPS. C: `sizeof(HOTT_EAM_MSG_t)` in telemetry/hott.h:261
const MESSAGE_LEN: usize = 44;
/// C: `HOTT_CRC_SIZE` in telemetry/hott.c:117
const HOTT_CRC_SIZE: u8 = 1;

// Positionen im EAM-Rahmen, 0-basiert. C: `HOTT_EAM_MSG_t` in telemetry/hott.h:261.
// Maßgeblich ist die Reihenfolge der Felder; die Kommentar-Nummern im Header
// zählen ab 1 und sind stellenweise falsch beschriftet.
const EAM_START: usize = 0; // 0x7C
const EAM_SENSOR_ID: usize = 1; // 0x8E
const EAM_WARNING_BEEPS: usize = 2;
const EAM_TEXT_ID: usize = 3; // 0xE0
const EAM_ALARM_INVERS1: usize = 4;
const EAM_BATT1_VOLTAGE_L: usize = 20;
const EAM_ALTITUDE_L: usize = 26;
const EAM_CURRENT_L: usize = 28;
const EAM_MAIN_VOLTAGE_L: usize = 30;
const EAM_BATT_CAP_L: usize = 32;
const EAM_CLIMBRATE_L: usize = 34;
const EAM_CLIMBRATE3S: usize = 36;
const EAM_STOP: usize = 43; // 0x7D

// Positionen im GPS-Rahmen, 0-basiert. C: `HOTT_GPS_MSG_t` in telemetry/hott.h:360
const GPS_START: usize = 0; // 0x7C
const GPS_SENSOR_ID: usize = 1; // 0x8A
const GPS_TEXT_ID: usize = 3; // 0xA0
const GPS_SPEED_L: usize = 7;
const GPS_POS_NS: usize = 9;
const GPS_POS_NS_DM_L: usize = 10;
const GPS_POS_NS_SEC_L: usize = 12;
const GPS_POS_EW: usize = 14;
const GPS_POS_EW_DM_L: usize = 15;
const GPS_POS_EW_SEC_L: usize = 17;
const GPS_HOME_DISTANCE_L: usize = 19;
const GPS_ALTITUDE_L: usize = 21;
const GPS_SATELITES: usize = 26;
const GPS_FIX_CHAR: usize = 27;
const GPS_HOME_DIRECTION: usize = 28;
const GPS_STOP: usize = 43; // 0x7D

/// Welche Nachricht gerade gesendet wird. C: der Zeiger `hottMsg`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Message {
    /// C: `hottEAMMessage`
    Eam,
    /// C: `hottGPSMessage`
    Gps,
}

/// Richtung der Einzelleitung; der Aufrufer stellt die Schnittstelle nach jedem
/// [`Hott::process`] darauf um. C: `hottIsSending` beziehungsweise der Portmodus
/// in `hottConfigurePortForTX`/`hottConfigurePortForRX` (telemetry/hott.c:384/396)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    /// C: `MODE_RX`
    Receive,
    /// C: `MODE_TX`
    Send,
}

/// HoTT-Telemetrie. C: die Statics in telemetry/hott.c
pub struct Hott {
    /// C: `rxSchedule` – der Textmodus stellt später auf 5000 um
    rx_schedule: u32,
    /// C: `txDelayUs` – der Textmodus stellt später auf 1000 um
    tx_delay_us: u32,
    /// C: `lastHoTTRequestCheckAt`
    last_request_check_at: u32,
    /// C: `lastMessagesPreparedAt`
    last_messages_prepared_at: u32,
    /// C: `lastHottAlarmSoundTime` in ms
    last_alarm_sound_time: u32,
    /// C: `hottIsSending`
    is_sending: bool,
    /// C: `hottMsg` – `None` wie NULL
    message: Option<Message>,
    /// C: der Index, auf den `hottMsg` zeigt
    index: u8,
    /// C: `hottMsgRemainingBytesToSendCount`
    remaining: u8,
    /// C: `hottMsgCrc`
    crc: u8,
    /// C: `lookingForRequest` in `hottCheckSerialData`
    looking_for_request: bool,
    /// C: `serialTimer` in `handleHoTTTelemetry`
    serial_timer: u32,
    /// C: `hottEAMMessage`
    eam: [u8; MESSAGE_LEN],
    /// C: `hottGPSMessage`
    gps: [u8; MESSAGE_LEN],
}

impl Default for Hott {
    fn default() -> Self {
        Self::new()
    }
}

impl Hott {
    /// C: src/main/telemetry/hott.c:172 (`initialiseMessages`, mit
    /// `initialiseEAMMessage` :145 und `initialiseGPSMessage` :162)
    pub fn new() -> Self {
        let mut eam = [0; MESSAGE_LEN];
        eam[EAM_START] = 0x7C;
        eam[EAM_SENSOR_ID] = HOTT_TELEMETRY_EAM_SENSOR_ID;
        eam[EAM_TEXT_ID] = HOTT_EAM_SENSOR_TEXT_ID;
        eam[EAM_STOP] = 0x7D;
        let mut gps = [0; MESSAGE_LEN];
        gps[GPS_START] = 0x7C;
        gps[GPS_SENSOR_ID] = HOTT_TELEMETRY_GPS_SENSOR_ID;
        gps[GPS_TEXT_ID] = HOTT_GPS_SENSOR_TEXT_ID;
        gps[GPS_STOP] = 0x7D;
        Self {
            rx_schedule: HOTT_RX_SCHEDULE,
            tx_delay_us: HOTT_TX_DELAY_US,
            last_request_check_at: 0,
            last_messages_prepared_at: 0,
            last_alarm_sound_time: 0,
            is_sending: false,
            message: None,
            index: 0,
            remaining: 0,
            crc: 0,
            looking_for_request: true,
            serial_timer: 0,
            eam,
            gps,
        }
    }

    /// Richtung der Einzelleitung; der Aufrufer stellt die Schnittstelle nach
    /// jedem `process` um. C: `hottIsSending` (telemetry/hott.c:384/396)
    pub fn direction(&self) -> Direction {
        if self.is_sending {
            Direction::Send
        } else {
            Direction::Receive
        }
    }

    /// C: src/main/telemetry/hott.c:680 (`handleHoTTTelemetry`);
    /// `hottTelemetryEnabled` prüft der Aufrufer.
    pub fn process(
        &mut self,
        now_us: u32,
        now_ms: u32,
        d: &FlightData,
        cfg: &TelemetryConfig,
        port: &mut impl Serial,
    ) {
        // C: shouldPrepareHoTTMessages (telemetry/hott.c:652)
        if now_us.wrapping_sub(self.last_messages_prepared_at)
            >= HOTT_MESSAGE_PREPARATION_FREQUENCY_5_HZ
        {
            self.prepare_messages(now_ms, d, cfg);
            self.last_messages_prepared_at = now_us;
        }

        // C: shouldCheckForHoTTRequest (telemetry/hott.c:657)
        if !self.is_sending {
            self.check_serial_data(now_us, d, port);
        }

        if self.message.is_none() {
            return;
        }

        if self.is_sending && now_us.wrapping_sub(self.serial_timer) < self.tx_delay_us {
            return;
        }
        self.send_telemetry_data(port);
        self.serial_timer = now_us;
    }

    /// C: src/main/telemetry/hott.c:452 (`hottPrepareMessages`)
    fn prepare_messages(&mut self, now_ms: u32, d: &FlightData, cfg: &TelemetryConfig) {
        self.prepare_eam(now_ms, d, cfg);
        // USE_GPS
        self.prepare_gps(d);
    }

    /// C: src/main/telemetry/hott.c:314 (`hottPrepareEAMResponse`)
    fn prepare_eam(&mut self, now_ms: u32, d: &FlightData, cfg: &TelemetryConfig) {
        // Reset alarms
        self.eam[EAM_WARNING_BEEPS] = 0;
        self.eam[EAM_ALARM_INVERS1] = 0;

        // C: hottEAMUpdateBattery (telemetry/hott.c:271)
        let volt = d.battery.legacy_voltage();
        put_u16(&mut self.eam, EAM_MAIN_VOLTAGE_L, volt);
        put_u16(&mut self.eam, EAM_BATT1_VOLTAGE_L, volt);
        self.update_alarm_battery_status(now_ms, d, cfg);

        // C: hottEAMUpdateCurrentMeter (telemetry/hott.c:282)
        let amp = d.battery.amperage / 10;
        put_u16(&mut self.eam, EAM_CURRENT_L, amp as u16);

        // C: hottEAMUpdateBatteryDrawnCapacity (telemetry/hott.c:289)
        let mah = d.battery.mah_drawn / 10;
        put_u16(&mut self.eam, EAM_BATT_CAP_L, mah as u16);

        // C: hottEAMUpdateAltitude (telemetry/hott.c:296)
        let altitude = (d.altitude_cm / 100).wrapping_add(HOTT_EAM_OFFSET_HEIGHT) as u16;
        put_u16(&mut self.eam, EAM_ALTITUDE_L, altitude);

        // C: hottEAMUpdateClimbrate (telemetry/hott.c:305), USE_VARIO
        let vario = i32::from(d.vario);
        put_u16(
            &mut self.eam,
            EAM_CLIMBRATE_L,
            30000i32.wrapping_add(vario) as u16,
        );
        self.eam[EAM_CLIMBRATE3S] = 120i32.wrapping_add(vario / 100) as u8;
    }

    /// C: src/main/telemetry/hott.c:252 (`updateAlarmBatteryStatus`, mit
    /// `shouldTriggerBatteryAlarmNow` :247)
    fn update_alarm_battery_status(&mut self, now_ms: u32, d: &FlightData, cfg: &TelemetryConfig) {
        if now_ms.wrapping_sub(self.last_alarm_sound_time)
            < u32::from(cfg.hottAlarmSoundInterval) * MILLISECONDS_IN_A_SECOND
        {
            return;
        }
        self.last_alarm_sound_time = now_ms;
        let voltage_state = d.battery.voltage_state;
        let consumption_state = d.battery.consumption_state;
        if voltage_state == BATTERY_WARNING || voltage_state == BATTERY_CRITICAL {
            self.eam[EAM_WARNING_BEEPS] = 0x10;
            self.eam[EAM_ALARM_INVERS1] = HOTT_EAM_ALARM1_FLAG_BATTERY_1;
        } else if consumption_state == BATTERY_WARNING || consumption_state == BATTERY_CRITICAL {
            self.eam[EAM_WARNING_BEEPS] = 0x16;
            self.eam[EAM_ALARM_INVERS1] = HOTT_EAM_ALARM1_FLAG_MAH;
        } else {
            self.eam[EAM_WARNING_BEEPS] = HOTT_EAM_ALARM1_FLAG_NONE;
            self.eam[EAM_ALARM_INVERS1] = HOTT_EAM_ALARM1_FLAG_NONE;
        }
    }

    /// C: src/main/telemetry/hott.c:211 (`hottPrepareGPSResponse`)
    fn prepare_gps(&mut self, d: &FlightData) {
        self.gps[GPS_SATELITES] = d.gps.num_sat;

        if !d.state(state_flag::GPS_FIX) {
            self.gps[GPS_FIX_CHAR] = GPS_FIX_CHAR_NONE;
            return;
        }

        self.gps[GPS_FIX_CHAR] = if d.gps.num_sat >= GPS_MIN_SAT_COUNT {
            GPS_FIX_CHAR_3D
        } else {
            GPS_FIX_CHAR_2D
        };

        add_gps_coordinates(&mut self.gps, d.gps.lat, d.gps.lon);

        // GPS-Geschwindigkeit kommt in cm/s (aus io/gps.c) und muss in km/h
        // gesendet werden (HoTT-Anforderung)
        let speed = (u32::from(d.gps.ground_speed) * 36 / 1000) as u16;
        put_u16(&mut self.gps, GPS_SPEED_L, speed);

        put_u16(&mut self.gps, GPS_HOME_DISTANCE_L, d.gps.distance_to_home);

        let altitude_m = d.altitude_cm / 100;
        // C: constrain(altitudeM + HOTT_GPS_ALTITUDE_OFFSET, 0, UINT16_MAX)
        let altitude = altitude_m
            .wrapping_add(HOTT_GPS_ALTITUDE_OFFSET)
            .clamp(0, i32::from(u16::MAX)) as u16;
        put_u16(&mut self.gps, GPS_ALTITUDE_L, altitude);

        self.gps[GPS_HOME_DIRECTION] = (i32::from(d.gps.direction_to_home) / 10) as u8;
    }

    /// C: src/main/telemetry/hott.c:580 (`hottCheckSerialData`)
    fn check_serial_data(&mut self, now_us: u32, d: &FlightData, port: &mut impl Serial) {
        // C: uint8_t bytesWaiting = serialRxBytesWaiting(hottPort), auf 8 Bit gekürzt
        let bytes_waiting = port.available() as u8;

        if bytes_waiting <= 1 {
            return;
        }

        if bytes_waiting != 2 {
            flush_rx(port);
            self.looking_for_request = true;
            return;
        }

        if self.looking_for_request {
            self.last_request_check_at = now_us;
            self.looking_for_request = false;
            return;
        }

        // C: enoughTimePassed = currentMicros - lastHoTTRequestCheckAt >= rxSchedule
        if now_us.wrapping_sub(self.last_request_check_at) < self.rx_schedule {
            return;
        }
        self.looking_for_request = true;

        let (Some(request_id), Some(address)) = (port.read(), port.read()) else {
            return;
        };

        /*
         * FIXME aus C: das erste Byte der Anfrage ist nur 0x80 (Binärmodus) oder
         * 0x7F (Textmodus). 0x00 ist ein Lesefehler des hohen Bits und wird als
         * Binärmodus gewertet, weil 0x7F der einzige andere gültige Wert ist.
         */
        if request_id == 0
            || request_id == HOTT_BINARY_MODE_REQUEST_ID
            || address == HOTT_TELEMETRY_NO_SENSOR_ID
        {
            self.process_binary_mode_request(address, d);
        }
        // Anfragen mit 0x7F (Textmodus) werden verworfen; USE_HOTT_TEXTMODE
        // folgt in einer späteren Aufgabe.
    }

    /// C: src/main/telemetry/hott.c:536 (`processBinaryModeRequest`)
    fn process_binary_mode_request(&mut self, address: u8, d: &FlightData) {
        match address {
            // USE_GPS
            HOTT_TELEMETRY_GPS_SENSOR_ID => {
                if d.has(sensors::GPS) {
                    self.send_response(Message::Gps);
                }
            }
            HOTT_TELEMETRY_EAM_SENSOR_ID => self.send_response(Message::Eam),
            _ => {}
        }
    }

    /// C: src/main/telemetry/hott.c:432 (`hottSendResponse`)
    fn send_response(&mut self, message: Message) {
        if self.is_sending {
            return;
        }
        self.message = Some(message);
        self.index = 0;
        self.remaining = MESSAGE_LEN as u8 + HOTT_CRC_SIZE;
    }

    /// C: src/main/telemetry/hott.c:629 (`hottSendTelemetryData`, mit
    /// `hottConfigurePortForTX` :384 und `hottConfigurePortForRX` :396; die
    /// Schnittstelle selbst stellt der Aufrufer nach `direction` um)
    fn send_telemetry_data(&mut self, port: &mut impl Serial) {
        if !self.is_sending {
            // C: hottConfigurePortForTX
            self.is_sending = true;
            self.crc = 0;
            return;
        }

        if self.remaining == 0 {
            // C: hottConfigurePortForRX
            self.message = None;
            self.is_sending = false;
            flush_rx(port);
            return;
        }

        self.remaining -= 1;
        if self.remaining == 0 {
            // Prüfsumme hinterher. C: hottSerialWrite(hottMsgCrc++)
            let crc = self.crc;
            self.crc = self.crc.wrapping_add(1);
            port.write_all(&[crc]);
            return;
        }

        let Some(message) = self.message else {
            return;
        };
        let byte = match message {
            Message::Eam => self.eam.get(self.index as usize).copied().unwrap_or(0),
            Message::Gps => self.gps.get(self.index as usize).copied().unwrap_or(0),
        };
        self.crc = self.crc.wrapping_add(byte);
        port.write_all(&[byte]);
        self.index = self.index.wrapping_add(1);
    }
}

/// C: src/main/telemetry/hott.c:184 (`addGPSCoordinates`).
/// C-FIX(F-045): Grad und Minuten aus dem Betrag der Koordinate; die Kennung
/// Süd/West bleibt wie in C. Für Nord und Ost ist das identisch.
fn add_gps_coordinates(msg: &mut [u8; MESSAGE_LEN], latitude: i32, longitude: i32) {
    let (lat_dm, lat_sec) = deg_min_sec(latitude.wrapping_abs());
    let (lon_dm, lon_sec) = deg_min_sec(longitude.wrapping_abs());
    msg[GPS_POS_NS] = u8::from(latitude < 0);
    put_u16(msg, GPS_POS_NS_DM_L, lat_dm);
    put_u16(msg, GPS_POS_NS_SEC_L, lat_sec);
    msg[GPS_POS_EW] = u8::from(longitude < 0);
    put_u16(msg, GPS_POS_EW_DM_L, lon_dm);
    put_u16(msg, GPS_POS_EW_SEC_L, lon_sec);
}

/// Grad*100+Minuten und Sekunden aus einem Koordinatenbetrag in 10^7 Grad.
/// C: die Rechnung in `addGPSCoordinates` (telemetry/hott.c:184)
fn deg_min_sec(value: i32) -> (u16, u16) {
    let deg = value / GPS_DEGREES_DIVIDER;
    let mut sec = (value - deg * GPS_DEGREES_DIVIDER) * 6;
    let min = sec / 1_000_000;
    sec = (sec % 1_000_000) / 100;
    ((deg * 100 + min) as u16, sec as u16)
}

/// C: src/main/telemetry/hott.c:358 (`flushHottRxBuffer`)
fn flush_rx(port: &mut impl Serial) {
    let mut waiting = port.available();
    while waiting > 0 {
        let _ = port.read();
        waiting -= 1;
    }
}

/// Schreibt die unteren 16 Bit little-endian ab `at`. C: `wert & 0xFF` und
/// `wert >> 8` auf zwei aufeinanderfolgende Bytes.
fn put_u16(buf: &mut [u8; MESSAGE_LEN], at: usize, value: u16) {
    if let Some(slot) = buf.get_mut(at) {
        *slot = value as u8;
    }
    if let Some(slot) = buf.get_mut(at + 1) {
        *slot = (value >> 8) as u8;
    }
}
