// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/ltm.c

use crate::data::{flight_mode, sensors, state_flag, FlightData};
use bf_hal_api::serial::Serial;

const LTM_CYCLETIME: u32 = 100;
const GPS_MIN_SAT_COUNT: u8 = 4;
const RSSI_MAX_VALUE: i32 = 1023;

/// Ein Rahmen `$T<Kennung><Daten><Prüfsumme>`; die Prüfsumme läuft nur über die Daten.
struct Frame {
    buf: [u8; 18],
    len: usize,
}

impl Frame {
    /// C: src/main/telemetry/ltm.c (`ltm_initialise_packet`)
    fn new(id: u8) -> Self {
        let mut f = Self {
            buf: [0; 18],
            len: 0,
        };
        f.push(b"$T");
        f.push(&[id]);
        f
    }

    fn push(&mut self, data: &[u8]) {
        for b in data {
            if let Some(slot) = self.buf.get_mut(self.len) {
                *slot = *b;
                self.len += 1;
            }
        }
    }

    /// C: src/main/telemetry/ltm.c (`ltm_finalise`)
    fn send(mut self, port: &mut impl Serial) {
        let data = self.buf.get(3..self.len).unwrap_or(&[]);
        let crc = data.iter().fold(0, |c, b| c ^ b);
        self.push(&[crc]);
        port.write_all(self.buf.get(..self.len).unwrap_or(&[]));
    }
}

/// Sendet LightTelemetry, 10 Durchgänge je Sekunde.
#[derive(Default)]
pub struct Ltm {
    last_cycle: u32,
    scheduler: u8,
}

impl Ltm {
    /// C: src/main/telemetry/ltm.c (`handleLtmTelemetry`)
    pub fn process(&mut self, now_ms: u32, d: &FlightData, port: &mut impl Serial) {
        if now_ms.wrapping_sub(self.last_cycle) < LTM_CYCLETIME {
            return;
        }
        attitude_frame(d).send(port);
        if self.scheduler & 1 != 0 {
            if d.has(sensors::GPS) {
                gps_frame(d).send(port);
            }
        } else {
            status_frame(d).send(port);
        }
        if self.scheduler == 0 {
            origin_frame(d).send(port);
        }
        self.scheduler = (self.scheduler + 1) % 10;
        self.last_cycle = now_ms;
    }
}

/// C: src/main/telemetry/ltm.c (`ltm_gframe`)
fn gps_frame(d: &FlightData) -> Frame {
    let fix = if !d.state(state_flag::GPS_FIX) {
        1
    } else if d.gps.num_sat < GPS_MIN_SAT_COUNT {
        2
    } else {
        3
    };
    let mut f = Frame::new(b'G');
    f.push(&d.gps.lat.to_le_bytes());
    f.push(&d.gps.lon.to_le_bytes());
    f.push(&[(d.gps.ground_speed / 100) as u8]);
    f.push(&d.altitude_cm.to_le_bytes());
    f.push(&[d.gps.num_sat << 2 | fix]);
    f
}

/// C: src/main/telemetry/ltm.c (`ltm_sframe`)
fn status_frame(d: &FlightData) -> Frame {
    let mode = [
        (flight_mode::PASSTHRU, 0),
        (flight_mode::HEADFREE, 4),
        (flight_mode::ANGLE, 2),
        (flight_mode::HORIZON, 3),
        (flight_mode::GPS_RESCUE, 13),
        (flight_mode::POS_HOLD, 9),
        (flight_mode::ALT_HOLD, 8),
    ]
    .into_iter()
    .find(|(flag, _)| d.mode(*flag))
    .map_or(1, |(_, mode)| mode);
    let state = u8::from(d.armed()) | u8::from(d.failsafe_active != 0) << 1;
    let mut f = Frame::new(b'S');
    f.push(&d.battery.voltage.wrapping_mul(10).to_le_bytes());
    f.push(&(d.battery.mah_drawn.clamp(0, 0xFFFF) as u16).to_le_bytes());
    f.push(&[(i32::from(d.rssi) * 255 / RSSI_MAX_VALUE).clamp(0, 255) as u8]);
    // keine Fluggeschwindigkeit
    f.push(&[0]);
    f.push(&[mode << 2 | state]);
    f
}

/// C: src/main/telemetry/ltm.c (`ltm_aframe`)
fn attitude_frame(d: &FlightData) -> Frame {
    let [roll, pitch, yaw] = d.attitude.map(|v| v / 10);
    let mut f = Frame::new(b'A');
    f.push(&pitch.to_le_bytes());
    f.push(&roll.to_le_bytes());
    f.push(&yaw.to_le_bytes());
    f
}

/// C: src/main/telemetry/ltm.c (`ltm_oframe`)
fn origin_frame(d: &FlightData) -> Frame {
    let mut f = Frame::new(b'O');
    f.push(&d.gps.home_lat.to_le_bytes());
    f.push(&d.gps.home_lon.to_le_bytes());
    // keine Höhe des Startpunkts
    f.push(&[0; 4]);
    // OSD immer an
    f.push(&[1]);
    f.push(&[u8::from(d.state(state_flag::GPS_FIX_HOME))]);
    f
}
