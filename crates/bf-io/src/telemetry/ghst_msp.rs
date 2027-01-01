// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/ghst.c

//! MSP über Ghost-Telemetrie: Anfragen aus den Rahmensorten
//! `GHST_UL_MSP_REQ` und `GHST_UL_MSP_WRITE` werden im
//! [`MspTunnel`] zusammengesetzt, Antworten gehen in Stücken zu 6 Bytes
//! als `GHST_DL_MSP_RESP`-Rahmen zurück.

use super::ghst::{GHST_ADDR_RX, GHST_DL_MSP_FRAME_SIZE, GHST_DL_MSP_RESP, GHST_PAYLOAD_SIZE};
use super::msp::{MspTunnel, Received, CHUNK_MAX};
use super::Frame;

/// Offene Antwort. C: `mspReplyPending`
pub struct GhstMsp {
    /// C: `mspReplyPending` in `src/main/telemetry/ghst.c`
    pending_reply: bool,
}

impl Default for GhstMsp {
    fn default() -> Self {
        Self::new()
    }
}

impl GhstMsp {
    /// C: Startwert von `mspReplyPending`
    pub const fn new() -> Self {
        Self {
            pending_reply: false,
        }
    }

    /// Nutzdaten eines Rahmens `GHST_UL_MSP_REQ` oder `GHST_UL_MSP_WRITE`.
    /// Bei `Received::Request` führt der Aufrufer `tunnel.request()` aus,
    /// ruft `tunnel.set_reply(…)` und danach `reply_ready` auf.
    /// `Received::Error` merkt die fertige Fehlerantwort selbst vor.
    /// C: Zweig in `ghstProcessFrame` (`src/main/rx/ghst.c:353`)
    pub fn receive(&mut self, tunnel: &mut MspTunnel, payload: &[u8]) -> Received {
        let received = tunnel.receive(payload);
        if received == Received::Error {
            // C: `handleMspFrame` liefert true, `ghstScheduleMspResponse` setzt
            // `mspReplyPending` (`src/main/rx/ghst.c:360`)
            self.pending_reply = true;
        }
        received
    }

    /// C: `ghstScheduleMspResponse` (`src/main/telemetry/ghst.c:226`)
    pub fn reply_ready(&mut self) {
        self.pending_reply = true;
    }

    /// `true`: Eine Antwort ist offen, der normale Sendeplan pausiert.
    /// C: `mspReplyPending`
    pub fn pending(&self) -> bool {
        self.pending_reply
    }

    /// Nächster Rahmen; nur aufrufen, wenn der Sendepuffer des Empfängers
    /// leer ist. C: `sendMspReply` mit `ghstSendMspResponse`
    /// (`src/main/telemetry/ghst.c:232`)
    pub fn next(&mut self, tunnel: &mut MspTunnel) -> Option<Frame> {
        let mut chunk = [0u8; CHUNK_MAX];
        let (n, more) = tunnel.send(GHST_DL_MSP_FRAME_SIZE, &mut chunk);
        if n == 0 {
            // Kein Teilrahmen: wie in C bleibt die Antwort geschlossen
            self.pending_reply = false;
            return None;
        }
        // C: `mspReplyPending = sendMspReply(...)` gibt `more` zurück
        self.pending_reply = more;
        Some(Frame::new(GHST_ADDR_RX, GHST_DL_MSP_RESP, |w| {
            if let Some(data) = chunk.get(..n) {
                w.data(data);
            }
            // C: `for (int i = 0; i < GHST_PAYLOAD_SIZE - payloadSize; ++i) sbufWriteU8(dst, 0)`
            for _ in n..GHST_PAYLOAD_SIZE {
                w.u8(0);
            }
        }))
    }
}
