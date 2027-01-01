// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/crsf.c

//! Rahmen für die CRSF-Telemetrie (TBS Crossfire, Tracer, ExpressLRS).
//! Das Öffnen, Teilen und Schliessen der Schnittstelle sowie der Sendeplan liegen beim Aufrufer.

use super::Frame;
use crate::data::{flight_mode, mode_box, state_flag, FlightData};
use bf_config::gen_pg::TelemetryConfig;
use bf_config::validate_rx::FEATURE_GPS;

// Rahmenarten und Adressen, C: src/main/rx/crsf_protocol.h:50-157
const CRSF_SYNC_BYTE: u8 = 0xC8;
const CRSF_FRAMETYPE_GPS: u8 = 0x02;
const CRSF_FRAMETYPE_GPS_TIME: u8 = 0x03;
const CRSF_FRAMETYPE_GPS_EXTENDED: u8 = 0x06;
const CRSF_FRAMETYPE_VARIO_SENSOR: u8 = 0x07;
const CRSF_FRAMETYPE_BATTERY_SENSOR: u8 = 0x08;
const CRSF_FRAMETYPE_BARO_ALTITUDE: u8 = 0x09;
const CRSF_FRAMETYPE_HEARTBEAT: u8 = 0x0B;
const CRSF_FRAMETYPE_BARO: u8 = 0x11;
const CRSF_FRAMETYPE_MAG: u8 = 0x12;
const CRSF_FRAMETYPE_ATTITUDE: u8 = 0x1E;
const CRSF_FRAMETYPE_FLIGHT_MODE: u8 = 0x21;
const CRSF_FRAMETYPE_DEVICE_INFO: u8 = 0x29;
const CRSF_ADDRESS_FLIGHT_CONTROLLER: u8 = 0xC8;
const CRSF_ADDRESS_RADIO_TRANSMITTER: u8 = 0xEA;

/// C: src/main/telemetry/crsf.c:83-84
const CRSF_DEVICEINFO_VERSION: u8 = 0x01;
const CRSF_DEVICEINFO_PARAMETER_COUNT: u8 = 0;

/// C: src/main/io/gps.h:39
const GPS_MIN_SAT_COUNT: u8 = 4;

/// C: src/main/telemetry/crsf.c:276 (`crsfFrameGps`)
pub fn gps(d: &FlightData) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_GPS, |w| {
        // CRSF und Betaflight benutzen dieselbe Einheit für Grad
        w.u32_be(d.gps.lat as u32);
        w.u32_be(d.gps.lon as u32);
        // groundSpeed ist in cm/s
        w.u16_be(((u32::from(d.gps.ground_speed) * 36 + 50) / 100) as u16);
        // groundCourse ist Grad * 10
        w.u16_be(d.gps.ground_course.wrapping_mul(10));
        // Höhe auf 0 bis 5000 m begrenzen
        w.u16_be((d.gps.alt_cm / 100 + 1000).clamp(0, 5000) as u16);
        w.u8(d.gps.num_sat);
    })
}

/// C: src/main/telemetry/crsf.c:300 (`crsfFrameGpsTime`)
pub fn gps_time(d: &FlightData) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_GPS_TIME, |w| {
        w.u16_be(d.gps.year);
        w.u8(d.gps.month);
        w.u8(d.gps.day);
        w.u8(d.gps.hour);
        w.u8(d.gps.min);
        w.u8(d.gps.sec);
        w.u16_be(d.gps.millis);
    })
}

/// C: src/main/telemetry/crsf.c:329 (`crsfFrameGpsExtended`)
pub fn gps_extended(d: &FlightData) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_GPS_EXTENDED, |w| {
        // Fix-Art aus der Satellitenzahl ableiten (1=kein Fix, 2=2D, 3=3D)
        let fix_type = if !d.state(state_flag::GPS_FIX) {
            1
        } else if d.gps.num_sat < GPS_MIN_SAT_COUNT {
            2
        } else {
            3
        };
        w.u8(fix_type);
        let [vel_n, vel_e, vel_d] = d.gps.velocity;
        w.u16_be(vel_n as u16);
        w.u16_be(vel_e as u16);
        // velD negieren (NED nach NEU), INT16_MIN auf INT16_MAX begrenzen
        let vel_u = if vel_d == i16::MIN {
            i16::MAX
        } else {
            vel_d.wrapping_neg()
        };
        w.u16_be(vel_u as u16);
        // sAcc ist in mm/s, hier cm/s
        w.u16_be((d.gps.s_acc / 10) as u16);
        // headAcc ist in 1e-5 Grad, hier 0,1 Grad
        w.u16_be((d.gps.head_acc / 10000) as u16);
        // altCm ist in cm, hier m
        w.u16_be((d.gps.alt_cm / 100) as u16);
        // hAcc und vAcc sind in mm, hier cm
        w.u16_be((d.gps.h_acc / 10) as u16);
        w.u16_be((d.gps.v_acc / 10) as u16);
        w.u8(0);
        // hdop und vdop sind mal 100 skaliert, hier 0,1 Einheiten
        w.u8((d.gps.hdop / 10).min(u16::from(u8::MAX)) as u8);
        w.u8((d.gps.vdop / 10).min(u16::from(u8::MAX)) as u8);
    })
}

/// C: src/main/telemetry/crsf.c:399 (`crsfFrameVarioSensor`)
pub fn vario(d: &FlightData) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_VARIO_SENSOR, |w| {
        w.u16_be(d.vario as u16);
    })
}

/// C: src/main/telemetry/crsf.c:414 (`crsfFrameBaro`)
pub fn baro(d: &FlightData) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_BARO, |w| {
        w.u32_be(d.baro_pressure as u32);
        // CRSF und Betaflight benutzen dieselbe Einheit für Grad
        w.u32_be(d.baro_temperature as u32);
    })
}

/// C: src/main/telemetry/crsf.c:432 (`crsfFrameMag`)
pub fn mag(d: &FlightData) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_MAG, |w| {
        let [x, y, z] = d.mag_adc;
        w.u16_be((x * 3.0) as i16 as u16);
        w.u16_be((y * 3.0) as i16 as u16);
        w.u16_be((z * 3.0) as i16 as u16);
    })
}

/// C: src/main/telemetry/crsf.c:451 (`crsfFrameBatterySensor`)
pub fn battery(d: &FlightData, cfg: &TelemetryConfig) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_BATTERY_SENSOR, |w| {
        if cfg.report_cell_voltage != 0 {
            // vbat ist in Einheiten von 0,01 V
            w.u16_be(((u32::from(d.battery.average_cell_voltage()) + 5) / 10) as u16);
        } else {
            w.u16_be(d.battery.legacy_voltage());
        }
        w.u16_be((d.battery.amperage / 10) as u16);
        let mah_drawn = d.battery.mah_drawn as u32;
        w.u8((mah_drawn >> 16) as u8);
        w.u8((mah_drawn >> 8) as u8);
        w.u8(mah_drawn as u8);
        w.u8(d.battery.percentage_remaining());
    })
}

/// Höhe in Dezimetern in 16 Bit packen. Wegen des OpenTX-Verhaltens, jeden Wert 0xFFFF
/// als falsch zu zählen, ist der maximale Sendewert auf 0xFFFE (32766 Meter) begrenzt.
/// C: src/main/telemetry/crsf.c:481 (`calcAltitudePacked`)
fn calc_altitude_packed(altitude_dm: i32) -> u16 {
    const ALT_DM_OFFSET: i32 = 10000;
    let val_dm = altitude_dm.wrapping_add(ALT_DM_OFFSET);
    if val_dm < 0 {
        return 0; // zu tief, Minimum zurückgeben
    }
    if val_dm < 0x8000 {
        return val_dm as u16; // 15 Bit für dm-Wert mit Offset
    }
    // positiver 15-Bit-Wert in Metern, mit OpenTX-Grenze
    (((altitude_dm.wrapping_add(5)) / 10).min(0x7fffe) | 0x8000) as u16
}

/// Vertikale Geschwindigkeit logarithmisch in 8 Bit packen.
/// C: src/main/telemetry/crsf.c:492 (`calcVerticalSpeedPacked`)
fn calc_vertical_speed_packed(vertical_speed: i16) -> i8 {
    // Linearitätskoeffizient: grössere Werte führen zu linearerer Ausgabe
    const KL: f32 = 100.0;
    // Bereichskoeffizient, von Hand gesetzt für Gleichheit von Packen und Auspacken
    const KR: f32 = 0.026;
    let sign: i32 = if vertical_speed < 0 { -1 } else { 1 };
    // C rechnet `verticalSpeed * sign` in int; -32768 * -1 = 32768 ist erlaubt
    let product = i32::from(vertical_speed) * sign;
    let result32 = (libm::rintf(log_approx(product as f32 / KL + 1.0) / KR) as i32) * sign;
    result32.clamp(i32::from(i8::MIN), i32::from(i8::MAX)) as i8
}

/// C: src/main/telemetry/crsf.c:514 (`crsfFrameAltitude`)
pub fn altitude(d: &FlightData) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_BARO_ALTITUDE, |w| {
        w.u16_be(calc_altitude_packed(
            ((d.baro_altitude + 5.0) / 10.0) as i32,
        ));
        w.u8(calc_vertical_speed_packed(d.vario) as u8);
    })
}

/// C: src/main/telemetry/crsf.c:530 (`crsfFrameHeartbeat`)
pub fn heartbeat() -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_HEARTBEAT, |w| {
        w.u16_be(u16::from(CRSF_ADDRESS_FLIGHT_CONTROLLER));
    })
}

/// Winkel in Dezigrad nach Radiant/10000 umrechnen, auf +/-180 Grad reduziert.
/// C: src/main/telemetry/crsf.c:584 (`decidegrees2Radians10000`)
fn decidegrees_to_radians10000(mut angle_decidegree: i16) -> i16 {
    const RAD: f32 = core::f32::consts::PI / 180.0;
    while angle_decidegree > 1800 {
        angle_decidegree = angle_decidegree.wrapping_sub(3600);
    }
    while angle_decidegree < -1800 {
        angle_decidegree = angle_decidegree.wrapping_add(3600);
    }
    (RAD * 1000.0 * f32::from(angle_decidegree)) as i16
}

/// C: src/main/telemetry/crsf.c:596 (`crsfFrameAttitude`)
pub fn attitude(d: &FlightData) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_ATTITUDE, |w| {
        // C: attitude.values.{pitch, roll, yaw}; raw[0]=roll, raw[1]=pitch, raw[2]=yaw
        let [roll, pitch, yaw] = d.attitude;
        w.u16_be(decidegrees_to_radians10000(pitch) as u16);
        w.u16_be(decidegrees_to_radians10000(roll) as u16);
        w.u16_be(decidegrees_to_radians10000(yaw) as u16);
    })
}

/// `rescue_min_sats`: Mindestzahl Satelliten, wenn GPS Rescue eingerichtet ist
/// (C: `gpsRescueIsConfigured()` und `gpsRescueConfig()->minSats`).
///
/// C: src/main/telemetry/crsf.c:610 (`crsfFrameFlightMode`)
pub fn flight_mode(d: &FlightData, rescue_min_sats: Option<u8>) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_FLIGHT_MODE, |w| {
        // Acro ist die Standard-Betriebsart, absteigende Reihenfolge der Wichtigkeit
        let mode: &[u8] = if d.mode(flight_mode::FAILSAFE) || d.active(mode_box::FAILSAFE) {
            b"!FS!"
        } else if d.mode(flight_mode::GPS_RESCUE) || d.active(mode_box::GPS_RESCUE) {
            // flightPlanNavIsRescuePlanActive() ist false
            b"RTH"
        } else if d.mode(flight_mode::PASSTHRU) {
            b"PASS"
        } else if d.mode(flight_mode::POS_HOLD) {
            // Position Hold und Altitude Hold erzwingen beide Angle, deshalb zuerst prüfen
            if d.pos_hold_failure != 0 {
                b"PHFL"
            } else {
                b"POSH"
            }
        } else if d.mode(flight_mode::ALT_HOLD) {
            b"ALTH"
        } else if d.mode(flight_mode::ANGLE) {
            b"ANGL"
        } else if d.mode(flight_mode::HORIZON) {
            b"HOR"
        } else if d.mode(flight_mode::CHIRP) {
            b"CHIR"
        } else if d.airmode != 0 {
            b"AIR"
        } else {
            b"ACRO"
        };
        w.data(mode);
        if !d.armed() && !d.mode(flight_mode::FAILSAFE) {
            // * = bereit zum Scharfschalten, ! = Scharfschalten gesperrt, ? = GPS-Rettung gesperrt
            let gps_rescue_disabled = d.feature(FEATURE_GPS)
                && rescue_min_sats.is_some_and(|min_sats| d.gps.num_sat < min_sats)
                && !d.state(state_flag::GPS_FIX);
            w.u8(if d.arming_disable_flags != 0 {
                b'!'
            } else if gps_rescue_disabled {
                b'?'
            } else {
                b'*'
            });
        }
        w.u8(0);
    })
}

/// `board`: `SystemConfig::boardIdentifier` ohne Nullen
///
/// C: src/main/telemetry/crsf.c:677 (`crsfFrameDeviceInfo`)
pub fn device_info(board: &[u8]) -> Frame {
    Frame::new(CRSF_SYNC_BYTE, CRSF_FRAMETYPE_DEVICE_INFO, |w| {
        w.u8(CRSF_ADDRESS_RADIO_TRANSMITTER);
        w.u8(CRSF_ADDRESS_FLIGHT_CONTROLLER);
        // C: tfp_sprintf(buff, "%s: %s", FC_FIRMWARE_NAME, boardIdentifier),
        // dann sbufWriteStringWithZeroTerminator; die Versionsnummer lässt C bewusst weg
        w.data(b"Betaflight: ");
        w.data(board);
        w.u8(0);
        for _ in 0..12 {
            w.u8(0);
        }
        w.u8(CRSF_DEVICEINFO_PARAMETER_COUNT);
        w.u8(CRSF_DEVICEINFO_VERSION);
    })
}

// Die Konstanten sind aus C übernommen und müssen bitgleich bleiben, deshalb
// mehr Stellen, als f32 auflöst.
#[allow(clippy::excessive_precision, clippy::approx_constant)]
/// C: src/main/common/explog_approx.c:76 (`log_approx`)
fn log_approx(val: f32) -> f32 {
    let bits = val.to_bits() as i32;
    let exp = (bits >> 23) as f32;
    // 89.970756366f = 127 * log(2) - konstanter Term des Polynoms
    let addcst = if val > 0.0 {
        -89.970756366f32
    } else {
        f32::NEG_INFINITY
    };
    let x = f32::from_bits(((bits & 0x7F_FFFF) | 0x3F80_0000) as u32);
    // Polynom in Sollya erzeugt, siehe explog_approx.c
    x * (3.529304993
        + x * (-2.461222105 + x * (1.130626167 + x * (-0.288739945 + x * 3.110401639e-2))))
        + (addcst + 0.69314718055995 * exp)
}
