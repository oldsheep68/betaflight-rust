// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/expresslrs_telemetry.c

//! Telemetrie-Frames für ExpressLRS: Rundlauf über GPS, Batterie, Lage und
//! Flugmodus, dazu Geräteinfo auf Anfrage und MSP-Antworten als Teilrahmen.
//! Die Sende- und Empfangslogik über die Funkverbindung liegt beim Aufrufer.

use crate::data::FlightData;
use crate::telemetry::crsf;
use crate::telemetry::msp::{crsf_frame, MspTunnel, Received};
use crate::telemetry::sensor;
use crate::telemetry::sensor_enabled;
use bf_config::gen_pg::TelemetryConfig;
use bf_config::validate_rx::{FEATURE_GPS, FEATURE_TELEMETRY};

/// Rahmenart `DEVICE_PING`, C: src/main/rx/crsf_protocol.h:65
const CRSF_FRAMETYPE_DEVICE_PING: u8 = 0x28;
/// Rahmenart `MSP_REQ`, C: src/main/rx/crsf_protocol.h:72
const CRSF_FRAMETYPE_MSP_REQ: u8 = 0x7A;
/// Rahmenart `MSP_WRITE`, C: src/main/rx/crsf_protocol.h:74
const CRSF_FRAMETYPE_MSP_WRITE: u8 = 0x7C;
/// Zieladresse der MSP-Antwort, C: src/main/rx/crsf_protocol.h:153
const CRSF_ADDRESS_RADIO_TRANSMITTER: u8 = 0xEA;
/// Nutzdaten beginnen ab Byte 5, C: src/main/rx/expresslrs_telemetry.h:38
const ELRS_MSP_PACKET_OFFSET: usize = 5;
/// Nutzdaten je MSP-Paket, C: src/main/rx/crsf_protocol.h:135
const CRSF_FRAME_RX_MSP_FRAME_SIZE: usize = 8;
/// Grösste Nutzdatenmenge eines MSP-Antwortrahmen, C: crsf.c (`crsfSendMspResponse`)
const CRSF_FRAME_TX_MSP_FRAME_SIZE: usize = 58;

// Reihenfolge der Rahmenarten, C: `frameTypeIndex_e` und `payloadTypes[]`
const KIND_GPS: u8 = 0;
const KIND_BATTERY: u8 = 1;
const KIND_ATTITUDE: u8 = 2;
const KIND_FLIGHT_MODE: u8 = 3;
const KIND_COUNT: u8 = 4;

/// Welche Rahmenarten `initTelemetry` freigegeben hat.
///
/// C: src/main/rx/expresslrs_telemetry.c:326 (`initTelemetry`, `tlmSensors`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    pub gps: bool,
    pub battery: bool,
    pub attitude: bool,
    pub flight_mode: bool,
}

impl Sources {
    /// `acc` ist `sensors(SENSOR_ACC)`, `voltage` und `current` die
    /// Konfiguriertheit von Spannung und Strom. Ohne `FEATURE_TELEMETRY`
    /// ist alles aus.
    pub fn new(
        cfg: &TelemetryConfig,
        features: u32,
        acc: bool,
        voltage: bool,
        current: bool,
    ) -> Self {
        if features & FEATURE_TELEMETRY == 0 {
            return Self {
                gps: false,
                battery: false,
                attitude: false,
                flight_mode: false,
            };
        }
        Self {
            gps: features & FEATURE_GPS != 0
                && sensor_enabled(
                    cfg,
                    sensor::ALTITUDE | sensor::LAT_LONG | sensor::GROUND_SPEED | sensor::HEADING,
                ),
            battery: (voltage && sensor_enabled(cfg, sensor::VOLTAGE))
                || (current && sensor_enabled(cfg, sensor::CURRENT | sensor::FUEL)),
            attitude: acc && sensor_enabled(cfg, sensor::PITCH | sensor::ROLL | sensor::HEADING),
            flight_mode: sensor_enabled(cfg, sensor::MODE),
        }
    }
}

/// Flugdaten und Konfiguration für einen Rahmen.
///
/// C: `getCrsfFrame` liest die aktuellen Messwerte und die Telemetriekonfiguration.
pub struct Data<'a> {
    pub flight: &'a FlightData,
    pub config: &'a TelemetryConfig,
    pub rescue_min_sats: Option<u8>,
    pub board: &'a [u8],
}

/// Telemetriezustand für ExpressLRS.
///
/// C: `tlmSensors`, `currentPayloadIndex`, `deviceInfoReplyPending` und
/// `mspReplyPending` in src/main/rx/expresslrs_telemetry.c.
pub struct ElrsTelemetry {
    sources: Sources,
    next_kind: u8,
    ping: bool,
    reply_open: bool,
}

impl ElrsTelemetry {
    /// C: `initTelemetry` setzt `currentPayloadIndex` und die Pending-Felder
    /// zurück; der Rundlauf beginnt bei GPS.
    pub const fn new(sources: Sources) -> Self {
        Self {
            sources,
            next_kind: KIND_GPS,
            ping: false,
            reply_open: false,
        }
    }

    fn enabled(&self, kind: u8) -> bool {
        match kind {
            KIND_GPS => self.sources.gps,
            KIND_BATTERY => self.sources.battery,
            KIND_ATTITUDE => self.sources.attitude,
            KIND_FLIGHT_MODE => self.sources.flight_mode,
            _ => false,
        }
    }

    fn frame(data: &Data, kind: u8) -> ([u8; 64], u8) {
        let frame = match kind {
            KIND_GPS => crsf::gps(data.flight),
            KIND_BATTERY => crsf::battery(data.flight, data.config),
            KIND_ATTITUDE => crsf::attitude(data.flight),
            _ => crsf::flight_mode(data.flight, data.rescue_min_sats),
        };
        let slice = frame.as_slice();
        let mut buf = [0; 64];
        if let Some(dst) = buf.get_mut(..slice.len()) {
            dst.copy_from_slice(slice);
        }
        (buf, slice.len() as u8)
    }

    /// Geräteinfo wurde angefragt.
    ///
    /// C: `processMspPacket` setzt bei `CRSF_FRAMETYPE_DEVICE_PING`
    /// `deviceInfoReplyPending`.
    pub fn ping(&mut self) {
        self.ping = true;
    }

    /// Ein empfangenes Paket prüfen, C: `processMspPacket`.
    ///
    /// Gibt `true` zurück, wenn eine vollständige MSP-Anfrage vorliegt:
    /// Der Aufrufer liest sie über `tunnel.request()`, setzt die Antwort
    /// mit `tunnel.set_reply(…)` und meldet sie mit `reply_ready`. Bei
    /// einem Fehler hat der Tunnel bereits die Fehlerantwort gesetzt;
    /// die wird hier für den Versand vermerkt und `false` zurückgegeben.
    pub fn receive(&mut self, tunnel: &mut MspTunnel, frame: &[u8]) -> bool {
        let Some(kind) = frame.get(2) else {
            return false;
        };
        match *kind {
            CRSF_FRAMETYPE_DEVICE_PING => {
                self.ping = true;
                false
            }
            CRSF_FRAMETYPE_MSP_REQ | CRSF_FRAMETYPE_MSP_WRITE => {
                let Some(chunk) = frame.get(
                    ELRS_MSP_PACKET_OFFSET..ELRS_MSP_PACKET_OFFSET + CRSF_FRAME_RX_MSP_FRAME_SIZE,
                ) else {
                    return false;
                };
                match tunnel.receive(chunk) {
                    Received::Request => true,
                    Received::Error => {
                        self.reply_open = true;
                        false
                    }
                    Received::Nothing => false,
                }
            }
            _ => false,
        }
    }

    /// Die Antwort im Tunnel ist bereit zum Versand.
    ///
    /// C: `processMspPacket` setzt `mspReplyPending`, sobald die Antwort
    /// gepuffert ist.
    pub fn reply_ready(&mut self) {
        self.reply_open = true;
    }

    /// Ein dringender Rahmen steht an: Geräteinfo oder eine offene
    /// MSP-Antwort. C: `getNextTelemetryPayload` prüft die Pending-Felder
    /// vor dem Rundlauf.
    pub fn urgent(&self) -> bool {
        self.ping || self.reply_open
    }

    /// Nächster Rahmen, C: `getNextTelemetryPayload`. Geräteinfo und
    /// MSP-Antworten gehen vor dem Rundlauf; der Rundlauf springt
    /// ausgeschaltete Arten in einem Aufruf über, statt wie C einen
    /// Aufruf mit `false` zu verschwenden. Die MSP-Antwort wird
    /// Teilrahmenweise gesendet, bis `tunnel.send` meldet, dass keine
    /// weiteren folgen (C-FIX F-117).
    pub fn next(&mut self, data: &Data, tunnel: &mut MspTunnel) -> Option<([u8; 64], u8)> {
        if self.ping {
            self.ping = false;
            let frame = crsf::device_info(data.board);
            let slice = frame.as_slice();
            let mut buf = [0; 64];
            if let Some(dst) = buf.get_mut(..slice.len()) {
                dst.copy_from_slice(slice);
            }
            return Some((buf, slice.len() as u8));
        }
        if self.reply_open {
            let mut chunk = [0; 64];
            let (len, more) = tunnel.send(CRSF_FRAME_TX_MSP_FRAME_SIZE as u8, &mut chunk);
            if len == 0 {
                self.reply_open = false;
                return None;
            }
            let payload = chunk;
            let written = crsf_frame(
                CRSF_ADDRESS_RADIO_TRANSMITTER,
                payload.get(..len).unwrap_or(&[]),
                &mut chunk,
            );
            if !more {
                self.reply_open = false;
            }
            return Some((chunk, written as u8));
        }
        for step in 0..KIND_COUNT {
            let kind = (self.next_kind + step) % KIND_COUNT;
            if self.enabled(kind) {
                self.next_kind = (kind + 1) % KIND_COUNT;
                return Some(Self::frame(data, kind));
            }
        }
        None
    }
}
