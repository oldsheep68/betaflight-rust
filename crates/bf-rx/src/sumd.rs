// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/sumd.c
//! SUMD-Empfänger (Graupner): Syncbyte 0xA8, danach Zustand und
//! Kanalzahl, dann Kanäle zu je 2 Byte (hohes Byte zuerst) und
//! 2 Byte CCITT-Prüfsumme über Kopf und Kanäle. Die Kanalzahl
//! 0 vor dem ersten Rahmen und ungültige Kanalzahlen (> 32)
//! verwerfen den Rest des Rahmens über `sumdSkipBytes`.

use bf_common::crc::crc16_ccitt;
use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, SerialSettings};

/// C: `SUMD_SYNCBYTE`.
const SUMD_SYNCBYTE: u8 = 0xA8;

/// C: `SUMD_MAX_CHANNEL`.
const SUMD_MAX_CHANNEL: u8 = 32;

/// C: `SUMD_BUFFSIZE` (`SUMD_MAX_CHANNEL * 2 + 5`).
const SUMD_BUFFSIZE: usize = SUMD_MAX_CHANNEL as usize * 2 + 5;

/// C: `SUMD_BAUDRATE`.
const SUMD_BAUDRATE: u32 = 115_200;

/// C: `SUMD_TIME_NEEDED_PER_FRAME` (µs).
const SUMD_TIME_NEEDED_PER_FRAME: i32 = 4000;

/// C: `SUMD_OFFSET_CHANNEL_1_HIGH`.
const SUMD_OFFSET_CHANNEL_1_HIGH: usize = 3;

/// C: `SUMD_OFFSET_CHANNEL_1_LOW`.
const SUMD_OFFSET_CHANNEL_1_LOW: usize = 4;

/// C: `SUMD_BYTES_PER_CHANNEL`.
const SUMD_BYTES_PER_CHANNEL: usize = 2;

/// C: `SUMD_SYNC_BYTE_INDEX`.
const SUMD_SYNC_BYTE_INDEX: u8 = 0;

/// C: `SUMD_CHANNEL_COUNT_INDEX`.
const SUMD_CHANNEL_COUNT_INDEX: u8 = 2;

/// C: `SUMD_HEADER_LENGTH`.
const SUMD_HEADER_LENGTH: usize = 3;

/// C: `SUMD_CRC_LENGTH`.
const SUMD_CRC_LENGTH: usize = 2;

/// C: `SUMDV1_FRAME_STATE_OK`.
const SUMDV1_FRAME_STATE_OK: u8 = 0x01;

/// C: `SUMDV3_FRAME_STATE_OK`.
const SUMDV3_FRAME_STATE_OK: u8 = 0x03;

/// C: `SUMD_FRAME_STATE_FAILSAFE`.
const SUMD_FRAME_STATE_FAILSAFE: u8 = 0x81;

/// C: `MAX_SUPPORTED_RC_CHANNEL_COUNT` (`rx.h:81`).
const MAX_SUPPORTED_RC_CHANNEL_COUNT: usize = 18;

/// C: `drivers/time.h`: `cmpTimeUs`.
fn cmp_time_us(current: u32, start: u32) -> i32 {
    current.wrapping_sub(start) as i32
}

pub struct Sumd {
    /// C: `sumdFrameDone`.
    frame_done: bool,
    /// C: `sumdChannels[MAX_SUPPORTED_RC_CHANNEL_COUNT]`.
    channels: [u16; MAX_SUPPORTED_RC_CHANNEL_COUNT],
    /// C: `crc`.
    crc: u16,
    /// C: `sumd[SUMD_BUFFSIZE]`.
    buffer: [u8; SUMD_BUFFSIZE],
    /// C: `sumdChannelCount` (0 vor dem ersten Rahmen).
    channel_count: u8,
    /// C: `lastFrameTimeUs` (Ankunft des letzten vollständigen Rahmens).
    last_frame_time_us: u32,
    /// C: `rxRuntimeState->lastRcFrameTimeUs`.
    last_rc_frame_time_us: u32,
    /// C: `sumdTimeLast` (statisch in `sumdDataReceive`).
    time_last: u32,
    /// C: `sumdIndex` (statisch in `sumdDataReceive`).
    index: u8,
    /// C: `sumdSkipBytes` (statisch in `sumdDataReceive`).
    skip_bytes: u16,
}

impl Sumd {
    /// C: `MIN(SUMD_MAX_CHANNEL, MAX_SUPPORTED_RC_CHANNEL_COUNT)`.
    pub const CHANNELS: usize = MAX_SUPPORTED_RC_CHANNEL_COUNT;

    /// C: `sumdInit` (`sumd.c:185`): alle statischen Werte sind 0.
    pub fn new(_cfg: &RxConfig) -> Self {
        Self {
            frame_done: false,
            channels: [0; MAX_SUPPORTED_RC_CHANNEL_COUNT],
            crc: 0,
            buffer: [0; SUMD_BUFFSIZE],
            channel_count: 0,
            last_frame_time_us: 0,
            last_rc_frame_time_us: 0,
            time_last: 0,
            index: 0,
            skip_bytes: 0,
        }
    }

    /// C: `sumdInit` (`sumd.c:185`): `SUMD_BAUDRATE`, `MODE_RX`
    /// (die Leitung ist im Orakel nicht geteilt), `SERIAL_INVERTED`
    /// nach `serialrx_inverted`, `SERIAL_BIDIR` nach `halfDuplex`.
    pub fn settings(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: SUMD_BAUDRATE,
            tx: false,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: cfg.halfDuplex != 0,
            push_pull: false,
        }
    }

    /// C: `sumdDataReceive` (`sumd.c:81`). Pausen: `microsISR()` ist
    /// hier `now_us`. `sumdIndex` wird nach dem Einfügen erhöht,
    /// erst dann läuft die Prüfsumme über Kopf und Kanäle.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        if cmp_time_us(now_us, self.time_last) > SUMD_TIME_NEEDED_PER_FRAME {
            self.index = 0;
            self.skip_bytes = 0;
        }
        self.time_last = now_us;

        if self.skip_bytes > 0 {
            // still inside a rejected frame, don't look for a sync byte in its payload
            self.skip_bytes -= 1;
            return;
        }

        if self.index == SUMD_SYNC_BYTE_INDEX {
            if b != SUMD_SYNCBYTE {
                return;
            } else {
                self.frame_done = false; // lazy main loop didnt fetch the stuff
                self.crc = 0;
            }
        } else if self.index == SUMD_CHANNEL_COUNT_INDEX {
            if b > SUMD_MAX_CHANNEL {
                // invalid channel count, drop the rest of the frame by its declared length.
                // a gap longer than SUMD_TIME_NEEDED_PER_FRAME still ends the skip early.
                self.skip_bytes =
                    (b as u16) * SUMD_BYTES_PER_CHANNEL as u16 + SUMD_CRC_LENGTH as u16;
                self.index = 0;
                return;
            }
            self.channel_count = b;
        }

        if (self.index as usize) < SUMD_BUFFSIZE {
            if let Some(slot) = self.buffer.get_mut(self.index as usize) {
                *slot = b;
            }
        }

        self.index = self.index.wrapping_add(1);
        let end = self.channel_count as usize * SUMD_BYTES_PER_CHANNEL + SUMD_HEADER_LENGTH;
        if (self.index as usize) <= end {
            self.crc = crc16_ccitt(self.crc, b);
        } else if (self.index as usize) == end + SUMD_CRC_LENGTH {
            self.last_frame_time_us = now_us;
            self.index = 0;
            self.frame_done = true;
        }
    }

    /// C: `sumdFrameStatus` (`sumd.c:134`). Die Rahmenzeit wird
    /// auch bei falscher Prüfsumme gesetzt, weil die Bedingung
    /// nur Failsafe und Verlust prüft. `now_us` wird im Original
    /// nicht benutzt; der Bericht bleibt unverändert.
    pub fn status(&mut self, _now_us: u32, _link: &mut LinkReport) -> u8 {
        let mut frame_status = status::PENDING;

        if !self.frame_done {
            return frame_status;
        }

        self.frame_done = false;

        // verify CRC
        let crc_high = *self
            .buffer
            .get(SUMD_BYTES_PER_CHANNEL * self.channel_count as usize + SUMD_OFFSET_CHANNEL_1_HIGH)
            .unwrap_or(&0);
        let crc_low = *self
            .buffer
            .get(SUMD_BYTES_PER_CHANNEL * self.channel_count as usize + SUMD_OFFSET_CHANNEL_1_LOW)
            .unwrap_or(&0);
        if self.crc == ((crc_high as u16) << 8 | crc_low as u16) {
            match *self.buffer.get(1).unwrap_or(&0) {
                SUMD_FRAME_STATE_FAILSAFE => frame_status = status::COMPLETE | status::FAILSAFE,
                SUMDV1_FRAME_STATE_OK | SUMDV3_FRAME_STATE_OK => frame_status = status::COMPLETE,
                _ => {}
            }

            if frame_status & status::COMPLETE != 0 {
                let channels_to_process =
                    (self.channel_count as usize).min(MAX_SUPPORTED_RC_CHANNEL_COUNT);
                for channel_index in 0..channels_to_process {
                    let high = *self
                        .buffer
                        .get(SUMD_BYTES_PER_CHANNEL * channel_index + SUMD_OFFSET_CHANNEL_1_HIGH)
                        .unwrap_or(&0);
                    let low = *self
                        .buffer
                        .get(SUMD_BYTES_PER_CHANNEL * channel_index + SUMD_OFFSET_CHANNEL_1_LOW)
                        .unwrap_or(&0);
                    if let Some(slot) = self.channels.get_mut(channel_index) {
                        *slot = ((high as u16) << 8) | low as u16;
                    }
                }
            }
        }

        if frame_status & (status::FAILSAFE | status::DROPPED) == 0 {
            self.last_rc_frame_time_us = self.last_frame_time_us;
        }

        frame_status
    }

    /// C: `sumdReadRawRC` (`sumd.c:179`). Kanäle ausserhalb der
    /// Kanäle geben 0.0 und lösen nie einen Panic aus.
    pub fn raw(&self, ch: usize) -> f32 {
        match self.channels.get(ch) {
            Some(&value) => value as f32 / 8.0,
            None => 0.0,
        }
    }

    /// C: `rxRuntimeState->lastRcFrameTimeUs` (0 = unbekannt).
    pub fn frame_time_us(&self) -> u32 {
        self.last_rc_frame_time_us
    }
}
