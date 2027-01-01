// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/jetiexbus.c
//! Jeti-EX-Bus-Empfänger: Kanalrahmen beginnen mit 0x3E, Telemetrieanfragen
//! mit 0x3D. Der Kopf ist 6 Byte (Sync, Req, Länge, Paketnummer, Data-ID,
//! Sublen), danach folgen die Nutzdaten und 2 Byte CRC16, deren Low-Byte
//! zuerst steht. Über die ganze Nachricht gerechnet ergibt die Prüfsumme 0.
//! Auf derselben Leitung fragt der Empfänger Telemetrie an; `request` erkennt
//! die Anfragen, die Antwort baut eine andere Aufgabe.

use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, SerialSettings};

/// C: `EXBUS_HEADER_LEN` (rx/jetiexbus.h:24).
const EXBUS_HEADER_LEN: usize = 6;
/// C: `EXBUS_CRC_LEN` (rx/jetiexbus.h:25).
const EXBUS_CRC_LEN: u8 = 2;
/// C: `EXBUS_MAX_CHANNEL_FRAME_SIZE` (rx/jetiexbus.h:27): 6 + 16*2 + 2.
const EXBUS_MAX_CHANNEL_FRAME_SIZE: u8 = 40;
/// C: `EXBUS_MAX_REQUEST_FRAME_SIZE` (rx/jetiexbus.h:29) = `EXBUS_MAX_REQUEST_BUFFER_SIZE`
/// = 8 + `EXTEL_MAX_LEN` (26, telemetry/jetiexbus.h:27).
const EXBUS_MAX_REQUEST_FRAME_SIZE: u8 = 34;
/// C: `JETIEXBUS_CHANNEL_COUNT` (jetiexbus.c:66).
const JETIEXBUS_CHANNEL_COUNT: usize = 16;
/// C: `JETIEXBUS_BAUDRATE` (jetiexbus.c:63).
const JETIEXBUS_BAUDRATE: u32 = 125_000;
/// C: `JETIEXBUS_MIN_FRAME_GAP` (jetiexbus.c:65), µs.
const JETIEXBUS_MIN_FRAME_GAP: i32 = 1000;
/// C: `EXBUS_START_CHANNEL_FRAME` (jetiexbus.c:68).
const EXBUS_START_CHANNEL_FRAME: u8 = 0x3E;
/// C: `EXBUS_START_REQUEST_FRAME` (jetiexbus.c:69).
const EXBUS_START_REQUEST_FRAME: u8 = 0x3D;
/// C: `EXBUS_CHANNELDATA` (jetiexbus.c:72).
const EXBUS_CHANNELDATA: u16 = 0x3E03;
/// C: `EXBUS_CHANNELDATA_DATA_REQUEST` (jetiexbus.c:73).
const EXBUS_CHANNELDATA_DATA_REQUEST: u16 = 0x3E01;
/// C: `EXBUS_EX_REQUEST` (rx/jetiexbus.h:31).
const EXBUS_EX_REQUEST: u8 = 0x3A;

/// C: `EXBUS_HEADER_SYNC` (rx/jetiexbus.h:34).
const EXBUS_HEADER_SYNC: usize = 0;
/// C: `EXBUS_HEADER_REQ` (rx/jetiexbus.h:35).
const EXBUS_HEADER_REQ: usize = 1;
/// C: `EXBUS_HEADER_MSG_LEN` (rx/jetiexbus.h:36).
const EXBUS_HEADER_MSG_LEN: usize = 2;
/// C: `EXBUS_HEADER_PACKET_ID` (rx/jetiexbus.h:37).
const EXBUS_HEADER_PACKET_ID: usize = 3;
/// C: `EXBUS_HEADER_DATA_ID` (rx/jetiexbus.h:38).
const EXBUS_HEADER_DATA_ID: usize = 4;
/// C: `EXBUS_HEADER_SUBLEN` (rx/jetiexbus.h:39).
const EXBUS_HEADER_SUBLEN: usize = 5;

/// C: `EXBUS_STATE_ZERO` (rx/jetiexbus.h:44).
const EXBUS_STATE_ZERO: u8 = 0;
/// C: `EXBUS_STATE_IN_PROGRESS` (rx/jetiexbus.h:45).
const EXBUS_STATE_IN_PROGRESS: u8 = 1;
/// C: `EXBUS_STATE_RECEIVED` (rx/jetiexbus.h:46).
const EXBUS_STATE_RECEIVED: u8 = 2;
/// C: `EXBUS_STATE_PROCESSED` (rx/jetiexbus.h:47).
const EXBUS_STATE_PROCESSED: u8 = 3;

/// C: `jetiExBusCalcCRC16` (jetiexbus.c:96). Das Längenbyte ist in C ein
/// `uint8_t`; längere slices kann C nicht aufnehmen, hier läuft die Schleife
/// über den ganzen slice. Innerhalb der Firmware sind es höchstens 40 Byte.
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &b in data {
        let mut d = b ^ (crc as u8);
        // C: `data ^= data << 4` mit uint8_t, die hohen Bits fallen weg.
        d ^= d << 4;
        crc = ((u16::from(d) << 8) | (crc & 0xFF00) >> 8) ^ u16::from(d >> 4) ^ (u16::from(d) << 3);
    }
    crc
}

/// Welcher der zwei Rahmenpuffer gerade beschrieben wird. C: `jetiExBusFrame`
/// (statisch in `jetiExBusDataReceive`, jetiexbus.c:153); vor dem ersten Rahmen
/// zeigt er auf nichts, das kann nicht vorkommen, weil Position 0 immer den
/// Puffer wählt.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Channel,
    Request,
}

pub struct Jeti {
    /// C: `jetiExBusChannelFrame[EXBUS_MAX_CHANNEL_FRAME_SIZE]` (jetiexbus.c:90).
    channel_frame: [u8; EXBUS_MAX_CHANNEL_FRAME_SIZE as usize],
    /// C: `jetiExBusRequestFrame[EXBUS_MAX_REQUEST_FRAME_SIZE]` (jetiexbus.c:91).
    request_frame: [u8; EXBUS_MAX_REQUEST_FRAME_SIZE as usize],
    /// C: `jetiExBusChannelData[JETIEXBUS_CHANNEL_COUNT]` (jetiexbus.c:93).
    channel_data: [u16; JETIEXBUS_CHANNEL_COUNT],
    /// C: `jetiExBusFramePosition` (jetiexbus.c:83).
    position: u8,
    /// C: `jetiExBusFrameLength` (jetiexbus.c:84).
    frame_length: u8,
    /// C: `jetiExBusFrameMaxSize` (statisch in `jetiExBusDataReceive`, jetiexbus.c:154).
    max_size: u8,
    /// C: `jetiExBusFrame` (statisch in `jetiExBusDataReceive`, jetiexbus.c:153).
    active: Option<FrameKind>,
    /// C: `jetiExBusFrameState` (jetiexbus.c:86).
    frame_state: u8,
    /// C: `jetiExBusRequestState` (jetiexbus.c:87).
    request_state: u8,
    /// C: `jetiExBusCanTx` (jetiexbus.c:81). Wird nur vom zweiten Byte eines
    /// Rahmens und von `answered` geändert, nicht von den Rücksetzern.
    can_tx: bool,
    /// C: `jetiExBusTimeLast` (statisch in `jetiExBusDataReceive`, jetiexbus.c:152).
    time_last: u32,
    /// C: `jetiTimeStampChannel` (jetiexbus.c:79).
    time_stamp_channel: u32,
    /// C: `jetiTimeStampRequest` (jetiexbus.c:78).
    time_stamp_request: u32,
    /// C: `rxRuntimeState->lastRcFrameTimeUs`.
    last_rc_frame_time_us: u32,
}

impl Jeti {
    /// C: `JETIEXBUS_CHANNEL_COUNT` (jetiexbus.c:66).
    pub const CHANNELS: usize = JETIEXBUS_CHANNEL_COUNT;

    /// C: `jetiExBusInit` (jetiexbus.c:282): alle statischen Werte sind 0,
    /// `jetiExBusFrameReset` setzt Position 0 und Länge auf die Kanalpuffergrösse.
    pub fn new(_cfg: &RxConfig) -> Self {
        Self {
            channel_frame: [0; EXBUS_MAX_CHANNEL_FRAME_SIZE as usize],
            request_frame: [0; EXBUS_MAX_REQUEST_FRAME_SIZE as usize],
            channel_data: [0; JETIEXBUS_CHANNEL_COUNT],
            position: 0,
            frame_length: EXBUS_MAX_CHANNEL_FRAME_SIZE,
            max_size: 0,
            active: None,
            frame_state: EXBUS_STATE_ZERO,
            request_state: EXBUS_STATE_ZERO,
            can_tx: false,
            time_last: 0,
            time_stamp_channel: 0,
            time_stamp_request: 0,
            last_rc_frame_time_us: 0,
        }
    }

    /// C: `jetiExBusInit` (jetiexbus.c:282): `JETIEXBUS_BAUDRATE`, `MODE_RXTX`,
    /// `SERIAL_STOPBITS_1 | SERIAL_PARITY_NO`, `SERIAL_INVERTED` nach
    /// `serialrx_inverted`, `SERIAL_BIDIR` immer (Eindraht).
    pub fn settings(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: JETIEXBUS_BAUDRATE,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: true,
            push_pull: false,
        }
    }

    /// C: `jetiExBusFrameReset` (jetiexbus.c:132).
    fn frame_reset(&mut self) {
        self.position = 0;
        self.frame_length = EXBUS_MAX_CHANNEL_FRAME_SIZE;
    }

    /// Byte aus dem gerade gewählten Rahmenpuffer. C: `jetiExBusFrame[index]`.
    fn frame_byte(&self, index: usize) -> u8 {
        match self.active {
            Some(FrameKind::Channel) => *self.channel_frame.get(index).unwrap_or(&0),
            Some(FrameKind::Request) => *self.request_frame.get(index).unwrap_or(&0),
            None => 0,
        }
    }

    /// C: `jetiExBusDataReceive` (jetiexbus.c:150). `now_us` ist `microsISR()`.
    /// Die Pausengrenze vergleicht `cmpTimeUs`, also mit Vorzeichen.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        // Pause: Rahmen abbrechen.
        if now_us.wrapping_sub(self.time_last) as i32 > JETIEXBUS_MIN_FRAME_GAP {
            self.frame_reset();
            self.frame_state = EXBUS_STATE_ZERO;
            self.request_state = EXBUS_STATE_ZERO;
        }
        self.time_last = now_us;

        // Rahmenbeginn?
        if self.position == 0 {
            match b {
                EXBUS_START_CHANNEL_FRAME => {
                    self.frame_state = EXBUS_STATE_IN_PROGRESS;
                    self.active = Some(FrameKind::Channel);
                    self.max_size = EXBUS_MAX_CHANNEL_FRAME_SIZE;
                }
                EXBUS_START_REQUEST_FRAME => {
                    self.request_state = EXBUS_STATE_IN_PROGRESS;
                    self.active = Some(FrameKind::Request);
                    self.max_size = EXBUS_MAX_REQUEST_FRAME_SIZE;
                }
                _ => return,
            }
        }

        if self.position as usize == EXBUS_HEADER_REQ {
            self.can_tx = b == 0x01;
        }

        if self.position == self.max_size {
            // Rahmenüberlauf
            self.frame_reset();
            self.frame_state = EXBUS_STATE_ZERO;
            self.request_state = EXBUS_STATE_ZERO;
            return;
        }

        // Byte in den gewählten Puffer speichern. Ohne gewählen Puffer kann
        // die Position nie über 0 hinauskommen.
        let Some(kind) = self.active else {
            return;
        };
        let stored = match kind {
            FrameKind::Channel => self
                .channel_frame
                .get_mut(self.position as usize)
                .map(|slot| *slot = b),
            FrameKind::Request => self
                .request_frame
                .get_mut(self.position as usize)
                .map(|slot| *slot = b),
        };
        if stored.is_none() {
            return;
        }
        self.position = self.position.wrapping_add(1);

        // Kopf vollständig: Länge prüfen.
        if self.position as usize == EXBUS_HEADER_LEN {
            let msg_len = self.frame_byte(EXBUS_HEADER_MSG_LEN);
            if self.frame_state == EXBUS_STATE_IN_PROGRESS
                && msg_len >= EXBUS_HEADER_LEN as u8 + EXBUS_CRC_LEN
                && msg_len <= EXBUS_MAX_CHANNEL_FRAME_SIZE
            {
                self.frame_length = msg_len;
                return;
            }
            if self.request_state == EXBUS_STATE_IN_PROGRESS
                && msg_len >= EXBUS_HEADER_LEN as u8 + EXBUS_CRC_LEN
                && msg_len <= EXBUS_MAX_REQUEST_FRAME_SIZE
            {
                self.frame_length = msg_len;
                return;
            }
            // kein gültiger Rahmen
            self.frame_reset();
            self.frame_state = EXBUS_STATE_ZERO;
            self.request_state = EXBUS_STATE_ZERO;
            return;
        }

        // Fertig?
        if self.position >= self.frame_length {
            if self.frame_state == EXBUS_STATE_IN_PROGRESS {
                self.frame_state = EXBUS_STATE_RECEIVED;
                self.request_state = EXBUS_STATE_ZERO;
                self.time_stamp_channel = now_us;
            }
            if self.request_state == EXBUS_STATE_IN_PROGRESS {
                self.frame_state = EXBUS_STATE_ZERO;
                self.request_state = EXBUS_STATE_RECEIVED;
                self.time_stamp_request = now_us;
            }
            self.frame_reset();
        }
    }

    /// C: `jetiExBusDecodeChannelFrame` (jetiexbus.c:110). Liest so viele
    /// Kanäle, wie SUBLEN/2 angibt, höchstens 16, auch über das Ende der
    /// Nachricht hinaus: Dort stehen Bytes früherer Rahmen im Puffer.
    /// Genau so lassen, C-COMPAT.
    fn decode_channel_frame(&mut self) {
        let sublen = *self.channel_frame.get(EXBUS_HEADER_SUBLEN).unwrap_or(&0);
        let count = usize::from(sublen / 2).min(JETIEXBUS_CHANNEL_COUNT);
        let header = (u16::from(*self.channel_frame.get(EXBUS_HEADER_SYNC).unwrap_or(&0)) << 8)
            | u16::from(*self.channel_frame.get(EXBUS_HEADER_REQ).unwrap_or(&0));
        match header {
            EXBUS_CHANNELDATA_DATA_REQUEST | EXBUS_CHANNELDATA => {
                for i in 0..count {
                    let addr = EXBUS_HEADER_LEN + i * 2;
                    let lo = *self.channel_frame.get(addr).unwrap_or(&0);
                    let hi = *self.channel_frame.get(addr + 1).unwrap_or(&0);
                    let value = (u16::from(hi) << 8) | u16::from(lo);
                    // In internes Format umrechnen
                    if let Some(slot) = self.channel_data.get_mut(i) {
                        *slot = value >> 3;
                    }
                }
            }
            _ => {}
        }
    }

    /// C: `jetiExBusFrameStatus` (jetiexbus.c:256). Die Rahmenzeit wird nur
    /// bei richtiger Prüfsumme gesetzt. RSSI meldet das Protokoll nicht, der
    /// Bericht bleibt unverändert.
    pub fn status(&mut self, _now_us: u32, _link: &mut LinkReport) -> u8 {
        let mut frame_status = status::PENDING;

        if self.frame_state == EXBUS_STATE_RECEIVED {
            let msg_len = *self.channel_frame.get(EXBUS_HEADER_MSG_LEN).unwrap_or(&0);
            let crc_ok = match self.channel_frame.get(..usize::from(msg_len)) {
                Some(frame) => crc16(frame) == 0,
                // Über die Puffergrenze hinaus kann die Kopfprüfung nicht
                // kommen; C läse dort fremden Speicher.
                None => false,
            };
            if crc_ok {
                self.decode_channel_frame();
                frame_status = status::COMPLETE;
                self.last_rc_frame_time_us = self.time_stamp_channel;
            }
            self.frame_state = EXBUS_STATE_ZERO;
        }

        frame_status
    }

    /// C: `jetiExBusReadRawRC` (jetiexbus.c:274). Kanäle ausserhalb der 16
    /// Kanäle geben 0.0.
    pub fn raw(&self, ch: usize) -> f32 {
        match self.channel_data.get(ch) {
            Some(&value) => value as f32,
            None => 0.0,
        }
    }

    /// C: `rxRuntimeState->lastRcFrameTimeUs` (0 = unbekannt).
    pub fn frame_time_us(&self) -> u32 {
        self.last_rc_frame_time_us
    }

    /// C: `handleJetiExBusTelemetry` (telemetry/jetiexbus.c:556) ohne das
    /// Senden. Liefert die Paketnummer einer gültigen Telemetrieanfrage, die
    /// jetzt beantwortet werden darf. `rx_pending`: Es liegen schon weitere
    /// Bytes an (`serialRxBytesWaiting != 0`), dann bleibt die Anfrage stehen.
    /// C vergleicht die Zeitdifferenz hier unsigned (`uint32_t timeDiff`),
    /// nicht mit `cmpTimeUs`.
    pub fn request(&mut self, now_us: u32, rx_pending: bool) -> Option<u8> {
        if !self.can_tx {
            return None;
        }
        if self.request_state != EXBUS_STATE_RECEIVED {
            return None;
        }

        // Auf Timing-Probleme von Anfrage zu Antwort reagieren - max. 4 ms
        if now_us.wrapping_sub(self.time_stamp_request) > 3000 {
            self.request_state = EXBUS_STATE_ZERO;
            return None;
        }

        let data_id = *self.request_frame.get(EXBUS_HEADER_DATA_ID).unwrap_or(&0);
        let msg_len = *self.request_frame.get(EXBUS_HEADER_MSG_LEN).unwrap_or(&0);
        let crc_ok = match self.request_frame.get(..usize::from(msg_len)) {
            Some(frame) => crc16(frame) == 0,
            None => false,
        };
        if data_id == EXBUS_EX_REQUEST && crc_ok {
            if !rx_pending {
                self.request_state = EXBUS_STATE_PROCESSED;
                return Some(*self.request_frame.get(EXBUS_HEADER_PACKET_ID).unwrap_or(&0));
            }
            // Weitere Bytes liegen an: die Anfrage bleibt stehen.
            return None;
        }
        self.request_state = EXBUS_STATE_ZERO;
        None
    }

    /// C: `jetiExBusTxDone` (jetiexbus.c:250): die Antwort ist gesendet.
    pub fn answered(&mut self) {
        self.can_tx = false;
    }

    /// Nur für Tests: C: `jetiExBusRequestState` (jetiexbus.c:87).
    #[doc(hidden)]
    pub fn request_state(&self) -> u8 {
        self.request_state
    }

    /// Nur für Tests: C: `jetiExBusCanTx` (jetiexbus.c:81).
    #[doc(hidden)]
    pub fn can_tx(&self) -> bool {
        self.can_tx
    }
}
