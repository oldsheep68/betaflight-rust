// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/sbus.c
//! SBUS-Empfänger.
//!
//! C: src/main/rx/sbus.c, src/main/rx/sbus_channels.c, src/main/rx/sbus_channels.h.
//! Rahmen: `<0x0F><22 Byte Kanäle><Flags><Endbyte>`; 16 Kanäle zu je 11 Bit,
//! LSB zuerst, anschliessend die beiden digitalen Kanäle aus den Flagbits 0 und 1.
//! `rssi_src_frame_errors` gehört zu `link.rs`, nicht zum Decoder.

use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, SerialSettings};

/// C: `SBUS_FRAME_BEGIN_BYTE`.
const FRAME_BEGIN_BYTE: u8 = 0x0F;

/// C: `SBUS_FRAME_SIZE` (`SBUS_CHANNEL_DATA_LENGTH` + 2).
const FRAME_SIZE: usize = 25;

/// C: `SBUS_TIME_NEEDED_PER_FRAME` / `SBUS_FRAME_SIZE` (~120 µs).
const TIME_NEEDED_PER_BYTE: i32 = 3000 / FRAME_SIZE as i32;

/// C: `SBUS_INTERBYTE_TIMEOUT_US` (5 * `SBUS_TIME_NEEDED_PER_BYTE`, ~600 µs).
const INTERBYTE_TIMEOUT_US: i32 = 5 * TIME_NEEDED_PER_BYTE;

/// C: `SBUS_DIGITAL_CHANNEL_MAX`.
const DIGITAL_CHANNEL_MAX: u16 = 1812;

/// C: `SBUS_DIGITAL_CHANNEL_MIN`.
const DIGITAL_CHANNEL_MIN: u16 = 173;

/// C: `SBUS_FLAG_CHANNEL_17` (`1 << 0`).
const FLAG_CHANNEL_17: u8 = 1 << 0;

/// C: `SBUS_FLAG_CHANNEL_18` (`1 << 1`).
const FLAG_CHANNEL_18: u8 = 1 << 1;

/// C: `SBUS_FLAG_SIGNAL_LOSS` (`1 << 2`).
const FLAG_SIGNAL_LOSS: u8 = 1 << 2;

/// C: `SBUS_FLAG_FAILSAFE_ACTIVE` (`1 << 3`).
const FLAG_FAILSAFE_ACTIVE: u8 = 1 << 3;

/// C: `drivers/time.h`: `cmpTimeUs`.
fn cmp_time_us(current: u32, start: u32) -> i32 {
    current.wrapping_sub(start) as i32
}

/// C: `sbusChannelsReadRawRC` (`(5 * (float)raw / 8) + 880`).
pub fn channel_us(raw: u16) -> f32 {
    5.0 * (raw as f32) / 8.0 + 880.0
}

/// C: `sbusChannelsDecode`: packt die 16 Kanäle (je 11 Bit, LSB zuerst) aus
/// `data[0..22]` in `channels[0..16]`, setzt die digitalen Kanäle 16 und 17
/// aus den Flagbits 0 und 1 und meldet Failsafe (Bit 3) vor Signalverlust
/// (Bit 2). `data` ist `sbusChannels_t` (22 Byte Kanäle + 1 Byte Flags).
pub fn decode_channels(data: &[u8; 23], channels: &mut [u16; 18]) -> u8 {
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut ch: usize = 0;
    for byte in data.iter().take(22) {
        acc |= (*byte as u32) << bits;
        bits += 8;
        while bits >= 11 && ch < 16 {
            if let Some(slot) = channels.get_mut(ch) {
                *slot = (acc & 0x7FF) as u16;
            }
            acc >>= 11;
            bits -= 11;
            ch += 1;
        }
    }
    let flags = *data.get(22).unwrap_or(&0);
    if let Some(slot) = channels.get_mut(16) {
        *slot = if flags & FLAG_CHANNEL_17 != 0 {
            DIGITAL_CHANNEL_MAX
        } else {
            DIGITAL_CHANNEL_MIN
        };
    }
    if let Some(slot) = channels.get_mut(17) {
        *slot = if flags & FLAG_CHANNEL_18 != 0 {
            DIGITAL_CHANNEL_MAX
        } else {
            DIGITAL_CHANNEL_MIN
        };
    }
    if flags & FLAG_FAILSAFE_ACTIVE != 0 {
        status::COMPLETE | status::FAILSAFE
    } else if flags & FLAG_SIGNAL_LOSS != 0 {
        status::COMPLETE | status::DROPPED
    } else {
        status::COMPLETE
    }
}

pub struct Sbus {
    /// C: `sbusFrameData.frame.bytes`.
    frame: [u8; FRAME_SIZE],
    /// C: `sbusFrameData.startAtUs`.
    start_at_us: u32,
    /// C: `sbusFrameData.lastByteAtUs`.
    last_byte_at_us: u32,
    /// C: `sbusFrameData.position`.
    position: usize,
    /// C: `sbusFrameData.done`.
    done: bool,
    /// C: `rxRuntimeState->channelData` (`SBUS_MAX_CHANNEL`).
    channel_data: [u16; Sbus::CHANNELS],
    /// C: `rxRuntimeState->lastRcFrameTimeUs` (Rahmenstart des letzten guten Rahmens).
    last_rc_frame_time_us: u32,
}

impl Sbus {
    /// C: `SBUS_MAX_CHANNEL`.
    pub const CHANNELS: usize = 18;

    /// C: `sbusInit` / `sbusChannelsInit`: Startwerte
    /// `(16 * midrc) / 10 - 1408` für alle Kanäle.
    pub fn new(cfg: &RxConfig) -> Self {
        let mut channel_data = [0u16; Self::CHANNELS];
        for slot in channel_data.iter_mut() {
            *slot = ((16 * cfg.midrc as i32) / 10 - 1408) as u16;
        }
        Self {
            frame: [0; FRAME_SIZE],
            start_at_us: 0,
            last_byte_at_us: 0,
            position: 0,
            done: false,
            channel_data,
            last_rc_frame_time_us: 0,
        }
    }

    /// C: `sbusInit`: `SBUS_BAUDRATE` (mit `sbus_baud_fast` `SBUS_FAST_BAUDRATE`),
    /// `SBUS_PORT_OPTIONS` (= `SERIAL_STOPBITS_2 | SERIAL_PARITY_EVEN`), bei SBUS
    /// ist `SERIAL_INVERTED` der Normalfall und fällt mit `serialrx_inverted` weg,
    /// `SERIAL_BIDIR` nach `halfDuplex`. Der Port ist im Testaufbau `MODE_RX`
    /// (`portShared` erfordert eine Telemetrie-Funktion auf demselben Port).
    pub fn settings(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: if cfg.sbus_baud_fast != 0 {
                200_000
            } else {
                100_000
            },
            tx: false,
            two_stop_bits: true,
            even_parity: true,
            inverted: cfg.serialrx_inverted == 0,
            half_duplex: cfg.halfDuplex != 0,
            push_pull: false,
        }
    }

    /// C: `sbusDataReceive`.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        let inter_byte_us = cmp_time_us(now_us, self.last_byte_at_us);
        self.last_byte_at_us = now_us;
        if inter_byte_us > INTERBYTE_TIMEOUT_US {
            self.position = 0;
        }
        if self.position == 0 {
            if b != FRAME_BEGIN_BYTE {
                return;
            }
            self.start_at_us = now_us;
        }
        if self.position < FRAME_SIZE {
            if let Some(slot) = self.frame.get_mut(self.position) {
                *slot = b;
            }
            self.position += 1;
            self.done = self.position >= FRAME_SIZE;
        }
    }

    /// C: `sbusFrameStatus`. `now_us` wird im Original nicht benutzt; der
    /// Bericht bleibt unverändert (keine RSSI-Aussage).
    pub fn status(&mut self, _now_us: u32, _link: &mut LinkReport) -> u8 {
        if !self.done {
            return status::PENDING;
        }
        self.done = false;
        let mut data = [0u8; 23];
        data.copy_from_slice(&self.frame[1..24]);
        let frame_status = decode_channels(&data, &mut self.channel_data);
        if frame_status & (status::FAILSAFE | status::DROPPED) == 0 {
            self.last_rc_frame_time_us = self.start_at_us;
        }
        frame_status
    }

    /// C: `sbusChannelsReadRawRC`.
    pub fn raw(&self, ch: usize) -> f32 {
        if ch >= Self::CHANNELS {
            return 0.0;
        }
        channel_us(self.channel_data[ch])
    }

    /// C: `rxRuntimeState->lastRcFrameTimeUs` (Rahmenstart; 0 = unbekannt).
    pub fn frame_time_us(&self) -> u32 {
        self.last_rc_frame_time_us
    }
}
