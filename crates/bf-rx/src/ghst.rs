// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/ghst.c
//! GHST-Empfänger (ImmersionRC Ghost).
//!
//! C: src/main/rx/ghst.c, src/main/rx/ghst.h, src/main/rx/ghst_protocol.h.
//! Rahmen: `<Adresse><Länge><Typ><Nutzeintrag><CRC>`; die CRC ist
//! `crc8_dvb_s2` über Typ und Nutzeintrag (C: `ghstFrameCRC`).

use bf_common::crc::crc8_dvb_s2;
use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, Report, SerialSettings};

/// C: src/main/rx/ghst_protocol.h:26
pub const RX_BAUDRATE: u32 = 420_000;

/// C: src/main/rx/ghst.h:25
pub const CHANNELS: usize = 16;

/// C: src/main/rx/ghst.c:54
const MAX_FRAME_TIME_US: u32 = 500;

/// C: src/main/rx/ghst_protocol.h:101
const FRAME_SIZE: usize = 14;

/// C: src/main/rx/ghst.c:68
const RC_CTR_VAL_12BIT_PRIMARY: u16 = 2048;

/// C: src/main/rx/ghst.c:69
const RC_CTR_VAL_12BIT_AUX: u16 = 128 << 2;

/// C: src/main/rx/ghst_protocol.h:38
const ADDR_FC: u8 = 0x82;

/// C: src/main/rx/ghst_protocol.h:83
const RF_PROTOCOL_UNDEFINED: u8 = 0x00;

/// C: src/main/rx/ghst.c:57
const RSSI_DBM_MIN: i32 = -117;

/// C: src/main/rx/ghst.c:58
const RSSI_DBM_MAX: i32 = -60;

/// C: src/main/rx/ghst_protocol.h:52
const UPLINK_TYPE_RC_CHANNELS_10BIT_FIRST: u8 = 0x10;
/// C: src/main/rx/ghst_protocol.h:53
const UPLINK_TYPE_RC_CHANNELS_10BIT_5TO8: u8 = 0x10;
/// C: src/main/rx/ghst_protocol.h:54
const UPLINK_TYPE_RC_CHANNELS_10BIT_9TO12: u8 = 0x11;
/// C: src/main/rx/ghst_protocol.h:55
const UPLINK_TYPE_RC_CHANNELS_10BIT_13TO16: u8 = 0x12;
/// C: src/main/rx/ghst_protocol.h:56
const UPLINK_TYPE_RC_CHANNELS_10BIT_RSSI: u8 = 0x13;
/// C: src/main/rx/ghst_protocol.h:57
const UPLINK_TYPE_RC_CHANNELS_10BIT_LAST: u8 = 0x1f;
/// C: src/main/rx/ghst_protocol.h:59
const UPLINK_TYPE_RC_CHANNELS_12BIT_FIRST: u8 = 0x30;
/// C: src/main/rx/ghst_protocol.h:60
const UPLINK_TYPE_RC_CHANNELS_12BIT_5TO8: u8 = 0x30;
/// C: src/main/rx/ghst_protocol.h:61
const UPLINK_TYPE_RC_CHANNELS_12BIT_9TO12: u8 = 0x31;
/// C: src/main/rx/ghst_protocol.h:62
const UPLINK_TYPE_RC_CHANNELS_12BIT_13TO16: u8 = 0x32;
/// C: src/main/rx/ghst_protocol.h:63
const UPLINK_TYPE_RC_CHANNELS_12BIT_RSSI: u8 = 0x33;
/// C: src/main/rx/ghst_protocol.h:64
const UPLINK_TYPE_RC_CHANNELS_12BIT_LAST: u8 = 0x3f;

/// C: src/main/common/maths.c:243
fn scale_range(x: i32, src_from: i32, src_to: i32, dest_from: i32, dest_to: i32) -> i32 {
    let a = (dest_to as i64 - dest_from as i64) * (x as i64 - src_from as i64);
    let b = src_to as i64 - src_from as i64;
    (a / b + dest_from as i64) as i32
}

/// C: src/main/drivers/time.h: `cmpTimeUs`.
fn cmp_time_us(current: u32, start: u32) -> i32 {
    current.wrapping_sub(start) as i32
}

/// C: src/main/rx/ghst.c:138
fn frame_crc(frame: &[u8; FRAME_SIZE]) -> u8 {
    let mut crc = crc8_dvb_s2(0, *frame.get(2).unwrap_or(&0));
    let count = (*frame.get(1).unwrap_or(&0) as i32) - 1 - 1; // TYPE + CRC
    if count > 0 {
        for i in 0..count {
            crc = crc8_dvb_s2(crc, *frame.get(3 + i as usize).unwrap_or(&0));
        }
    }
    crc
}

/// C: src/main/rx/ghst.c:148
fn rx_swap_frame_buffers(incoming: usize, validated: usize) -> (usize, usize) {
    (validated, incoming)
}

/// C: src/main/rx/ghst_protocol.h: `ghstFrame_t` / `ghstRssiFrame_t` (12-Bit-Kanäle 1–4).
fn ch1to4(frame: &[u8; FRAME_SIZE]) -> [u16; 4] {
    let b = |i: usize| *frame.get(i).unwrap_or(&0) as u16;
    [
        b(3) | ((b(4) & 0x0F) << 8),
        (b(4) >> 4) | (b(5) << 4),
        b(6) | ((b(7) & 0x0F) << 8),
        (b(7) >> 4) | (b(8) << 4),
    ]
}

/// C: src/main/rx/ghst_protocol.h: `ghstFrame_t` (aux-Kanäle `cha` … `chd`).
fn aux_channels(frame: &[u8; FRAME_SIZE]) -> [u16; 4] {
    let b = |i: usize| *frame.get(i).unwrap_or(&0) as u16;
    [b(9), b(10), b(11), b(12)]
}

pub struct Ghst {
    /// C: `ghstFrame` / `ghstFrameValidated` (`ghstFrame_t[2]`).
    frame_buffers: [[u8; FRAME_SIZE]; 2],
    /// C: `pGhstFrame` (Index des eingehenden Puffers).
    incoming: usize,
    /// C: `pGhstFrameValidated` (Index des geprüften Puffers).
    validated: usize,
    /// C: `ghstFrameIdx`.
    frame_idx: usize,
    /// C: `ghstFrameAvailable`.
    frame_available: bool,
    /// C: `ghstFrameValidatedAvailable`.
    validated_frame_available: bool,
    /// C: `ghstChannelData`.
    channel_data: [u16; CHANNELS],
    /// C: `ghstRfProtocol`.
    rf_protocol: u8,
    /// C: `ghstRxFrameStartAtUs`.
    rx_frame_start_at_us: u32,
    /// C: `ghstRxFrameEndAtUs`.
    rx_frame_end_at_us: u32,
    /// C: `lastRcFrameTimeUs`.
    last_rc_frame_time_us: u32,
}

impl Ghst {
    /// C: `GHST_MAX_NUM_CHANNELS`.
    pub const CHANNELS: usize = 16;

    /// C: `ghstRxInit` (Kanalstartwerte).
    pub fn new(cfg: &RxConfig) -> Self {
        let _ = cfg;
        let mut channel_data = [RC_CTR_VAL_12BIT_AUX; CHANNELS];
        for slot in channel_data.iter_mut().take(4) {
            *slot = RC_CTR_VAL_12BIT_PRIMARY;
        }
        Self {
            frame_buffers: [[0; FRAME_SIZE]; 2],
            incoming: 0,
            validated: 1,
            frame_idx: 0,
            frame_available: false,
            validated_frame_available: false,
            channel_data,
            rf_protocol: RF_PROTOCOL_UNDEFINED,
            rx_frame_start_at_us: 0,
            rx_frame_end_at_us: 0,
            last_rc_frame_time_us: 0,
        }
    }

    /// C: `ghstRxInit` (Serielle Schnittstelle: `GHST_PORT_OPTIONS`, `GHST_PORT_MODE`).
    pub fn settings(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: RX_BAUDRATE,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: true,
            push_pull: true,
        }
    }

    /// C: `ghstDataReceive`.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        if cmp_time_us(now_us, self.rx_frame_start_at_us) > MAX_FRAME_TIME_US as i32 {
            self.frame_idx = 0;
        }
        if self.frame_idx == 0 {
            self.rx_frame_start_at_us = now_us;
        }
        let full_frame_length: i32 = if self.frame_idx < 3 {
            5
        } else {
            *self
                .frame_buffers
                .get(self.incoming)
                .and_then(|buf| buf.get(1))
                .unwrap_or(&0) as i32
                + 2
        };
        if (self.frame_idx as i32) < full_frame_length && self.frame_idx < FRAME_SIZE {
            if let Some(buf) = self.frame_buffers.get_mut(self.incoming) {
                if let Some(slot) = buf.get_mut(self.frame_idx) {
                    *slot = b;
                }
            }
            self.frame_idx += 1;
            if (self.frame_idx as i32) >= full_frame_length {
                self.frame_idx = 0;
                let addr = self
                    .frame_buffers
                    .get(self.incoming)
                    .and_then(|buf| buf.first())
                    .copied()
                    .unwrap_or(0);
                if addr == ADDR_FC {
                    let (incoming, validated) =
                        rx_swap_frame_buffers(self.incoming, self.validated);
                    self.incoming = incoming;
                    self.validated = validated;
                    self.frame_available = true;
                    self.rx_frame_end_at_us = now_us;
                }
            }
        }
    }

    /// C: `ghstFrameStatus`.
    pub fn status(&mut self, _now_us: u32, _link: &mut LinkReport) -> u8 {
        if self.frame_available {
            self.frame_available = false;
            let frame = self
                .frame_buffers
                .get(self.validated)
                .copied()
                .unwrap_or([0; FRAME_SIZE]);
            let full_frame_length = (*frame.get(1).unwrap_or(&0) as usize) + 2;
            let crc = frame_crc(&frame);
            if Some(crc) == frame.get(full_frame_length - 1).copied() {
                self.validated_frame_available = true;
                self.last_rc_frame_time_us = self.rx_frame_end_at_us;
                return status::COMPLETE | status::PROCESSING_REQUIRED;
            }
            return status::DROPPED;
        }
        status::PENDING
    }

    /// C: `ghstReadRawRC`.
    pub fn raw(&self, ch: usize) -> f32 {
        if ch >= CHANNELS {
            return 0.0;
        }
        let mut pwm = self.channel_data.get(ch).copied().unwrap_or(0) as f32;
        if ch < 4 {
            pwm *= 0.25;
        }
        pwm + 988.0
    }

    /// C: `ghstGetLastRcFrameTimeUs`.
    pub fn frame_time_us(&self) -> u32 {
        self.last_rc_frame_time_us
    }

    /// C: `ghstProcessFrame`.
    pub fn process(&mut self, link: &mut LinkReport) {
        if !self.validated_frame_available {
            return;
        }
        self.validated_frame_available = false;
        let frame = self
            .frame_buffers
            .get(self.validated)
            .copied()
            .unwrap_or([0; FRAME_SIZE]);
        let frame_type = *frame.get(2).unwrap_or(&0);
        let scaling_legacy = (UPLINK_TYPE_RC_CHANNELS_10BIT_FIRST
            ..=UPLINK_TYPE_RC_CHANNELS_10BIT_LAST)
            .contains(&frame_type);
        let scaling_12bit = (UPLINK_TYPE_RC_CHANNELS_12BIT_FIRST
            ..=UPLINK_TYPE_RC_CHANNELS_12BIT_LAST)
            .contains(&frame_type);
        if !(scaling_legacy || scaling_12bit) {
            return;
        }
        let mut start_idx: usize = 0;
        match frame_type {
            UPLINK_TYPE_RC_CHANNELS_10BIT_RSSI | UPLINK_TYPE_RC_CHANNELS_12BIT_RSSI => {
                self.rf_protocol = *frame.get(11).unwrap_or(&0);
                // C-FIX(F-021): In C überläuft `scaleRange` für Signale
                // schwächer als -117 dBm zu 1023; hier 0.
                let rssi = *frame.get(10).unwrap_or(&0) as i32;
                let rssi_dbm = -rssi;
                let rssi_percent: u16 = if rssi_dbm < RSSI_DBM_MIN {
                    0
                } else {
                    let v = scale_range(
                        rssi_dbm,
                        RSSI_DBM_MIN,
                        RSSI_DBM_MAX,
                        0,
                        crate::frame::RSSI_MAX as i32,
                    ) as u16;
                    if v > crate::frame::RSSI_MAX {
                        crate::frame::RSSI_MAX
                    } else {
                        v
                    }
                };
                link.rssi = Some(Report::Filtered(rssi_percent));
                link.rssi_dbm = Some(Report::Filtered(rssi_dbm as i16));
                link.link_quality = Some(*frame.get(9).unwrap_or(&0) as u16);
            }
            UPLINK_TYPE_RC_CHANNELS_10BIT_5TO8 | UPLINK_TYPE_RC_CHANNELS_12BIT_5TO8 => {
                start_idx = 4;
            }
            UPLINK_TYPE_RC_CHANNELS_10BIT_9TO12 | UPLINK_TYPE_RC_CHANNELS_12BIT_9TO12 => {
                start_idx = 8;
            }
            UPLINK_TYPE_RC_CHANNELS_10BIT_13TO16 | UPLINK_TYPE_RC_CHANNELS_12BIT_13TO16 => {
                start_idx = 12;
            }
            _ => {}
        }
        if self.rf_protocol != RF_PROTOCOL_UNDEFINED {
            let primary = ch1to4(&frame);
            for (idx, value) in primary.iter().enumerate() {
                if let Some(slot) = self.channel_data.get_mut(idx) {
                    *slot = *value;
                }
            }
            if start_idx > 0 {
                let aux = aux_channels(&frame);
                for value in aux.iter() {
                    if let Some(slot) = self.channel_data.get_mut(start_idx) {
                        *slot = value.wrapping_shl(2);
                    }
                    start_idx += 1;
                }
            }
            if scaling_legacy {
                for i in 0..4 {
                    let v = self.channel_data.get(i).copied().unwrap_or(0) as i32;
                    if let Some(slot) = self.channel_data.get_mut(i) {
                        *slot = (((5 * v) >> 2) - 430) as u16;
                    }
                    if start_idx > 4 {
                        start_idx -= 1;
                        let aux_v = self.channel_data.get(start_idx).copied().unwrap_or(0) as i32;
                        if let Some(slot) = self.channel_data.get_mut(start_idx) {
                            *slot = (5 * (aux_v >> 2) - 108) as u16;
                        }
                    }
                }
            }
        }
    }
}
