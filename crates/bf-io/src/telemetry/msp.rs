// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/msp_shared.c und src/main/telemetry/crsf.c

//! MSP über Telemetrie: setzt Anfragen aus Teilrahmen zusammen und zerlegt Antworten in
//! Teilrahmen. Das Ausführen der Anfrage (`mspFcProcessCommand`) und der Sendeplan liegen
//! beim Aufrufer.

use bf_common::sbuf::Writer;

/// C: src/main/msp/msp_serial.h:104 (`MSP_PORT_INBUF_SIZE`, als `MSP_TLM_INBUF_SIZE`)
pub const REQUEST_SIZE: usize = 192;
/// C: src/main/msp/msp_serial.h:105 (`MSP_PORT_OUTBUF_SIZE_MIN`, als `MSP_TLM_OUTBUF_SIZE`)
pub const REPLY_SIZE: usize = 512;
/// Grösster Teilrahmen über alle Protokolle. C: src/main/rx/crsf_protocol.h:41 (`CRSF_FRAME_SIZE_MAX`)
pub const CHUNK_MAX: usize = 64;

// Statusbyte, C: src/main/telemetry/msp_shared.c:80-86
const MSP_STATUS_SEQUENCE_MASK: u8 = 0x0f;
const MSP_STATUS_START_MASK: u8 = 0x10;
const MSP_STATUS_VERSION_MASK: u8 = 0x60;
const MSP_STATUS_ERROR_MASK: u8 = 0x80;
const MSP_STATUS_VERSION_SHIFT: u8 = 5;

// Fehlercodes, sie stehen als einziges Byte in der Fehlerantwort.
// C: src/main/telemetry/msp_shared.c:88-93
const TELEMETRY_MSP_VER_MISMATCH: u8 = 0;
const TELEMETRY_MSP_REQUEST_IS_TOO_BIG: u8 = 3;

/// Höchste verstandene MSP-Version. C: src/main/telemetry/msp_shared.c:75 (`TELEMETRY_MSP_VERSION`)
const TELEMETRY_MSP_VERSION: u8 = 2;
/// C: src/main/msp/msp_protocol.h:277 (`MSP_EEPROM_WRITE`)
const MSP_EEPROM_WRITE: u16 = 250;

// Mindestlängen eines Rahmens, C: src/main/telemetry/msp_shared.c:95-101
const MIN_LENGTH_CHUNK: usize = 2;
const MIN_LENGTH_REQUEST_V1: usize = 3;
const MIN_LENGTH_REQUEST_JUMBO: usize = 5;
const MIN_LENGTH_REQUEST_V2: usize = 6;

// Bytepositionen im Teilrahmen, C: src/main/telemetry/msp_shared.c:103-121
const MSP_INDEX_SIZE_V1: usize = 1;
const MSP_INDEX_ID_V1: usize = 2;
const MSP_INDEX_PAYLOAD_V1: usize = 3;
const MSP_INDEX_SIZE_JUMBO_LO: usize = 3;
const MSP_INDEX_SIZE_JUMBO_HI: usize = 4;
const MSP_INDEX_PAYLOAD_JUMBO: usize = 5;
const MSP_INDEX_FLAG_V2: usize = 1;
const MSP_INDEX_ID_LO: usize = 2;
const MSP_INDEX_ID_HI: usize = 3;
const MSP_INDEX_SIZE_V2_LO: usize = 4;
const MSP_INDEX_SIZE_V2_HI: usize = 5;
const MSP_INDEX_PAYLOAD_V2: usize = 6;

// CRSF, C: src/main/telemetry/crsf.c:86-87 und src/main/rx/crsf_protocol.h:39-150
const CRSF_MSP_BUFFER_SIZE: usize = 96;
const CRSF_MSP_LENGTH_OFFSET: usize = 1;
const CRSF_SYNC_BYTE: u8 = 0xC8;
const CRSF_FRAMETYPE_MSP_RESP: u8 = 0x7B;
const CRSF_ADDRESS_FLIGHT_CONTROLLER: u8 = 0xC8;
const CRSF_FRAME_LENGTH_EXT_TYPE_CRC: usize = 4;
/// Grösster MSP-Teilrahmen über CRSF. C: src/main/rx/crsf_protocol.h:134 (`CRSF_FRAME_TX_MSP_FRAME_SIZE`)
const CRSF_FRAME_TX_MSP_FRAME_SIZE: usize = 58;

/// Ausgang von [`MspTunnel::receive`]. C: Rückgabewert von `handleMspFrame`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Received {
    /// Weiter warten oder verworfen. C: `handleMspFrame` liefert false
    Nothing,
    /// `request()` lesen, ausführen, `set_reply` aufrufen
    Request,
    /// Fehlerantwort liegt bereit
    Error,
}

/// Vollständig zusammengesetzte Anfrage. C: `requestPacket` nach `handleMspFrame`
pub struct Request<'a> {
    pub command: u16,
    pub flags: u8,
    pub payload: &'a [u8],
}

/// Tunnel für MSP über Telemetrie. C: die statischen Variablen in
/// src/main/telemetry/msp_shared.c (`requestBuffer`, `responseBuffer`, `requestPacket`,
/// `responsePacket`, `lastRequestVersion`, `headerSent`, `mspStarted`, `lastSeq`, `seq`)
pub struct MspTunnel {
    // Anfrage, C: `requestBuffer` und `requestPacket`
    request_buf: [u8; REQUEST_SIZE],
    request_size: usize,
    request_filled: usize,
    request_cmd: u16,
    request_flags: u8,
    // C: `mspStarted` und `lastSeq` in `handleMspFrame`
    started: bool,
    last_seq: u8,
    // C: `lastRequestVersion`
    last_version: u8,
    // Antwort, C: `responseBuffer` und `responsePacket`
    reply_buf: [u8; REPLY_SIZE],
    reply_len: usize,
    reply_pos: usize,
    reply_cmd: u16,
    reply_error: bool,
    // C: `headerSent`
    header_sent: bool,
    // C: `seq` in `sendMspReply`, zählt über alle Antworten weiter
    seq: u8,
}

impl Default for MspTunnel {
    fn default() -> Self {
        Self::new()
    }
}

impl MspTunnel {
    /// C: src/main/telemetry/msp_shared.c:136 (`initSharedMsp`, ohne den Deskriptor)
    pub const fn new() -> Self {
        Self {
            request_buf: [0; REQUEST_SIZE],
            request_size: 0,
            request_filled: 0,
            request_cmd: 0,
            request_flags: 0,
            started: false,
            last_seq: 0,
            last_version: 0,
            reply_buf: [0; REPLY_SIZE],
            reply_len: 0,
            reply_pos: 0,
            reply_cmd: 0,
            reply_error: false,
            header_sent: false,
            seq: 0,
        }
    }

    /// Ein Teilrahmen ab dem Statusbyte. C: src/main/telemetry/msp_shared.c:182
    /// (`handleMspFrame` ohne `processMspPacket`)
    pub fn receive(&mut self, frame: &[u8]) -> Received {
        if frame.len() < MIN_LENGTH_CHUNK {
            // verhindert die Analyse von Müll
            return Received::Nothing;
        }
        let status = frame[0];
        let seq_number = status & MSP_STATUS_SEQUENCE_MASK;
        self.last_version = (status & MSP_STATUS_VERSION_MASK) >> MSP_STATUS_VERSION_SHIFT;

        if self.last_version > TELEMETRY_MSP_VERSION {
            self.set_error_reply(TELEMETRY_MSP_VER_MISMATCH, 0);
            return Received::Error;
        }

        // Nutzdaten hinter dem Kopf des Rahmens
        let incoming: &[u8];
        if status & MSP_STATUS_START_MASK != 0 {
            // erster Rahmen in der Folge
            let mut size: u16;
            if self.last_version == 1 {
                // MSPv1
                if frame.len() < MIN_LENGTH_REQUEST_V1 {
                    return Received::Nothing;
                }
                size = u16::from(frame[MSP_INDEX_SIZE_V1]);
                self.request_cmd = u16::from(frame[MSP_INDEX_ID_V1]);
                if size == 0xff {
                    // Jumbo-Rahmen
                    if frame.len() < MIN_LENGTH_REQUEST_JUMBO {
                        return Received::Nothing;
                    }
                    size = u16::from_le_bytes([
                        frame[MSP_INDEX_SIZE_JUMBO_LO],
                        frame[MSP_INDEX_SIZE_JUMBO_HI],
                    ]);
                    incoming = &frame[MSP_INDEX_PAYLOAD_JUMBO..];
                } else {
                    incoming = &frame[MSP_INDEX_PAYLOAD_V1..];
                }
            } else {
                // MSPv2, Version 0 und 2 liest C gleich
                if frame.len() < MIN_LENGTH_REQUEST_V2 {
                    return Received::Nothing;
                }
                self.request_flags = frame[MSP_INDEX_FLAG_V2];
                self.request_cmd =
                    u16::from_le_bytes([frame[MSP_INDEX_ID_LO], frame[MSP_INDEX_ID_HI]]);
                size =
                    u16::from_le_bytes([frame[MSP_INDEX_SIZE_V2_LO], frame[MSP_INDEX_SIZE_V2_HI]]);
                incoming = &frame[MSP_INDEX_PAYLOAD_V2..];
            }
            if usize::from(size) <= REQUEST_SIZE {
                // verhindert Überlauf des Puffers
                self.request_size = usize::from(size);
                self.request_filled = 0;
                self.started = true;
            } else {
                // diese MSP-Anfrage ist zu gross für den Puffer
                self.set_error_reply(TELEMETRY_MSP_REQUEST_IS_TOO_BIG, self.request_cmd);
                return Received::Error;
            }
        } else {
            // zweiter und folgende Rahmen
            if !self.started {
                // noch kein Startrahmen, diesen verwerfen
                return Received::Nothing;
            }
            if self.last_seq.wrapping_add(1) & MSP_STATUS_SEQUENCE_MASK != seq_number {
                // Paketverlust erkannt
                self.started = false;
                return Received::Nothing;
            }
            incoming = &frame[1..];
        }

        self.last_seq = seq_number;

        let expecting = self.request_size.saturating_sub(self.request_filled);
        if expecting > incoming.len() {
            self.fill(incoming);
            return Received::Nothing;
        }
        // das ist der letzte/einzige Rahmen, übrige Bytes werden ignoriert
        self.fill(&incoming[..expecting]);
        self.started = false;
        Received::Request
    }

    /// Die zusammengesetzte Anfrage. C: `requestPacket` nach `sbufSwitchToReader`
    pub fn request(&self) -> Request<'_> {
        Request {
            command: self.request_cmd,
            flags: self.request_flags,
            payload: self.request_buf.get(..self.request_filled).unwrap_or(&[]),
        }
    }

    /// Antwort übernehmen. `error`: das Ergebnis ist negativ. Mehr als REPLY_SIZE Bytes
    /// werden abgeschnitten. C: Ende von `processMspPacket`
    /// (src/main/telemetry/msp_shared.c:149). Der Aufrufer reicht die Nutzdaten so weiter,
    /// wie C sie nach `mspFcProcessCommand` im `responseBuffer` hat; bei `MSP_RESULT_ERROR`
    /// hängt C dort noch das Byte `TELEMETRY_MSP_ERROR` an.
    pub fn set_reply(&mut self, command: u16, error: bool, payload: &[u8]) {
        let len = payload.len().min(REPLY_SIZE);
        if let (Some(dst), Some(src)) = (self.reply_buf.get_mut(..len), payload.get(..len)) {
            dst.copy_from_slice(src);
        }
        self.reply_len = len;
        self.reply_pos = 0;
        self.reply_cmd = command;
        self.reply_error = error;
        // C: `headerSent = false` zu Beginn von `processMspPacket`
        self.header_sent = false;
    }

    /// Nächster Teilrahmen mit höchstens `max` Bytes nach `out`; Länge und ob noch etwas
    /// folgt. C: src/main/telemetry/msp_shared.c:279 (`sendMspReply`)
    pub fn send(&mut self, max: u8, out: &mut [u8; CHUNK_MAX]) -> (usize, bool) {
        // `max` über 64 gilt als 64, der Rahmen passt sonst nicht in `out`
        let max = usize::from(max).min(CHUNK_MAX);
        let Some(buf) = out.get_mut(..max) else {
            return (0, false);
        };
        let remaining = self.reply_len.saturating_sub(self.reply_pos);

        // Kopf des Rahmens
        let header = if self.header_sent {
            1
        } else if self.last_version == 1 {
            // MSPv1, bei grosser Antwort als Jumbo-Rahmen
            if remaining >= 0xff {
                5
            } else {
                3
            }
        } else {
            6
        };
        if max < header {
            // C schriebe mit den ungeprüften `sbuf`-Schreibern über das Feld hinaus;
            // hier bricht der Aufruf ohne Zustandsänderung ab.
            return (0, false);
        }

        let mut w = Writer::new(buf);
        if !self.header_sent {
            // erster Rahmen der Antwort: Kopf mit Status und Grösse
            let mut status = MSP_STATUS_START_MASK
                | (self.seq & MSP_STATUS_SEQUENCE_MASK)
                | (self.last_version << MSP_STATUS_VERSION_SHIFT);
            self.seq = self.seq.wrapping_add(1);
            if self.reply_error {
                status |= MSP_STATUS_ERROR_MASK;
            }
            w.u8(status);
            if self.last_version == 1 {
                // MSPv1
                if remaining >= 0xff {
                    // Jumbo-Rahmen senden
                    w.u8(0xff);
                    w.u8(self.reply_cmd as u8);
                    w.u16(remaining as u16);
                } else {
                    w.u8(remaining as u8);
                    w.u8(self.reply_cmd as u8);
                }
            } else {
                // MSPv2; die Flags der Antwort bleiben 0, C setzt `responsePacket.flags` nie
                w.u8(0);
                w.u16(self.reply_cmd);
                w.u16(remaining as u16);
            }
            self.header_sent = true;
        } else {
            // Kopf ohne Start-Flag
            w.u8((self.seq & MSP_STATUS_SEQUENCE_MASK)
                | (self.last_version << MSP_STATUS_VERSION_SHIFT));
            self.seq = self.seq.wrapping_add(1);
        }

        let chunk_remainder = max - w.len();
        let input_remainder = self.reply_len.saturating_sub(self.reply_pos);
        // C-COMPAT: passt der Rest genau in den Rahmen, nimmt C den Teilzweig (`>=`),
        // liefert true und schickt danach noch einen Rahmen ohne Nutzdaten;
        // der Sender ist darauf eingestellt.
        if input_remainder >= chunk_remainder {
            // teilweise senden, der Rahmen ist genau voll
            self.write_reply(&mut w, chunk_remainder);
            // C: `responseFn(payloadArray, payloadSizeMax)`
            (max, true)
        } else {
            // letzter/einziger Rahmen
            self.write_reply(&mut w, input_remainder);
            // C: `sbufSwitchToReader` setzt den Leser auf den Anfang zurück, ein erneutes
            // Senden ohne neue Antwort beginnt wieder vorn.
            self.reply_pos = 0;
            self.header_sent = false;
            (w.len(), false)
        }
    }

    /// Fehlerantwort bereitstellen. C: src/main/telemetry/msp_shared.c:168 (`sendMspErrorResponse`)
    fn set_error_reply(&mut self, error: u8, command: u16) {
        if let Some(slot) = self.reply_buf.first_mut() {
            *slot = error;
        }
        self.reply_len = 1;
        self.reply_pos = 0;
        self.reply_cmd = command;
        // C: `responsePacket.result = TELEMETRY_MSP_RES_ERROR` (-10), also negativ
        self.reply_error = true;
        self.header_sent = false;
    }

    /// Schreibt `data` an die aktuelle Stelle der Anfrage. C: `sbufWriteData` auf `requestPacket.buf`
    fn fill(&mut self, data: &[u8]) {
        let start = self.request_filled;
        if let Some(dst) = self.request_buf.get_mut(start..start + data.len()) {
            dst.copy_from_slice(data);
            self.request_filled = start + data.len();
        }
    }

    /// Schreibt `n` Bytes der Antwort ab der Leseposition in den Rahmen. C: `sbufWriteData`
    fn write_reply(&mut self, w: &mut Writer, n: usize) {
        let start = self.reply_pos;
        if let Some(src) = self.reply_buf.get(start..start + n) {
            w.data(src);
            self.reply_pos = start + n;
        }
    }
}

/// `true`: Die Antwort auf MSP_EEPROM_WRITE (250) lässt fünf Telemetrieanfragen aus
/// (`TELEMETRY_REQUEST_SKIPS_AFTER_EEPROMWRITE` 5). C: `skipsBeforeResponse` in
/// src/main/telemetry/msp_shared.c:271
pub fn skips_requests(command: u16) -> bool {
    command == MSP_EEPROM_WRITE
}

/// Wartende Teilrahmen von CRSF. C: src/main/telemetry/crsf.c:107 (`mspBuffer_t`, `mspRxBuffer`)
pub struct CrsfQueue {
    bytes: [u8; CRSF_MSP_BUFFER_SIZE],
    len: usize,
}

impl Default for CrsfQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl CrsfQueue {
    /// C: src/main/telemetry/crsf.c:183 (`initCrsfMspBuffer`)
    pub const fn new() -> Self {
        Self {
            bytes: [0; CRSF_MSP_BUFFER_SIZE],
            len: 0,
        }
    }

    /// `false`: voll. C: src/main/telemetry/crsf.c:186 (`bufferCrsfMspFrame`).
    /// Gerechnet wird wie in C mit der Länge und einem Byte dazu; Rahmen über 95 Bytes
    /// werden abgelehnt.
    pub fn push(&mut self, frame: &[u8]) -> bool {
        if self.len + CRSF_MSP_LENGTH_OFFSET + frame.len() > CRSF_MSP_BUFFER_SIZE {
            return false;
        }
        let at = self.len;
        // die Prüfung oben sichert den Bereich
        self.bytes[at] = frame.len() as u8;
        self.bytes[at + CRSF_MSP_LENGTH_OFFSET..at + CRSF_MSP_LENGTH_OFFSET + frame.len()]
            .copy_from_slice(frame);
        self.len += CRSF_MSP_LENGTH_OFFSET + frame.len();
        true
    }

    /// C: `mspRxBuffer.len == 0`
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Alle wartenden Teilrahmen der Reihe nach; danach leer.
    /// C: Schleife in src/main/telemetry/crsf.c:199 (`handleCrsfMspFrameBuffer`)
    pub fn drain(&mut self, each: &mut dyn FnMut(&[u8])) {
        let mut pos = 0;
        while pos < self.len {
            let Some(&frame_len) = self.bytes.get(pos) else {
                break;
            };
            let start = pos + CRSF_MSP_LENGTH_OFFSET;
            let end = start + usize::from(frame_len);
            if end > self.len {
                // über `push` nicht erreichbar
                break;
            }
            if let Some(frame) = self.bytes.get(start..end) {
                each(frame);
            }
            pos = end;
        }
        self.len = 0;
    }
}

/// Rahmen um einen Teil der Antwort; `payload` höchstens 58 Bytes, mehr schriebe C über
/// den Rahmen hinaus und wird hier abgeschnitten.
/// C: src/main/telemetry/crsf.c:991 (`crsfSendMspResponse`)
pub fn crsf_frame(origin: u8, payload: &[u8], out: &mut [u8; CHUNK_MAX]) -> usize {
    let payload = payload
        .get(..payload.len().min(CRSF_FRAME_TX_MSP_FRAME_SIZE))
        .unwrap_or(&[]);
    let mut w = Writer::new(out);
    w.u8(CRSF_SYNC_BYTE);
    // Grösse des CRSF-Rahmens (alles ausser Adresse und Länge selbst)
    w.u8((payload.len() + CRSF_FRAME_LENGTH_EXT_TYPE_CRC) as u8);
    w.u8(CRSF_FRAMETYPE_MSP_RESP);
    // Ziel ist der Ursprung der Anfrage, damit die Antwort ankommt; Ursprung ist immer dieses Gerät
    w.u8(origin);
    w.u8(CRSF_ADDRESS_FLIGHT_CONTROLLER);
    w.data(payload);
    w.append_crc8_dvb_s2(2);
    w.len()
}
