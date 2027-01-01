// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/esc_sensor.c
//! Telemetrie der Regler nach dem KISS-Protokoll: Die Regler werden reihum um
//! einen 10-Byte-Rahmen gebeten und die Antworten ausgewertet.
//!
//! Das Öffnen der seriellen Schnittstelle bleibt beim Aufrufer (C: `escSensorInit`,
//! hier nicht im Umfang); [`EscSensor::process`] wird nur gerufen, solange der
//! Port offen ist (C: `!escSensorPort`). Das Feature `FEATURE_ESC_SENSOR` prüft
//! der Aufrufer wie in C `getEscSensorData`.

use crate::data::EscReading;
use bf_common::crc::crc8_update;

/// C: `ESC_SENSOR_BAUDRATE` (src/main/sensors/esc_sensor.c:113)
pub const BAUD: u32 = 115_200;

/// C: `ESC_BOOTTIME` (src/main/sensors/esc_sensor.c:114)
const BOOT_TIME_MS: u32 = 5_000;

/// Wartezeit nach einer Anfrage in Mikrosekunden. C: `ESC_REQUEST_TIMEOUT`
/// (src/main/sensors/esc_sensor.c:115), dort 100 ganze Millisekunden.
const REQUEST_TIMEOUT_US: u32 = 100_000;

/// C: `TELEMETRY_FRAME_SIZE` (src/main/sensors/esc_sensor.c:117)
const FRAME_SIZE: usize = 10;

/// C: `MAX_SUPPORTED_MOTORS` (src/main/target/common_defaults_post.h:434)
const MAX_MOTORS: usize = 8;

/// C: `escTlmFrameState_t` (src/main/sensors/esc_sensor.c:101)
#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameState {
    Pending,
    Complete,
    Failed,
}

/// C: `escSensorTriggerState_t` (src/main/sensors/esc_sensor.c:107)
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Startup,
    Ready,
    Pending,
}

/// Zustand der Reglertelemetrie; der Aufrufer besitzt ihn.
/// C: die `static`-Variablen in src/main/sensors/esc_sensor.c:118-136.
/// `combinedEscSensorData` und `combinedDataNeedsUpdate` (ebd. 132-133) entfallen:
/// [`EscSensor::combined`] rechnet bei jedem Aufruf neu.
pub struct EscSensor {
    /// C: `telemetryBuffer` (src/main/sensors/esc_sensor.c:118). Den Zeiger
    /// `buffer` (ebd. 120) braucht es nicht: Gelesen wird immer aus diesem Array.
    frame: [u8; FRAME_SIZE],
    /// C: `bufferSize` (src/main/sensors/esc_sensor.c:121); 0 vor der ersten Anfrage
    frame_len: u8,
    /// C: `bufferPosition` (src/main/sensors/esc_sensor.c:122)
    frame_pos: u8,
    /// C: `escSensorData` (src/main/sensors/esc_sensor.c:126)
    motors: [EscReading; MAX_MOTORS],
    /// C: `escSensorTriggerState` (src/main/sensors/esc_sensor.c:128)
    trigger: Trigger,
    /// C: `escTriggerTimestamp` (src/main/sensors/esc_sensor.c:129), hier in
    /// Mikrosekunden statt in ganzen Millisekunden, siehe [`EscSensor::process`]
    trigger_us: u32,
    /// C: `escSensorMotor` (src/main/sensors/esc_sensor.c:130)
    motor: u8,
    /// C: `totalTimeoutCount` (src/main/sensors/esc_sensor.c:135)
    timeouts: u16,
    /// C: `totalCrcErrorCount` (src/main/sensors/esc_sensor.c:136)
    crc_errors: u16,
}

impl Default for EscSensor {
    fn default() -> Self {
        Self::new()
    }
}

impl EscSensor {
    /// Alle Regler ungültig, Zähler und Ablauf am Anfang.
    /// C: `escSensorInit` ohne das Öffnen der Schnittstelle
    /// (src/main/sensors/esc_sensor.c:254)
    pub fn new() -> Self {
        Self {
            frame: [0; FRAME_SIZE],
            frame_len: 0,
            frame_pos: 0,
            motors: [EscReading {
                data_age: EscReading::INVALID,
                ..EscReading::default()
            }; MAX_MOTORS],
            trigger: Trigger::Startup,
            trigger_us: 0,
            motor: 0,
            timeouts: 0,
            crc_errors: 0,
        }
    }

    /// Ein empfangenes Byte; überzählige werden verworfen. Vor der ersten Anfrage
    /// sind Position und Länge 0, also gilt jeder Rahmen als voll und alles
    /// wird verworfen.
    /// C: `escSensorDataReceive` (src/main/sensors/esc_sensor.c:240)
    pub fn receive(&mut self, byte: u8) {
        // C: `isFrameComplete` (src/main/sensors/esc_sensor.c:150)
        if self.frame_pos == self.frame_len {
            return;
        }
        // Die Position bleibt hinter der Länge zurück, also im Puffer.
        if let Some(slot) = self.frame.get_mut(self.frame_pos as usize) {
            *slot = byte;
            self.frame_pos += 1;
        }
    }

    /// Alle 10 ms aufrufen. `Some(motor)`: diesen Regler um Telemetrie bitten
    /// (C: `motorRequestTelemetry`). Bei `motors_enabled == false` (C:
    /// `motorIsEnabled`) und bei `motor_count == 0` geschieht nichts; C teilt
    /// dort in `getEscSensorData` durch 0. Werte über 8 werden auf 8 begrenzt.
    /// C: `escSensorProcess` (src/main/sensors/esc_sensor.c:347)
    pub fn process(&mut self, now_us: u32, motors_enabled: bool, motor_count: u8) -> Option<u8> {
        if !motors_enabled || motor_count == 0 {
            return None;
        }
        let count = motor_count.min(MAX_MOTORS as u8);
        match self.trigger {
            Trigger::Startup => {
                // Wartezeit nach dem Start (let the system boot first); sie gilt
                // nur einmal und braucht keinen Schutz vor dem Überlauf.
                if now_us / 1000 >= BOOT_TIME_MS {
                    self.trigger = Trigger::Ready;
                }
                None
            }
            Trigger::Ready => {
                // Auf ganze Millisekunden abgerundet, damit die Wartezeit wie in C endet
                self.trigger_us = now_us - now_us % 1000;
                // C: `startEscDataRead(telemetryBuffer, TELEMETRY_FRAME_SIZE)`
                // (src/main/sensors/esc_sensor.c:138)
                self.frame_pos = 0;
                self.frame_len = FRAME_SIZE as u8;
                self.trigger = Trigger::Pending;
                Some(self.motor)
            }
            Trigger::Pending => {
                // C-FIX(F-087): C vergleicht `currentTimeMs < escTriggerTimestamp
                // + ESC_REQUEST_TIMEOUT` mit ganzen Millisekunden
                // (`now_us / 1000 - start_us / 1000 >= 100`) und bleibt nach einem
                // Überlauf der Mikrosekunden-Uhr bis zu 71 Minuten im Warten
                // stehen. Hier läuft die Wartezeit über `wrapping_sub` auf
                // Mikrosekunden und endet ab 100 ms; ohne Überlauf fällt der
                // Wechsel auf dieselbe Millisekunde wie in C.
                if now_us.wrapping_sub(self.trigger_us) < REQUEST_TIMEOUT_US {
                    match self.decode_frame() {
                        FrameState::Complete => {
                            self.select_next_motor(count);
                            self.trigger = Trigger::Ready;
                        }
                        FrameState::Failed => {
                            self.increase_data_age();
                            self.select_next_motor(count);
                            self.trigger = Trigger::Ready;
                            // C zählt nur bei `debug_mode = ESC_SENSOR`, weil
                            // DEBUG_SET den Zähler nur dann auswertet; hier immer.
                            self.crc_errors = self.crc_errors.wrapping_add(1);
                        }
                        FrameState::Pending => {}
                    }
                } else {
                    // Move on to next ESC, we'll come back to this one
                    self.increase_data_age();
                    self.select_next_motor(count);
                    self.trigger = Trigger::Ready;
                    self.timeouts = self.timeouts.wrapping_add(1);
                }
                None
            }
        }
    }

    /// Messwerte eines Reglers wie in C `getEscSensorData(motor)` für
    /// `motor < motorCount`; die Motorzahl prüft der Aufrufer. Für `motor >= 8`
    /// (C: hinter dem Array) kommen Nullwerte.
    /// C: `getEscSensorData` (src/main/sensors/esc_sensor.c:160)
    pub fn reading(&self, motor: u8) -> EscReading {
        self.motors.get(motor as usize).copied().unwrap_or_default()
    }

    /// Alle Regler zusammen: höchstes Alter und höchste Temperatur, Spannung und
    /// Drehzahl als Mittel, Strom und Ladung als Summe. Bei `motor_count == 0`
    /// lauter Null (C teilt dort durch 0), Werte über 8 auf 8 begrenzt. Rechnet
    /// bei jedem Aufruf neu.
    /// C: `getEscSensorData(ESC_SENSOR_COMBINED)` (src/main/sensors/esc_sensor.c:160)
    pub fn combined(&self, motor_count: u8) -> EscReading {
        let count = motor_count.min(MAX_MOTORS as u8);
        if count == 0 {
            return EscReading::default();
        }
        let mut combined = EscReading::default();
        for reading in self.motors.iter().take(count as usize) {
            combined.data_age = combined.data_age.max(reading.data_age);
            combined.temperature = combined.temperature.max(reading.temperature);
            // C lässt die Feldtypen überlaufen: `uint16_t` bzw. `int16_t`.
            combined.voltage = combined.voltage.wrapping_add(reading.voltage);
            combined.current = combined.current.wrapping_add(reading.current);
            combined.consumption = combined.consumption.wrapping_add(reading.consumption);
            combined.rpm = combined.rpm.wrapping_add(reading.rpm);
        }
        // C teilt in `int` und kürzt das Ergebnis auf den Feldtyp zurück.
        combined.voltage = (i32::from(combined.voltage) / i32::from(count)) as u16;
        combined.rpm = (i32::from(combined.rpm) / i32::from(count)) as i16;
        combined
    }

    /// Zahl der Zeitüberschreitungen. C: `totalTimeoutCount`
    /// (src/main/sensors/esc_sensor.c:135), dort nur bei `debug_mode = ESC_SENSOR`.
    pub fn timeouts(&self) -> u16 {
        self.timeouts
    }

    /// Zahl der Rahmen mit falscher Prüfsumme. C: `totalCrcErrorCount`
    /// (src/main/sensors/esc_sensor.c:136), dort nur bei `debug_mode = ESC_SENSOR`.
    pub fn crc_errors(&self) -> u16 {
        self.crc_errors
    }

    /// Wertet einen vollen Rahmen aus.
    /// C: `decodeEscFrame` (src/main/sensors/esc_sensor.c:295)
    fn decode_frame(&mut self) -> FrameState {
        // C: `isFrameComplete` (src/main/sensors/esc_sensor.c:150)
        if self.frame_pos != self.frame_len {
            return FrameState::Pending;
        }
        // C: `calculateCrc8(telemetryBuffer, TELEMETRY_FRAME_SIZE - 1)` über die
        // ersten 9 Bytes, Saat 0, Polynom 0x07 (src/main/sensors/esc_sensor.c:285);
        // das letzte Byte enthält die empfangene Prüfsumme.
        if crc8_update(0, &self.frame[..FRAME_SIZE - 1], 0x07) != self.frame[FRAME_SIZE - 1] {
            return FrameState::Failed;
        }
        // C schiebt je zwei Bytes zu `int` zusammen und weist sie den Feldtypen
        // zu: `voltage`, `current` und `consumption` bleiben positiv, `rpm`
        // wird vorzeichenbehaftet auf 16 Bit gekürzt.
        let reading = EscReading {
            current: i32::from(u16::from_be_bytes([self.frame[3], self.frame[4]])),
            consumption: i32::from(u16::from_be_bytes([self.frame[5], self.frame[6]])),
            voltage: u16::from_be_bytes([self.frame[1], self.frame[2]]),
            rpm: i16::from_be_bytes([self.frame[7], self.frame[8]]),
            temperature: self.frame[0],
            data_age: 0,
            _pad: [0; 2],
        };
        // C schreibt `escSensorData[escSensorMotor]`. Liegt der Index ausserhalb
        // (nur wenn die Motorzahl zur Laufzeit unter ihn schrumpft), schreibt C
        // neben das Array; das wird nicht nachgebildet.
        if let Some(slot) = self.motors.get_mut(self.motor as usize) {
            *slot = reading;
        }
        FrameState::Complete
    }

    /// Alter des aktuellen Reglers um eins erhöhen, bis `ESC_DATA_INVALID`.
    /// C: `increaseDataAge` (src/main/sensors/esc_sensor.c:328)
    fn increase_data_age(&mut self) {
        if let Some(slot) = self.motors.get_mut(self.motor as usize) {
            // C: `ESC_DATA_INVALID` (src/main/sensors/esc_sensor.h:44)
            if slot.data_age < EscReading::INVALID {
                slot.data_age += 1;
            }
        }
    }

    /// C: `selectNextMotor` (src/main/sensors/esc_sensor.c:337)
    fn select_next_motor(&mut self, count: u8) {
        self.motor = self.motor.wrapping_add(1);
        if self.motor >= count {
            self.motor = 0;
        }
    }
}
