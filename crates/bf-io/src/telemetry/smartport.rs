// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/smartport.c

use crate::data::{flight_mode, sensors, state_flag, EscReading, FlightData};
use crate::telemetry::{sensor, sensor_enabled};
use bf_config::gen_pg::TelemetryConfig;
use bf_config::validate_rx::FEATURE_GPS;
use bf_hal_api::serial::Serial;

/// Rahmen ohne Prüfsumme: Art, Kennung (2 Byte), Wert (4 Byte), je kleinstes Byte zuerst.
/// C: `smartPortPayload_t` (src/main/telemetry/smartport.h:58)
pub type Payload = [u8; 7];

// Rahmen- und Sensorkennungen. C: src/main/telemetry/smartport.h:36
const FSSP_START_STOP: u8 = 0x7E;
const FSSP_DLE: u8 = 0x7D;
const FSSP_DLE_XOR: u8 = 0x20;
const FSSP_DATA_FRAME: u8 = 0x10;
const FSSP_SENSOR_ID1: u8 = 0x1B;
const FSSP_SENSOR_ID2: u8 = 0x0D;

// Datenkennungen. C: src/main/telemetry/smartport.c:90
const FSSP_DATAID_ALTITUDE: u16 = 0x0100;
const FSSP_DATAID_VARIO: u16 = 0x0110;
const FSSP_DATAID_CURRENT: u16 = 0x0200;
const FSSP_DATAID_CURRENT1: u16 = 0x0201;
const FSSP_DATAID_CURRENT8: u16 = 0x0208;
const FSSP_DATAID_VFAS: u16 = 0x0210;
const FSSP_DATAID_VFAS1: u16 = 0x0211;
const FSSP_DATAID_VFAS8: u16 = 0x0218;
const FSSP_DATAID_T1: u16 = 0x0400;
const FSSP_DATAID_T2: u16 = 0x0410;
const FSSP_DATAID_HOME_DIST: u16 = 0x0420;
const FSSP_DATAID_RPM: u16 = 0x0500;
const FSSP_DATAID_RPM1: u16 = 0x0501;
const FSSP_DATAID_RPM8: u16 = 0x0508;
const FSSP_DATAID_FUEL: u16 = 0x0600;
const FSSP_DATAID_ACCX: u16 = 0x0700;
const FSSP_DATAID_ACCY: u16 = 0x0710;
const FSSP_DATAID_ACCZ: u16 = 0x0720;
const FSSP_DATAID_LATLONG: u16 = 0x0800;
const FSSP_DATAID_GPS_ALT: u16 = 0x0820;
const FSSP_DATAID_SPEED: u16 = 0x0830;
const FSSP_DATAID_HEADING: u16 = 0x0840;
const FSSP_DATAID_A4: u16 = 0x0910;
const FSSP_DATAID_TEMP: u16 = 0x0B70;
const FSSP_DATAID_TEMP1: u16 = 0x0B71;
const FSSP_DATAID_TEMP8: u16 = 0x0B78;
const FSSP_DATAID_PITCH: u16 = 0x5230;
const FSSP_DATAID_ROLL: u16 = 0x5240;
const FSSP_DATAID_CAP_USED: u16 = 0x5250;

/// Zahl der Sensoren in der Liste. C: `MAX_DATAIDS` (src/main/telemetry/smartport.c:167)
const MAX_DATAIDS: usize = 20;
/// Zahl der Regler-Sensoren. C: `MAX_ESC_DATAIDS` (smartport.c:174)
const MAX_ESC_DATAIDS: usize = 4;
/// Zahl normaler Messwerte zwischen den Reglerwerten. C: `ESC_SENSOR_PERIOD` (smartport.c:171)
const ESC_SENSOR_PERIOD: u8 = 7;
/// Statt der 1 ms Suchzeit in C: höchstens so viele Schritte, dann `None` (Aufgabe T-1270).
const MAX_STEPS: usize = 64;

/// Zerlegt den Eingang. C: `smartPortDataReceive` mit seinen `static` Variablen.
pub struct Receiver {
    /// C: `rxBuffer`
    rx: [u8; 7],
    /// C: `smartPortRxBytes`
    rx_bytes: u8,
    /// C: `skipUntilStart`
    skip_until_start: bool,
    /// C: `awaitingSensorId`
    awaiting_sensor_id: bool,
    /// C: `byteStuffing`
    byte_stuffing: bool,
    /// C: `checksum`
    checksum: u16,
}

impl Default for Receiver {
    /// Startwerte wie in C: `skipUntilStart` beginnt auf true, alles andere auf 0.
    fn default() -> Self {
        Self {
            rx: [0; 7],
            rx_bytes: 0,
            skip_until_start: true,
            awaiting_sensor_id: false,
            byte_stuffing: false,
            checksum: 0,
        }
    }
}

impl Receiver {
    /// Nimmt ein Byte entgegen und liefert (Sendeerlaubnis geändert auf, vollständiger
    /// Rahmen). `line_free` ist C `readyToSend()` (hinter diesem Byte wartet keins mehr),
    /// `checksum` C `useChecksum`.
    ///
    /// C: src/main/telemetry/smartport.c:215 (`smartPortDataReceive`)
    pub fn push(
        &mut self,
        byte: u8,
        line_free: bool,
        checksum: bool,
    ) -> (Option<bool>, Option<Payload>) {
        if byte == FSSP_START_STOP {
            // C setzt hier nur diese vier Variablen; `byteStuffing` und `checksum`
            // bleiben über den Rahmenanfang hinweg stehen.
            self.rx_bytes = 0;
            self.awaiting_sensor_id = true;
            self.skip_until_start = false;
            return (Some(false), None);
        }
        if self.skip_until_start {
            return (None, None);
        }
        if self.awaiting_sensor_id {
            self.awaiting_sensor_id = false;
            if byte == FSSP_SENSOR_ID1 && line_free {
                // Unser Slot beginnt, ab jetzt senden; nichts mehr dekodieren.
                self.skip_until_start = true;
                return (Some(true), None);
            }
            if byte == FSSP_SENSOR_ID2 {
                self.checksum = 0;
            } else {
                self.skip_until_start = true;
            }
            return (None, None);
        }
        let mut c = byte;
        if c == FSSP_DLE {
            self.byte_stuffing = true;
            return (None, None);
        }
        if self.byte_stuffing {
            c ^= FSSP_DLE_XOR;
            self.byte_stuffing = false;
        }
        let mut frame = None;
        if self.rx_bytes < 7 {
            if let Some(slot) = self.rx.get_mut(self.rx_bytes as usize) {
                *slot = c;
            }
            self.rx_bytes += 1;
            self.checksum = self.checksum.wrapping_add(u16::from(c));
            if !checksum && self.rx_bytes == 7 {
                self.skip_until_start = true;
                frame = Some(self.rx);
            }
        } else {
            self.skip_until_start = true;
            self.checksum = self.checksum.wrapping_add(u16::from(c));
            // C faltet beim Empfang nur einmal, nicht in einer Schleife.
            self.checksum = (self.checksum & 0xFF) + (self.checksum >> 8);
            if self.checksum == 0xFF {
                frame = Some(self.rx);
            }
        }
        (None, frame)
    }
}

/// Einstellungen für `pidValuesAsTelemetry`: die Reglerwerte des aktiven Profils in der
/// Reihenfolge Roll, Pitch, Yaw. C: `currentPidProfile->pid[...]` und
/// `currentControlRateProfile->rates[...]`.
#[derive(Clone, Copy, Default)]
pub struct Tuning {
    pub p: [u8; 3],
    pub i: [u8; 3],
    pub d: [u8; 3],
    pub rates: [u8; 3],
}

/// SmartPort-Telemetrie: antwortet auf die Abfrage des Empfängers mit dem nächsten
/// Messwert aus der Liste. Die `static` Variablen von C sind Felder dieser Struktur.
pub struct SmartPort {
    /// C: `frSkyDataIdTable` mit `frSkyDataIdTableInfo`
    data_ids: [u16; MAX_DATAIDS],
    data_size: u8,
    data_index: u8,
    /// C: `frSkyEscDataIdTable` mit `frSkyEscDataIdTableInfo` (USE_ESC_SENSOR_TELEMETRY)
    esc_ids: [u16; MAX_ESC_DATAIDS],
    esc_size: u8,
    esc_index: u8,
    /// C: `smartPortIdCycleCnt`
    id_cycle_cnt: u8,
    /// C: `t1Cnt`
    t1_cnt: u8,
    /// C: `t2Cnt`
    t2_cnt: u8,
    /// C: `smartPortIdOffset`
    id_offset: u8,
    /// C: die `static` Variablen in `smartPortDataReceive`
    rx: Receiver,
}

/// C: `ADD_SENSOR(dataId)` / `ADD_ESC_SENSOR(dataId)` (smartport.c:324)
fn add(table: &mut [u16], n: &mut usize, id: u16) {
    if let Some(slot) = table.get_mut(*n) {
        *slot = id;
        *n += 1;
    }
}

/// C: `getEscSensorData(i)` für einen einzelnen Motor: `None`, wenn die Funktion
/// `ESC_SENSOR` aus ist oder `i` nicht kleiner als die Motorzahl ist
/// (src/main/sensors/esc_sensor.c:160).
fn esc_motor(d: &FlightData, i: u16) -> Option<&EscReading> {
    if d.esc.enabled == 0 || i >= u16::from(d.motor_count) {
        return None;
    }
    d.esc.motors.get(i as usize)
}

/// C: `getEscSensorData(ESC_SENSOR_COMBINED)`: `None`, wenn die Funktion aus ist.
fn esc_combined(d: &FlightData) -> Option<&EscReading> {
    if d.esc.enabled == 0 {
        return None;
    }
    Some(&d.esc.combined)
}

/// C: src/main/common/maths.c (`scaleRange`), in `long` (am PC 64 Bit).
fn scale_range(x: i32, src_from: i32, src_to: i32, dest_from: i32, dest_to: i32) -> i32 {
    let a = (i64::from(dest_to) - i64::from(dest_from)) * (i64::from(x) - i64::from(src_from));
    let b = i64::from(src_to) - i64::from(src_from);
    ((a / b) + i64::from(dest_from)) as i32
}

/// C: FSSP_DATAID_LATLONG in `processSmartPortTelemetry`. Die gleiche Kennung wird
/// zweimal gesendet, einmal für lon, einmal für lat; das gerade/ungerade Bit des schon
/// erhöhten Index der gewählten Tabelle entscheidet, das höchste Bit des Werts hilft
/// FrSky bei der Zuordnung.
fn lat_long(d: &FlightData, index_after: u8) -> u32 {
    let (value, long) = if index_after & 1 != 0 {
        (d.gps.lon, true)
    } else {
        (d.gps.lat, false)
    };
    let mut tmp = value.wrapping_abs() as u32;
    // 6/100 = 1.5/25, Division durch eine Zweierpotenz ist schnell
    tmp = tmp.wrapping_add(tmp / 2) / 25;
    if long {
        tmp |= 0x8000_0000;
    }
    if value < 0 {
        tmp |= 0x4000_0000;
    }
    tmp
}

/// C: `smartPortSendPackage` (src/main/telemetry/smartport.c:315): Datenrahmen bauen.
fn package(id: u16, value: u32) -> Payload {
    let mut payload = [0u8; 7];
    payload[0] = FSSP_DATA_FRAME;
    payload[1..3].copy_from_slice(&id.to_le_bytes());
    payload[3..7].copy_from_slice(&value.to_le_bytes());
    payload
}

impl SmartPort {
    /// Legt die Liste der Messwerte fest. Eingeschaltet sind GPS, MAG, BARO, ACC, VARIO,
    /// ESC_SENSOR_TELEMETRY und BATTERY_CONTINUE; `USE_ADC_INTERNAL` ist aus, T11 entfällt.
    ///
    /// C: src/main/telemetry/smartport.c:328 (`initSmartPortSensors`)
    pub fn new(d: &FlightData, cfg: &TelemetryConfig) -> Self {
        let mut s = Self {
            data_ids: [0; MAX_DATAIDS],
            data_size: 0,
            data_index: 0,
            esc_ids: [0; MAX_ESC_DATAIDS],
            esc_size: 0,
            esc_index: 0,
            id_cycle_cnt: 0,
            t1_cnt: 0,
            t2_cnt: 0,
            id_offset: 0,
            rx: Receiver::default(),
        };
        let mut n = 0;
        if sensor_enabled(cfg, sensor::MODE) {
            add(&mut s.data_ids, &mut n, FSSP_DATAID_T1);
            add(&mut s.data_ids, &mut n, FSSP_DATAID_T2);
        }
        if d.battery.voltage_configured != 0 && sensor_enabled(cfg, sensor::VOLTAGE) {
            if !sensor_enabled(cfg, sensor::ESC_VOLTAGE) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_VFAS);
            }
            add(&mut s.data_ids, &mut n, FSSP_DATAID_A4);
        }
        if d.battery.amperage_configured != 0 && sensor_enabled(cfg, sensor::CURRENT) {
            if !sensor_enabled(cfg, sensor::ESC_CURRENT) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_CURRENT);
            }
            if sensor_enabled(cfg, sensor::FUEL) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_FUEL);
            }
            if sensor_enabled(cfg, sensor::CAP_USED) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_CAP_USED);
            }
        }
        if sensor_enabled(cfg, sensor::HEADING) {
            add(&mut s.data_ids, &mut n, FSSP_DATAID_HEADING);
        }
        if d.has(sensors::ACC) {
            if sensor_enabled(cfg, sensor::PITCH) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_PITCH);
            }
            if sensor_enabled(cfg, sensor::ROLL) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_ROLL);
            }
            if sensor_enabled(cfg, sensor::ACC_X) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_ACCX);
            }
            if sensor_enabled(cfg, sensor::ACC_Y) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_ACCY);
            }
            if sensor_enabled(cfg, sensor::ACC_Z) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_ACCZ);
            }
        }
        if d.has(sensors::BARO) {
            if sensor_enabled(cfg, sensor::ALTITUDE) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_ALTITUDE);
            }
            if sensor_enabled(cfg, sensor::VARIO) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_VARIO);
            }
        }
        if d.feature(FEATURE_GPS) {
            if sensor_enabled(cfg, sensor::GROUND_SPEED) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_SPEED);
            }
            if sensor_enabled(cfg, sensor::LAT_LONG) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_LATLONG);
                add(&mut s.data_ids, &mut n, FSSP_DATAID_LATLONG); // zweimal (lat und lon)
            }
            if sensor_enabled(cfg, sensor::DISTANCE) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_HOME_DIST);
            }
            if sensor_enabled(cfg, sensor::ALTITUDE) {
                add(&mut s.data_ids, &mut n, FSSP_DATAID_GPS_ALT);
            }
        }
        s.data_size = n as u8;
        s.data_index = 0;

        let mut m = 0;
        if sensor_enabled(cfg, sensor::ESC_VOLTAGE) {
            add(&mut s.esc_ids, &mut m, FSSP_DATAID_VFAS);
        }
        if sensor_enabled(cfg, sensor::ESC_CURRENT) {
            add(&mut s.esc_ids, &mut m, FSSP_DATAID_CURRENT);
        }
        if sensor_enabled(cfg, sensor::ESC_RPM) {
            add(&mut s.esc_ids, &mut m, FSSP_DATAID_RPM);
        }
        if sensor_enabled(cfg, sensor::ESC_TEMPERATURE) {
            add(&mut s.esc_ids, &mut m, FSSP_DATAID_TEMP);
        }
        s.esc_size = m as u8;
        s.esc_index = 0;
        s
    }

    /// Nächster Messwert, wenn der Empfänger fragt. C sucht bis zu 1 ms nach einem
    /// sendbaren Wert; hier sind es höchstens `MAX_STEPS` Schritte, dann `None`, damit
    /// nichts von der Rechenzeit abhängt.
    ///
    /// C: src/main/telemetry/smartport.c:522 (`processSmartPortTelemetry`)
    pub fn next(
        &mut self,
        d: &FlightData,
        cfg: &TelemetryConfig,
        tuning: &Tuning,
    ) -> Option<Payload> {
        for _ in 0..MAX_STEPS {
            if let Some(payload) = self.step(d, cfg, tuning) {
                return Some(payload);
            }
        }
        None
    }

    /// Liest die Abfrage des Empfängers vom Port und antwortet mit dem nächsten
    /// Messwert. MSP über Telemetrie (Rahmen 0x30/0x31) folgt in einer eigenen Aufgabe:
    /// solche Rahmen werden hier überlesen, ihr Inhalt nicht ausgewertet.
    ///
    /// C: src/main/telemetry/smartport.c:910 (`handleSmartPortTelemetry`)
    pub fn process(
        &mut self,
        d: &FlightData,
        cfg: &TelemetryConfig,
        tuning: &Tuning,
        port: &mut impl Serial,
    ) {
        let mut clear_to_send = false;
        let mut payload = None;
        // C liest alle wartenden Bytes, bis ein Rahmen vollständig ist; der Rest bleibt
        // im Puffer liegen.
        while payload.is_none() {
            let Some(byte) = port.read() else {
                break;
            };
            // C: `serialReadyToSend` (smartport.c:905) — hinter diesem Byte wartet keins.
            let line_free = port.available() == 0;
            let (changed, frame) = self.rx.push(byte, line_free, true);
            if let Some(value) = changed {
                clear_to_send = value;
            }
            payload = frame;
        }
        let _ = payload;
        if clear_to_send {
            if let Some(frame) = self.next(d, cfg, tuning) {
                write_frame(&frame, 0, port);
            }
        }
    }

    /// Ein Schritt der Suchschleife: Tabelle und Kennung wählen, Zähler weiterziehen,
    /// Wert bauen. Wie in C werden die Zähler auch dann weitergezogen, wenn nichts
    /// gesendet wird.
    fn step(&mut self, d: &FlightData, cfg: &TelemetryConfig, tuning: &Tuning) -> Option<Payload> {
        // Ab ESC_SENSOR_PERIOD sind die Reglerwerte dran.
        let mut esc = self.id_cycle_cnt >= ESC_SENSOR_PERIOD;
        if esc && self.esc_index == self.esc_size {
            // Ende der Regler-Tabelle, zurück zu den anderen Sensoren.
            self.esc_index = 0;
            self.id_cycle_cnt = 0;
            self.id_offset = self.id_offset.wrapping_add(1);
            if u16::from(self.id_offset) == u16::from(d.motor_count) + 1 {
                // jeder Motor und ESC_SENSOR_COMBINED
                self.id_offset = 0;
            }
        }
        if self.id_cycle_cnt < ESC_SENSOR_PERIOD {
            esc = false;
            if self.data_index == self.data_size {
                // Ende der Tabelle erreicht, von vorne.
                self.data_index = 0;
            }
        }
        let (table, size, index): (&[u16], u8, u8) = if esc {
            (&self.esc_ids, self.esc_size, self.esc_index)
        } else {
            (&self.data_ids, self.data_size, self.data_index)
        };
        // C liest bei leerer Tabelle hinter ihrem Ende und sendet Zufälliges;
        // Rust sendet dann nichts. C-FIX(F-048)
        let id = if index < size {
            table.get(index as usize).copied()
        } else {
            None
        };
        self.id_cycle_cnt = self.id_cycle_cnt.wrapping_add(1);
        if esc {
            self.esc_index = self.esc_index.wrapping_add(1);
        } else {
            self.data_index = self.data_index.wrapping_add(1);
        }
        let mut id = id?;
        if esc {
            id = id.wrapping_add(u16::from(self.id_offset));
        }
        // Der Index nach der Erhöhung, wie C ihn in `tableInfo->index` sieht.
        let index_after = if esc { self.esc_index } else { self.data_index };
        let value = self.value(id, index_after, d, cfg, tuning)?;
        Some(package(id, value))
    }

    /// Der Wert zur Kennung, oder `None`, wenn C nichts senden würde (dann sucht die
    /// Schleife mit der nächsten Kennung weiter). C: der `switch (id)` in
    /// `processSmartPortTelemetry` (smartport.c:604).
    fn value(
        &mut self,
        id: u16,
        index_after: u8,
        d: &FlightData,
        cfg: &TelemetryConfig,
        tuning: &Tuning,
    ) -> Option<u32> {
        match id {
            FSSP_DATAID_VFAS => Some(u32::from(if cfg.report_cell_voltage != 0 {
                d.battery.average_cell_voltage()
            } else {
                d.battery.voltage
            })),
            FSSP_DATAID_VFAS1..=FSSP_DATAID_VFAS8 => {
                esc_motor(d, id - FSSP_DATAID_VFAS1).map(|e| u32::from(e.voltage))
            }
            // in 0,1 A gemäß SmartPort-Spezifikation
            FSSP_DATAID_CURRENT => Some((d.battery.amperage / 10) as u32),
            FSSP_DATAID_CURRENT1..=FSSP_DATAID_CURRENT8 => {
                esc_motor(d, id - FSSP_DATAID_CURRENT1).map(|e| e.current as u32)
            }
            FSSP_DATAID_RPM => esc_combined(d).map(|e| libm::rintf(d.esc.rpm(e)) as i32 as u32),
            FSSP_DATAID_RPM1..=FSSP_DATAID_RPM8 => {
                esc_motor(d, id - FSSP_DATAID_RPM1).map(|e| libm::rintf(d.esc.rpm(e)) as i32 as u32)
            }
            FSSP_DATAID_TEMP => esc_combined(d).map(|e| u32::from(e.temperature)),
            FSSP_DATAID_TEMP1..=FSSP_DATAID_TEMP8 => {
                esc_motor(d, id - FSSP_DATAID_TEMP1).map(|e| u32::from(e.temperature))
            }
            // in cm gemäß SmartPort-Spezifikation
            FSSP_DATAID_ALTITUDE => Some(d.altitude_cm as u32),
            FSSP_DATAID_FUEL => Some(if d.battery.capacity > 0 {
                u32::from(d.battery.percentage_remaining())
            } else {
                d.battery.mah_drawn as u32
            }),
            // in mAh angegeben, gemäß SmartPort-Spezifikation wären Prozent richtig
            FSSP_DATAID_CAP_USED => Some(d.battery.mah_drawn as u32),
            // in cm/s gemäß SmartPort-Spezifikation
            FSSP_DATAID_VARIO => Some(i32::from(d.vario) as u32),
            // in Grad * 100 gemäß SmartPort-Spezifikation
            FSSP_DATAID_HEADING => Some(i32::from(d.attitude[2]).wrapping_mul(10) as u32),
            // in 10*deg angegeben
            FSSP_DATAID_PITCH => Some(i32::from(d.attitude[1]) as u32),
            FSSP_DATAID_ROLL => Some(i32::from(d.attitude[0]) as u32),
            // Mit 100 multiplizieren, um auf dem Taranis als x.xx g zu erscheinen
            FSSP_DATAID_ACCX => {
                Some(libm::rintf(100.0 * d.acc_adc[0] * d.acc_1g_rec) as i32 as u32)
            }
            FSSP_DATAID_ACCY => {
                Some(libm::rintf(100.0 * d.acc_adc[1] * d.acc_1g_rec) as i32 as u32)
            }
            FSSP_DATAID_ACCZ => {
                Some(libm::rintf(100.0 * d.acc_adc[2] * d.acc_1g_rec) as i32 as u32)
            }
            FSSP_DATAID_T1 => Some(self.t1(d)),
            FSSP_DATAID_T2 => self.t2(d, cfg, tuning),
            FSSP_DATAID_SPEED => d.state(state_flag::GPS_FIX).then(|| {
                // in Knoten/1000 (GPS-Geschwindigkeit ist in cm/s): 1 cm/s = 0,0194384449 kn
                u32::from(d.gps.ground_speed).wrapping_mul(1944) / 100
            }),
            FSSP_DATAID_LATLONG => d
                .state(state_flag::GPS_FIX)
                .then(|| lat_long(d, index_after)),
            FSSP_DATAID_HOME_DIST => d
                .state(state_flag::GPS_FIX)
                .then(|| u32::from(d.gps.distance_to_home)),
            FSSP_DATAID_GPS_ALT => d.state(state_flag::GPS_FIX).then_some(d.gps.alt_cm as u32),
            // in 0,01 V gemäß SmartPort-Spezifikation
            FSSP_DATAID_A4 => Some(u32::from(d.battery.average_cell_voltage())),
            _ => None,
        }
    }

    /// C: FSSP_DATAID_T1 (smartport.c:747) — alle Flags als Dezimalziffern, damit sie
    /// sich auf dem Taranis leicht lesen lassen.
    fn t1(&mut self, d: &FlightData) -> u32 {
        // t1Cnt sorgt dafür, dass die Telemetrie-Anzeige wenigstens etwas Änderung zeigt
        self.t1_cnt = self.t1_cnt.wrapping_add(1);
        if self.t1_cnt == 4 {
            self.t1_cnt = 1;
        }
        // Mit mindestens einer Ziffer beginnen, damit die führende 0 nicht abgeschnitten
        // wird; der Taranis passt 5 Ziffern auf den Bildschirm und hält die Zahl für
        // eine vorzeichenbehaftete 16-Bit-Zahl.
        let mut tmpi = i32::from(self.t1_cnt) * 10000;
        if d.arming_disable_flags == 0 {
            tmpi += 1;
        } else {
            tmpi += 2;
        }
        if d.armed() {
            tmpi += 4;
        }
        if d.mode(flight_mode::ANGLE | flight_mode::ALT_HOLD | flight_mode::POS_HOLD) {
            tmpi += 10;
        }
        if d.mode(flight_mode::HORIZON) {
            tmpi += 20;
        }
        if d.mode(flight_mode::PASSTHRU) {
            tmpi += 40;
        }
        if d.mode(flight_mode::MAG) {
            tmpi += 100;
        }
        if d.mode(flight_mode::HEADFREE) {
            tmpi += 4000;
        }
        tmpi as u32
    }

    /// C: FSSP_DATAID_T2 (smartport.c:783) — GPS-Güte oder die Reglerwerte als Telemetrie.
    fn t2(&mut self, d: &FlightData, cfg: &TelemetryConfig, tuning: &Tuning) -> Option<u32> {
        if d.has(sensors::GPS) {
            // Satelliten-Genauigkeit PDOP: 0 = schlechteste [PDOP > 5.5m], 9 = beste
            // [PDOP <= 1.0m]. Der Kommentar in C stimmt nicht ganz: DOP ist die Genauigkeit
            // relativ zur angegebenen Genauigkeit des Moduls, nicht in Metern.
            let pdop = scale_range(i32::from(d.gps.pdop), 100, 550, 9, 0).clamp(0, 9) * 100;
            let fix = if d.state(state_flag::GPS_FIX) {
                1000
            } else {
                0
            };
            let home = if d.state(state_flag::GPS_FIX_HOME) {
                2000
            } else {
                0
            };
            Some((fix + home + pdop + i32::from(d.gps.num_sat)) as u32)
        } else if d.feature(FEATURE_GPS) {
            Some(0)
        } else if cfg.pidValuesAsTelemetry != 0 {
            let v = match self.t2_cnt {
                0 => tuning.p,
                1 => tuning.i,
                2 => tuning.d,
                _ => tuning.rates,
            };
            let mut tmp2 = u32::from(v[0]) + (u32::from(v[1]) << 8) + (u32::from(v[2]) << 16);
            tmp2 += u32::from(self.t2_cnt) << 24;
            self.t2_cnt = self.t2_cnt.wrapping_add(1);
            if self.t2_cnt == 4 {
                self.t2_cnt = 0;
            }
            Some(tmp2)
        } else {
            None
        }
    }
}

/// Schreibt ein Byte mit Maskierung und zählt es zur Prüfsumme.
///
/// C: src/main/telemetry/smartport.c:280 (`smartPortSendByte`)
fn send_byte(c: u8, checksum: Option<&mut u16>, port: &mut impl Serial) {
    // Smart-Port-Escape-Sequenz
    if c == FSSP_DLE || c == FSSP_START_STOP {
        port.write_all(&[FSSP_DLE, c ^ FSSP_DLE_XOR]);
    } else {
        port.write_all(&[c]);
    }
    if let Some(sum) = checksum {
        // C: `frskyCheckSumStep` (src/main/rx/frsky_crc.c:25)
        *sum = sum.wrapping_add(u16::from(c));
    }
}

/// Schreibt den Rahmen mit Maskierung und Prüfsumme, die bei `checksum` beginnt.
///
/// C: src/main/telemetry/smartport.c:300 (`smartPortWriteFrameSerial`)
pub fn write_frame(payload: &Payload, checksum: u16, port: &mut impl Serial) {
    let mut sum = checksum;
    for &b in payload.iter() {
        send_byte(b, Some(&mut sum), port);
    }
    // C: `frskyCheckSumFini` (src/main/rx/frsky_crc.c:31): falten, bis es passt.
    while sum > 0xFF {
        sum = (sum & 0xFF) + (sum >> 8);
    }
    sum = 0xFF - sum;
    send_byte(sum as u8, None, port);
}
