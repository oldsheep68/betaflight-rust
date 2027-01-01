// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/ibus.c
//! IBUS-Empfänger (FlySky): Bauformen IA6B (32 Byte, Beginn 32,
//! Prüfsumme ab 0xFFFF) und IA6 (31 Byte, Beginn 0x55, Prüfsumme als
//! Summe der Kanäle). 4-Byte-Rahmen sind Telemetrieanfragen und melden
//! keinen fertigen Rahmen. Kanäle 15..18 stecken in den oberen vier
//! Bits der ersten Kanäle. Telemetrie auf derselben Leitung ist nicht
//! im Umfang; `rxBytesToIgnore` bleibt deshalb 0.

use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, SerialSettings};

/// C: `IBUS_MAX_CHANNEL`.
pub const MAX_CHANNEL: usize = 18;

/// C: `IBUS_MAX_SLOTS`.
const MAX_SLOTS: usize = 14;

/// C: `IBUS_BUFFSIZE`.
const BUFFSIZE: usize = 32;

/// C: `IBUS_MODEL_IA6B`.
const MODEL_IA6B: u8 = 0;

/// C: `IBUS_MODEL_IA6`.
const MODEL_IA6: u8 = 1;

/// C: `IBUS_FRAME_GAP` (µs).
const FRAME_GAP: i32 = 500;

/// C: `IBUS_BAUDRATE`.
const BAUDRATE: u32 = 115_200;

/// C: `IBUS_TELEMETRY_PACKET_LENGTH`.
const TELEMETRY_PACKET_LENGTH: u8 = 4;

/// C: `IBUS_SERIAL_RX_PACKET_LENGTH`.
const SERIAL_RX_PACKET_LENGTH: u8 = 32;

/// C: `IBUS_MODEL_IA6` Startbyte.
const SYNC_IA6: u8 = 0x55;

/// C: `drivers/time.h`: `cmpTimeUs`.
fn cmp_time_us(current: u32, start: u32) -> i32 {
    current.wrapping_sub(start) as i32
}

/// C: `isValidIa6bIbusPacketLength` (`ibus.c:80`).
fn is_valid_ia6b_packet_length(length: u8) -> bool {
    length == TELEMETRY_PACKET_LENGTH || length == SERIAL_RX_PACKET_LENGTH
}

pub struct Ibus {
    /// C: `ibusModel`.
    model: u8,
    /// C: `ibusSyncByte`.
    sync_byte: u8,
    /// C: `ibusFrameSize`.
    frame_size: u8,
    /// C: `ibusChannelOffset`.
    channel_offset: u8,
    /// C: `rxBytesToIgnore`.
    bytes_to_ignore: u8,
    /// C: `ibusChecksum`.
    checksum: u16,
    /// C: `ibusFrameDone`.
    frame_done: bool,
    /// C: `ibusChannelData`.
    channel_data: [u32; MAX_CHANNEL],
    /// C: `ibus`.
    buffer: [u8; BUFFSIZE],
    /// C: `lastFrameTimeUs`.
    last_frame_time_us: u32,
    /// C: `ibusTimeLast` (statisch in `ibusDataReceive`).
    time_last: u32,
    /// C: `ibusFramePosition` (statisch in `ibusDataReceive`).
    frame_position: u8,
    /// C: `rxRuntimeState->lastRcFrameTimeUs`.
    last_rc_frame_time_us: u32,
}

impl Ibus {
    /// C: `IBUS_MAX_CHANNEL`.
    pub const CHANNELS: usize = 18;

    /// C: `ibusInit` (`ibus.c:188`): `ibusSyncByte = 0`,
    /// `rxBytesToIgnore = 0`; alle übrigen statischen Werte sind 0.
    pub fn new(_cfg: &RxConfig) -> Self {
        Self {
            model: MODEL_IA6B,
            sync_byte: 0,
            frame_size: 0,
            channel_offset: 0,
            bytes_to_ignore: 0,
            checksum: 0,
            frame_done: false,
            channel_data: [0; MAX_CHANNEL],
            buffer: [0; BUFFSIZE],
            last_frame_time_us: 0,
            time_last: 0,
            frame_position: 0,
            last_rc_frame_time_us: 0,
        }
    }

    /// C: `ibusInit` (`ibus.c:203`): `IBUS_BAUDRATE`, `MODE_RX`
    /// (die Leitung ist im Orakel nicht geteilt), `SERIAL_INVERTED`
    /// nach `serialrx_inverted`, `SERIAL_BIDIR` nach `halfDuplex`.
    pub fn settings(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: BAUDRATE,
            tx: false,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: cfg.halfDuplex != 0,
            push_pull: false,
        }
    }

    /// C: `ibusDataReceive` (`ibus.c:87`). Pausen: `microsISR()` ist
    /// hier `now_us`. Nach dem letzten Byte bleibt `ibusFramePosition`
    /// stehen, bis eine Lücke von mehr als 500 µs kommt; jedes weitere
    /// Byte überschreibt die letzte Stelle und meldet erneut einen
    /// fertigen Rahmen.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        if cmp_time_us(now_us, self.time_last) > FRAME_GAP {
            self.frame_position = 0;
            self.bytes_to_ignore = 0;
        } else if self.bytes_to_ignore != 0 {
            self.bytes_to_ignore -= 1;
            return;
        }

        self.time_last = now_us;

        if self.frame_position == 0 {
            if is_valid_ia6b_packet_length(b) {
                self.model = MODEL_IA6B;
                self.sync_byte = b;
                self.frame_size = b;
                self.channel_offset = 2;
                self.checksum = 0xFFFF;
            } else if self.sync_byte == 0 && b == SYNC_IA6 {
                self.model = MODEL_IA6;
                self.sync_byte = SYNC_IA6;
                self.frame_size = 31;
                self.checksum = 0x0000;
                self.channel_offset = 1;
            } else if self.sync_byte != b {
                return;
            }
        }

        if let Some(slot) = self.buffer.get_mut(self.frame_position as usize) {
            *slot = b;
        }

        if self.frame_position == self.frame_size.wrapping_sub(1) {
            self.last_frame_time_us = now_us;
            self.frame_done = true;
        } else {
            self.frame_position = self.frame_position.wrapping_add(1);
        }
    }

    /// C: `ibusFrameStatus` (`ibus.c:160`). `now_us` wird im Original
    /// nicht benutzt; der Bericht bleibt unverändert.
    pub fn status(&mut self, _now_us: u32, _link: &mut LinkReport) -> u8 {
        if !self.frame_done {
            return status::PENDING;
        }
        self.frame_done = false;

        if self.checksum_is_ok()
            && (self.model == MODEL_IA6 || self.sync_byte == SERIAL_RX_PACKET_LENGTH)
        {
            self.update_channel_data();
            self.last_rc_frame_time_us = self.last_frame_time_us;
            return status::COMPLETE;
        }
        status::PENDING
    }

    /// C: `checksumIsOk` (`ibus.c:132`).
    fn checksum_is_ok(&self) -> bool {
        if self.model == MODEL_IA6 {
            self.is_checksum_ok_ia6()
        } else {
            Self::is_checksum_ok_ia6b(&self.buffer, self.frame_size)
        }
    }

    /// C: `isChecksumOkIa6` (`ibus.c:121`): Summe der 14 Slots ab
    /// `ibusChecksum` (0x0000), Vergleich mit den letzten zwei Bytes
    /// (niederwertiges zuerst).
    fn is_checksum_ok_ia6(&self) -> bool {
        let size = self.frame_size as usize;
        let Some(&low) = self.buffer.get(size.wrapping_sub(2)) else {
            return false;
        };
        let Some(&high) = self.buffer.get(size.wrapping_sub(1)) else {
            return false;
        };
        let mut chksum = self.checksum;
        let mut offset = self.channel_offset as usize;
        for _ in 0..MAX_SLOTS {
            let Some(&slot_low) = self.buffer.get(offset) else {
                return false;
            };
            let Some(&slot_high) = self.buffer.get(offset + 1) else {
                return false;
            };
            chksum = chksum
                .wrapping_add(slot_low as u16)
                .wrapping_add((slot_high as u16) << 8);
            offset += 2;
        }
        chksum == (low as u16).wrapping_add((high as u16) << 8)
    }

    /// C: `calculateChecksum` und `isChecksumOkIa6b`
    /// (`telemetry/ibus_shared.c:494`): Startwert 0xFFFF, jedes Byte
    /// ausser den letzten zwei abziehen; Vergleich mit den letzten
    /// zwei Bytes (niederwertiges zuerst).
    fn is_checksum_ok_ia6b(buffer: &[u8; BUFFSIZE], length: u8) -> bool {
        let length = length as usize;
        if length < 2 {
            return false;
        }
        let Some(&first) = buffer.first() else {
            return false;
        };
        let data_size = first.wrapping_sub(2) as usize;
        let mut checksum: u16 = 0xFFFF;
        for i in 0..data_size {
            if let Some(&byte) = buffer.get(i) {
                checksum = checksum.wrapping_sub(byte as u16);
            }
        }
        let Some(&last) = buffer.get(length - 1) else {
            return false;
        };
        let Some(&second_last) = buffer.get(length - 2) else {
            return false;
        };
        (checksum >> 8) == last as u16 && (checksum & 0xFF) == second_last as u16
    }

    /// C: `updateChannelData` (`ibus.c:141`): 14 Slots zu je 12 Bit,
    /// dann Kanäle 15..18 aus den oberen vier Bits der ersten Kanäle.
    fn update_channel_data(&mut self) {
        for (i, offset) in (0..MAX_SLOTS).zip((self.channel_offset as usize..).step_by(2)) {
            let low = *self.buffer.get(offset).unwrap_or(&0) as u32;
            let high = *self.buffer.get(offset + 1).unwrap_or(&0) as u32;
            if let Some(slot) = self.channel_data.get_mut(i) {
                *slot = low + ((high & 0x0F) << 8);
            }
        }
        let mut offset = self.channel_offset as usize + 1;
        for i in MAX_SLOTS..MAX_CHANNEL {
            if offset + 4 >= BUFFSIZE {
                break;
            }
            let first = *self.buffer.get(offset).unwrap_or(&0) as u32;
            let second = *self.buffer.get(offset + 2).unwrap_or(&0) as u32;
            let third = *self.buffer.get(offset + 4).unwrap_or(&0) as u32;
            if let Some(slot) = self.channel_data.get_mut(i) {
                *slot = ((first & 0xF0) >> 4) | (second & 0xF0) | ((third & 0xF0) << 4);
            }
            offset += 6;
        }
    }

    /// C: `ibusReadRawRC` (`ibus.c:182`). Kanäle ausserhalb der
    /// Kanäle geben 0.0 und lösen nie einen Panic aus.
    pub fn raw(&self, ch: usize) -> f32 {
        match self.channel_data.get(ch) {
            Some(&value) => value as f32,
            None => 0.0,
        }
    }

    /// C: `rxRuntimeState->lastRcFrameTimeUs` (Ankunft des letzten
    /// fertigen Rahmens; 0 = unbekannt).
    pub fn frame_time_us(&self) -> u32 {
        self.last_rc_frame_time_us
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bf_oracle_fc::flight::test_config;

    fn test_ibus() -> Ibus {
        Ibus {
            model: MODEL_IA6B,
            sync_byte: 0,
            frame_size: 0,
            channel_offset: 0,
            bytes_to_ignore: 0,
            checksum: 0,
            frame_done: false,
            channel_data: [0; MAX_CHANNEL],
            buffer: [0; BUFFSIZE],
            last_frame_time_us: 0,
            time_last: 0,
            frame_position: 0,
            last_rc_frame_time_us: 0,
        }
    }

    #[test]
    fn constants_match_c() {
        assert_eq!(MAX_CHANNEL, 18);
        assert_eq!(Ibus::CHANNELS, 18);
        assert_eq!(BUFFSIZE, 32);
        assert_eq!(MAX_SLOTS, 14);
        assert_eq!(FRAME_GAP, 500);
        assert_eq!(BAUDRATE, 115_200);
        assert_eq!(TELEMETRY_PACKET_LENGTH, 4);
        assert_eq!(SERIAL_RX_PACKET_LENGTH, 32);
        assert_eq!(SYNC_IA6, 0x55);
    }

    #[test]
    fn new_starts_at_zero() {
        let cfg = test_config();
        let ib = Ibus::new(cfg.get::<RxConfig>());
        assert_eq!(ib.model, MODEL_IA6B);
        assert_eq!(ib.sync_byte, 0);
        assert_eq!(ib.frame_size, 0);
        assert_eq!(ib.channel_offset, 0);
        assert_eq!(ib.bytes_to_ignore, 0);
        assert_eq!(ib.checksum, 0);
        assert!(!ib.frame_done);
        assert_eq!(ib.channel_data, [0; MAX_CHANNEL]);
        assert_eq!(ib.buffer, [0; BUFFSIZE]);
        assert_eq!(ib.last_frame_time_us, 0);
        assert_eq!(ib.time_last, 0);
        assert_eq!(ib.frame_position, 0);
        assert_eq!(ib.last_rc_frame_time_us, 0);
    }

    #[test]
    fn ia6b_checksum_short_lengths() {
        // Länge 0 und 1: keine Prüfung möglich.
        let buffer = [0u8; BUFFSIZE];
        assert!(!Ibus::is_checksum_ok_ia6b(&buffer, 0));
        assert!(!Ibus::is_checksum_ok_ia6b(&buffer, 1));
        // Länge 2 ist gültig: erstes Byte 0, zweites 0xFF ergibt
        // Prüfsumme 0xFF00 (data_size überläuft auf 254, nur die
        // vorhandenen Bytes werden abgezogen).
        let mut ok = [0u8; BUFFSIZE];
        ok[1] = 0xFF;
        assert!(Ibus::is_checksum_ok_ia6b(&ok, 2));
        assert!(!Ibus::is_checksum_ok_ia6b(&buffer, 2));
        // Länge 4 (Telemetrie): 0xFFFF - 4 - 0x21 = 0xFFDA.
        let mut tel = [0u8; BUFFSIZE];
        tel[0] = 4;
        tel[1] = 0x21;
        tel[2] = 0xDA;
        tel[3] = 0xFF;
        assert!(Ibus::is_checksum_ok_ia6b(&tel, 4));
        tel[2] ^= 1;
        assert!(!Ibus::is_checksum_ok_ia6b(&tel, 4));
    }

    #[test]
    fn ia6_checksum_missing_slot_is_false() {
        // Gültiger IA6-Zustand: 14 Slots ab Offset 1, Prüfsumme 0.
        let mut ib = test_ibus();
        ib.frame_size = 31;
        ib.channel_offset = 1;
        assert!(ib.is_checksum_ok_ia6());
        // Offset 32: erstes Slot-Byte fehlt.
        ib.channel_offset = 32;
        assert!(!ib.is_checksum_ok_ia6());
        // Offset 31: erstes Slot-Byte da, zweites fehlt.
        ib.channel_offset = 31;
        assert!(!ib.is_checksum_ok_ia6());
    }

    #[test]
    fn update_channel_data_boundary_offset_plus_4() {
        // Offset 27: 27 + 4 = 31 < 32, der Kanal wird noch gelesen.
        let mut ib = test_ibus();
        ib.channel_offset = 26;
        ib.buffer[27] = 0xF0;
        ib.buffer[29] = 0xF0;
        ib.buffer[31] = 0xF0;
        ib.channel_data[14] = 123;
        ib.update_channel_data();
        // ((0xF0 >> 4) | 0xF0 | (0xF0 << 4)) = 15 + 240 + 3840.
        assert_eq!(ib.channel_data[14], 4095);
        // Offset 28: 28 + 4 = 32, die Schleife bricht, der Kanal
        // bleibt unverändert.
        let mut ib2 = test_ibus();
        ib2.channel_offset = 27;
        ib2.channel_data[14] = 123;
        ib2.update_channel_data();
        assert_eq!(ib2.channel_data[14], 123);
    }
}
