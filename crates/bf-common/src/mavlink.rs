// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, lib/modules/mavlink/mavlink_helpers.h und checksum.h
//! MAVLink-Rahmen: Version 2 packen, Rahmen der Versionen 1 und 2 byteweise zerlegen.

use crate::sbuf::Writer;

/// Startbyte eines Rahmens der Version 2. C: MAVLINK_STX
const STX: u8 = 0xFD;
/// Startbyte eines Rahmens der Version 1. C: MAVLINK_STX_MAVLINK1
const STX_V1: u8 = 0xFE;

/// C: MAVLINK_IFLAG_SIGNED
const IFLAG_SIGNED: u8 = 0x01;
/// C: MAVLINK_IFLAG_SYSID32
const IFLAG_SYSID32: u8 = 0x02;
/// C: MAVLINK_IFLAG_TARGET32
const IFLAG_TARGET32: u8 = 0x04;
/// C: MAVLINK_IFLAG_MASK
const IFLAG_MASK: u8 = 0x07;

/// C: MAVLINK_SIGNATURE_BLOCK_LEN
const SIGNATURE_LEN: u8 = 13;
/// C: X25_INIT_CRC
const X25_INIT: u16 = 0xFFFF;

/// C: crc_accumulate, lib/modules/mavlink/checksum.h:35
fn crc_accumulate(data: u8, crc: u16) -> u16 {
    let tmp = data ^ ((crc & 0xFF) as u8);
    let tmp = tmp ^ (tmp << 4);
    (crc >> 8) ^ ((tmp as u16) << 8) ^ ((tmp as u16) << 3) ^ ((tmp as u16) >> 4)
}

/// Eine Nachrichtenart. C: MAVLINK_MSG_ID_…, …_LEN, …_CRC
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kind {
    pub id: u32,
    pub len: u8,
    pub crc_extra: u8,
}

/// Arten, die der Zerleger annimmt
pub mod kind {
    use super::Kind;

    /// C: MAVLINK_MSG_ID_HEARTBEAT, MAVLINK_MSG_ID_HEARTBEAT_LEN, MAVLINK_MSG_ID_HEARTBEAT_CRC
    pub const HEARTBEAT: Kind = Kind {
        id: 0,
        len: 9,
        crc_extra: 50,
    };
    /// C: MAVLINK_MSG_ID_PING, …_LEN, …_CRC
    pub const PING: Kind = Kind {
        id: 4,
        len: 14,
        crc_extra: 237,
    };
    /// C: MAVLINK_MSG_ID_RC_CHANNELS_OVERRIDE, …_LEN, …_CRC
    pub const RC_CHANNELS_OVERRIDE: Kind = Kind {
        id: 70,
        len: 38,
        crc_extra: 124,
    };
    /// C: MAVLINK_MSG_ID_COMMAND_INT, …_LEN, …_CRC
    pub const COMMAND_INT: Kind = Kind {
        id: 75,
        len: 35,
        crc_extra: 158,
    };
    /// C: MAVLINK_MSG_ID_COMMAND_LONG, …_LEN, …_CRC
    pub const COMMAND_LONG: Kind = Kind {
        id: 76,
        len: 33,
        crc_extra: 152,
    };
    /// C: MAVLINK_MSG_ID_RADIO_STATUS, …_LEN, …_CRC
    pub const RADIO_STATUS: Kind = Kind {
        id: 109,
        len: 9,
        crc_extra: 185,
    };
    /// C: MAVLINK_MSG_ID_TIMESYNC, …_LEN, …_CRC
    pub const TIMESYNC: Kind = Kind {
        id: 111,
        len: 18,
        crc_extra: 34,
    };

    /// Alle Arten in einer Liste.
    pub const ALL: [Kind; 7] = [
        HEARTBEAT,
        PING,
        RC_CHANNELS_OVERRIDE,
        COMMAND_INT,
        COMMAND_LONG,
        RADIO_STATUS,
        TIMESYNC,
    ];

    /// C: mavlink_get_msg_entry, auf die Arten aus `kind` begrenzt
    pub fn lookup(id: u32) -> Option<Kind> {
        ALL.iter().find(|k| k.id == id).copied()
    }
}

/// Längster Rahmen, den dieses Gerät sendet
pub const MAX_FRAME: usize = 232;

/// Packt Rahmen der Version 2. C: mavlink_status_t je Kanal
#[derive(Default)]
pub struct Encoder {
    /// C: mavlink_status_t.current_tx_seq
    seq: u8,
}

impl Encoder {
    /// Packt einen Rahmen und liefert seine Länge. `payload` schreibt genau `kind.len` Bytes, der
    /// Rest wird mit 0 aufgefüllt. `target`: Zielsystem oder 0. Absender ist System 1, Gerät 1.
    /// C: mavlink_finalize_message_buffer_target, mavlink_msg_to_send_buffer
    pub fn encode(
        &mut self,
        kind: Kind,
        target: u32,
        payload: impl FnOnce(&mut Writer),
        out: &mut [u8; MAX_FRAME],
    ) -> usize {
        // Nutzdaten auf die volle Länge der Art bringen; unbeschriebene Bytes bleiben 0
        let mut buf = [0u8; 255];
        let full = kind.len as usize;
        // `full` ist als u8 höchstens 255 und passt damit immer in `buf`
        if let Some(slot) = buf.get_mut(..full) {
            let mut w = Writer::new(slot);
            payload(&mut w);
        }
        // C: _mav_trim_payload, mavlink_helpers.h:115
        let mut len = full;
        while len > 1 && buf.get(len - 1) == Some(&0) {
            len -= 1;
        }
        // C: _mav_header_pack, mavlink_helpers.h:124; Absender 1/1 ist nie 32 Bit breit
        let incompat = if target > 255 { IFLAG_TARGET32 } else { 0 };
        let head = {
            let mut w = Writer::new(&mut out[..]);
            w.u8(STX);
            w.u8(len as u8);
            w.u8(incompat);
            w.u8(0); // compat, C: msg->compat_flags = 0
            w.u8(self.seq);
            w.u8(1); // sysid
            w.u8(1); // compid
            w.u8(kind.id as u8);
            w.u8((kind.id >> 8) as u8);
            w.u8((kind.id >> 16) as u8);
            if target > 255 {
                w.u32(target);
            }
            if let Some(slot) = buf.get(..len) {
                w.data(slot);
            }
            w.len()
        };
        // C: crc_calculate über den Kopf nach dem Startbyte, crc_accumulate_buffer über die
        // Nutzdaten, dann crc_accumulate(crc_extra)
        let mut crc = X25_INIT;
        if let Some(body) = out.get(1..head) {
            for &b in body {
                crc = crc_accumulate(b, crc);
            }
        }
        crc = crc_accumulate(kind.crc_extra, crc);
        let mut n = head;
        if let Some(slot) = out.get_mut(n) {
            *slot = crc as u8;
            n += 1;
        }
        if let Some(slot) = out.get_mut(n) {
            *slot = (crc >> 8) as u8;
            n += 1;
        }
        self.seq = self.seq.wrapping_add(1);
        n
    }
}

/// Größte gespeicherte Nutzdatenlänge
pub const MAX_PAYLOAD: usize = 64;

/// Eine empfangene Nachricht. Nicht empfangene Bytes sind 0; Bytes über [`MAX_PAYLOAD`] hinaus
/// zählen für Länge und Prüfsumme, werden aber nicht gespeichert.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Message {
    pub id: u32,
    pub sysid: u32,
    pub compid: u8,
    pub len: u8,
    pub payload: [u8; MAX_PAYLOAD],
}

/// Zustand des Zerlegers, benannt nach dem Byte, das er erwartet.
/// C: mavlink_parse_state_t
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum State {
    /// C: MAVLINK_PARSE_STATE_UNINIT, MAVLINK_PARSE_STATE_IDLE
    #[default]
    Idle,
    /// Wartet auf die Länge. C: MAVLINK_PARSE_STATE_GOT_STX
    Len,
    /// Wartet auf die incompat-Flags. C: MAVLINK_PARSE_STATE_GOT_LENGTH
    Incompat,
    /// Wartet auf die compat-Flags. C: MAVLINK_PARSE_STATE_GOT_INCOMPAT_FLAGS
    Compat,
    /// Wartet auf die Laufnummer. C: MAVLINK_PARSE_STATE_GOT_COMPAT_FLAGS
    Seq,
    /// Wartet auf das erste Byte der Systemkennung. C: MAVLINK_PARSE_STATE_GOT_SEQ
    Sysid0,
    /// C: MAVLINK_PARSE_STATE_GOT_SYSID1
    Sysid1,
    /// C: MAVLINK_PARSE_STATE_GOT_SYSID2
    Sysid2,
    /// C: MAVLINK_PARSE_STATE_GOT_SYSID3
    Sysid3,
    /// Wartet auf die Gerätekennung. C: MAVLINK_PARSE_STATE_GOT_SYSID
    Compid,
    /// Wartet auf das erste Byte der Nummer. C: MAVLINK_PARSE_STATE_GOT_COMPID
    Msgid0,
    /// C: MAVLINK_PARSE_STATE_GOT_MSGID1
    Msgid1,
    /// C: MAVLINK_PARSE_STATE_GOT_MSGID2
    Msgid2,
    /// Wartet auf das erste Byte des Ziels. C: MAVLINK_PARSE_STATE_GOT_MSGID3_TARGET32
    Target0,
    /// C: MAVLINK_PARSE_STATE_GOT_TARGET_SYSID1
    Target1,
    /// C: MAVLINK_PARSE_STATE_GOT_TARGET_SYSID2
    Target2,
    /// C: MAVLINK_PARSE_STATE_GOT_TARGET_SYSID3
    Target3,
    /// Empfängt die Nutzdaten. C: MAVLINK_PARSE_STATE_GOT_MSGID3
    Payload,
    /// Wartet auf das erste Prüfbyte. C: MAVLINK_PARSE_STATE_GOT_PAYLOAD
    Crc0,
    /// Wartet auf das zweite Prüfbyte, das erste stimmte. C: MAVLINK_PARSE_STATE_GOT_CRC1
    Crc1,
    /// Wartet auf das zweite Prüfbyte; der Rahmen ist verloren.
    /// C: MAVLINK_PARSE_STATE_GOT_BAD_CRC1
    BadCrc1,
    /// Liest die Signatur; die Prüfsumme stimmte. C: MAVLINK_PARSE_STATE_SIGNATURE_WAIT
    Sig,
}

/// Zerlegt Rahmen der Versionen 1 und 2 byteweise. C: mavlink_status_t und mavlink_message_t
/// je Kanal
pub struct Parser {
    state: State,
    /// C: MAVLINK_STATUS_FLAG_IN_MAVLINK1
    in_mavlink1: bool,
    /// C: rxmsg->incompat_flags
    incompat: u8,
    /// C: rxmsg->len
    len: u8,
    /// C: status->packet_idx
    idx: u16,
    /// C: rxmsg->sysid
    sysid: u32,
    /// C: rxmsg->compid
    compid: u8,
    /// C: rxmsg->msgid
    msgid: u32,
    /// C: rxmsg->checksum
    crc: u16,
    /// Nutzdaten, soweit sie in [`MAX_PAYLOAD`] passen
    payload: [u8; MAX_PAYLOAD],
    /// Aufgelöste Art der Nummer; `None`: Nummer ausserhalb von [`kind`]
    kind: Option<Kind>,
    /// C: status->signature_wait
    sig_wait: u8,
}

impl Default for Parser {
    /// C: mavlink_reset_channel_status (Ruhezustand, Kennung für Version 1 aus)
    fn default() -> Self {
        Self {
            state: State::Idle,
            in_mavlink1: false,
            incompat: 0,
            len: 0,
            idx: 0,
            sysid: 0,
            compid: 0,
            msgid: 0,
            crc: 0,
            payload: [0; MAX_PAYLOAD],
            kind: None,
            sig_wait: 0,
        }
    }
}

impl Parser {
    /// `Some`, sobald eine gültige Nachricht aus [`kind`] vollständig ist. C: mavlink_parse_char
    pub fn push(&mut self, byte: u8) -> Option<Message> {
        match self.state {
            State::Idle => {
                if byte == STX {
                    self.start(false);
                } else if byte == STX_V1 {
                    self.start(true);
                }
                None
            }
            State::Len => {
                // C: MAVLINK_PARSE_STATE_GOT_STX; bei MAVLINK_MAX_PAYLOAD_LEN 255 gibt es
                // keine Längenprüfung
                self.len = byte;
                self.idx = 0;
                self.crc = crc_accumulate(byte, self.crc);
                if self.in_mavlink1 {
                    // Version 1 überspringt die Flag-Zustände und löscht die Flags
                    self.incompat = 0;
                    self.state = State::Seq;
                } else {
                    self.state = State::Incompat;
                }
                None
            }
            State::Incompat => {
                self.incompat = byte;
                if byte & !IFLAG_MASK != 0 {
                    // Unverstandenes Flag: Rahmen abbrechen. C: _mav_parse_error
                    self.state = State::Idle;
                } else {
                    self.crc = crc_accumulate(byte, self.crc);
                    self.state = State::Compat;
                }
                None
            }
            State::Compat => {
                self.crc = crc_accumulate(byte, self.crc);
                self.state = State::Seq;
                None
            }
            State::Seq => {
                self.crc = crc_accumulate(byte, self.crc);
                self.state = State::Sysid0;
                None
            }
            State::Sysid0 => {
                self.sysid = byte as u32;
                self.crc = crc_accumulate(byte, self.crc);
                self.state = if self.incompat & IFLAG_SYSID32 != 0 {
                    State::Sysid1
                } else {
                    State::Compid
                };
                None
            }
            State::Sysid1 => {
                self.sysid |= (byte as u32) << 8;
                self.crc = crc_accumulate(byte, self.crc);
                self.state = State::Sysid2;
                None
            }
            State::Sysid2 => {
                self.sysid |= (byte as u32) << 16;
                self.crc = crc_accumulate(byte, self.crc);
                self.state = State::Sysid3;
                None
            }
            State::Sysid3 => {
                self.sysid |= (byte as u32) << 24;
                self.crc = crc_accumulate(byte, self.crc);
                self.state = State::Compid;
                None
            }
            State::Compid => {
                self.compid = byte;
                self.crc = crc_accumulate(byte, self.crc);
                self.state = State::Msgid0;
                None
            }
            State::Msgid0 => {
                self.msgid = byte as u32;
                self.crc = crc_accumulate(byte, self.crc);
                if self.in_mavlink1 {
                    self.header_complete();
                } else {
                    self.state = State::Msgid1;
                }
                None
            }
            State::Msgid1 => {
                self.msgid |= (byte as u32) << 8;
                self.crc = crc_accumulate(byte, self.crc);
                self.state = State::Msgid2;
                None
            }
            State::Msgid2 => {
                self.msgid |= (byte as u32) << 16;
                self.crc = crc_accumulate(byte, self.crc);
                if self.incompat & IFLAG_TARGET32 != 0 {
                    self.state = State::Target0;
                } else {
                    self.header_complete();
                }
                None
            }
            State::Target0 => {
                // Das Ziel wird mitgezählt, aber nicht gespeichert
                self.crc = crc_accumulate(byte, self.crc);
                self.state = State::Target1;
                None
            }
            State::Target1 => {
                self.crc = crc_accumulate(byte, self.crc);
                self.state = State::Target2;
                None
            }
            State::Target2 => {
                self.crc = crc_accumulate(byte, self.crc);
                self.state = State::Target3;
                None
            }
            State::Target3 => {
                self.crc = crc_accumulate(byte, self.crc);
                self.header_complete();
                None
            }
            State::Payload => {
                if let Some(slot) = self.payload.get_mut(self.idx as usize) {
                    *slot = byte;
                }
                self.idx += 1;
                self.crc = crc_accumulate(byte, self.crc);
                if self.idx == self.len as u16 {
                    self.state = State::Crc0;
                }
                None
            }
            State::Crc0 => {
                // C: MAVLINK_PARSE_STATE_GOT_PAYLOAD
                match self.kind {
                    Some(k) => {
                        self.crc = crc_accumulate(k.crc_extra, self.crc);
                        self.state = if byte == (self.crc & 0xFF) as u8 {
                            State::Crc1
                        } else {
                            State::BadCrc1
                        };
                    }
                    None => {
                        // Nummer ausserhalb von `kind`: kein CRC-Zusatz, der Rahmen wird
                        // bis zum Ende gelesen und verworfen
                        self.state = State::BadCrc1;
                    }
                }
                None
            }
            State::Crc1 => {
                let ok = byte == (self.crc >> 8) as u8;
                self.second_crc(ok, byte)
            }
            State::BadCrc1 => self.second_crc(false, byte),
            State::Sig => {
                self.sig_wait = self.sig_wait.saturating_sub(1);
                if self.sig_wait == 0 {
                    self.finish(true, byte)
                } else {
                    None
                }
            }
        }
    }

    /// Neuer Rahmen am Startbyte. C: MAVLINK_PARSE_STATE_IDLE
    fn start(&mut self, mavlink1: bool) {
        self.state = State::Len;
        self.len = 0;
        self.in_mavlink1 = mavlink1;
        self.crc = X25_INIT;
    }

    /// Die Nummer ist vollständig: Art auflösen und zu den Nutzdaten übergehen.
    /// C: Übergänge aus MAVLINK_PARSE_STATE_GOT_COMPID, GOT_MSGID2 und GOT_TARGET_SYSID3
    fn header_complete(&mut self) {
        self.kind = kind::lookup(self.msgid);
        self.state = if self.len > 0 {
            State::Payload
        } else {
            State::Crc0
        };
    }

    /// Zweites Prüfbyte ist da. C: MAVLINK_PARSE_STATE_GOT_CRC1 / GOT_BAD_CRC1
    /// zusammen mit mavlink_parse_char
    fn second_crc(&mut self, ok: bool, byte: u8) -> Option<Message> {
        if ok && self.incompat & IFLAG_SIGNED != 0 {
            // Signatur folgt; sie wird gelesen und nicht geprüft (C ohne `signing`).
            self.sig_wait = SIGNATURE_LEN;
            self.state = State::Sig;
            None
        } else {
            // Bei falscher Prüfsumme verwirft mavlink_parse_char den Rahmen sofort,
            // auch bei gesetztem Signatur-Flag: frame_char_buffer meldet BAD_CRC,
            // worauf parse_char den Zerleger zurücksetzt. Die Signaturbytes gelten
            // dann als normale Bytes.
            self.finish(ok, byte)
        }
    }

    /// Der Rahmen ist zu Ende (zweites Prüfbyte oder letztes Signaturbyte).
    /// C: mavlink_frame_char_buffer zusammen mit mavlink_parse_char
    fn finish(&mut self, ok: bool, byte: u8) -> Option<Message> {
        if ok {
            let message = self.message();
            self.state = State::Idle;
            return Some(message);
        }
        // C: mavlink_parse_char verwirft den Rahmen nach falscher Prüfsumme
        self.state = State::Idle;
        if self.kind.is_some() && byte == STX {
            // Bei einer bekannten Art beginnt wie in C sofort ein neuer Rahmen; die Kennung
            // für Version 1 bleibt dabei stehen. Nummern ausserhalb von `kind` beginnen von
            // vorn, auch wenn das letzte Byte 0xFD ist.
            self.len = 0;
            self.crc = X25_INIT;
            self.state = State::Len;
        }
        None
    }

    /// C: memcpy(r_message, rxmsg, …) bei MAVLINK_FRAMING_OK
    fn message(&self) -> Message {
        let mut payload = [0u8; MAX_PAYLOAD];
        let n = (self.len as usize).min(MAX_PAYLOAD);
        if let (Some(src), Some(dst)) = (self.payload.get(..n), payload.get_mut(..n)) {
            dst.copy_from_slice(src);
        }
        Message {
            id: self.msgid,
            sysid: self.sysid,
            compid: self.compid,
            len: self.len,
            payload,
        }
    }
}
