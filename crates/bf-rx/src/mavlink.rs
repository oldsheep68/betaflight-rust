// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/mavlink.c
//! MAVLink-Empfänger (ELRS im MAVLink-Betrieb).
//!
//! C: src/main/rx/mavlink.c, src/main/rx/mavlink.h.
//! Steuerkanäle kommen aus RC_CHANNELS_OVERRIDE, Funkwerte aus RADIO_STATUS;
//! PING, TIMESYNC, COMMAND_LONG und COMMAND_INT hebt der Empfänger für die
//! Telemetrie auf (C hebt dort jede andere Art auf, wertet aber nur diese vier aus).
//! Das Zerlegen der Rahmen übernimmt `bf_common::mavlink::Parser` (T-1622).

use bf_common::mavlink::{kind, Kind, Message, Parser, MAX_PAYLOAD};
use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, Report, SerialSettings, RSSI_MAX};

/// C: MAVLINK_CHANNEL_COUNT, src/main/rx/mavlink.c:45
const CHANNEL_COUNT: usize = 18;

/// C: MAVLINK_BAUD_RATE_INDEX = BAUD_460800, src/main/rx/mavlink.c:46
/// Standardrate für das ELRS-Sendemodul, wenn keine Telemetrie am selben Port läuft.
const BAUD_DEFAULT: u32 = 460_800;

/// C: RSSI_DBM_MIN, src/main/rx/mavlink.h:20
const RSSI_DBM_MIN: i32 = -130;
/// C: RSSI_DBM_MAX, src/main/rx/mavlink.h:21
const RSSI_DBM_MAX: i32 = 0;

/// Zahl der aufgehobenen Nachrichten. C: MAVLINK_RX_QUEUE_SIZE 16 (Ring, 15 nutzbar),
/// src/main/rx/mavlink.h:31; hier auf 4 begrenzt, denn nur PING, TIMESYNC,
/// COMMAND_LONG und COMMAND_INT wertet die Telemetrie aus.
const QUEUE: usize = 4;

/// Arten, die für die Telemetrie aufgehoben werden. C: Standardzweig in
/// mavlinkDataReceive (src/main/rx/mavlink.c:184) hebt jede andere Art auf.
const QUEUED: [Kind; 4] = [
    kind::PING,
    kind::TIMESYNC,
    kind::COMMAND_LONG,
    kind::COMMAND_INT,
];

/// C: scaleRange, src/main/common/maths.c:242. Ganzzahldivision wie in C
/// (gegen 0 gerundet); alle Aufrufe hier bleiben im i32-Bereich.
fn scale_range(x: i32, src_from: i32, src_to: i32, dest_from: i32, dest_to: i32) -> i32 {
    let a = (dest_to - dest_from) * (x - src_from);
    let b = src_to - src_from;
    a / b + dest_from
}

/// Byte aus den Nutzdaten; fehlende Bytes sind 0 (C füllt kurze Rahmen in
/// mavlink_frame_char_buffer mit `memset` bis zur vollen Länge der Art auf,
/// lib/modules/mavlink/mavlink_helpers.h:946).
fn byte_at(payload: &[u8; MAX_PAYLOAD], offset: usize) -> u8 {
    payload.get(offset).copied().unwrap_or(0)
}

/// Little-Endian-u16 aus den Nutzdaten, fehlende Bytes sind 0.
/// C: _MAV_RETURN_uint16_t (lib/modules/mavlink/protocol.h:328) in den
/// Zugriffen von mavlink_msg_…_decode.
fn u16_at(payload: &[u8; MAX_PAYLOAD], offset: usize) -> u16 {
    u16::from_le_bytes([byte_at(payload, offset), byte_at(payload, offset + 1)])
}

/// C: mavlink_status_t und mavlink_message_t des Empfangs (mavRecvStatus, mavRecvMsg),
/// src/main/rx/mavlink.c:52-53, dazu die Modulvariablen desselben Abschnitts.
pub struct Mavlink {
    /// C: mavRecvStatus/mavRecvMsg (Zerleger des Empfangskanals 0)
    parser: Parser,
    /// C: mavlinkChannelData, src/main/rx/mavlink.c:47
    channel_data: [u16; CHANNEL_COUNT],
    /// C: frameReceived, src/main/rx/mavlink.c:48
    frame_received: bool,
    /// C: rxRuntimeState.lastRcFrameTimeUs (gesetzt in mavlinkDataReceive)
    last_rc_frame_time_us: u32,
    /// C: txbuff_free und txbuff_valid, src/main/rx/mavlink.c:54-55;
    /// `None`, solange keine RADIO_STATUS-Meldung eingegangen ist
    tx_free: Option<u8>,
    /// Funkwerte der letzten RADIO_STATUS, bis `status` sie überträgt
    pending: LinkReport,
    /// C: mavlinkRxQueue, src/main/rx/mavlink.c:56 (auf QUEUE Nachrichten begrenzt)
    queue: [Option<Message>; QUEUE],
    queue_head: usize,
    queue_tail: usize,
    queue_len: usize,
}

impl Mavlink {
    /// C: MAVLINK_CHANNEL_COUNT.
    pub const CHANNELS: usize = CHANNEL_COUNT;

    /// C: mavlinkRxInit, src/main/rx/mavlink.c:190 (Kanalstartwerte; die Schnittstelle
    /// öffnet der Aufrufer mit [`Mavlink::settings`]).
    pub fn new(cfg: &RxConfig) -> Self {
        Self {
            parser: Parser::default(),
            channel_data: [cfg.midrc; CHANNEL_COUNT],
            frame_received: false,
            last_rc_frame_time_us: 0,
            tx_free: None,
            pending: LinkReport::default(),
            queue: [None; QUEUE],
            queue_head: 0,
            queue_tail: 0,
            queue_len: 0,
        }
    }

    /// C: mavlinkRxInit, src/main/rx/mavlink.c:190: Rate der MAVLink-Telemetrie am
    /// selben Port (`telemetryProviderBaud`), sonst 460800 (ELRS-Standard);
    /// `MODE_RXTX`, `SERIAL_INVERTED` bei `serialrx_inverted`.
    pub fn settings(cfg: &RxConfig, telemetry_baud: Option<u32>) -> SerialSettings {
        SerialSettings {
            baud: telemetry_baud.unwrap_or(BAUD_DEFAULT),
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: false,
            push_pull: false,
        }
    }

    /// C: mavlinkDataReceive, src/main/rx/mavlink.c:169.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        let Some(msg) = self.parser.push(b) else {
            return;
        };
        if msg.id == kind::RC_CHANNELS_OVERRIDE.id {
            // Kanaldaten sofort übernehmen für maximale RC-Rate (C: Kommentar in mavlinkDataReceive)
            self.handle_rc_channels_override(&msg);
            self.last_rc_frame_time_us = now_us;
        } else if msg.id == kind::RADIO_STATUS.id {
            self.handle_radio_status(&msg);
        } else if QUEUED.iter().any(|k| k.id == msg.id) {
            // Für die Telemetrie aufheben (C: mavlinkAddMessageToQueue im Standardzweig)
            self.enqueue(msg);
        }
        // Andere Arten (z. B. HEARTBEAT) hebt C ebenfalls auf; die Telemetrie
        // wertet sie nicht aus, darum bleiben sie hier liegen.
    }

    /// C: mavlinkRxHandleMessage mit mavlink_msg_rc_channels_override_decode,
    /// src/main/rx/mavlink.c:78 und 126. Kanal 1 bis 8 als u16 ab Byte 0, Ziel in
    /// Byte 16 und 17 (wie in C ungeprüft), Kanal 9 bis 18 ab Byte 18.
    fn handle_rc_channels_override(&mut self, msg: &Message) {
        for i in 0..CHANNEL_COUNT {
            let offset = if i < 8 { 2 * i } else { 18 + 2 * (i - 8) };
            let value = u16_at(&msg.payload, offset);
            // 0 und UINT16_MAX lassen den Kanal unverändert (C: channels[i] != 0 && != UINT16_MAX)
            if value != 0 && value != u16::MAX {
                if let Some(slot) = self.channel_data.get_mut(i) {
                    *slot = value;
                }
            }
        }
        self.frame_received = true;
    }

    /// C: handleIncoming_RADIO_STATUS mit mavlinkParseRxStats,
    /// src/main/rx/mavlink.c:157 und 134. RADIO_STATUS: rxerrors u16 ab Byte 0,
    /// fixed u16 ab Byte 2, dann rssi, remrssi, txbuf, noise, remnoise je u8
    /// (Byte 4 bis 8).
    fn handle_radio_status(&mut self, msg: &Message) {
        let payload = &msg.payload;
        let rssi = byte_at(payload, 4);
        let remrssi = byte_at(payload, 5);
        self.tx_free = Some(byte_at(payload, 6));
        // C: scaleRange(-remrssi, RSSI_DBM_MIN, RSSI_DBM_MAX, 0, RSSI_MAX_VALUE)
        let rssi_dbm = -i32::from(remrssi);
        let scaled = scale_range(rssi_dbm, RSSI_DBM_MIN, RSSI_DBM_MAX, 0, i32::from(RSSI_MAX));
        // C-FIX(F-110): remrssi über 130 ergäbe in C einen negativen Wert, der als
        // uint16_t überläuft und volle Feldstärke meldet; auf 0 begrenzen.
        self.pending.rssi = Some(Report::Filtered(scaled.max(0) as u16));
        self.pending.rssi_dbm = Some(Report::Filtered(-(remrssi as i16)));
        self.pending.rsnr = Some(Report::Filtered(i16::from(byte_at(payload, 7))));
        // C: scaleRange(rssi, 0, 255, 0, 100) mit setLinkQualityDirect
        self.pending.link_quality = Some(scale_range(i32::from(rssi), 0, 255, 0, 100) as u16);
    }

    /// C: mavlinkAddMessageToQueue, src/main/rx/mavlink.c:58. Ist die Warteschlange
    /// voll, fällt die neue Nachricht weg (C: next == tail).
    fn enqueue(&mut self, msg: Message) {
        if self.queue_len == QUEUE {
            return;
        }
        if let Some(slot) = self.queue.get_mut(self.queue_head) {
            *slot = Some(msg);
        }
        self.queue_head = (self.queue_head + 1) % QUEUE;
        self.queue_len += 1;
    }

    /// C: mavlinkFrameStatus, src/main/rx/mavlink.c:110; überträgt auch die Funkwerte
    /// der letzten RADIO_STATUS in den Bericht.
    pub fn status(&mut self, link: &mut LinkReport) -> u8 {
        if self.pending.rssi.is_some() {
            link.rssi = self.pending.rssi;
        }
        if self.pending.rssi_dbm.is_some() {
            link.rssi_dbm = self.pending.rssi_dbm;
        }
        if self.pending.rsnr.is_some() {
            link.rsnr = self.pending.rsnr;
        }
        if self.pending.link_quality.is_some() {
            link.link_quality = self.pending.link_quality;
        }
        self.pending = LinkReport::default();
        if self.frame_received {
            self.frame_received = false;
            status::COMPLETE
        } else {
            status::PENDING
        }
    }

    /// C: mavlinkReadRawRC, src/main/rx/mavlink.c:120; Kanäle ausserhalb
    /// 0..18 geben wie bei den anderen Empfängern 0 (C liest dort ungeprüft).
    pub fn raw(&self, ch: usize) -> f32 {
        f32::from(self.channel_data.get(ch).copied().unwrap_or(0))
    }

    /// C: rxRuntimeState->lastRcFrameTimeUs (Ankunft des letzten RC_CHANNELS_OVERRIDE,
    /// src/main/rx/mavlink.c:178).
    pub fn frame_time_us(&self) -> u32 {
        self.last_rc_frame_time_us
    }

    /// Freier Sendepuffer im Funkmodul in Prozent, `None` vor der ersten
    /// RADIO_STATUS-Meldung. C: txbuff_free, txbuff_valid, src/main/rx/mavlink.c:54-55.
    pub fn tx_free(&self) -> Option<u8> {
        self.tx_free
    }

    /// Nächste aufgehobene Nachricht für die Telemetrie.
    /// C: mavlinkGetNextQueueMessage, src/main/rx/mavlink.c:67.
    pub fn take_message(&mut self) -> Option<Message> {
        if self.queue_len == 0 {
            return None;
        }
        let msg = self.queue.get(self.queue_tail).copied().flatten();
        self.queue_tail = (self.queue_tail + 1) % QUEUE;
        self.queue_len -= 1;
        msg
    }
}
