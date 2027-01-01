// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/blackbox/blackbox.c
//! Bedingungen für die aufgezeichneten Felder und ihre Beschreibung in den Kopfzeilen.
//!
//! [`Inputs::conditions`] legt fest, welche Felder aufgezeichnet werden (`blackboxBuildConditionCache`),
//! [`FieldSender`] schreibt die Kopfzeilen `H Field …` stückweise (`sendFieldDefinition`).

use super::fields::Field;
use super::{condition, field, Budget, Conditions, Device};
use crate::data::sensors;
use bf_common::printf::{format, Arg};

/// C: `VOLTAGE_METER_NONE` (src/main/sensors/voltage.h:40)
const VOLTAGE_METER_NONE: u8 = 0;
/// C: `CURRENT_METER_NONE` (src/main/sensors/current.h:27)
const CURRENT_METER_NONE: u8 = 0;
/// C: `CURRENT_METER_VIRTUAL` (src/main/sensors/current.h:29)
const CURRENT_METER_VIRTUAL: u8 = 2;
/// C: `DEBUG_NONE` (src/main/build/debug.h:112)
const DEBUG_NONE: u8 = 0;

/// Namen der Kopfzeilen. C: `blackboxFieldHeaderNames` (src/main/blackbox/blackbox.c:139)
const HEADER_NAMES: [&str; 6] = [
    "name",
    "signed",
    "predictor",
    "encoding",
    "predictor",
    "encoding",
];

/// C: `BLACKBOX_DELTA_FIELD_HEADER_COUNT` (src/main/blackbox/blackbox.c:158)
const DELTA_HEADER_COUNT: u32 = 6;
/// C: `BLACKBOX_SIMPLE_FIELD_HEADER_COUNT` (src/main/blackbox/blackbox.c:159)
const SIMPLE_HEADER_COUNT: u32 = 4;

/// Woraus sich die Bedingungen ergeben
#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    /// C: blackboxConfig()->fields_disabled_mask
    pub disabled_mask: u32,
    pub motor_count: u8,
    /// C: useDshotTelemetry
    pub dshot_telemetry: bool,
    /// C: hasServos()
    pub servos: bool,
    /// Bits aus crate::data::sensors
    pub sensors: u32,
    /// C: batteryConfig()->voltageMeterSource, currentMeterSource
    pub voltage_meter: u8,
    pub current_meter: u8,
    /// C: isRssiConfigured()
    pub rssi_configured: bool,
    pub debug_mode: u8,
    /// C: currentPidProfile->pid[i].D
    pub pid_d: [u8; 3],
    pub i_interval: i16,
    pub p_interval: i8,
}

impl Inputs {
    /// `field` aus super::field. C: isFieldEnabled (src/main/blackbox/blackbox.c:498)
    pub fn enabled(&self, field: u8) -> bool {
        self.disabled_mask & 1u32.wrapping_shl(u32::from(field)) == 0
    }

    /// Eine Bedingung einzeln prüfen. C: testBlackboxConditionUncached
    /// (src/main/blackbox/blackbox.c:503)
    ///
    /// `USE_WING` und `USE_PITOT` gibt es in der Portierung nicht; deren Zweige
    /// entfallen wie im Original ohne die Schalter (Fall `default`: `false`).
    fn test_condition(&self, cond: u8) -> bool {
        if cond == condition::ALWAYS {
            return true;
        }
        if (condition::AT_LEAST_MOTORS_1..=condition::AT_LEAST_MOTORS_1 + 7).contains(&cond) {
            return u32::from(self.motor_count)
                >= u32::from(cond - condition::AT_LEAST_MOTORS_1 + 1)
                && self.enabled(field::MOTOR);
        }
        if (condition::MOTOR_1_HAS_RPM..=condition::MOTOR_1_HAS_RPM + 7).contains(&cond) {
            return u32::from(self.motor_count) >= u32::from(cond - condition::MOTOR_1_HAS_RPM + 1)
                && self.dshot_telemetry
                && self.enabled(field::RPM);
        }
        if cond == condition::SERVOS {
            return self.servos && self.enabled(field::SERVO);
        }
        if cond == condition::MAG {
            return self.sensors & sensors::MAG != 0 && self.enabled(field::MAG);
        }
        if cond == condition::BARO {
            return self.sensors & sensors::BARO != 0 && self.enabled(field::ALTITUDE);
        }
        if cond == condition::VBAT {
            return self.voltage_meter != VOLTAGE_METER_NONE && self.enabled(field::BATTERY);
        }
        if cond == condition::AMPERAGE_ADC {
            return self.current_meter != CURRENT_METER_NONE
                && self.current_meter != CURRENT_METER_VIRTUAL
                && self.enabled(field::BATTERY);
        }
        if cond == condition::RANGEFINDER {
            return self.sensors & sensors::RANGEFINDER != 0 && self.enabled(field::ALTITUDE);
        }
        if cond == condition::RSSI {
            return self.rssi_configured && self.enabled(field::RSSI);
        }
        if cond == condition::PID {
            return self.enabled(field::PID);
        }
        if (condition::NONZERO_PID_D_0..=condition::NONZERO_PID_D_0 + 2).contains(&cond) {
            let axis = usize::from(cond - condition::NONZERO_PID_D_0);
            return self.pid_d.get(axis).copied().unwrap_or(0) != 0 && self.enabled(field::PID);
        }
        if cond == condition::RC_COMMANDS {
            return self.enabled(field::RC_COMMANDS);
        }
        if cond == condition::SETPOINT {
            return self.enabled(field::SETPOINT);
        }
        if cond == condition::NOT_LOGGING_EVERY_FRAME {
            // C vergleicht int8_t mit int16_t, beide zu int erweitert
            return i32::from(self.p_interval) != i32::from(self.i_interval);
        }
        if cond == condition::GYRO {
            return self.enabled(field::GYRO);
        }
        if cond == condition::GYROUNFILT {
            return self.enabled(field::GYROUNFILT);
        }
        if cond == condition::ACC {
            return self.sensors & sensors::ACC != 0 && self.enabled(field::ACC);
        }
        if cond == condition::DEBUG_LOG {
            return self.debug_mode != DEBUG_NONE && self.enabled(field::DEBUG_LOG);
        }
        if cond == condition::ATTITUDE {
            return self.sensors & sensors::ACC != 0 && self.enabled(field::ATTITUDE);
        }
        // TRICOPTER hat im Original keinen Zweig, NEVER und alles andere ist false
        false
    }

    /// C: blackboxBuildConditionCache (src/main/blackbox/blackbox.c:618)
    pub fn conditions(&self) -> Conditions {
        let mut cache = 0u64;
        let mut cond = condition::ALWAYS;
        while cond <= condition::NEVER {
            if self.test_condition(cond) {
                cache |= 1u64 << cond;
            }
            cond += 1;
        }
        Conditions(cache)
    }
}

/// Schreibt die Beschreibung einer Rahmenart stückweise. C: xmitState, needComma
#[derive(Clone, Copy, Debug, Default)]
pub struct FieldSender {
    /// C: `xmitState.headerIndex`
    header_index: u32,
    /// C: `xmitState.u.fieldIndex` um 1 erhöht: 0 entspricht dem C-Wert -1
    /// (Zeilenanfang steht noch aus), damit `Default` dem Anfangszustand entspricht
    field_index: u32,
    /// C: `needComma`
    need_comma: bool,
}

impl FieldSender {
    pub fn new() -> Self {
        Self::default()
    }

    /// Einmal je Takt; `true`: es kommt noch mehr. `main` ist die Rahmenart, `delta` die
    /// des zugehörigen P-Rahmens. C: sendFieldDefinition
    /// (src/main/blackbox/blackbox.c:1393)
    pub fn send(
        &mut self,
        main: u8,
        delta: Option<u8>,
        fields: &[Field],
        conditions: Conditions,
        device: &mut impl Device,
        budget: &mut Budget,
    ) -> bool {
        let header_count = if delta.is_some() {
            DELTA_HEADER_COUNT
        } else {
            SIMPLE_HEADER_COUNT
        };
        let field_count = fields.len() as u32;

        /*
         * We're chunking up the header data so we don't exceed our datarate. So we'll be called multiple times to transmit
         * the whole header.
         */

        // On our first call we need to print the name of the header and a colon
        if self.field_index == 0 {
            if self.header_index >= header_count {
                return false; // Someone probably called us again after we had already completed transmission
            }
            let Some(&name) = HEADER_NAMES.get(self.header_index as usize) else {
                return false;
            };
            // strlen("H Field x :") + strlen(Name)
            let chars = 11 + name.len() as i32;
            if !budget.reserve(device, chars) {
                return true; // Try again later
            }
            let frame = match delta {
                Some(delta) if self.header_index >= SIMPLE_HEADER_COUNT => delta,
                _ => main,
            };
            let mut written = 0i32;
            let mut put = |byte: u8| {
                device.write(byte);
                written += 1;
            };
            format(&mut put, "H Field %c %s:", &[Arg::C(frame), Arg::S(name)]);
            budget.0 -= written;
            self.field_index = 1;
            self.need_comma = false;
        }

        // The longest we expect an integer to be as a string:
        const LONGEST_INTEGER_STRLEN: i32 = 2;

        while self.field_index <= field_count {
            let Some(def) = fields.get((self.field_index - 1) as usize) else {
                break;
            };
            if conditions.has(def.condition) {
                // First (over)estimate the length of the string we want to print
                let mut bytes = 1; // Leading comma
                if self.header_index == 0 {
                    // The first header is a field name
                    bytes += def.name.len() as i32 + 2 + LONGEST_INTEGER_STRLEN;
                } else {
                    // The other headers are integers
                    bytes += LONGEST_INTEGER_STRLEN;
                }
                // Now perform the write if the buffer is large enough
                if !budget.reserve(device, bytes) {
                    // Ran out of space!
                    return true;
                }
                budget.0 -= bytes;
                if self.need_comma {
                    device.write(b',');
                } else {
                    self.need_comma = true;
                }
                if self.header_index == 0 {
                    for &byte in def.name.as_bytes() {
                        device.write(byte);
                    }
                    // Do we need to print an index in brackets after the name?
                    if def.index != -1 {
                        let mut put = |byte: u8| device.write(byte);
                        format(&mut put, "[%d]", &[Arg::I(i32::from(def.index))]);
                    }
                } else {
                    // The other headers are integers
                    let value = def
                        .columns
                        .get((self.header_index - 1) as usize)
                        .copied()
                        .unwrap_or(0);
                    let mut put = |byte: u8| device.write(byte);
                    format(&mut put, "%d", &[Arg::I(i32::from(value))]);
                }
            }
            self.field_index += 1;
        }

        // Did we complete this line?
        if self.field_index == field_count + 1 && budget.reserve(device, 1) {
            budget.0 -= 1;
            device.write(b'\n');
            self.header_index += 1;
            self.field_index = 0;
        }

        self.header_index < header_count
    }
}
