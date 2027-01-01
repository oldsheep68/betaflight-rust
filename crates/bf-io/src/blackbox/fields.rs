// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/blackbox/blackbox.c
//! Felder der Aufzeichnung, wie sie in den Kopfzeilen stehen. Aus den Tabellen des Originals erzeugt.
//!
//! Die Beschreibung kodiert nichts: `frames` muss genau das schreiben, was hier versprochen wird.

use super::condition;

/// C: `blackboxDeltaFieldDefinition_t`, `blackboxConditionalFieldDefinition_t`, `blackboxSimpleFieldDefinition_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    /// Nummer in eckigen Klammern hinter dem Namen, -1: keine
    pub index: i8,
    /// Vorzeichen, Vorhersage, Kodierung; bei I/P-Rahmen dazu Vorhersage und Kodierung im P-Rahmen, sonst 0
    pub columns: [u8; 5],
    /// Eine Bedingung aus [`condition`]
    pub condition: u8,
}

const fn field(name: &'static str, index: i8, columns: [u8; 5], condition: u8) -> Field {
    Field {
        name,
        index,
        columns,
        condition,
    }
}

/// I- und P-Rahmen. C: `blackboxMainFields`
pub static MAIN: [Field; 74] = [
    field("loopIteration", -1, [0, 0, 1, 6, 9], condition::ALWAYS),
    field("time", -1, [0, 0, 1, 2, 0], condition::ALWAYS),
    field("axisP", 0, [1, 0, 0, 1, 0], condition::PID),
    field("axisP", 1, [1, 0, 0, 1, 0], condition::PID),
    field("axisP", 2, [1, 0, 0, 1, 0], condition::PID),
    field("axisI", 0, [1, 0, 0, 1, 7], condition::PID),
    field("axisI", 1, [1, 0, 0, 1, 7], condition::PID),
    field("axisI", 2, [1, 0, 0, 1, 7], condition::PID),
    field("axisD", 0, [1, 0, 0, 1, 0], condition::NONZERO_PID_D_0),
    field("axisD", 1, [1, 0, 0, 1, 0], condition::NONZERO_PID_D_0 + 1),
    field("axisD", 2, [1, 0, 0, 1, 0], condition::NONZERO_PID_D_0 + 2),
    field("axisF", 0, [1, 0, 0, 1, 0], condition::PID),
    field("axisF", 1, [1, 0, 0, 1, 0], condition::PID),
    field("axisF", 2, [1, 0, 0, 1, 0], condition::PID),
    field("rcCommand", 0, [1, 0, 0, 1, 8], condition::RC_COMMANDS),
    field("rcCommand", 1, [1, 0, 0, 1, 8], condition::RC_COMMANDS),
    field("rcCommand", 2, [1, 0, 0, 1, 8], condition::RC_COMMANDS),
    field("rcCommand", 3, [0, 0, 1, 1, 8], condition::RC_COMMANDS),
    field("setpoint", 0, [1, 0, 0, 1, 8], condition::SETPOINT),
    field("setpoint", 1, [1, 0, 0, 1, 8], condition::SETPOINT),
    field("setpoint", 2, [1, 0, 0, 1, 8], condition::SETPOINT),
    field("setpoint", 3, [1, 0, 0, 1, 8], condition::SETPOINT),
    field("vbatLatest", -1, [0, 9, 3, 1, 6], condition::VBAT),
    field(
        "amperageLatest",
        -1,
        [1, 0, 0, 1, 6],
        condition::AMPERAGE_ADC,
    ),
    field("magADC", 0, [1, 0, 0, 1, 6], condition::MAG),
    field("magADC", 1, [1, 0, 0, 1, 6], condition::MAG),
    field("magADC", 2, [1, 0, 0, 1, 6], condition::MAG),
    field("baroAlt", -1, [1, 0, 0, 1, 6], condition::BARO),
    field("surfaceRaw", -1, [1, 0, 0, 1, 6], condition::RANGEFINDER),
    field("rssi", -1, [0, 0, 1, 1, 6], condition::RSSI),
    field("gyroADC", 0, [1, 0, 0, 3, 0], condition::GYRO),
    field("gyroADC", 1, [1, 0, 0, 3, 0], condition::GYRO),
    field("gyroADC", 2, [1, 0, 0, 3, 0], condition::GYRO),
    field("gyroUnfilt", 0, [1, 0, 0, 3, 0], condition::GYROUNFILT),
    field("gyroUnfilt", 1, [1, 0, 0, 3, 0], condition::GYROUNFILT),
    field("gyroUnfilt", 2, [1, 0, 0, 3, 0], condition::GYROUNFILT),
    field("accSmooth", 0, [1, 0, 0, 3, 0], condition::ACC),
    field("accSmooth", 1, [1, 0, 0, 3, 0], condition::ACC),
    field("accSmooth", 2, [1, 0, 0, 3, 0], condition::ACC),
    field("imuQuaternion", 0, [1, 0, 0, 3, 0], condition::ATTITUDE),
    field("imuQuaternion", 1, [1, 0, 0, 3, 0], condition::ATTITUDE),
    field("imuQuaternion", 2, [1, 0, 0, 3, 0], condition::ATTITUDE),
    field("debug", 0, [1, 0, 0, 3, 0], condition::DEBUG_LOG),
    field("debug", 1, [1, 0, 0, 3, 0], condition::DEBUG_LOG),
    field("debug", 2, [1, 0, 0, 3, 0], condition::DEBUG_LOG),
    field("debug", 3, [1, 0, 0, 3, 0], condition::DEBUG_LOG),
    field("debug", 4, [1, 0, 0, 3, 0], condition::DEBUG_LOG),
    field("debug", 5, [1, 0, 0, 3, 0], condition::DEBUG_LOG),
    field("debug", 6, [1, 0, 0, 3, 0], condition::DEBUG_LOG),
    field("debug", 7, [1, 0, 0, 3, 0], condition::DEBUG_LOG),
    field("motor", 0, [0, 11, 1, 3, 0], condition::AT_LEAST_MOTORS_1),
    field(
        "motor",
        1,
        [0, 5, 0, 3, 0],
        condition::AT_LEAST_MOTORS_1 + 1,
    ),
    field(
        "motor",
        2,
        [0, 5, 0, 3, 0],
        condition::AT_LEAST_MOTORS_1 + 2,
    ),
    field(
        "motor",
        3,
        [0, 5, 0, 3, 0],
        condition::AT_LEAST_MOTORS_1 + 3,
    ),
    field(
        "motor",
        4,
        [0, 5, 0, 3, 0],
        condition::AT_LEAST_MOTORS_1 + 4,
    ),
    field(
        "motor",
        5,
        [0, 5, 0, 3, 0],
        condition::AT_LEAST_MOTORS_1 + 5,
    ),
    field(
        "motor",
        6,
        [0, 5, 0, 3, 0],
        condition::AT_LEAST_MOTORS_1 + 6,
    ),
    field(
        "motor",
        7,
        [0, 5, 0, 3, 0],
        condition::AT_LEAST_MOTORS_1 + 7,
    ),
    field("servo", 0, [0, 8, 6, 1, 6], condition::SERVOS),
    field("servo", 1, [0, 8, 6, 1, 6], condition::SERVOS),
    field("servo", 2, [0, 8, 6, 1, 6], condition::SERVOS),
    field("servo", 3, [0, 8, 6, 1, 6], condition::SERVOS),
    field("servo", 4, [0, 8, 6, 1, 6], condition::SERVOS),
    field("servo", 5, [0, 8, 6, 1, 6], condition::SERVOS),
    field("servo", 6, [0, 8, 6, 1, 6], condition::SERVOS),
    field("servo", 7, [0, 8, 6, 1, 6], condition::SERVOS),
    field("eRPM", 0, [0, 0, 1, 1, 0], condition::MOTOR_1_HAS_RPM),
    field("eRPM", 1, [0, 0, 1, 1, 0], condition::MOTOR_1_HAS_RPM + 1),
    field("eRPM", 2, [0, 0, 1, 1, 0], condition::MOTOR_1_HAS_RPM + 2),
    field("eRPM", 3, [0, 0, 1, 1, 0], condition::MOTOR_1_HAS_RPM + 3),
    field("eRPM", 4, [0, 0, 1, 1, 0], condition::MOTOR_1_HAS_RPM + 4),
    field("eRPM", 5, [0, 0, 1, 1, 0], condition::MOTOR_1_HAS_RPM + 5),
    field("eRPM", 6, [0, 0, 1, 1, 0], condition::MOTOR_1_HAS_RPM + 6),
    field("eRPM", 7, [0, 0, 1, 1, 0], condition::MOTOR_1_HAS_RPM + 7),
];

/// Position, Rahmen G. C: `blackboxGpsGFields`
pub static GPS: [Field; 11] = [
    field(
        "time",
        -1,
        [0, 10, 1, 0, 0],
        condition::NOT_LOGGING_EVERY_FRAME,
    ),
    field("GPS_numSat", -1, [0, 0, 1, 0, 0], condition::ALWAYS),
    field("GPS_coord", 0, [1, 7, 0, 0, 0], condition::ALWAYS),
    field("GPS_coord", 1, [1, 7, 0, 0, 0], condition::ALWAYS),
    field("GPS_altitude", -1, [1, 0, 0, 0, 0], condition::ALWAYS),
    field("GPS_speed", -1, [0, 0, 1, 0, 0], condition::ALWAYS),
    field("GPS_ground_course", -1, [0, 0, 1, 0, 0], condition::ALWAYS),
    field("GPS_velned", 0, [1, 0, 0, 0, 0], condition::ALWAYS),
    field("GPS_velned", 1, [1, 0, 0, 0, 0], condition::ALWAYS),
    field("GPS_velned", 2, [1, 0, 0, 0, 0], condition::ALWAYS),
    field("GPS_time", -1, [0, 0, 1, 0, 0], condition::ALWAYS),
];

/// Startpunkt, Rahmen H. C: `blackboxGpsHFields`
pub static GPS_HOME: [Field; 4] = [
    field("GPS_home", 0, [1, 0, 0, 0, 0], condition::ALWAYS),
    field("GPS_home", 1, [1, 0, 0, 0, 0], condition::ALWAYS),
    field("GPS_home", 2, [1, 0, 0, 0, 0], condition::ALWAYS),
    field("GPS_home_epoch", -1, [0, 0, 1, 0, 0], condition::ALWAYS),
];

/// Selten geänderte Werte, Rahmen S. C: `blackboxSlowFields`
pub static SLOW: [Field; 5] = [
    field("flightModeFlags", -1, [0, 0, 1, 0, 0], condition::ALWAYS),
    field("stateFlags", -1, [0, 0, 1, 0, 0], condition::ALWAYS),
    field("failsafePhase", -1, [0, 0, 7, 0, 0], condition::ALWAYS),
    field("rxSignalReceived", -1, [0, 0, 7, 0, 0], condition::ALWAYS),
    field(
        "rxFlightChannelsValid",
        -1,
        [0, 0, 7, 0, 0],
        condition::ALWAYS,
    ),
];
