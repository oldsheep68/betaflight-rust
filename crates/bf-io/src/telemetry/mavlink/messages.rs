// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/mavlink.c
//! Nachrichten mit Flugdaten für die MAVLink-Telemetrie. Den Rahmen packt
//! `bf_common::mavlink::Encoder`; die Felder stehen hier in der Reihenfolge auf der
//! Leitung, wie die erzeugten `mavlink_msg_…_pack` sie ablegen.

use super::{mav_mode, MavInput};
use crate::data::{flight_mode, sensors, state_flag, FlightData};
use bf_common::mavlink::{Encoder, Kind, MAX_FRAME};
use bf_common::sbuf::Writer;
use bf_hal_api::serial::Serial;

/// C: MAVLINK_MSG_ID_SYS_STATUS, MAVLINK_MSG_ID_SYS_STATUS_LEN, MAVLINK_MSG_ID_SYS_STATUS_CRC
const SYS_STATUS: Kind = Kind {
    id: 1,
    len: 43,
    crc_extra: 124,
};
/// C: MAVLINK_MSG_ID_SYSTEM_TIME, …_LEN, …_CRC
const SYSTEM_TIME: Kind = Kind {
    id: 2,
    len: 12,
    crc_extra: 137,
};
/// C: MAVLINK_MSG_ID_RC_CHANNELS_RAW, …_LEN, …_CRC
const RC_CHANNELS_RAW: Kind = Kind {
    id: 35,
    len: 22,
    crc_extra: 244,
};
/// C: MAVLINK_MSG_ID_GPS_RAW_INT, …_LEN, …_CRC
const GPS_RAW_INT: Kind = Kind {
    id: 24,
    len: 52,
    crc_extra: 24,
};
/// C: MAVLINK_MSG_ID_GLOBAL_POSITION_INT, …_LEN, …_CRC
const GLOBAL_POSITION_INT: Kind = Kind {
    id: 33,
    len: 28,
    crc_extra: 104,
};
/// C: MAVLINK_MSG_ID_GPS_GLOBAL_ORIGIN, …_LEN, …_CRC
const GPS_GLOBAL_ORIGIN: Kind = Kind {
    id: 49,
    len: 20,
    crc_extra: 39,
};
/// C: MAVLINK_MSG_ID_HOME_POSITION, …_LEN, …_CRC
const HOME_POSITION: Kind = Kind {
    id: 242,
    len: 60,
    crc_extra: 104,
};
/// C: MAVLINK_MSG_ID_ATTITUDE, …_LEN, …_CRC
const ATTITUDE: Kind = Kind {
    id: 30,
    len: 28,
    crc_extra: 39,
};
/// C: MAVLINK_MSG_ID_HEARTBEAT, …_LEN, …_CRC
const HEARTBEAT: Kind = Kind {
    id: 0,
    len: 9,
    crc_extra: 50,
};
/// C: MAVLINK_MSG_ID_VFR_HUD, …_LEN, …_CRC
const VFR_HUD: Kind = Kind {
    id: 74,
    len: 20,
    crc_extra: 20,
};
/// C: MAVLINK_MSG_ID_BATTERY_STATUS, …_LEN, …_CRC
const BATTERY_STATUS: Kind = Kind {
    id: 147,
    len: 54,
    crc_extra: 154,
};

/// C: GPS_MIN_SAT_COUNT (src/main/io/gps.h:39)
const GPS_MIN_SAT_COUNT: u8 = 4;
/// C: RSSI_MAX_VALUE (src/main/rx/rx.h:235)
const RSSI_MAX_VALUE: i32 = 1023;
/// C: BATTERY_NOT_PRESENT (src/main/sensors/battery.h:106)
const BATTERY_NOT_PRESENT: u8 = 3;
/// C: MAVLINK_MSG_BATTERY_STATUS_FIELD_VOLTAGES_LEN + …_VOLTAGES_EXT_LEN
const BATTERY_CELLS: usize = 10 + 4;

/// Nummern der zehn regelmässigen Nachrichten, in der Reihenfolge von C (mavTelemetryOutputMessages)
pub const OUTPUTS: [u32; 10] = [1, 35, 24, 33, 49, 242, 30, 0, 74, 147];

/// Schreibt Little-Endian-Werte, für die [`Writer`] keine eigene Methode hat.
fn put_i16(w: &mut Writer, v: i16) {
    w.data(&v.to_le_bytes());
}

/// Wie [`put_i16`].
fn put_i32(w: &mut Writer, v: i32) {
    w.data(&v.to_le_bytes());
}

/// Wie [`put_i16`].
fn put_u64(w: &mut Writer, v: u64) {
    w.data(&v.to_le_bytes());
}

/// f32 als Bits, wie `_mav_put_float` die Bytes ablegt.
fn put_f32(w: &mut Writer, v: f32) {
    w.data(&v.to_bits().to_le_bytes());
}

/// Packt und sendet einen Rahmen, auch für andere Module. C: mavlinkSendMessage
/// (src/main/telemetry/mavlink.c:161)
pub fn send(
    kind: Kind,
    target: u32,
    encoder: &mut Encoder,
    port: &mut dyn Serial,
    payload: impl FnOnce(&mut Writer),
) {
    let mut out = [0u8; MAX_FRAME];
    let n = encoder.encode(kind, target, payload, &mut out);
    if let Some(frame) = out.get(..n) {
        port.write_all(frame);
    }
}

/// Sendet die Nachricht `id` aus [`OUTPUTS`], sofern Daten da sind; nach SYS_STATUS folgt SYSTEM_TIME.
/// C: mavTelemetryOutputMessages[].sendMessageFunc (src/main/telemetry/mavlink.c:1356)
pub fn send_output(id: u32, input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    match id {
        1 => send_system_status(input, encoder, port),
        35 => send_rc_channels(input, encoder, port),
        24 => send_gps_raw(input, encoder, port),
        33 => send_global_position(input, encoder, port),
        49 => send_gps_global_origin(input, encoder, port),
        242 => send_home_position(input, encoder, port),
        30 => send_attitude(input, encoder, port),
        0 => send_heartbeat(input, encoder, port),
        74 => send_hud(input, encoder, port),
        147 => send_battery_status(input, encoder, port),
        // Unbekannte Nummer sendet nichts.
        _ => {}
    }
}

/// Wert für `custom_mode`, siehe [`mav_mode`]. C: mavlinkComputeCustomMode
/// (src/main/telemetry/mavlink.c:354)
pub fn custom_mode(d: &FlightData) -> u8 {
    if d.mode(flight_mode::FAILSAFE) || d.failsafe_active != 0 {
        return mav_mode::FAILSAFE;
    }
    // C prüft zusätzlich flightPlanNavIsRescuePlanActive; Wegpunkte gibt es nicht.
    if d.mode(flight_mode::GPS_RESCUE) {
        return mav_mode::RTL;
    }
    if d.mode(flight_mode::AUTOPILOT) {
        return mav_mode::AUTOPILOT;
    }
    if d.mode(flight_mode::POS_HOLD) {
        return mav_mode::POS_HOLD;
    }
    if d.mode(flight_mode::ALT_HOLD) {
        return mav_mode::ALT_HOLD;
    }
    if d.mode(flight_mode::HORIZON) {
        return mav_mode::HORIZON;
    }
    if d.mode(flight_mode::ANGLE) {
        return mav_mode::ANGLE;
    }
    mav_mode::ACRO
}

/// C: mavlinkSendSystemStatus (src/main/telemetry/mavlink.c:880)
fn send_system_status(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    let d = input.data;
    // C: Bitmaske onboard_control_sensors_present, Kommentar in mavlink.c:885
    let mut onboard = 35843u32;
    if d.has(sensors::MAG) {
        onboard |= 4100;
    }
    if d.has(sensors::BARO) {
        onboard |= 8200;
    }
    if d.has(sensors::GPS) {
        onboard |= 16416;
    }

    let b = &d.battery;
    let mut voltage = 0u16;
    let mut amperage = -1i16;
    let mut remaining = 100i8;
    if b.state < BATTERY_NOT_PRESENT {
        if b.voltage_configured != 0 {
            // C: getBatteryVoltage() * 10, in uint16_t
            voltage = b.voltage.wrapping_mul(10);
            remaining = b.percentage_remaining() as i8;
        }
        if b.amperage_configured != 0 {
            // C: getAmperage() in int16_t
            amperage = b.amperage as i16;
        }
    }

    send(SYS_STATUS, 0, encoder, port, |w| {
        w.u32(onboard); // onboard_control_sensors_present
        w.u32(onboard); // onboard_control_sensors_enabled
        w.u32(onboard & 1023); // onboard_control_sensors_health
        w.u16(0); // load
        w.u16(voltage);
        put_i16(w, amperage);
        // drop_rate_comm, errors_comm, errors_count1..4
        for _ in 0..6 {
            w.u16(0);
        }
        w.u8(remaining as u8);
        // onboard_control_sensors_…_extended
        w.u32(0);
        w.u32(0);
        w.u32(0);
    });
    send_system_time(input, encoder, port);
}

/// C: mavlinkSendSystemTime (src/main/telemetry/mavlink.c:231)
fn send_system_time(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    // C: rtcHasTime() && rtcGet(&rtcMs) && rtcMs > 0; `clock_ms` ist der Wert von
    // rtcGet, 0 wenn die Uhrzeit unbekannt ist.
    let unix_us = if input.clock_ms > 0 {
        (input.clock_ms as u64).wrapping_mul(1000)
    } else {
        0
    };
    send(SYSTEM_TIME, 0, encoder, port, |w| {
        put_u64(w, unix_us);
        w.u32(input.now_ms);
    });
}

/// C: mavlinkSendRCChannelsAndRSSI (src/main/telemetry/mavlink.c:956)
fn send_rc_channels(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    let d = input.data;
    // C: scaleRange(getRssi(), 0, RSSI_MAX_VALUE, 0, 254) in long int (maths.c:242)
    let rssi = (254 * i32::from(d.rssi)) / RSSI_MAX_VALUE;
    send(RC_CHANNELS_RAW, 0, encoder, port, |w| {
        w.u32(input.now_ms);
        // C: (rxRuntimeState.channelCount >= i + 1) ? rcNormToUs(rcGetChannel(i)) : 0,
        // rcNormToUs (rx/rx.h:101) = norm * (1000 / 2) + 1500
        for (i, &norm) in d.rc_data.iter().take(8).enumerate() {
            let us = if d.channel_count as usize > i {
                (norm * 500.0 + 1500.0) as u16
            } else {
                0
            };
            w.u16(us);
        }
        w.u8(0); // port
        w.u8(rssi as u8);
    });
}

/// C: mavlinkSendGpsRaw (src/main/telemetry/mavlink.c:992)
fn send_gps_raw(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    let d = input.data;
    if !d.has(sensors::GPS) {
        return;
    }
    let g = &d.gps;
    let fix = if !d.state(state_flag::GPS_FIX) {
        1
    } else if g.num_sat < GPS_MIN_SAT_COUNT {
        2
    } else {
        3
    };
    // C: gpsSol.llh.altCm * 10 in int32_t
    let alt_mm = g.alt_cm.wrapping_mul(10);
    send(GPS_RAW_INT, 0, encoder, port, |w| {
        put_u64(w, u64::from(input.now_us));
        put_i32(w, g.lat);
        put_i32(w, g.lon);
        put_i32(w, alt_mm);
        w.u16(g.hdop);
        w.u16(g.vdop);
        w.u16(g.ground_speed);
        // C: gpsSol.groundCourse * 10 in uint16_t
        w.u16(g.ground_course.wrapping_mul(10));
        w.u8(fix);
        w.u8(g.num_sat);
        put_i32(w, alt_mm); // alt_ellipsoid
        w.u32(g.h_acc);
        w.u32(g.v_acc);
        w.u32(g.s_acc);
        w.u32(u32::MAX); // hdg_acc, unbenutzt
        w.u16(0); // yaw, unbenutzt
    });
}

/// C: mavlinkSendGpsGlobalPosition (src/main/telemetry/mavlink.c:1060)
fn send_global_position(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    let d = input.data;
    if !d.has(sensors::GPS) {
        return;
    }
    let g = &d.gps;
    send(GLOBAL_POSITION_INT, 0, encoder, port, |w| {
        // C-FIX(F-108): C schreibt micros() in time_boot_ms, Rust millis().
        w.u32(input.now_ms);
        put_i32(w, g.lat);
        put_i32(w, g.lon);
        put_i32(w, g.alt_cm.wrapping_mul(10));
        // C: getEstimatedAltitudeCm() * 10 in int32_t
        put_i32(w, d.altitude_cm.wrapping_mul(10));
        for v in g.velocity {
            put_i16(w, v);
        }
        // C: getHeadingCentidegrees = (uint16_t)(attitude.values.yaw * 10)
        w.u16(i32::from(d.attitude[2]).wrapping_mul(10) as u16);
    });
}

/// C: mavlinkSendGpsGlobalOrigin (src/main/telemetry/mavlink.c:1093)
fn send_gps_global_origin(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    let d = input.data;
    if !d.has(sensors::GPS) || !d.state(state_flag::GPS_FIX_HOME) {
        return;
    }
    let g = &d.gps;
    send(GPS_GLOBAL_ORIGIN, 0, encoder, port, |w| {
        put_i32(w, g.home_lat);
        put_i32(w, g.home_lon);
        put_i32(w, g.home_alt_cm.wrapping_mul(10));
        put_u64(w, u64::from(input.now_us));
    });
}

/// C: mavlinkSendHomePosition (src/main/telemetry/mavlink.c:1114)
fn send_home_position(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    let d = input.data;
    if !d.state(state_flag::GPS_FIX_HOME) {
        return;
    }
    let g = &d.gps;
    send(HOME_POSITION, 0, encoder, port, |w| {
        put_i32(w, g.home_lat);
        put_i32(w, g.home_lon);
        put_i32(w, g.home_alt_cm.wrapping_mul(10));
        // x, y, z
        put_f32(w, 0.0);
        put_f32(w, 0.0);
        put_f32(w, 0.0);
        // q: Einheitsquaternion
        put_f32(w, 1.0);
        put_f32(w, 0.0);
        put_f32(w, 0.0);
        put_f32(w, 0.0);
        // approach_x, approach_y, approach_z
        put_f32(w, 0.0);
        put_f32(w, 0.0);
        put_f32(w, 0.0);
        put_u64(w, u64::from(input.now_us));
    });
}

/// C: mavlinkSendAttitude (src/main/telemetry/mavlink.c:1134)
#[allow(clippy::excessive_precision)] // Literal wie in C: `0.0174532925f`
fn send_attitude(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    let d = input.data;
    // C: DECIDEGREES_TO_RADIANS(angle) = (angle) / 10.0f * 0.0174532925f (maths.h:43)
    let rad = |v: i32| v as f32 / 10.0 * 0.0174532925;
    send(ATTITUDE, 0, encoder, port, |w| {
        w.u32(input.now_ms);
        put_f32(w, rad(i32::from(d.attitude[0])));
        // C: DECIDEGREES_TO_RADIANS(-attitude.values.pitch), Vorzeichen in Ganzzahlen
        put_f32(w, rad(-i32::from(d.attitude[1])));
        put_f32(w, rad(i32::from(d.attitude[2])));
        // rollspeed, pitchspeed, yawspeed
        put_f32(w, 0.0);
        put_f32(w, 0.0);
        put_f32(w, 0.0);
    });
}

/// Fahrzeugart aus dem Mixer. C: switch (mixerConfig()->mixerMode) in
/// mavlinkSendHeartbeat (src/main/telemetry/mavlink.c:1172)
fn mav_type(mixer_mode: u8) -> u8 {
    match mixer_mode {
        1 => 15,                 // MIXER_TRI -> MAV_TYPE_TRICOPTER
        2 | 3 | 9 | 17 => 2,     // QUADP, QUADX, Y4, VTAIL4 -> MAV_TYPE_QUADROTOR
        6 | 7 | 10 => 13,        // Y6, HEX6, HEX6X -> MAV_TYPE_HEXAROTOR
        11 | 27 | 12 | 13 => 14, // OCTOX8, OCTOX8P, OCTOFLATP, OCTOFLATX -> MAV_TYPE_OCTOROTOR
        8 | 14 | 24 => 1,        // FLYING_WING, AIRPLANE, CUSTOM_AIRPLANE -> MAV_TYPE_FIXED_WING
        15 | 16 => 4,            // HELI_120_CCPM, HELI_90_DEG -> MAV_TYPE_HELICOPTER
        _ => 0,                  // MAV_TYPE_GENERIC
    }
}

/// C: mavlinkSendHeartbeat (src/main/telemetry/mavlink.c:1161)
fn send_heartbeat(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    let d = input.data;
    // C: MAV_MODE_MANUAL_DISARMED 64, MAV_MODE_MANUAL_ARMED 192,
    // MAV_MODE_FLAG_STABILIZE_ENABLED 16
    let mut base_mode = 64u8;
    if d.armed() {
        base_mode |= 192;
    }
    let custom = custom_mode(d);
    if custom != mav_mode::ACRO {
        base_mode |= 16;
    }
    // C: MAV_STATE_STANDBY 3, MAV_STATE_ACTIVE 4, MAV_STATE_CRITICAL 5
    let state = if d.armed() {
        if d.failsafe_active != 0 {
            5
        } else {
            4
        }
    } else {
        3
    };
    send(HEARTBEAT, 0, encoder, port, |w| {
        w.u32(u32::from(custom));
        w.u8(mav_type(input.mixer_mode));
        w.u8(22); // MAV_AUTOPILOT_BETAFLIGHT
        w.u8(base_mode);
        w.u8(state);
        w.u8(3); // mavlink_version, vom Generator fest eingetragen
    });
}

/// Kurs oder skalierte verbrauchte Kapazität. C: headingOrScaledMilliAmpereHoursDrawn
/// (src/main/telemetry/mavlink.c:170)
fn heading_or_mah(input: &MavInput) -> i16 {
    let d = input.data;
    let b = &d.battery;
    let divisor = i32::from(input.cfg.mavlink_mah_as_heading_divisor);
    if b.amperage_configured != 0 && divisor > 0 {
        // C: getMAhDrawn() / mavlink_mah_as_heading_divisor, Rückgabe int16_t
        (b.mah_drawn / divisor) as i16
    } else {
        // C: DECIDEGREES_TO_DEGREES(attitude.values.yaw) = yaw / 10, ganzzahlig (maths.h:42)
        (i32::from(d.attitude[2]) / 10) as i16
    }
}

/// C: mavlinkSendHUD (src/main/telemetry/mavlink.c:1244)
fn send_hud(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    let d = input.data;
    // C: gpsSol.groundSpeed / 100.0f nur mit GPS-Sensor
    let ground_speed = if d.has(sensors::GPS) {
        f32::from(d.gps.ground_speed) / 100.0
    } else {
        0.0
    };
    // C: getEstimatedAltitudeCm() / 100.0f
    let altitude = d.altitude_cm as f32 / 100.0;
    let heading = heading_or_mah(input);
    // C: scaleRangef(constrainf(rcGetChannel(THROTTLE), -1, 1), -1, 1, 0, 100) (maths.c:249)
    let x = d.rc_data[3].clamp(-1.0, 1.0);
    let a = (100.0f32 - 0.0) * (x - -1.0f32);
    let b = 1.0f32 - -1.0f32;
    let throttle = a / b + 0.0f32;
    send(VFR_HUD, 0, encoder, port, |w| {
        put_f32(w, 0.0); // airspeed
        put_f32(w, ground_speed);
        put_f32(w, altitude);
        put_f32(w, 0.0); // climb
        put_i16(w, heading);
        w.u16(throttle as u16);
    });
}

/// C: mavlinkSendBatteryStatus (src/main/telemetry/mavlink.c:1278)
fn send_battery_status(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    let d = input.data;
    let b = &d.battery;
    // C: memset(voltages, 0xff, …), memset(voltagesExt, 0, …)
    let mut voltages = [0xFFFFu16; 10];
    let mut voltages_ext = [0u16; 4];
    if b.voltage_configured != 0 {
        let cells = b.cell_count;
        if cells > 0 && input.cfg.report_cell_voltage != 0 {
            // C: für cell < batteryCellCount && cell < 10 + 4 je
            // getBatteryAverageCellVoltage() * 10 in uint16_t
            let avg = b.average_cell_voltage().wrapping_mul(10);
            for slot in voltages
                .iter_mut()
                .chain(voltages_ext.iter_mut())
                .take(usize::from(cells).min(BATTERY_CELLS))
            {
                *slot = avg;
            }
        } else {
            // C: getBatteryVoltage() * 10 in uint16_t
            voltages[0] = b.voltage.wrapping_mul(10);
        }
    }
    // C: Strom in cA, -1 wenn nicht vorhanden; int32_t nach int16_t
    let amperage = if b.amperage_configured != 0 {
        b.amperage as i16
    } else {
        -1
    };
    // C: getMAhDrawn(), -1 wenn nicht vorhanden
    let consumed = if b.amperage_configured != 0 {
        b.mah_drawn
    } else {
        -1
    };
    let remaining = if b.voltage_configured != 0 {
        b.percentage_remaining() as i8
    } else {
        -1
    };
    send(BATTERY_STATUS, 0, encoder, port, |w| {
        put_i32(w, consumed); // current_consumed
        put_i32(w, -1); // energy_consumed
        put_i16(w, i16::MAX); // temperature: unbekannt
        for v in voltages {
            w.u16(v);
        }
        put_i16(w, amperage); // current_battery
        w.u8(0); // id
        w.u8(0); // battery_function
        w.u8(0); // type
        w.u8(remaining as u8); // battery_remaining
        put_i32(w, 0); // time_remaining
        w.u8(0); // charge_state
        for v in voltages_ext {
            w.u16(v);
        }
        w.u8(0); // mode
        w.u32(0); // fault_bitmask
    });
}
