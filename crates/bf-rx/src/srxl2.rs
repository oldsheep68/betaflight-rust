// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/srxl2.c
//! SRXL2-Empfänger (Spektrum).
//!
//! C: src/main/rx/srxl2.c, src/main/rx/srxl2_types.h.
//! Rahmen: `<0xA6><Typ><Länge><Nutzeintrag><CRC-Hi><CRC-Lo>`; die CRC ist
//! `crc16_ccitt` über den ganzen Rahmen. Ein Paket wird erst nach `idle`
//! (Leerlauf) von `status` verarbeitet. Zwei Paketpuffer wechseln bei
//! `idle` die Rollen.

use bf_common::crc::crc16_ccitt_update;
use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, Report, SerialSettings};

/// C: src/main/rx/srxl2.c:52
pub const MAX_CHANNELS: usize = 32;

/// C: src/main/rx/srxl2.c:52
const SRXL2_MAX_CHANNELS: usize = 32;

/// C: src/main/rx/srxl2.c:53
const FRAME_TIMEOUT_US: u32 = 50_000;

/// C: src/main/rx/srxl2.c:54
const CHANNEL_SHIFT: u32 = 2;

/// C: src/main/rx/srxl2.c:55
const CHANNEL_CENTER: u16 = 0x8000;

/// C: src/main/rx/srxl2.c:58
const PORT_BAUDRATE_DEFAULT: u32 = 115_200;

/// C: src/main/rx/srxl2.c:59
const PORT_BAUDRATE_HIGH: u32 = 400_000;

/// C: src/main/rx/srxl2.c:65
const ID: u8 = 0xA6;

/// C: src/main/rx/srxl2.c:66
const MAX_PACKET_LENGTH: usize = 80;

/// C: src/main/rx/srxl2.c:67
const DEVICE_ID_BROADCAST: u8 = 0xFF;

/// C: src/main/rx/srxl2.c:71
const LISTEN_FOR_ACTIVITY_TIMEOUT_US: u32 = 50_000;

/// C: src/main/rx/srxl2.c:72
const SEND_HANDSHAKE_TIMEOUT_US: u32 = 50_000;

/// C: src/main/rx/srxl2.c:73
const LISTEN_FOR_HANDSHAKE_TIMEOUT_US: u32 = 200_000;

/// C: src/main/rx/srxl2.c:75
const PULSE_OFFSET: f32 = 988.0;

/// C: src/main/rx/srxl2.c:63: `2 * 10 * 1000000 / SRXL2_PORT_BAUDRATE_DEFAULT`.
const REPLY_QUIESCENCE_US: u32 = 2 * 10 * 1_000_000 / PORT_BAUDRATE_DEFAULT;

/// C: src/main/rx/srxl2_types.h:7
const PACKET_TYPE_HANDSHAKE: u8 = 0x21;
/// C: src/main/rx/srxl2_types.h:12
const PACKET_TYPE_CONTROL_DATA: u8 = 0xCD;

/// C: src/main/rx/srxl2_types.h:48
const CONTROL_COMMAND_CHANNEL_DATA: u8 = 0x00;
/// C: src/main/rx/srxl2_types.h:49
const CONTROL_COMMAND_FAILSAFE_CHANNEL_DATA: u8 = 0x01;
/// C: src/main/rx/srxl2_types.h:50
const CONTROL_COMMAND_VTX_DATA: u8 = 0x02;

/// C: src/main/rx/srxl2_types.h:62
const DEVICE_TYPE_FLIGHT_CONTROLLER: u8 = 3;

/// C: src/main/rx/srxl2_types.h:68
const DEVICE_ID_BROADCAST_VALUE: u8 = 0xFF;

/// C: src/main/rx/srxl2_types.h:3
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Srxl2State {
    Disabled,
    ListenForActivity,
    SendHandshake,
    ListenForHandshake,
    Running,
}

/// C: src/main/drivers/time.h: `cmpTimeUs`.
fn cmp_time_us(current: u32, start: u32) -> i32 {
    current.wrapping_sub(start) as i32
}

/// C: src/main/common/maths.c:242, `scaleRange(x, 0, 100, 0, RSSI_MAX_VALUE)`.
fn scale_rssi(percent: i32) -> u16 {
    // `scaleRange(x, 0, 100, 0, RSSI_MAX)` mit Null-Anfangsgrenzen:
    // `((RSSI_MAX - 0) * (x - 0)) / (100 - 0) + 0`.
    (crate::frame::RSSI_MAX as i32 * percent / 100) as u16
}

pub struct Srxl2 {
    /// C: `unitId`.
    unit_id: u8,
    /// C: `baudRate` (`srxl2_baud_fast`).
    baud_rate_flag: u8,
    /// C: `serialGetBaudRate(serialPort)` (Zustand merken).
    current_baud: u32,
    /// Neu gesetzte Baudrate, einmal gemeldet.
    pending_baud: Option<u32>,
    /// C: `state`.
    state: Srxl2State,
    /// C: `timeoutTimestamp`.
    timeout_timestamp: u32,
    /// C: `fullTimeoutTimestamp`.
    full_timeout_timestamp: u32,
    /// C: `lastValidPacketTimestamp`.
    last_valid_packet_timestamp: u32,
    /// C: `lastReceiveTimestamp`.
    last_receive_timestamp: u32,
    /// C: `lastIdleTimestamp`.
    last_idle_timestamp: u32,
    /// C: `rxRuntimeState->channelData` (`SRXL2_MAX_CHANNELS`).
    channel_data: [u16; SRXL2_MAX_CHANNELS],
    /// C: `rxRuntimeState->lastRcFrameTimeUs`.
    last_rc_frame_time_us: u32,
    /// C: `globalResult`.
    global_result: u8,
    /// C: `readBuffer[2].packet.raw`.
    buffers: [[u8; MAX_PACKET_LENGTH]; 2],
    /// C: `readBuffer[2].len`.
    lens: [usize; 2],
    /// C: `readBufferPtr` (Index).
    read_buf: usize,
    /// C: `processBufferPtr` (Index).
    process_buf: usize,
    /// C: `readBufferIdx`.
    read_pos: usize,
    /// C: `writeBuffer`.
    write_buffer: [u8; MAX_PACKET_LENGTH],
    /// C: `writeBufferIdx`.
    write_buffer_idx: usize,
    /// C: `transmittingTelemetry`.
    transmitting_telemetry: bool,
    /// C: `telemetryRequested`.
    telemetry_requested: bool,
    /// C: `busMasterDeviceId`.
    bus_master_device_id: u8,
    /// C: `vtxControl_ipc` (`io/spektrum_vtx_control.c:144`), bis
    /// `take_vtx_control` abholt; ein neues Wort ersetzt ein altes.
    vtx_control: Option<u32>,
    /// RSSI aus dem gerade verarbeiteten Paket, bis `status` sie meldet.
    pending_rssi: Option<Report<u16>>,
}

impl Srxl2 {
    /// C: `SRXL2_MAX_CHANNELS`.
    pub const CHANNELS: usize = 32;

    /// C: `srxl2RxInit` (Kanalstartwerte, `state = ListenForActivity`,
    /// `timeoutTimestamp = micros() + SRXL2_LISTEN_FOR_ACTIVITY_TIMEOUT_US`).
    pub fn new(cfg: &RxConfig, now_us: u32) -> Self {
        let state = if cfg.rx_uart == -1 {
            Srxl2State::Disabled
        } else {
            Srxl2State::ListenForActivity
        };
        let timeout_timestamp = if state == Srxl2State::Disabled {
            0
        } else {
            now_us.wrapping_add(LISTEN_FOR_ACTIVITY_TIMEOUT_US)
        };
        Self {
            unit_id: cfg.srxl2_unit_id,
            baud_rate_flag: cfg.srxl2_baud_fast,
            current_baud: PORT_BAUDRATE_DEFAULT,
            pending_baud: None,
            state,
            timeout_timestamp,
            full_timeout_timestamp: 0,
            last_valid_packet_timestamp: 0,
            last_receive_timestamp: 0,
            last_idle_timestamp: 0,
            channel_data: [CHANNEL_CENTER; SRXL2_MAX_CHANNELS],
            last_rc_frame_time_us: 0,
            global_result: 0,
            buffers: [[0; MAX_PACKET_LENGTH]; 2],
            lens: [0, 0],
            read_buf: 0,
            process_buf: 1,
            read_pos: 0,
            write_buffer: [0; MAX_PACKET_LENGTH],
            write_buffer_idx: 0,
            transmitting_telemetry: false,
            telemetry_requested: false,
            bus_master_device_id: DEVICE_ID_BROADCAST,
            vtx_control: None,
            pending_rssi: None,
        }
    }

    /// C: `srxl2RxInit`: `SRXL2_PORT_BAUDRATE_DEFAULT`, `MODE_RXTX`,
    /// `SRXL2_PORT_OPTIONS` (`SERIAL_STOPBITS_1 | SERIAL_PARITY_NO | SERIAL_BIDIR`),
    /// `SERIAL_INVERTED` bei `serialrx_inverted`; `SERIAL_BIDIR` steht immer,
    /// `SERIAL_BIDIR_PP` nie.
    pub fn settings(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: PORT_BAUDRATE_DEFAULT,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: true,
            push_pull: false,
        }
    }

    /// C: `srxl2DataReceive`.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        self.last_receive_timestamp = now_us;
        if self.lens[self.read_buf] > 0 || self.read_pos >= MAX_PACKET_LENGTH {
            self.read_pos = 0;
            self.global_result = status::DROPPED;
        } else if let Some(slot) = self.buffers[self.read_buf].get_mut(self.read_pos) {
            *slot = b;
            self.read_pos += 1;
        }
    }

    /// C: `srxl2Idle`.
    pub fn idle(&mut self, now_us: u32) {
        if self.transmitting_telemetry {
            self.transmitting_telemetry = false;
        } else if self.read_pos == 0 {
            self.lens[self.read_buf] = 0;
        } else {
            self.last_idle_timestamp = now_us;
            if self.process_buf == 0 {
                self.process_buf = 1;
                self.read_buf = 0;
            } else {
                self.process_buf = 0;
                self.read_buf = 1;
            }
            self.lens[self.process_buf] = self.read_pos;
        }
        self.read_pos = 0;
    }

    /// C: `srxl2FrameStatus`.
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8 {
        self.global_result = status::PENDING;
        self.pending_rssi = None;
        if self.lens[self.process_buf] != 0 {
            self.process_packet(now_us);
            self.lens[self.process_buf] = 0;
        }
        if let Some(rssi) = self.pending_rssi.take() {
            link.rssi = Some(rssi);
        }
        let mut result = self.global_result;
        match self.state {
            Srxl2State::Disabled => {}
            Srxl2State::ListenForActivity => {
                if self.last_valid_packet_timestamp != 0 {
                    self.state = Srxl2State::Running;
                } else if cmp_time_us(self.last_idle_timestamp, self.last_receive_timestamp) > 0 {
                    if self.baud_rate_flag != 0 {
                        if self.current_baud == PORT_BAUDRATE_DEFAULT {
                            self.set_baud(PORT_BAUDRATE_HIGH);
                        } else {
                            self.set_baud(PORT_BAUDRATE_DEFAULT);
                        }
                    }
                } else if cmp_time_us(now_us, self.timeout_timestamp) >= 0 {
                    if self.unit_id == 0 {
                        self.state = Srxl2State::SendHandshake;
                        self.timeout_timestamp = now_us.wrapping_add(SEND_HANDSHAKE_TIMEOUT_US);
                        self.full_timeout_timestamp =
                            now_us.wrapping_add(LISTEN_FOR_HANDSHAKE_TIMEOUT_US);
                    } else {
                        self.state = Srxl2State::ListenForHandshake;
                        self.timeout_timestamp =
                            now_us.wrapping_add(LISTEN_FOR_HANDSHAKE_TIMEOUT_US);
                    }
                }
            }
            Srxl2State::SendHandshake => {
                if cmp_time_us(now_us, self.timeout_timestamp) >= 0 {
                    result |= status::PROCESSING_REQUIRED;
                }
                if cmp_time_us(now_us, self.full_timeout_timestamp) >= 0 {
                    self.set_baud(PORT_BAUDRATE_DEFAULT);
                    self.timeout_timestamp = now_us.wrapping_add(LISTEN_FOR_ACTIVITY_TIMEOUT_US);
                    result = (result & !status::PENDING) | status::FAILSAFE;
                    self.state = Srxl2State::ListenForActivity;
                    self.last_receive_timestamp = 0;
                }
            }
            Srxl2State::ListenForHandshake => {
                if cmp_time_us(now_us, self.timeout_timestamp) >= 0 {
                    self.set_baud(PORT_BAUDRATE_DEFAULT);
                    self.timeout_timestamp = now_us.wrapping_add(LISTEN_FOR_ACTIVITY_TIMEOUT_US);
                    result = (result & !status::PENDING) | status::FAILSAFE;
                    self.state = Srxl2State::ListenForActivity;
                    self.last_receive_timestamp = 0;
                }
            }
            Srxl2State::Running => {
                if cmp_time_us(now_us, self.last_valid_packet_timestamp) >= FRAME_TIMEOUT_US as i32
                {
                    self.set_baud(PORT_BAUDRATE_DEFAULT);
                    self.timeout_timestamp = now_us.wrapping_add(LISTEN_FOR_ACTIVITY_TIMEOUT_US);
                    result = (result & !status::PENDING) | status::FAILSAFE;
                    self.state = Srxl2State::ListenForActivity;
                    self.last_receive_timestamp = 0;
                    self.last_valid_packet_timestamp = 0;
                }
            }
        }
        if self.write_buffer_idx != 0 {
            result |= status::PROCESSING_REQUIRED;
        }
        if result & (status::FAILSAFE | status::DROPPED) == 0 {
            self.last_rc_frame_time_us = self.last_idle_timestamp;
        }
        result
    }

    /// C: `srxl2ReadRawRC`.
    pub fn raw(&self, ch: usize) -> f32 {
        let Some(&data) = self.channel_data.get(ch) else {
            return 0.0;
        };
        ((data >> CHANNEL_SHIFT) as f32 / 16.0) + PULSE_OFFSET
    }

    /// C: `rxRuntimeState->lastRcFrameTimeUs`.
    pub fn frame_time_us(&self) -> u32 {
        self.last_rc_frame_time_us
    }

    /// Neue Baudrate, einmal gemeldet (`serialSetBaudRate`).
    pub fn take_baud(&mut self) -> Option<u32> {
        self.pending_baud.take()
    }

    /// Der Empfänger hat nach Telemetrie gefragt.
    /// C: `srxl2TelemetryRequested` (`rx/srxl2.c:531`).
    pub fn telemetry_requested(&self) -> bool {
        self.telemetry_requested
    }

    /// Gerät für den Kopf des Rahmens.
    /// C: `busMasterDeviceId` (`rx/srxl2.c:110`).
    pub fn bus_master(&self) -> u8 {
        self.bus_master_device_id
    }

    /// Ganzer Rahmen mit 2 Bytes für die Prüfsumme am Ende: Prüfsumme
    /// über die Bytes davor rechnen, den Rahmen in den Schreibpuffer
    /// legen und die Anfrage als beantwortet gelten lassen.
    /// C: `srxl2FinalizeFrame` (`rx/srxl2.c:547`, Schreibpuffer über
    /// `srxl2RxWriteData` `rx/srxl2.c:467`).
    pub fn write_telemetry(&mut self, frame: &[u8; 22]) {
        self.rx_write_data(frame);
        self.telemetry_requested = false;
    }

    /// Steuerwort für den Videosender, einmal gemeldet.
    /// C: `spektrumHandleVtxControl` (`io/spektrum_vtx_control.c:147`).
    pub fn take_vtx_control(&mut self) -> Option<u32> {
        self.vtx_control.take()
    }

    /// C: `srxl2ProcessFrame`.
    pub fn process(&mut self, now_us: u32, out: &mut [u8; MAX_PACKET_LENGTH]) -> usize {
        if self.write_buffer_idx == 0 {
            return 0;
        }
        if cmp_time_us(self.last_idle_timestamp, self.last_receive_timestamp) > 0
            && cmp_time_us(now_us, self.last_receive_timestamp) > REPLY_QUIESCENCE_US as i32
        {
            self.transmitting_telemetry = true;
            let n = self.write_buffer_idx;
            out[..n].copy_from_slice(&self.write_buffer[..n]);
            self.write_buffer_idx = 0;
            n
        } else {
            0
        }
    }

    /// C: `serialSetBaudRate` (Zustand merken).
    fn set_baud(&mut self, baud: u32) {
        if baud != self.current_baud {
            self.current_baud = baud;
            self.pending_baud = Some(baud);
        }
    }

    /// C: `srxl2RxWriteData`.
    fn rx_write_data(&mut self, data: &[u8]) {
        if data.len() < 2 {
            return;
        }
        let crc = crc16_ccitt_update(0, &data[..data.len() - 2]);
        let len = core::cmp::min(data.len(), MAX_PACKET_LENGTH);
        self.write_buffer[..len].copy_from_slice(&data[..len]);
        if len >= 2 {
            self.write_buffer[len - 2] = (crc >> 8) as u8;
            self.write_buffer[len - 1] = (crc & 0xFF) as u8;
        }
        self.write_buffer_idx = len;
    }

    /// C: `srxl2Process` (setzt `lastValidPacketTimestamp` nach ID- und CRC-Prüfung).
    fn process_packet(&mut self, now_us: u32) {
        let len = self.lens[self.process_buf];
        let header_id = *self.buffers[self.process_buf].first().unwrap_or(&0);
        let header_length = *self.buffers[self.process_buf].get(2).unwrap_or(&0) as usize;
        if header_id != ID || len != header_length {
            self.global_result = status::DROPPED;
            return;
        }
        let calculated_crc = crc16_ccitt_update(0, &self.buffers[self.process_buf][..len]);
        if calculated_crc != 0 {
            self.global_result = status::DROPPED;
            return;
        }
        self.last_valid_packet_timestamp = now_us;
        if self.process_packet_dispatch() {
            return;
        }
        self.global_result = status::DROPPED;
    }

    /// C: `srxl2ProcessPacket`.
    fn process_packet_dispatch(&mut self) -> bool {
        let packet_type = *self.buffers[self.process_buf].get(1).unwrap_or(&0);
        match packet_type {
            PACKET_TYPE_HANDSHAKE => self.process_handshake(),
            PACKET_TYPE_CONTROL_DATA => self.process_control_data(),
            _ => false,
        }
    }

    /// C: `srxl2ProcessHandshake`.
    fn process_handshake(&mut self) -> bool {
        let source = *self.buffers[self.process_buf].get(3).unwrap_or(&0);
        let destination = *self.buffers[self.process_buf].get(4).unwrap_or(&0);
        let baud_supported = *self.buffers[self.process_buf].get(6).unwrap_or(&0);
        if destination == DEVICE_ID_BROADCAST_VALUE {
            self.bus_master_device_id = source;
            if baud_supported == 1 {
                self.set_baud(PORT_BAUDRATE_HIGH);
            }
            self.state = Srxl2State::Running;
            return true;
        }
        let own_id = (DEVICE_TYPE_FLIGHT_CONTROLLER << 4) | self.unit_id;
        if destination != own_id {
            return true;
        }
        let mut response = [0u8; 14];
        response[0] = *self.buffers[self.process_buf].first().unwrap_or(&0);
        response[1] = *self.buffers[self.process_buf].get(1).unwrap_or(&0);
        response[2] = *self.buffers[self.process_buf].get(2).unwrap_or(&0);
        response[3] = destination;
        response[4] = source;
        response[5] = 10;
        response[6] = self.baud_rate_flag;
        self.rx_write_data(&response);
        true
    }

    /// C: `srxl2ProcessControlData`.
    fn process_control_data(&mut self) -> bool {
        let command = *self.buffers[self.process_buf].get(3).unwrap_or(&0);
        let reply_id = *self.buffers[self.process_buf].get(4).unwrap_or(&0);
        let own_id = (DEVICE_TYPE_FLIGHT_CONTROLLER << 4) | self.unit_id;
        if reply_id == own_id {
            self.telemetry_requested = true;
        }
        match command {
            CONTROL_COMMAND_CHANNEL_DATA => self.process_channel_data(),
            CONTROL_COMMAND_FAILSAFE_CHANNEL_DATA => {
                self.global_result |= status::FAILSAFE;
                self.pending_rssi = Some(Report::Direct(0));
            }
            CONTROL_COMMAND_VTX_DATA => {
                // C: `srxl2ProcessControlData`, Fall `VTXData`
                // (`rx/srxl2.c:216`): Felder ab Byte 5 (hinter command
                // und replyId). Wie in C liest der Zugriff den Paketpuffer
                // ungeprüft: bei kurzen Rahmen stehen dort alte Bytes des
                // Puffers (im ersten Paket 0), nicht automatisch 0.
                // `powerDec` (Byte 9/10) geht wie in C nicht ins Steuerwort
                // ein.
                let buf = &self.buffers[self.process_buf];
                let band = *buf.get(5).unwrap_or(&0);
                let channel = *buf.get(6).unwrap_or(&0);
                let pit = *buf.get(7).unwrap_or(&0);
                let power = *buf.get(8).unwrap_or(&0);
                let region = *buf.get(11).unwrap_or(&0);
                // Wie in C als altes Spektrum-Steuerwort gepackt
                // (`rx/srxl2.c:229`) und an `spektrumHandleVtxControl`
                // gemeldet (`rx/srxl2.c:234`).
                self.vtx_control = Some(
                    (0xE0u32 << 24)
                        | (0xE0u32 << 8)
                        | ((u32::from(band) & 0x07) << 21)
                        | ((u32::from(channel) & 0x0F) << 16)
                        | ((u32::from(pit) & 0x01) << 4)
                        | ((u32::from(region) & 0x01) << 3)
                        | (u32::from(power) & 0x07),
                );
            }
            _ => {}
        }
        true
    }

    /// C: `srxl2ProcessChannelData`.
    fn process_channel_data(&mut self) {
        self.global_result = status::COMPLETE;
        let rssi = *self.buffers[self.process_buf].get(5).unwrap_or(&0) as i8;
        if rssi >= 0 {
            self.pending_rssi = Some(Report::Filtered(scale_rssi(rssi as i32)));
        }
        let mask_bytes = [
            *self.buffers[self.process_buf].get(8).unwrap_or(&0),
            *self.buffers[self.process_buf].get(9).unwrap_or(&0),
            *self.buffers[self.process_buf].get(10).unwrap_or(&0),
            *self.buffers[self.process_buf].get(11).unwrap_or(&0),
        ];
        let mut channel_mask = u32::from_le_bytes(mask_bytes);
        if channel_mask == 0 {
            self.global_result |= status::DROPPED;
            return;
        }
        let len = self.lens[self.process_buf];
        let mut pos = 12usize;
        while channel_mask != 0 {
            let idx = channel_mask.trailing_zeros() as usize;
            let mask = 1u32 << idx;
            if pos + 1 >= len {
                self.global_result |= status::DROPPED;
                break;
            }
            let value = (*self.buffers[self.process_buf].get(pos).unwrap_or(&0) as u16)
                | ((*self.buffers[self.process_buf].get(pos + 1).unwrap_or(&0) as u16) << 8);
            if let Some(slot) = self.channel_data.get_mut(idx) {
                *slot = value;
            }
            pos += 2;
            channel_mask &= !mask;
        }
    }
}
