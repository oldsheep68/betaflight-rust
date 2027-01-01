// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/smartport.c

//! MSP über SmartPort und FPort: entscheidet je Schleife, ob eine MSP-Antwort
//! oder ein Sensorwert gesendet wird. Das Ausführen der Anfrage und das
//! Senden der Rahmen liegt beim Aufrufer.

use super::msp::{skips_requests, MspTunnel, Received};
use super::smartport::Payload;

/// Rahmen- und Sensorkennungen. C: src/main/telemetry/smartport.h:44-46
const FSSP_MSPC_FRAME_SMARTPORT: u8 = 0x30;
const FSSP_MSPC_FRAME_FPORT: u8 = 0x31;
const FSSP_MSPS_FRAME: u8 = 0x32;
/// Nutzdaten eines Rahmens hinter der Kennung. C: `SMARTPORT_MSP_PAYLOAD_SIZE`
/// (src/main/telemetry/smartport.c:207)
const SMARTPORT_MSP_PAYLOAD_SIZE: u8 = 6;
/// Schleifen nach `MSP_EEPROM_WRITE` ohne Antwort. C:
/// `TELEMETRY_REQUEST_SKIPS_AFTER_EEPROMWRITE` (src/main/telemetry/msp_shared.c:93)
const SKIPS_AFTER_EEPROM_WRITE: u8 = 5;

/// Was der Aufrufer im Sende-Slot sendet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Nächster Messwert. C: `processSmartPortTelemetry` ohne offene Antwort
    Sensor,
    /// Ein Teilrahmen der MSP-Antwort, Kennung `0x32` (C: `FSSP_MSPS_FRAME`).
    Reply(Payload),
    /// Antwort gesperrt, nichts senden. C: `skipRequests` ungleich 0
    Skip,
}

/// MSP über SmartPort. Die `static` Variablen von C sind Felder dieser Struktur.
pub struct SmartPortMsp {
    /// C: `smartPortMspReplyPending` (src/main/telemetry/smartport.c:212)
    reply_pending: bool,
    /// C: `skipRequests` (src/main/telemetry/smartport.c:527)
    skip_requests: u8,
}

impl Default for SmartPortMsp {
    fn default() -> Self {
        Self::new()
    }
}

impl SmartPortMsp {
    /// Startwerte wie in C: `smartPortMspReplyPending` und `skipRequests` sind 0.
    ///
    /// C: src/main/telemetry/smartport.c:212 und :527
    pub const fn new() -> Self {
        Self {
            reply_pending: false,
            skip_requests: 0,
        }
    }

    /// Ein empfangener Rahmen, falls einer kam. Bei `Received::Request` führt
    /// der Aufrufer `tunnel.request()` aus und ruft `tunnel.set_reply(…)` auf.
    /// Nicht-MSP-Rahmen und Rahmen während der Sperrzeit werden nicht ausgewertet.
    ///
    /// C: src/main/telemetry/smartport.c:533-546 (`processSmartPortTelemetry`)
    pub fn receive(&mut self, tunnel: &mut MspTunnel, payload: Option<&Payload>) -> Received {
        if self.skip_requests != 0 {
            // Jede Schleife zählt die Sperrzeit herunter, auch ohne Rahmen;
            // ein MSP-Rahmen wird in dieser Zeit nicht ausgewertet.
            self.skip_requests -= 1;
            return Received::Nothing;
        }
        let Some(payload) = payload else {
            return Received::Nothing;
        };
        // C: `smartPortPayloadContainsMSP` (src/main/telemetry/smartport.c:295)
        if payload.first() != Some(&FSSP_MSPC_FRAME_SMARTPORT)
            && payload.first() != Some(&FSSP_MSPC_FRAME_FPORT)
        {
            return Received::Nothing;
        }
        let Some(subframe) = payload.get(1..) else {
            return Received::Nothing;
        };
        let received = tunnel.receive(subframe);
        // C-COMPAT: jeder MSP-Rahmen überschreibt den offenen Zustand mit dem
        // Ergebnis von `handleMspFrame`; ein unvollständiger Rahmen während
        // einer laufenden Antwort bricht sie ab.
        self.reply_pending = matches!(received, Received::Request | Received::Error);
        if received == Received::Request && skips_requests(tunnel.request().command) {
            // C: `handleMspFrame` setzt `*skipsBeforeResponse` auf 5
            // (src/main/telemetry/msp_shared.c:269)
            self.skip_requests = SKIPS_AFTER_EEPROM_WRITE;
        }
        received
    }

    /// Der Sende-Slot, nur aufrufen, wenn der Empfänger eine Sendeerlaubnis
    /// gibt (`clearToSend`). C: Schleife in `processSmartPortTelemetry`
    /// (src/main/telemetry/smartport.c:555-575)
    pub fn slot(&mut self, tunnel: &mut MspTunnel) -> Slot {
        if self.skip_requests != 0 {
            return Slot::Skip;
        }
        if !self.reply_pending {
            return Slot::Sensor;
        }
        let mut chunk = [0u8; 64];
        let (n, more) = tunnel.send(SMARTPORT_MSP_PAYLOAD_SIZE, &mut chunk);
        self.reply_pending = more;
        if n == 0 {
            // Mit 6 Bytes passt immer der Kopf; ohne Teilrahmen bleibt die
            // Antwort geschlossen, wie in C bei `sendMspReply` ohne Rahmen.
            return Slot::Sensor;
        }
        let mut reply = [0u8; 7];
        reply[0] = FSSP_MSPS_FRAME;
        // C-FIX(F-124): `smartPortSendMspResponse` kopiert nur `dataSize` Bytes
        // und lässt den Rest des Stapels unverändert; Rust füllt ihn mit 0.
        if let Some(data) = chunk.get(..n) {
            if let Some(dst) = reply.get_mut(1..1 + n) {
                dst.copy_from_slice(data);
            }
        }
        Slot::Reply(reply)
    }
}
