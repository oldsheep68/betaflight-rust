// SPDX-License-Identifier: GPL-3.0-or-later
//! CRSF-Empfänger (Crossfire / ExpressLRS).
//!
//! C: src/main/rx/crsf.c, src/main/rx/crsf.h, src/main/rx/crsf_protocol.h.
//! Rahmen: `<Adresse><Länge><Typ><Nutzeintrag><CRC>`; die CRC ist
//! `crc8_dvb_s2` über Typ und Nutzeintrag (C: `crsfFrameCRC`).

use bf_common::crc::crc8_dvb_s2;
use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, Report, SerialSettings};

/// C: src/main/rx/crsf_protocol.h:30
pub const SYNC_BYTE: u8 = 0xC8;

/// C: src/main/rx/crsf_protocol.h:32
const FRAME_SIZE_MAX: usize = 64;

/// C: src/main/rx/crsf.h:28
pub const CHANNELS: usize = 16;

/// C: src/main/rx/crsf.c:56
const TIME_NEEDED_PER_FRAME_US: u32 = 1748;

/// C: src/main/rx/crsf.c:64
const LINK_STATUS_UPDATE_TIMEOUT_US: u32 = 250_000;

/// C: src/main/rx/crsf.h:57
const RSSI_MIN: i16 = -130;
/// C: src/main/rx/crsf.h:58
const RSSI_MAX: i16 = 0;
/// C: src/main/rx/crsf.h:59
const SNR_MIN: i16 = -30;

/// C: src/main/rx/crsf.h:39
const RC_CHANNEL_SCALE_LEGACY: f32 = 0.6247712;
/// C: src/main/rx/crsf.h:43
const SUBSET_RC_CHANNEL_SCALE_10B: f32 = 1.0;
/// C: src/main/rx/crsf.h:47
const SUBSET_RC_CHANNEL_SCALE_11B: f32 = 0.5;
/// C: src/main/rx/crsf.h:51
const SUBSET_RC_CHANNEL_SCALE_12B: f32 = 0.25;
/// C: src/main/rx/crsf.h:55
const SUBSET_RC_CHANNEL_SCALE_13B: f32 = 0.125;

/// C: src/main/rx/crsf_protocol.h:34
const BAUDRATE: u32 = 420_000;

/// C: src/main/rx/crsf.c:77
const UPLINK_TX_POWER_STATES_MW: [u16; 9] = [0, 10, 25, 100, 500, 1000, 2000, 250, 50];

/// C: src/main/rx/crsf_protocol.h:36
const FRAMETYPE_LINK_STATISTICS: u8 = 0x14;
/// C: src/main/rx/crsf_protocol.h:39
const FRAMETYPE_RC_CHANNELS_PACKED: u8 = 0x16;
/// C: src/main/rx/crsf_protocol.h:40
const FRAMETYPE_SUBSET_RC_CHANNELS_PACKED: u8 = 0x17;
/// C: src/main/rx/crsf_protocol.h:41
const FRAMETYPE_LINK_STATISTICS_TX: u8 = 0x1D;
/// C: src/main/rx/crsf_protocol.h (`CRSF_FRAMETYPE_DEVICE_PING`)
const FRAMETYPE_DEVICE_PING: u8 = 0x28;

/// C: src/main/rx/crsf_protocol.h:116
const ADDRESS_FLIGHT_CONTROLLER: u8 = 0xC8;
/// C: src/main/rx/crsf_protocol.h:95
const FRAME_LINK_STATISTICS_PAYLOAD_SIZE: usize = 10;
/// C: src/main/rx/crsf_protocol.h:96
const FRAME_LINK_STATISTICS_TX_PAYLOAD_SIZE: usize = 6;

/// C: src/main/common/maths.h:83, DEFINE_SCALE_FN.
/// Rechenfolge wie in C: `input * factor + offset`, nicht `scale_rangef`.
fn scale_range_crsf_rssi(input: f32) -> f32 {
    let factor = (crate::frame::RSSI_MAX as f32 - 0.0) / (RSSI_MAX as f32 - RSSI_MIN as f32);
    let offset = 0.0 - factor * (RSSI_MIN as f32);
    input * factor + offset
}

/// C: src/main/rx/crsf.c:279, DEFINE_SCALE_FN(..., 0, 100, 0, RSSI_MAX_VALUE).
fn scale_range_crsf_rssi_v3(input: f32) -> f32 {
    let factor = (crate::frame::RSSI_MAX as f32 - 0.0) / (100.0 - 0.0);
    let offset = 0.0 - factor * 0.0;
    input * factor + offset
}

/// C: src/main/drivers/time.h: `cmpTimeUs`.
fn cmp_time_us(current: u32, start: u32) -> i32 {
    current.wrapping_sub(start) as i32
}

pub struct Crsf {
    /// C: `crsfFrame` (64 Byte, `CRSF_FRAME_SIZE_MAX`).
    frame: [u8; FRAME_SIZE_MAX],
    /// C: `crsfChannelDataFrame`.
    channel_data_frame: [u8; FRAME_SIZE_MAX],
    /// C: `crsfFramePosition`.
    frame_position: usize,
    /// C: `crsfFrameDone`.
    frame_done: bool,
    /// C: `crsfFrameStartAtUs`.
    frame_start_at_us: u32,
    /// C: `lastRcFrameTimeUs`.
    last_rc_frame_time_us: u32,
    /// C: `lastLinkStatisticsFrameUs`.
    last_link_statistics_frame_us: u32,
    /// C: `crsfChannelData`.
    channel_data: [u32; CHANNELS],
    /// C: `channelScale`.
    channel_scale: f32,
    /// Aus wartenden Statistikrahmen, bis `status` sie überträgt.
    pending: LinkReport,
    /// Der Sender hat nach dem Gerät gefragt. C: `deviceInfoReplyPending`
    ping: bool,
}

impl Crsf {
    /// C: `CRSF_MAX_CHANNEL`.
    pub const CHANNELS: usize = 16;

    /// C: `crsfRxInit` (Kanalstartwerte und Skalierung).
    pub fn new(cfg: &RxConfig) -> Self {
        let initial = ((16 * cfg.midrc as i32) / 10 - 1408) as u32;
        Self {
            frame: [0; FRAME_SIZE_MAX],
            channel_data_frame: [0; FRAME_SIZE_MAX],
            frame_position: 0,
            frame_done: false,
            frame_start_at_us: 0,
            last_rc_frame_time_us: 0,
            last_link_statistics_frame_us: 0,
            channel_data: [initial; CHANNELS],
            channel_scale: RC_CHANNEL_SCALE_LEGACY,
            pending: LinkReport::default(),
            ping: false,
        }
    }

    /// Gerätefrage des Senders; holt ab und leert. C: `crsfScheduleDeviceInfoResponse`
    pub fn take_ping(&mut self) -> bool {
        core::mem::take(&mut self.ping)
    }

    /// C: `crsfRxInit`: `CRSF_BAUDRATE`, `MODE_RXTX`,
    /// `CRSF_PORT_OPTIONS` (= `SERIAL_STOPBITS_1 | SERIAL_PARITY_NO`, beide 0)
    /// plus `SERIAL_INVERTED` bei `serialrx_inverted`.
    /// `SERIAL_BIDIR` (8) und `SERIAL_BIDIR_PP` (16) sind nicht gesetzt.
    pub fn settings(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: BAUDRATE,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: false,
            push_pull: false,
        }
    }

    /// C: `crsfDataReceive`.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        if cmp_time_us(now_us, self.frame_start_at_us) > TIME_NEEDED_PER_FRAME_US as i32 {
            self.frame_position = 0;
        }
        if self.frame_position == 0 {
            self.frame_start_at_us = now_us;
        }
        if self.frame_position == 2 {
            let frame_length = *self.frame.get(1).unwrap_or(&0);
            if !(2..=(FRAME_SIZE_MAX - 2) as u8).contains(&frame_length) {
                self.frame_position = 0;
                return;
            }
        }
        let full_frame_length = if self.frame_position < 3 {
            5
        } else {
            *self.frame.get(1).unwrap_or(&0) as usize + 2
        };
        if self.frame_position < full_frame_length {
            if let Some(slot) = self.frame.get_mut(self.frame_position) {
                *slot = b;
            }
            self.frame_position += 1;
            if self.frame_position >= full_frame_length {
                self.complete_frame(now_us);
            }
        }
    }

    /// C: Abschluss eines Rahmens in `crsfDataReceive` (`crsfFrameCRC`).
    fn complete_frame(&mut self, now_us: u32) {
        self.frame_position = 0;
        let frame_length = *self.frame.get(1).unwrap_or(&0) as usize;
        let payload_len = frame_length.saturating_sub(2);
        let mut crc = crc8_dvb_s2(0, *self.frame.get(2).unwrap_or(&0));
        for i in 0..payload_len {
            if let Some(&payload_byte) = self.frame.get(3 + i) {
                crc = crc8_dvb_s2(crc, payload_byte);
            }
        }
        if crc != *self.frame.get(frame_length + 1).unwrap_or(&0) {
            return;
        }
        let address = self.frame.first().copied().unwrap_or(0);
        let frame_type = *self.frame.get(2).unwrap_or(&0);
        match frame_type {
            FRAMETYPE_RC_CHANNELS_PACKED | FRAMETYPE_SUBSET_RC_CHANNELS_PACKED => {
                if address == ADDRESS_FLIGHT_CONTROLLER {
                    self.last_rc_frame_time_us = now_us;
                    self.channel_data_frame = self.frame;
                    self.frame_done = true;
                }
            }
            FRAMETYPE_LINK_STATISTICS
                if address == ADDRESS_FLIGHT_CONTROLLER
                    && frame_length == 2 + FRAME_LINK_STATISTICS_PAYLOAD_SIZE =>
            {
                self.handle_link_statistics(now_us);
            }
            FRAMETYPE_LINK_STATISTICS_TX
                if address == ADDRESS_FLIGHT_CONTROLLER
                    && frame_length == 2 + FRAME_LINK_STATISTICS_TX_PAYLOAD_SIZE =>
            {
                self.handle_link_statistics_tx(now_us);
            }
            FRAMETYPE_DEVICE_PING => self.ping = true,
            _ => {}
        }
    }

    /// C: `handleCrsfLinkStatisticsFrame` (0x14, ohne Quellenprüfung).
    fn handle_link_statistics(&mut self, now_us: u32) {
        self.last_link_statistics_frame_us = now_us;
        let payload = |index: usize| *self.frame.get(3 + index).unwrap_or(&0);
        let rssi_dbm = -if payload(4) != 0 {
            payload(1) as i16
        } else {
            payload(0) as i16
        };
        self.pending.rssi = Some(Report::Filtered(scale_range_crsf_rssi(
            rssi_dbm.clamp(RSSI_MIN, RSSI_MAX) as f32,
        ) as u16));
        self.pending.rssi_dbm = Some(Report::Filtered(rssi_dbm));
        self.pending.antenna = Some(payload(4));
        self.pending.rsnr = Some(Report::Filtered(payload(3) as i8 as i16));
        self.pending.link_quality = Some(payload(2) as u16);
        self.pending.rf_mode = Some(payload(5));
        let index = if (payload(6) as usize) < UPLINK_TX_POWER_STATES_MW.len() {
            payload(6) as usize
        } else {
            0
        };
        self.pending.uplink_mw = Some(UPLINK_TX_POWER_STATES_MW[index]);
    }

    /// C: `handleCrsfLinkStatisticsTxFrame` (0x1D, ohne Quellenprüfung).
    fn handle_link_statistics_tx(&mut self, now_us: u32) {
        self.last_link_statistics_frame_us = now_us;
        let payload = |index: usize| *self.frame.get(3 + index).unwrap_or(&0);
        self.pending.rssi = Some(Report::Filtered(scale_range_crsf_rssi_v3(
            payload(1).min(100) as f32
        ) as u16));
        self.pending.rssi_dbm = Some(Report::Filtered(-(payload(0) as i16)));
        self.pending.rsnr = Some(Report::Filtered(payload(3) as i8 as i16));
        self.pending.link_quality = Some(payload(2) as u16);
    }

    /// C: `crsfFrameStatus` und `crsfCheckRssi`.
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8 {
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
        if self.pending.rf_mode.is_some() {
            link.rf_mode = self.pending.rf_mode;
        }
        if self.pending.uplink_mw.is_some() {
            link.uplink_mw = self.pending.uplink_mw;
        }
        if self.pending.antenna.is_some() {
            link.antenna = self.pending.antenna;
        }
        self.pending = LinkReport::default();
        if cmp_time_us(now_us, self.last_link_statistics_frame_us)
            > LINK_STATUS_UPDATE_TIMEOUT_US as i32
        {
            link.rssi = Some(Report::Direct(0));
            link.rssi_dbm = Some(Report::Direct(RSSI_MIN));
            link.rsnr = Some(Report::Direct(SNR_MIN));
            link.link_quality = Some(0);
        }
        if !self.frame_done {
            return status::PENDING;
        }
        self.frame_done = false;
        let frame_type = *self.channel_data_frame.get(2).unwrap_or(&0);
        if frame_type == FRAMETYPE_RC_CHANNELS_PACKED {
            self.unpack_packed();
            self.channel_scale = RC_CHANNEL_SCALE_LEGACY;
            return status::COMPLETE;
        }
        self.unpack_subset()
    }

    /// C: `crsfFrameStatus`, 0x16: 16 Kanäle, 11 Bit, Nutzeintrag 22 Byte.
    fn unpack_packed(&mut self) {
        let mut acc: u32 = 0;
        let mut bits: usize = 0;
        let mut index: usize = 0;
        for channel in 0..CHANNELS {
            while bits < 11 {
                if let Some(&byte) = self.channel_data_frame.get(3 + index) {
                    acc |= (byte as u32) << bits;
                }
                index += 1;
                bits += 8;
            }
            if let Some(slot) = self.channel_data.get_mut(channel) {
                *slot = acc & 0x07FF;
            }
            acc >>= 11;
            bits -= 11;
        }
    }

    /// C: `crsfFrameStatus`, 0x17: Konfigurationsbyte, Auflösung, Kanäle bis 16.
    fn unpack_subset(&mut self) -> u8 {
        let frame_length = *self.channel_data_frame.get(1).unwrap_or(&0) as i32;
        let packed_len = frame_length - 2 - 1;
        let config = *self.channel_data_frame.get(3).unwrap_or(&0);
        let start_channel = (config & 0x1F) as usize;
        let channel_bits = match (config >> 5) & 0x03 {
            0 => (10, 0x03FF, SUBSET_RC_CHANNEL_SCALE_10B),
            1 => (11, 0x07FF, SUBSET_RC_CHANNEL_SCALE_11B),
            2 => (12, 0x0FFF, SUBSET_RC_CHANNEL_SCALE_12B),
            _ => (13, 0x1FFF, SUBSET_RC_CHANNEL_SCALE_13B),
        };
        let num_channels = if packed_len > 0 {
            ((packed_len * 8) / channel_bits.0 as i32) as usize
        } else {
            0
        };
        if num_channels == 0 || start_channel >= CHANNELS {
            return status::DROPPED;
        }
        let channels_to_process = num_channels.min(CHANNELS - start_channel);
        let mut acc: u32 = 0;
        let mut bits: usize = 0;
        let mut index: usize = 1;
        for n in 0..channels_to_process {
            while bits < channel_bits.0 {
                if let Some(&byte) = self.channel_data_frame.get(3 + index) {
                    acc |= (byte as u32) << bits;
                }
                index += 1;
                bits += 8;
            }
            if let Some(slot) = self.channel_data.get_mut(start_channel + n) {
                *slot = acc & channel_bits.1;
            }
            acc >>= channel_bits.0;
            bits -= channel_bits.0;
        }
        self.channel_scale = channel_bits.2;
        status::COMPLETE
    }

    /// C: `crsfReadRawRC`; ungültige Kanäle geben `0.0`.
    pub fn raw(&self, ch: usize) -> f32 {
        let Some(&data) = self.channel_data.get(ch) else {
            return 0.0;
        };
        if self.channel_scale == RC_CHANNEL_SCALE_LEGACY {
            self.channel_scale * (data as f32) + 881.0
        } else {
            self.channel_scale * (data as f32) + 988.0
        }
    }

    /// C: `lastRcFrameTimeUs` (Ankunft des letzten fertigen RC-Rahmens).
    pub fn frame_time_us(&self) -> u32 {
        self.last_rc_frame_time_us
    }
}
