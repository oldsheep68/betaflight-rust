// SPDX-License-Identifier: GPL-3.0-or-later
//! Telemetrieprotokolle. Muster für neue Protokolle: `ltm.rs` mit `tests/telemetry_ltm.rs`.
//!
//! Das Öffnen, Teilen und Schliessen der Schnittstelle (`check…State`, `configure…Port`) liegt beim Aufrufer.

pub mod crsf;
pub mod crsf_schedule;
pub mod elrs;
pub mod frsky_hub;
pub mod ghst;
pub mod ghst_msp;
pub mod hott;
pub mod ibus;
pub mod jeti;
pub mod ltm;
pub mod mavlink;
pub mod msp;
pub mod smartport;
pub mod smartport_msp;
pub mod srxl;

use bf_common::sbuf::Writer;
use bf_config::gen_pg::TelemetryConfig;

/// Messwerte, die sich mit `telemetry_disabled_…` einzeln abschalten lassen.
///
/// C: src/main/telemetry/telemetry.h (`sensor_e`)
pub mod sensor {
    pub const VOLTAGE: u32 = 1 << 0;
    pub const CURRENT: u32 = 1 << 1;
    pub const FUEL: u32 = 1 << 2;
    pub const MODE: u32 = 1 << 3;
    pub const ACC_X: u32 = 1 << 4;
    pub const ACC_Y: u32 = 1 << 5;
    pub const ACC_Z: u32 = 1 << 6;
    pub const PITCH: u32 = 1 << 7;
    pub const ROLL: u32 = 1 << 8;
    pub const HEADING: u32 = 1 << 9;
    pub const ALTITUDE: u32 = 1 << 10;
    pub const VARIO: u32 = 1 << 11;
    pub const LAT_LONG: u32 = 1 << 12;
    pub const GROUND_SPEED: u32 = 1 << 13;
    pub const DISTANCE: u32 = 1 << 14;
    pub const ESC_CURRENT: u32 = 1 << 15;
    pub const ESC_VOLTAGE: u32 = 1 << 16;
    pub const ESC_RPM: u32 = 1 << 17;
    pub const ESC_TEMPERATURE: u32 = 1 << 18;
    pub const TEMPERATURE: u32 = 1 << 19;
    pub const CAP_USED: u32 = 1 << 20;
}

/// Mindestens einer der Messwerte in `mask` soll gesendet werden.
///
/// C: src/main/telemetry/telemetry.c:328 (`telemetryIsSensorEnabled`)
pub fn sensor_enabled(cfg: &TelemetryConfig, mask: u32) -> bool {
    !cfg.disabledSensors & mask != 0
}

/// Rahmen von CRSF und Ghost: Adresse, Länge, Art, Nutzdaten, Prüfsumme. Die Länge zählt ab der Art.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    buf: [u8; 64],
    len: usize,
}

impl Frame {
    /// `payload` schreibt die Nutzdaten, Länge und Prüfsumme kommen dazu.
    ///
    /// C: src/main/telemetry/crsf.c:233 (`crsfInitializeFrame`, `crsfFinalize`)
    pub fn new(address: u8, kind: u8, payload: impl FnOnce(&mut Writer)) -> Self {
        let mut buf = [0; 64];
        let mut w = Writer::new(&mut buf);
        w.data(&[address, 0, kind]);
        payload(&mut w);
        w.append_crc8_dvb_s2(2);
        let len = w.len();
        if let Some(slot) = buf.get_mut(1) {
            *slot = len.saturating_sub(2) as u8;
        }
        Self { buf, len }
    }

    pub fn as_slice(&self) -> &[u8] {
        self.buf.get(..self.len).unwrap_or(&[])
    }
}
