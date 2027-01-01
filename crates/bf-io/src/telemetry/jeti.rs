// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/jetiexbus.c

//! Telemetrie für Jeti-Empfänger am EX Bus. Beantwortet die Anfragen des Empfängers:
//! zuerst die Bezeichnungen und Einheiten der Messwerte, danach die Werte.
//! Zeitpunkt der Antwort und Erkennen der Anfrage liegen beim Aufrufer (T-1325).

use bf_config::validate_rx::{FEATURE_ESC_SENSOR, FEATURE_GPS};

use crate::data::{sensors, EscReading, FlightData};

// Rahmenkopf EX Bus (src/main/rx/jetiexbus.h).
const EXBUS_HEADER_SYNC: usize = 0;
const EXBUS_HEADER_REQ: usize = 1;
const EXBUS_HEADER_MSG_LEN: usize = 2;
const EXBUS_HEADER_PACKET_ID: usize = 3;
const EXBUS_HEADER_DATA_ID: usize = 4;
const EXBUS_HEADER_SUBLEN: usize = 5;
const EXBUS_HEADER_DATA: usize = 6;
const EXBUS_OVERHEAD: u8 = 8; // 6 Kopf + 2 Prüfsumme
const EXBUS_CRC_LEN: usize = 2;

// Rahmenkopf EX Telemetry, relativ zu EXBUS_HEADER_DATA (src/main/telemetry/jetiexbus.c:67).
const EXTEL_HEADER_SYNC: usize = 0;
const EXTEL_HEADER_TYPE_LEN: usize = 1;
const EXTEL_HEADER_USN_LB: usize = 2;
const EXTEL_HEADER_USN_HB: usize = 3;
const EXTEL_HEADER_LSN_LB: usize = 4;
const EXTEL_HEADER_LSN_HB: usize = 5;
const EXTEL_HEADER_RES: usize = 6;
const EXTEL_HEADER_ID: usize = 7;
const EXTEL_HEADER_DATA: usize = 8;
const EXTEL_HEADER_LEN: usize = 6;
const EXTEL_CRC_LEN: usize = 1;
const EXTEL_OVERHEAD: u8 = 1 + EXTEL_HEADER_LEN as u8 + EXTEL_CRC_LEN as u8;
const EXTEL_DATA_MSG: u8 = 0x40;
const EXTEL_UNMASK_TYPE: u8 = 0x3F;
const EXTEL_MAX_LEN: u8 = 26;
const EXTEL_MAX_PAYLOAD: usize = (EXTEL_MAX_LEN - EXTEL_OVERHEAD) as usize;

/// Länge des Rahmens: EXBUS_OVERHEAD + EXTEL_MAX_LEN.
const FRAME_LEN: usize = EXBUS_OVERHEAD as usize + EXTEL_MAX_LEN as usize;

// Datenarten (src/main/telemetry/jetiexbus.c:98).
const EX_TYPE_22B: u8 = 4;
const EX_TYPE_GPS: u8 = 9;
const EX_TYPE_DES: u8 = 255; // nur für die Gerätebezeichnung

// Nummern der Messwerte (src/main/telemetry/jetiexbus.c:160). Nach je 15 Messwerten
// überspringt eine Nummer die Gerätebezeichnung.
const EX_VOLTAGE: u8 = 1;
const EX_CURRENT: u8 = 2;
const EX_ALTITUDE: u8 = 3;
const EX_CAPACITY: u8 = 4;
const EX_POWER: u8 = 5;
const EX_ROLL_ANGLE: u8 = 6;
const EX_PITCH_ANGLE: u8 = 7;
const EX_HEADING: u8 = 8;
const EX_VARIO: u8 = 9;
const EX_GPS_SATS: u8 = 10;
const EX_GPS_LONG: u8 = 11;
const EX_GPS_LAT: u8 = 12;
const EX_GPS_SPEED: u8 = 13;
const EX_GPS_DISTANCE_TO_HOME: u8 = 14;
const EX_GPS_DIRECTION_TO_HOME: u8 = 15;
const EX_GPS_HEADING: u8 = 17;
const EX_GPS_ALTITUDE: u8 = 18;
const EX_GFORCE_X: u8 = 19;
const EX_GFORCE_Y: u8 = 20;
const EX_GFORCE_Z: u8 = 21;
const EX_RPM: u8 = 22;
const EX_TRIP_DISTANCE: u8 = 23;
const EX_DEBUG0: u8 = 24;
const EX_DEBUG7: u8 = 31;
const SENSOR_COUNT: u8 = 32;

/// `GPS_DEGREES_DIVIDER` (src/main/io/gps.h:34).
const GPS_DEGREES_DIVIDER: u32 = 10_000_000;

/// Ein Messwert in der Tabelle `jetiExSensors`. C: `exBusSensor_t`.
struct ExSensor {
    label: &'static [u8],
    unit: &'static [u8],
    data_type: u8,
    /// Dezimalstellen, schon mit `DECIMAL_MASK` (<< 5) verschoben.
    decimals: u8,
}

impl ExSensor {
    const fn new(label: &'static [u8], unit: &'static [u8], data_type: u8, decimals: u8) -> Self {
        Self {
            label,
            unit,
            data_type,
            decimals,
        }
    }
}

/// `DECIMAL_MASK(decimals)` (src/main/telemetry/jetiexbus.c:125).
const fn dec(decimals: u8) -> u8 {
    decimals << 5
}

/// C: src/main/telemetry/jetiexbus.c:127 (`jetiExSensors`). Texte sind Bytes, das Gradzeichen ist 0xB0.
#[rustfmt::skip]
const JETI_EX_SENSORS: [ExSensor; SENSOR_COUNT as usize] = [
    ExSensor::new(b"BF D1",          b"",     EX_TYPE_DES, 0),       // 0 Gerätebezeichnung
    ExSensor::new(b"Voltage",        b"V",    EX_TYPE_22B, dec(1)), // 1
    ExSensor::new(b"Current",        b"A",    EX_TYPE_22B, dec(2)), // 2
    ExSensor::new(b"Altitude",       b"m",    EX_TYPE_22B, dec(2)), // 3
    ExSensor::new(b"Capacity",       b"mAh",  EX_TYPE_22B, dec(0)), // 4
    ExSensor::new(b"Power",          b"W",    EX_TYPE_22B, dec(1)), // 5
    ExSensor::new(b"Roll angle",     b"\xB0", EX_TYPE_22B, dec(1)), // 6
    ExSensor::new(b"Pitch angle",    b"\xB0", EX_TYPE_22B, dec(1)), // 7
    ExSensor::new(b"Heading",        b"\xB0", EX_TYPE_22B, dec(1)), // 8
    ExSensor::new(b"Vario",          b"m/s",  EX_TYPE_22B, dec(2)), // 9
    ExSensor::new(b"GPS Sats",       b"",     EX_TYPE_22B, dec(0)), // 10
    ExSensor::new(b"GPS Long",       b"",     EX_TYPE_GPS, dec(0)), // 11
    ExSensor::new(b"GPS Lat",        b"",     EX_TYPE_GPS, dec(0)), // 12
    ExSensor::new(b"GPS Speed",      b"m/s",  EX_TYPE_22B, dec(2)), // 13
    ExSensor::new(b"GPS H-Distance", b"m",    EX_TYPE_22B, dec(0)), // 14
    ExSensor::new(b"GPS H-Direction",b"\xB0", EX_TYPE_22B, dec(1)), // 15
    ExSensor::new(b"BF D2",          b"",     EX_TYPE_DES, 0),       // 16 Gerätebezeichnung
    ExSensor::new(b"GPS Heading",    b"\xB0", EX_TYPE_22B, dec(1)), // 17
    ExSensor::new(b"GPS Altitude",   b"m",    EX_TYPE_22B, dec(2)), // 18
    ExSensor::new(b"G-Force X",      b"",     EX_TYPE_22B, dec(3)), // 19
    ExSensor::new(b"G-Force Y",      b"",     EX_TYPE_22B, dec(3)), // 20
    ExSensor::new(b"G-Force Z",      b"",     EX_TYPE_22B, dec(3)), // 21
    ExSensor::new(b"RPM",            b"",     EX_TYPE_22B, dec(0)), // 22
    ExSensor::new(b"Trip Distance",  b"m",    EX_TYPE_22B, dec(1)), // 23
    ExSensor::new(b"DEBUG0",         b"",     EX_TYPE_22B, dec(0)), // 24
    ExSensor::new(b"DEBUG1",         b"",     EX_TYPE_22B, dec(0)), // 25
    ExSensor::new(b"DEBUG2",         b"",     EX_TYPE_22B, dec(0)), // 26
    ExSensor::new(b"DEBUG3",         b"",     EX_TYPE_22B, dec(0)), // 27
    ExSensor::new(b"DEBUG4",         b"",     EX_TYPE_22B, dec(0)), // 28
    ExSensor::new(b"DEBUG5",         b"",     EX_TYPE_22B, dec(0)), // 29
    ExSensor::new(b"DEBUG6",         b"",     EX_TYPE_22B, dec(0)), // 30
    ExSensor::new(b"DEBUG7",         b"",     EX_TYPE_22B, dec(0)), // 31
];

/// Bytelänge eines Wertes je Datenart. C: `exDataTypeLen` (src/main/telemetry/jetiexbus.c:110),
/// dort ein Feld mit 10 Einträgen; andere Arten haben dort 0. Die Gerätebezeichnung (255)
/// läge in C hinter dem Feld (F-075) und erreicht diese Funktion hier nie.
fn data_type_len(data_type: u8) -> usize {
    match data_type {
        0 => 1, // EX_TYPE_6b
        1 => 2, // EX_TYPE_14b
        EX_TYPE_22B => 3,
        5 => 3, // EX_TYPE_DT
        8 => 4, // EX_TYPE_30b
        EX_TYPE_GPS => 4,
        _ => 0,
    }
}

/// Ein Rahmen, höchstens 34 Bytes. C: `jetiExBusTelemetryFrame` (src/main/telemetry/jetiexbus.c:204).
pub struct JetiFrame {
    buf: [u8; FRAME_LEN],
    len: usize,
}

impl JetiFrame {
    /// Rahmen mit den festen Kopfdaten aus `initJetiExBusTelemetry`.
    /// C: src/main/telemetry/jetiexbus.c:250
    fn new() -> Self {
        let mut f = Self {
            buf: [0; FRAME_LEN],
            len: 0,
        };
        f.put(EXBUS_HEADER_SYNC, 0x3B); // Startbyte
        f.put(EXBUS_HEADER_REQ, 0x01);
        f.put(EXBUS_HEADER_DATA_ID, 0x3A); // Ex Telemetry
        let b = EXBUS_HEADER_DATA;
        f.put(b + EXTEL_HEADER_SYNC, 0x9F); // Startbyte
        f.put(b + EXTEL_HEADER_USN_LB, 0x1E); // Seriennummer 4 Byte
        f.put(b + EXTEL_HEADER_USN_HB, 0xA4);
        f.put(b + EXTEL_HEADER_LSN_HB, 0x00); // Zähler (%16), nur 15 Werte je Gerät
        f.put(b + EXTEL_HEADER_RES, 0x00); // reserviert, Standard 0x00
        f
    }

    /// Schreibt ein Byte; passt es nicht mehr in den Rahmen, fällt es weg.
    fn put(&mut self, index: usize, byte: u8) {
        if let Some(slot) = self.buf.get_mut(index) {
            *slot = byte;
        }
    }

    fn byte(&self, index: usize) -> u8 {
        self.buf.get(index).copied().unwrap_or(0)
    }

    pub fn as_slice(&self) -> &[u8] {
        self.buf.get(..self.len).unwrap_or(&[])
    }
}

/// Zustand der Jeti-EX-Bus-Telemetrie. Entspricht den statischen Variablen des C-Moduls.
pub struct JetiTelemetry {
    /// Eingeschaltete Messwerte, ein Bit je Nummer. C: `exSensorEnabled`
    ex_sensor_enabled: u32,
    /// Erster eingeschalteter Messwert. C: `firstActiveSensor`
    first_active_sensor: u8,
    /// Messwert, mit dem die nächste Wertnachricht beginnt. C: `item` in `handleJetiExBusTelemetry`
    item: u8,
    /// Nächste Bezeichnung. C: `sensorDescriptionCounter`
    sensor_description_counter: u8,
    /// Restliche Bezeichnungsnachrichten vor den Werten. C: `requestLoop`
    request_loop: u8,
    /// C: `allSensorsActive`
    all_sensors_active: bool,
}

impl JetiTelemetry {
    /// C: src/main/telemetry/jetiexbus.c:250 (`initJetiExBusTelemetry`).
    /// `debug_on`: `debugMode` ist nicht `DEBUG_NONE`.
    pub fn new(d: &FlightData, debug_on: bool) -> Self {
        let mut t = Self {
            ex_sensor_enabled: 0,
            first_active_sensor: 0,
            item: 0,
            sensor_description_counter: 0xFF,
            request_loop: 0xFF,
            all_sensors_active: true,
        };
        // Welche Messwerte verfügbar sind
        if d.battery.voltage_configured != 0 {
            t.set(EX_VOLTAGE);
        }
        if d.battery.amperage_configured != 0 {
            t.set(EX_CURRENT);
        }
        if d.battery.voltage_configured != 0 && d.battery.amperage_configured != 0 {
            t.set(EX_POWER);
            t.set(EX_CAPACITY);
        }
        if d.has(sensors::BARO) {
            t.set(EX_ALTITUDE);
            t.set(EX_VARIO); // USE_VARIO ist eingeschaltet
        }
        if d.has(sensors::ACC) {
            t.set(EX_ROLL_ANGLE);
            t.set(EX_PITCH_ANGLE);
            t.set(EX_GFORCE_X);
            t.set(EX_GFORCE_Y);
            t.set(EX_GFORCE_Z);
        }
        if d.has(sensors::MAG) {
            t.set(EX_HEADING);
        }
        t.enable_gps(d.feature(FEATURE_GPS));
        // USE_DSHOT und USE_ESC_SENSOR sind eingeschaltet
        if d.feature(FEATURE_ESC_SENSOR) {
            t.set(EX_RPM);
        }
        if debug_on {
            for sensor in EX_DEBUG0..=EX_DEBUG7 {
                t.set(sensor);
            }
        }
        t.first_active_sensor = t.next_active_sensor(0); // ersten aktiven Messwert finden
        t
    }

    /// Antwort auf Anfrage Nummer `packet`. C: src/main/telemetry/jetiexbus.c:589 (`sendJetiExBusTelemetry`)
    pub fn answer(&mut self, packet: u8, d: &FlightData, debug: &[i16; 8]) -> JetiFrame {
        let mut frame = JetiFrame::new();
        let mut item = self.item;
        if self.request_loop != 0 {
            loop {
                self.sensor_description_counter = self.sensor_description_counter.wrapping_add(1);
                let counter = self.sensor_description_counter;
                if counter >= SENSOR_COUNT {
                    break;
                }
                let enabled = (self.ex_sensor_enabled >> counter) & 1 != 0;
                let description = JETI_EX_SENSORS
                    .get(counter as usize)
                    .is_some_and(|s| s.data_type == EX_TYPE_DES);
                if enabled || description {
                    break;
                }
            }
            if self.sensor_description_counter == SENSOR_COUNT {
                self.sensor_description_counter = 0;
            }
            if let Some(sensor) = JETI_EX_SENSORS.get(self.sensor_description_counter as usize) {
                create_text_message(&mut frame, self.sensor_description_counter, sensor);
            }
            self.request_loop = self.request_loop.wrapping_sub(1);
            // C-FIX(F-075): Ist kein Messwert aktiv, folgen auf die Bezeichnungen
            // weitere Bezeichnungen; `requestLoop` geht dann nicht unter 1.
            if self.request_loop == 0 && self.ex_sensor_enabled == 0 {
                self.request_loop = 1;
            }
            if self.request_loop == 0 {
                item = self.first_active_sensor;
                if d.feature(FEATURE_GPS) {
                    self.enable_gps(false);
                    self.all_sensors_active = false;
                }
            }
        } else {
            item = self.create_value_message(&mut frame, item, d, debug);
            if !self.all_sensors_active && d.has(sensors::GPS) {
                self.enable_gps(true);
                self.all_sensors_active = true;
            }
        }
        self.item = item;
        finish_bus_message(&mut frame, packet);
        frame
    }

    /// C: `bitArraySet(&exSensorEnabled, sensor)` (src/main/common/bitarray.c:29).
    fn set(&mut self, sensor: u8) {
        self.ex_sensor_enabled |= 1u32 << sensor;
    }

    /// C: src/main/telemetry/jetiexbus.c:222 (`enableGpsTelemetry`)
    fn enable_gps(&mut self, enable: bool) {
        for sensor in [
            EX_GPS_SATS,
            EX_GPS_LONG,
            EX_GPS_LAT,
            EX_GPS_SPEED,
            EX_GPS_DISTANCE_TO_HOME,
            EX_GPS_DIRECTION_TO_HOME,
            EX_GPS_HEADING,
            EX_GPS_ALTITUDE,
        ] {
            if enable {
                self.set(sensor);
            } else {
                self.ex_sensor_enabled &= !(1u32 << sensor);
            }
        }
    }

    /// C: src/main/telemetry/jetiexbus.c:480 (`getNextActiveSensor`)
    fn next_active_sensor(&self, current: u8) -> u8 {
        let mut sensor = current;
        loop {
            sensor = sensor.wrapping_add(1);
            if sensor >= SENSOR_COUNT {
                break;
            }
            if (self.ex_sensor_enabled >> sensor) & 1 != 0 {
                break;
            }
        }
        if sensor == SENSOR_COUNT {
            sensor = self.first_active_sensor;
        }
        sensor
    }

    /// C: src/main/telemetry/jetiexbus.c:493 (`createExTelemetryValueMessage`).
    /// Liefert den Messwert, mit dem die nächste Wertnachricht beginnt.
    fn create_value_message(
        &self,
        frame: &mut JetiFrame,
        item: u8,
        d: &FlightData,
        debug: &[i16; 8],
    ) -> u8 {
        let start_item = item;
        let group_max = (item & 0xF0).wrapping_add(0x10);
        let mut item = item;
        frame.put(EXBUS_HEADER_DATA + EXTEL_HEADER_LSN_LB, item & 0xF0); // Device ID
        let id_start = EXBUS_HEADER_DATA + EXTEL_HEADER_ID;
        let mut p = id_start;

        while item < group_max {
            let Some(sensor) = JETI_EX_SENSORS.get(item as usize) else {
                break;
            };
            // Sensor ID (%16) | EX Data Type
            frame.put(p, ((item & 0x0F) << 4) | sensor.data_type);
            p += 1;
            let mut value = sensor_value(item, d, debug) as u32;
            let mut count = data_type_len(sensor.data_type);
            while count > 1 {
                frame.put(p, value as u8);
                p += 1;
                value >>= 8;
                count -= 1;
            }
            if sensor.data_type != EX_TYPE_GPS {
                frame.put(p, ((value & 0x9F) | u32::from(sensor.decimals)) as u8);
            } else {
                frame.put(p, value as u8);
            }
            p += 1;

            item = self.next_active_sensor(item);
            if start_item >= item {
                break;
            }
            let next_len = JETI_EX_SENSORS
                .get(item as usize)
                .map_or(0, |s| data_type_len(s.data_type));
            if (p - id_start) + next_len + 1 >= EXTEL_MAX_PAYLOAD {
                break;
            }
        }
        let message_size = EXTEL_HEADER_LEN + (p - id_start);
        let type_len = EXBUS_HEADER_DATA + EXTEL_HEADER_TYPE_LEN;
        frame.put(type_len, EXTEL_DATA_MSG | message_size as u8);
        let crc = calc_crc8(
            frame
                .buf
                .get(type_len..type_len + message_size)
                .unwrap_or(&[]),
        );
        frame.put(type_len + message_size, crc);
        item // nächster Messwert
    }
}

/// C: src/main/telemetry/jetiexbus.c:318 (`createExTelemetryTextMessage`)
fn create_text_message(frame: &mut JetiFrame, message_id: u8, sensor: &ExSensor) {
    let label_len = sensor.label.len() as u8;
    let unit_len = sensor.unit.len() as u8;
    let base = EXBUS_HEADER_DATA;
    let type_len = EXTEL_OVERHEAD
        .wrapping_add(label_len)
        .wrapping_add(unit_len);
    frame.put(base + EXTEL_HEADER_TYPE_LEN, type_len);
    frame.put(base + EXTEL_HEADER_LSN_LB, message_id & 0xF0); // Device ID
    frame.put(base + EXTEL_HEADER_ID, message_id & 0x0F); // Sensor ID (%16)
    frame.put(
        base + EXTEL_HEADER_DATA,
        ((u16::from(label_len) << 3) + u16::from(unit_len)) as u8,
    );
    for (i, &b) in sensor.label.iter().enumerate() {
        frame.put(base + EXTEL_HEADER_DATA + 1 + i, b);
    }
    for (i, &b) in sensor.unit.iter().enumerate() {
        frame.put(base + EXTEL_HEADER_DATA + 1 + label_len as usize + i, b);
    }
    let type_len_at = base + EXTEL_HEADER_TYPE_LEN;
    let crc = calc_crc8(
        frame
            .buf
            .get(type_len_at..type_len_at + type_len as usize)
            .unwrap_or(&[]),
    );
    frame.put(type_len_at + type_len as usize, crc);
}

/// C: src/main/telemetry/jetiexbus.c:538 (`createExBusMessage`)
fn finish_bus_message(frame: &mut JetiFrame, packet_id: u8) {
    frame.put(EXBUS_HEADER_PACKET_ID, packet_id);
    // +2: Startbyte & CRC8
    let sublen =
        (frame.byte(EXBUS_HEADER_DATA + EXTEL_HEADER_TYPE_LEN) & EXTEL_UNMASK_TYPE).wrapping_add(2);
    frame.put(EXBUS_HEADER_SUBLEN, sublen);
    let msg_len = EXBUS_OVERHEAD.wrapping_add(sublen);
    frame.put(EXBUS_HEADER_MSG_LEN, msg_len);
    let len = usize::from(msg_len);
    let crc = calc_crc16(
        frame
            .buf
            .get(..len.saturating_sub(EXBUS_CRC_LEN))
            .unwrap_or(&[]),
    );
    frame.put(len.saturating_sub(2), crc as u8);
    frame.put(len.saturating_sub(1), (crc >> 8) as u8);
    frame.len = len.min(FRAME_LEN);
}

/// C: src/main/telemetry/jetiexbus.c:212 (`calcCRC8`). `crc << 1` und `crc << 2` laufen über.
fn calc_crc8(pt: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in pt {
        crc ^= b;
        crc = crc
            ^ crc.wrapping_shl(1)
            ^ crc.wrapping_shl(2)
            ^ ((0x0e09_0700u32 >> ((crc >> 3) & 0x18)) as u8);
    }
    crc
}

/// C: src/main/rx/jetiexbus.c:96 (`jetiExBusCalcCRC16`)
fn calc_crc16(pt: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in pt {
        let mut data = b ^ (crc as u8);
        data ^= data.wrapping_shl(4);
        crc = ((u16::from(data) << 8) | (crc >> 8)) ^ u16::from(data >> 4) ^ (u16::from(data) << 3);
    }
    crc
}

/// C: src/main/telemetry/jetiexbus.c:335 (`calcGpsDDMMmmm`)
fn calc_gps_ddmmmmm(value: i32, is_long: bool) -> u32 {
    let abs = value.wrapping_abs() as u32;
    let deg = (abs / GPS_DEGREES_DIVIDER) as u16;
    // C: `uint16_t min16`, die Zuweisung kürzt auf 16 Bit.
    let min = ((abs.wrapping_sub(u32::from(deg).wrapping_mul(GPS_DEGREES_DIVIDER))).wrapping_mul(6)
        / 1000) as u16;
    let mut word1 = deg;
    if is_long {
        word1 |= 0x2000;
    }
    if value < 0 {
        word1 |= 0x4000;
    }
    u32::from(min) | (u32::from(word1) << 16)
}

/// C: src/main/telemetry/jetiexbus.c:351 (`getSensorValue`)
fn sensor_value(sensor: u8, d: &FlightData, debug: &[i16; 8]) -> i32 {
    match sensor {
        EX_VOLTAGE => i32::from(d.battery.legacy_voltage()),
        EX_CURRENT => d.battery.amperage,
        EX_ALTITUDE => d.altitude_cm,
        EX_CAPACITY => d.battery.mah_drawn,
        EX_POWER => i32::from(d.battery.voltage).wrapping_mul(d.battery.amperage) / 1000,
        EX_ROLL_ANGLE => i32::from(d.attitude[0]),
        EX_PITCH_ANGLE => i32::from(d.attitude[1]),
        EX_HEADING => i32::from(d.attitude[2]),
        EX_VARIO => i32::from(d.vario),
        EX_GPS_SATS => i32::from(d.gps.num_sat),
        EX_GPS_LONG => calc_gps_ddmmmmm(d.gps.lon, true) as i32,
        EX_GPS_LAT => calc_gps_ddmmmmm(d.gps.lat, false) as i32,
        EX_GPS_SPEED => i32::from(d.gps.ground_speed),
        EX_GPS_DISTANCE_TO_HOME => i32::from(d.gps.distance_to_home),
        EX_GPS_DIRECTION_TO_HOME => i32::from(d.gps.direction_to_home) / 10,
        EX_GPS_HEADING => i32::from(d.gps.ground_course),
        EX_GPS_ALTITUDE => d.gps.alt_cm,
        // C dividiert durch `acc.dev.acc_1G`; in `FlightData` steht nur der Kehrwert.
        // `acc_1G` ist im Test 2048, also `1.0 / acc_1g_rec` gerundet.
        EX_GFORCE_X => gforce(d.acc_adc[0], d),
        EX_GFORCE_Y => gforce(d.acc_adc[1], d),
        EX_GFORCE_Z => gforce(d.acc_adc[2], d),
        // Platzhalter, bis eine echte Quelle für die Trip-Distanz existiert
        EX_TRIP_DISTANCE => 0,
        EX_RPM => rpm_value(d),
        EX_DEBUG0..=EX_DEBUG7 => i32::from(
            debug
                .get((sensor - EX_DEBUG0) as usize)
                .copied()
                .unwrap_or(0),
        ),
        _ => -1,
    }
}

/// C: `getSensorValue(EX_GFORCE_…)`: `(int16_t)((accADC / acc_1G) * 1000)`.
fn gforce(adc: f32, d: &FlightData) -> i32 {
    let acc_1g = libm::roundf(1.0 / d.acc_1g_rec);
    ((adc / acc_1g) * 1000.0) as i16 as i32
}

/// C: `getSensorValue(EX_RPM)`: mittlere Drehzahl aller gültigen Regler in rpm/10,
/// damit sie in den 22-Bit-Wert passt.
fn rpm_value(d: &FlightData) -> i32 {
    // Ohne eingeschaltete Reglerdaten liefert C `NULL` und damit 0.
    if d.esc.enabled == 0 {
        return 0;
    }
    let mut sum = 0i32;
    let mut valid = 0u8;
    for reading in d.esc.motors.iter().take(usize::from(d.motor_count)) {
        if reading.data_age < EscReading::INVALID {
            sum = sum.wrapping_add(i32::from(reading.rpm));
            valid = valid.wrapping_add(1);
        }
    }
    if valid == 0 {
        return 0;
    }
    // Wie `EscData::rpm`, aber mit der Summe statt eines einzelnen Messwerts:
    // C wandelt `int32_t` in `uint32_t`, negative Summen werden riesig.
    let erpm_to_hz = 100.0f32 / 60.0 / (f32::from(d.esc.motor_poles) / 2.0);
    let rpm = (sum as u32) as f32 * erpm_to_hz * 60.0;
    libm::rintf(rpm / 10.0 / f32::from(valid)) as i32
}
