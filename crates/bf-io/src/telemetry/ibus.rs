// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/ibus_shared.c und src/main/telemetry/ibus.c

//! Telemetrie für FlySky-Empfänger (IBUS): antwortet auf die Abfrage
//! einzelner Sensoren. Das Öffnen, Teilen und Schliessen der Schnittstelle
//! (`checkIbusTelemetryState`, `configureIbusTelemetryPort`,
//! `freeIbusTelemetryPort`) sowie die Prüfung von `ibusTelemetryEnabled`
//! liegen beim Aufrufer; eingeschaltet sind GPS, MAG, BARO, ACC, VARIO,
//! ESC_SENSOR_TELEMETRY, BATTERY_CONTINUE und USE_TELEMETRY_IBUS_EXTENDED.
//!
//! C-Fund (F-072): `calculateChecksum` bestimmt die
//! Länge aus dem ersten Byte des Rahmens. Bei den Vier-Byte-Empfangsfenstern
//! in [`Ibus::process`] liegt die angeforderte Länge fast immer ausserhalb
//! des Puffers, und C liest benachbarten Speicher mit (abhängig von
//! Speicherlayout und ASLR). Rust wertet solche Fenster als ungültig; ein
//! bytegleicher Vergleich ist dort prinzipiell nicht möglich.

use crate::data::{flight_mode, sensors, state_flag, FlightData};
use bf_config::gen_pg::TelemetryConfig;
use bf_config::validate_rx::FEATURE_MOTOR_STOP;
use bf_hal_api::serial::Serial;

/// C: `IBUS_CHECKSUM_SIZE` in telemetry/ibus_shared.h:30
const IBUS_CHECKSUM_SIZE: u8 = 2;
/// C: `IBUS_TEMPERATURE_OFFSET` in telemetry/ibus_shared.c:57
const IBUS_TEMPERATURE_OFFSET: u16 = 400;
/// C: `INVALID_IBUS_ADDRESS` in telemetry/ibus_shared.c:58
const INVALID_IBUS_ADDRESS: u8 = 0;
/// C: `IBUS_BUFFSIZE` in telemetry/ibus_shared.c:59
const IBUS_BUFFSIZE: usize = 33;
/// C: `IBUS_HEADER_FOOTER_SIZE` in telemetry/ibus_shared.c:60
const IBUS_HEADER_FOOTER_SIZE: u8 = 4;
/// C: `IBUS_2BYTE_SESNSOR` in telemetry/ibus_shared.c:61
const IBUS_2BYTE_SESNSOR: u8 = 2;
/// C: `IBUS_4BYTE_SESNSOR` in telemetry/ibus_shared.c:62
const IBUS_4BYTE_SESNSOR: u8 = 4;
/// C: `IBUS_RX_BUF_LEN` in telemetry/ibus.c:80 (`IBUS_MAX_RX_LEN` = 4)
const IBUS_RX_BUF_LEN: usize = 4;

// C: `ibusCommand_e` in telemetry/ibus_shared.c:70
const IBUS_COMMAND_DISCOVER_SENSOR: u8 = 0x80;
const IBUS_COMMAND_SENSOR_TYPE: u8 = 0x90;
const IBUS_COMMAND_MEASUREMENT: u8 = 0xA0;

// C: `ibusSensorType_e` in telemetry/ibus_shared.h:34
const IBUS_SENSOR_TYPE_NONE: u8 = 0x00;
const IBUS_SENSOR_TYPE_TEMPERATURE: u8 = 0x01;
const IBUS_SENSOR_TYPE_RPM_FLYSKY: u8 = 0x02;
const IBUS_SENSOR_TYPE_EXTERNAL_VOLTAGE: u8 = 0x03;
const IBUS_SENSOR_TYPE_CELL: u8 = 0x04;
const IBUS_SENSOR_TYPE_BAT_CURR: u8 = 0x05;
const IBUS_SENSOR_TYPE_FUEL: u8 = 0x06;
const IBUS_SENSOR_TYPE_RPM: u8 = 0x07;
const IBUS_SENSOR_TYPE_CMP_HEAD: u8 = 0x08;
const IBUS_SENSOR_TYPE_CLIMB_RATE: u8 = 0x09;
const IBUS_SENSOR_TYPE_COG: u8 = 0x0a;
const IBUS_SENSOR_TYPE_GPS_STATUS: u8 = 0x0b;
const IBUS_SENSOR_TYPE_ACC_X: u8 = 0x0c;
const IBUS_SENSOR_TYPE_ACC_Y: u8 = 0x0d;
const IBUS_SENSOR_TYPE_ACC_Z: u8 = 0x0e;
const IBUS_SENSOR_TYPE_ROLL: u8 = 0x0f;
const IBUS_SENSOR_TYPE_PITCH: u8 = 0x10;
const IBUS_SENSOR_TYPE_YAW: u8 = 0x11;
const IBUS_SENSOR_TYPE_VERTICAL_SPEED: u8 = 0x12;
const IBUS_SENSOR_TYPE_GROUND_SPEED: u8 = 0x13;
const IBUS_SENSOR_TYPE_GPS_DIST: u8 = 0x14;
const IBUS_SENSOR_TYPE_ARMED: u8 = 0x15;
const IBUS_SENSOR_TYPE_FLIGHT_MODE: u8 = 0x16;
const IBUS_SENSOR_TYPE_PRES: u8 = 0x41;
const IBUS_SENSOR_TYPE_ODO1: u8 = 0x7c;
const IBUS_SENSOR_TYPE_ODO2: u8 = 0x7d;
const IBUS_SENSOR_TYPE_SPE: u8 = 0x7e;
const IBUS_SENSOR_TYPE_GPS_LAT: u8 = 0x80;
const IBUS_SENSOR_TYPE_GPS_LON: u8 = 0x81;
const IBUS_SENSOR_TYPE_GPS_ALT: u8 = 0x82;
const IBUS_SENSOR_TYPE_ALT: u8 = 0x83;
const IBUS_SENSOR_TYPE_ALT_MAX: u8 = 0x84;
const IBUS_SENSOR_TYPE_GPS_FULL: u8 = 0xfd;
const IBUS_SENSOR_TYPE_VOLT_FULL: u8 = 0xf0;
const IBUS_SENSOR_TYPE_ACC_FULL: u8 = 0xef;

/// C: `GPS_MIN_SAT_COUNT` in io/gps.h:39
const GPS_MIN_SAT_COUNT: u8 = 4;
/// C: `THROTTLE` in fc/rc_controls.h:33 (`rc_alias_e`)
const THROTTLE: usize = 3;

/// C: `GPS_IDS` in telemetry/ibus_shared.c:76 (USE_GPS)
const GPS_IDS: [u8; 10] = [
    IBUS_SENSOR_TYPE_GPS_STATUS,
    IBUS_SENSOR_TYPE_SPE,
    IBUS_SENSOR_TYPE_GPS_LAT,
    IBUS_SENSOR_TYPE_GPS_LON,
    IBUS_SENSOR_TYPE_GPS_ALT,
    IBUS_SENSOR_TYPE_GROUND_SPEED,
    IBUS_SENSOR_TYPE_ODO1,
    IBUS_SENSOR_TYPE_ODO2,
    IBUS_SENSOR_TYPE_GPS_DIST,
    IBUS_SENSOR_TYPE_COG,
];

// C: `FULL_GPS_IDS`, `FULL_VOLT_IDS`, `FULL_ACC_IDS` in telemetry/ibus_shared.c:86-108
// (USE_TELEMETRY_IBUS_EXTENDED)
const FULL_GPS_IDS: [u8; 4] = [
    IBUS_SENSOR_TYPE_GPS_STATUS,
    IBUS_SENSOR_TYPE_GPS_LAT,
    IBUS_SENSOR_TYPE_GPS_LON,
    IBUS_SENSOR_TYPE_GPS_ALT,
];
const FULL_VOLT_IDS: [u8; 5] = [
    IBUS_SENSOR_TYPE_EXTERNAL_VOLTAGE,
    IBUS_SENSOR_TYPE_CELL,
    IBUS_SENSOR_TYPE_BAT_CURR,
    IBUS_SENSOR_TYPE_FUEL,
    IBUS_SENSOR_TYPE_RPM,
];
const FULL_ACC_IDS: [u8; 6] = [
    IBUS_SENSOR_TYPE_ACC_X,
    IBUS_SENSOR_TYPE_ACC_Y,
    IBUS_SENSOR_TYPE_ACC_Z,
    IBUS_SENSOR_TYPE_ROLL,
    IBUS_SENSOR_TYPE_PITCH,
    IBUS_SENSOR_TYPE_YAW,
];

/// IBUS-Telemetrie. C: die Statics in telemetry/ibus_shared.c:127-129 und
/// telemetry/ibus.c:85-90
pub struct Ibus {
    /// C: `ibusBaseAddress`, Startwert `INVALID_IBUS_ADDRESS`
    base_address: u8,
    /// C: `sendBuffer[IBUS_BUFFSIZE]`
    send_buffer: [u8; IBUS_BUFFSIZE],
    /// C: `ibusReceiveBuffer[IBUS_RX_BUF_LEN]`
    receive_buffer: [u8; IBUS_RX_BUF_LEN],
    /// C: `outboundBytesToIgnoreOnRxCount` – die Leitung ist halbduplex,
    /// das eigene Echo wird überlesen
    outbound_bytes_to_ignore: u8,
    /// Der Chip empfängt im Eindrahtbetrieb, was er selbst sendet.
    /// `false` beim AT32F435 (am Board gemessen, `hil/io_check.py`).
    echo: bool,
}

impl Default for Ibus {
    fn default() -> Self {
        Self::new()
    }
}

impl Ibus {
    /// C: `initSharedIbusTelemetry` (telemetry/ibus_shared.c:486) und die
    /// Startwerte der Statics in telemetry/ibus.c:85-90
    pub fn new() -> Self {
        Self {
            base_address: INVALID_IBUS_ADDRESS,
            send_buffer: [0; IBUS_BUFFSIZE],
            receive_buffer: [0; IBUS_RX_BUF_LEN],
            outbound_bytes_to_ignore: 0,
            echo: true,
        }
    }

    /// Für Chips ohne eigenes Echo im Eindrahtbetrieb (AT32F435).
    ///
    /// C-FIX(F-137): C überliest auch dort so viele Bytes, wie es gesendet
    /// hat, und verpasst damit die nächste Anfrage.
    pub fn without_echo() -> Self {
        Self {
            echo: false,
            ..Self::new()
        }
    }

    /// C: src/main/telemetry/ibus.c:101 (`handleIbusTelemetry`);
    /// `ibusTelemetryEnabled` prüft der Aufrufer.
    pub fn process(&mut self, d: &FlightData, cfg: &TelemetryConfig, port: &mut impl Serial) {
        let mut waiting = port.available();
        while waiting > 0 {
            waiting -= 1;
            let Some(c) = port.read() else {
                break;
            };
            if self.outbound_bytes_to_ignore > 0 {
                self.outbound_bytes_to_ignore -= 1;
                continue;
            }
            // C: pushOntoTail (telemetry/ibus.c:88)
            self.receive_buffer.rotate_left(1);
            self.receive_buffer[IBUS_RX_BUF_LEN - 1] = c;
            if self.checksum_ok() {
                let request = self.receive_buffer;
                let sent = self.respond(&request, d, cfg, port);
                if self.echo {
                    self.outbound_bytes_to_ignore =
                        self.outbound_bytes_to_ignore.wrapping_add(sent);
                }
            }
        }
    }

    /// Beantwortet eine geprüfte Anfrage von 4 Byte; liefert die Zahl der
    /// gesendeten Bytes. Auch der IBUS-Empfänger ruft sie auf.
    /// C: src/main/telemetry/ibus_shared.c:466 (`respondToIbusRequest`)
    pub fn respond(
        &mut self,
        request: &[u8; 4],
        d: &FlightData,
        cfg: &TelemetryConfig,
        port: &mut impl Serial,
    ) -> u8 {
        let return_address = request[1] & 0x0F;
        // C: autodetectFirstReceivedAddressAsBaseAddress (ibus_shared.c:451)
        if self.base_address == INVALID_IBUS_ADDRESS && return_address != INVALID_IBUS_ADDRESS {
            self.base_address = return_address;
        }
        // Puffer auf ungültig setzen
        self.send_buffer[0] = INVALID_IBUS_ADDRESS;
        if self.address_in_range(return_address, cfg) {
            if is_command(IBUS_COMMAND_DISCOVER_SENSOR, request) {
                self.set_discover_reply(return_address);
            } else if is_command(IBUS_COMMAND_SENSOR_TYPE, request) {
                self.set_sensor_type(return_address, cfg);
            } else if is_command(IBUS_COMMAND_MEASUREMENT, request) {
                self.set_measurement(return_address, d, cfg);
            }
        }
        self.transmit(port)
    }

    /// C: src/main/telemetry/ibus_shared.c:459 (`theAddressIsWithinOurRange`)
    fn address_in_range(&self, return_address: u8, cfg: &TelemetryConfig) -> bool {
        return_address >= self.base_address
            && return_address.wrapping_sub(self.base_address) < cfg.flysky_sensors.len() as u8
            && cfg
                .flysky_sensors
                .get(return_address.wrapping_sub(self.base_address) as usize)
                .copied()
                .unwrap_or(IBUS_SENSOR_TYPE_NONE)
                != IBUS_SENSOR_TYPE_NONE
    }

    /// C: src/main/telemetry/ibus_shared.c:133 (`getSensorID`); alle Prüfungen
    /// stehen in `theAddressIsWithinOurRange`, ein Index hinter der Liste
    /// kommt hier nicht vor.
    fn sensor_id(&self, address: u8, cfg: &TelemetryConfig) -> u8 {
        cfg.flysky_sensors
            .get(address.wrapping_sub(self.base_address) as usize)
            .copied()
            .unwrap_or(IBUS_SENSOR_TYPE_NONE)
    }

    /// C: src/main/telemetry/ibus_shared.c:195 (`setIbusDiscoverSensorReply`)
    fn set_discover_reply(&mut self, address: u8) {
        self.send_buffer[0] = IBUS_HEADER_FOOTER_SIZE;
        self.send_buffer[1] = IBUS_COMMAND_DISCOVER_SENSOR | address;
    }

    /// C: src/main/telemetry/ibus_shared.c:201 (`setIbusSensorType`)
    fn set_sensor_type(&mut self, address: u8, cfg: &TelemetryConfig) {
        let sensor_id = self.sensor_id(address, cfg);
        let sensor_length = sensor_length(sensor_id);
        self.send_buffer[0] = IBUS_HEADER_FOOTER_SIZE.wrapping_add(2);
        self.send_buffer[1] = IBUS_COMMAND_SENSOR_TYPE | address;
        self.send_buffer[2] = sensor_id;
        self.send_buffer[3] = sensor_length;
    }

    /// C: src/main/telemetry/ibus_shared.c:432 (`setIbusMeasurement`)
    fn set_measurement(&mut self, address: u8, d: &FlightData, cfg: &TelemetryConfig) {
        let sensor_id = self.sensor_id(address, cfg);
        let length = sensor_length(sensor_id);
        self.send_buffer[0] = IBUS_HEADER_FOOTER_SIZE.wrapping_add(length);
        self.send_buffer[1] = IBUS_COMMAND_MEASUREMENT | address;
        set_value(&mut self.send_buffer, 2, sensor_id, length, d, cfg);
    }

    /// C: src/main/telemetry/ibus_shared.c:179 (`transmitIbusPacket`)
    fn transmit(&mut self, port: &mut impl Serial) -> u8 {
        let frame_length = self.send_buffer[0];
        if frame_length == INVALID_IBUS_ADDRESS {
            return 0;
        }
        let payload_length = frame_length.wrapping_sub(IBUS_CHECKSUM_SIZE) as usize;
        let checksum = calculate_checksum(&self.send_buffer);
        if let Some(payload) = self.send_buffer.get(..payload_length) {
            port.write_all(payload);
        }
        port.write_all(&[(checksum & 0xFF) as u8, (checksum >> 8) as u8]);
        frame_length
    }

    /// C: src/main/telemetry/ibus_shared.c:505 (`isChecksumOkIa6b` mit
    /// `calculateChecksum` :494) auf dem Vier-Byte-Empfangsfenster.
    ///
    /// C-Fund: bei `dataSize > 4` liest C über den Puffer hinaus (undefiniert,
    /// vom Nachbar-speicher abhängig); Rust wertet das Fenster als ungültig.
    fn checksum_ok(&self) -> bool {
        let packet = &self.receive_buffer;
        let data_size = packet[0].wrapping_sub(IBUS_CHECKSUM_SIZE);
        if data_size as usize > packet.len() {
            return false;
        }
        let mut checksum = 0xFFFFu16;
        for i in 0..data_size as usize {
            if let Some(b) = packet.get(i) {
                checksum = checksum.wrapping_sub(u16::from(*b));
            }
        }
        (checksum >> 8) == u16::from(packet[IBUS_RX_BUF_LEN - 1])
            && (checksum & 0xFF) == u16::from(packet[IBUS_RX_BUF_LEN - 2])
    }
}

/// C: src/main/telemetry/ibus_shared.c:441 (`isCommand`)
fn is_command(expected: u8, packet: &[u8; 4]) -> bool {
    packet[1] & 0xF0 == expected
}

/// C: src/main/telemetry/ibus_shared.c:494 (`calculateChecksum`); der Aufruf
/// aus `transmit` bleibt immer innerhalb des Sendepufffers.
fn calculate_checksum(packet: &[u8]) -> u16 {
    let mut checksum = 0xFFFFu16;
    let data_size = packet[0].wrapping_sub(IBUS_CHECKSUM_SIZE) as usize;
    for i in 0..data_size {
        match packet.get(i) {
            Some(b) => checksum = checksum.wrapping_sub(u16::from(*b)),
            // C läse hier über den Puffer hinaus (C-Fund, siehe Modulkopf)
            None => break,
        }
    }
    checksum
}

/// C: src/main/telemetry/ibus_shared.c:141 (`getSensorStruct`),
/// USE_TELEMETRY_IBUS_EXTENDED
fn sensor_struct(sensor_type: u8) -> Option<&'static [u8]> {
    match sensor_type {
        IBUS_SENSOR_TYPE_GPS_FULL => Some(&FULL_GPS_IDS),
        IBUS_SENSOR_TYPE_VOLT_FULL => Some(&FULL_VOLT_IDS),
        IBUS_SENSOR_TYPE_ACC_FULL => Some(&FULL_ACC_IDS),
        _ => None,
    }
}

/// C: src/main/telemetry/ibus_shared.c:160 (`getSensorLength`)
fn sensor_length(sensor_type: u8) -> u8 {
    if sensor_type == IBUS_SENSOR_TYPE_PRES
        || (IBUS_SENSOR_TYPE_GPS_LAT..=IBUS_SENSOR_TYPE_ALT_MAX).contains(&sensor_type)
    {
        return IBUS_4BYTE_SESNSOR;
    }
    if let Some(structure) = sensor_struct(sensor_type) {
        return structure
            .iter()
            .fold(0u8, |size, t| size.wrapping_add(sensor_length(*t)));
    }
    IBUS_2BYTE_SESNSOR
}

/// C: src/main/telemetry/ibus_shared.c:211 (`getVoltage`)
fn voltage(d: &FlightData, cfg: &TelemetryConfig) -> u16 {
    if cfg.report_cell_voltage != 0 {
        d.battery.average_cell_voltage()
    } else {
        d.battery.voltage
    }
}

/// C: src/main/telemetry/ibus_shared.c:216 (`getTemperature`), USE_BARO
fn temperature(d: &FlightData) -> u16 {
    let mut temperature = (d.gyro_temperature as u16).wrapping_mul(10);
    if d.has(sensors::BARO) {
        temperature = (libm::rintf(d.baro_temperature as f32 / 10.0) as i32) as u16;
    }
    temperature.wrapping_add(IBUS_TEMPERATURE_OFFSET)
}

/// C: src/main/telemetry/ibus_shared.c:227 (`getFuel`)
fn fuel(d: &FlightData) -> u16 {
    if d.battery.capacity > 0 {
        u16::from(d.battery.percentage_remaining())
    } else {
        d.battery.mah_drawn.clamp(0, 0xFFFF) as u16
    }
}

/// C: src/main/telemetry/ibus_shared.c:238 (`getRPM`); `rcThrottleToUs` ist
/// `1000.0 + x * 1000.0` in `f32` (rx/rx.h:121), danach wird abgeschnitten.
fn rpm(d: &FlightData) -> u16 {
    if d.armed() {
        let mut rpm = (1000.0f32 + d.rc_command[THROTTLE] * 1000.0f32) as u16;
        // C: calculateThrottleStatus() == THROTTLE_LOW und FEATURE_MOTOR_STOP
        if d.throttle_low != 0 && d.feature(FEATURE_MOTOR_STOP) {
            rpm = 0;
        }
        rpm
    } else {
        d.battery.capacity
    }
}

/// C: src/main/telemetry/ibus_shared.c:251 (`getMode`)
fn mode(d: &FlightData) -> u16 {
    let mut flight_mode = 1u16; // Acro
    if d.mode(flight_mode::ANGLE | flight_mode::ALT_HOLD | flight_mode::POS_HOLD) {
        flight_mode = 0; // Stab
    }
    if d.mode(flight_mode::PASSTHRU) {
        flight_mode = 3; // Auto
    }
    if d.mode(flight_mode::HEADFREE | flight_mode::MAG) {
        flight_mode = 4; // Guided! (there in no HEAD, MAG so use Guided)
    }
    if d.mode(flight_mode::HORIZON) {
        flight_mode = 7; // Circle! (there in no horizon so use Circle)
    }
    if d.mode(flight_mode::FAILSAFE) {
        flight_mode = 9; // Land
    }
    flight_mode
}

/// C: src/main/telemetry/ibus_shared.c:273 (`getACC`), USE_ACC
fn acc(d: &FlightData, index: usize) -> i16 {
    match d.acc_adc.get(index) {
        Some(v) => (*v * d.acc_1g_rec * 1000.0) as i16,
        None => 0,
    }
}

/// C: src/main/telemetry/ibus_shared.c:292 (`setGPS`), USE_GPS. Liefert
/// `true` für jede GPS-Sensorart, auch ohne GPS-Empfang; dann bleibt der
/// Wert wie in C genullt.
fn set_gps(sensor_type: u8, value: &mut [u8; 4], d: &FlightData) -> bool {
    if !GPS_IDS.contains(&sensor_type) {
        return false;
    }
    if d.has(sensors::GPS)
        && (d.state(state_flag::GPS_FIX) || sensor_type == IBUS_SENSOR_TYPE_GPS_STATUS)
    {
        let gps_fix_type: u16 = if !d.state(state_flag::GPS_FIX) {
            1
        } else if d.gps.num_sat < GPS_MIN_SAT_COUNT {
            2
        } else {
            3
        };
        match sensor_type {
            IBUS_SENSOR_TYPE_SPE => {
                set_u16(value, (i32::from(d.gps.ground_speed) * 36 / 100) as u16)
            }
            IBUS_SENSOR_TYPE_GPS_LAT => set_i32(value, d.gps.lat),
            IBUS_SENSOR_TYPE_GPS_LON => set_i32(value, d.gps.lon),
            IBUS_SENSOR_TYPE_GPS_ALT => set_i32(value, d.gps.alt_cm),
            IBUS_SENSOR_TYPE_GROUND_SPEED => set_u16(value, d.gps.ground_speed),
            IBUS_SENSOR_TYPE_ODO1 | IBUS_SENSOR_TYPE_ODO2 | IBUS_SENSOR_TYPE_GPS_DIST => {
                set_u16(value, d.gps.distance_to_home)
            }
            IBUS_SENSOR_TYPE_COG => set_u16(value, (i32::from(d.gps.ground_course) * 100) as u16),
            IBUS_SENSOR_TYPE_GPS_STATUS => {
                value[0] = gps_fix_type as u8;
                value[1] = d.gps.num_sat;
            }
            _ => {}
        }
    }
    true
}

/// C: src/main/telemetry/ibus_shared.c:280 (`setCombinedFrame`),
/// USE_TELEMETRY_IBUS_EXTENDED
fn set_combined_frame(
    buf: &mut [u8],
    offset: usize,
    structure: &[u8],
    d: &FlightData,
    cfg: &TelemetryConfig,
) {
    let mut offset = offset;
    for t in structure {
        let size = sensor_length(*t);
        set_value(buf, offset, *t, size, d, cfg);
        offset += size as usize;
    }
}

/// C: src/main/telemetry/ibus_shared.c:343 (`setValue`). `value` ist die
/// Union `ibusTelemetry_s`; C nullt darin nur die ersten `length` Bytes,
/// die übrigen werden nie gelesen, deshalb startet Rust mit lauter Nullen.
fn set_value(
    buf: &mut [u8],
    offset: usize,
    sensor_type: u8,
    length: u8,
    d: &FlightData,
    cfg: &TelemetryConfig,
) {
    if let Some(structure) = sensor_struct(sensor_type) {
        set_combined_frame(buf, offset, structure, d, cfg);
        return;
    }
    let mut value = [0u8; 4];
    // Ergebnis löschen
    for i in 0..length as usize {
        if let Some(slot) = buf.get_mut(offset + i) {
            *slot = 0;
        }
    }
    if set_gps(sensor_type, &mut value, d) {
        copy_value(buf, offset, &value, length);
        return;
    }
    match sensor_type {
        IBUS_SENSOR_TYPE_EXTERNAL_VOLTAGE => set_u16(&mut value, voltage(d, cfg)),
        IBUS_SENSOR_TYPE_TEMPERATURE => set_u16(&mut value, temperature(d)),
        IBUS_SENSOR_TYPE_RPM_FLYSKY => set_i16(
            &mut value,
            (1000.0f32 + d.rc_command[THROTTLE] * 1000.0f32) as i16,
        ),
        IBUS_SENSOR_TYPE_FUEL => set_u16(&mut value, fuel(d)),
        IBUS_SENSOR_TYPE_RPM => set_u16(&mut value, rpm(d)),
        IBUS_SENSOR_TYPE_FLIGHT_MODE => set_u16(&mut value, mode(d)),
        IBUS_SENSOR_TYPE_CELL => set_u16(&mut value, d.battery.average_cell_voltage()),
        IBUS_SENSOR_TYPE_BAT_CURR => set_u16(&mut value, d.battery.amperage as u16),
        IBUS_SENSOR_TYPE_ACC_X | IBUS_SENSOR_TYPE_ACC_Y | IBUS_SENSOR_TYPE_ACC_Z => {
            let index = sensor_type.wrapping_sub(IBUS_SENSOR_TYPE_ACC_X) as usize;
            set_i16(&mut value, acc(d, index));
        }
        IBUS_SENSOR_TYPE_ROLL | IBUS_SENSOR_TYPE_PITCH | IBUS_SENSOR_TYPE_YAW => {
            let index = sensor_type.wrapping_sub(IBUS_SENSOR_TYPE_ROLL) as usize;
            let raw = d.attitude.get(index).copied().unwrap_or(0);
            set_i16(&mut value, raw.wrapping_mul(10));
        }
        IBUS_SENSOR_TYPE_ARMED => set_u16(&mut value, u16::from(d.armed())),
        IBUS_SENSOR_TYPE_CMP_HEAD => {
            // C: DECIDEGREES_TO_DEGREES(attitude.values.yaw), common/maths.h:42
            set_u16(&mut value, (i32::from(d.attitude[2]) / 10) as u16)
        }
        IBUS_SENSOR_TYPE_VERTICAL_SPEED | IBUS_SENSOR_TYPE_CLIMB_RATE => {
            // C: (int16_t)constrain(getEstimatedVario(), SHRT_MIN, SHRT_MAX) – ändern nichts
            set_i16(&mut value, d.vario)
        }
        IBUS_SENSOR_TYPE_ALT | IBUS_SENSOR_TYPE_ALT_MAX => {
            set_i32(&mut value, d.baro_altitude as i32)
        }
        IBUS_SENSOR_TYPE_PRES => set_u32(
            &mut value,
            (d.baro_pressure as u32) | (u32::from(temperature(d)) << 19),
        ),
        _ => {}
    }
    copy_value(buf, offset, &value, length);
}

/// Schreibt die ersten `length` Bytes von `value` ab `offset` in `buf`.
/// C: die Kopierschleifen am Ende von `setValue` (ibus_shared.c:357/429)
fn copy_value(buf: &mut [u8], offset: usize, value: &[u8; 4], length: u8) {
    for i in 0..length as usize {
        if let (Some(slot), Some(b)) = (buf.get_mut(offset + i), value.get(i)) {
            *slot = *b;
        }
    }
}

fn set_u16(value: &mut [u8; 4], v: u16) {
    value[0..2].copy_from_slice(&v.to_le_bytes());
}

fn set_i16(value: &mut [u8; 4], v: i16) {
    value[0..2].copy_from_slice(&v.to_le_bytes());
}

fn set_u32(value: &mut [u8; 4], v: u32) {
    value[0..4].copy_from_slice(&v.to_le_bytes());
}

fn set_i32(value: &mut [u8; 4], v: i32) {
    value[0..4].copy_from_slice(&v.to_le_bytes());
}
