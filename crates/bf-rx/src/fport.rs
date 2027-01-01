// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/fport.c
//! FPort-Empfänger (FrSky).
//!
//! C: src/main/rx/fport.c, src/main/rx/frsky_crc.c,
//! src/main/rx/sbus_channels.c, src/main/rx/sbus_channels.h.
//! Drei Puffer als Ring: ein Rahmen wird erst durch das naechste
//! Markierung-Byte `0x7E` abgeschlossen. Escape-Byte `0x7D` mit Maske
//! `0x20`; die Pruefsumme ist `frskyCheckSumIsGood` (Summe mit
//! Uebertrag, Ergebnis `0xFF`). Steuerrahmen enthalten 18 SBUS-Kanaele
//! (`sbus::decode_channels`) plus ein RSSI-Byte.

use bf_common::maths::scale_range;
use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, Report, SerialSettings};
use crate::sbus::{channel_us, decode_channels};

/// C: `NUM_RX_BUFFERS`.
const NUM_BUFFERS: usize = 3;

/// C: `BUFFER_SIZE` (`sizeof(fportFrame_t)` + 2).
const BUFFER_SIZE: usize = 27;

/// C: `FPORT_FRAME_MARKER`.
const FRAME_MARKER: u8 = 0x7E;

/// C: `FPORT_ESCAPE_CHAR`.
const ESCAPE_CHAR: u8 = 0x7D;

/// C: `FPORT_ESCAPE_MASK`.
const ESCAPE_MASK: u8 = 0x20;

/// C: `FPORT_TIME_NEEDED_PER_FRAME_US` + 500.
const FRAME_TIMEOUT_US: i32 = 3000 + 500;

/// C: `FPORT_MIN_TELEMETRY_RESPONSE_DELAY_US`.
const MIN_TELEMETRY_RESPONSE_DELAY_US: i32 = 500;

/// C: `FPORT_MAX_TELEMETRY_AGE_MS`.
const MAX_TELEMETRY_AGE_MS: u32 = 500;

/// C: `FPORT_BAUDRATE`.
const BAUDRATE: u32 = 115_200;

/// C: `FPORT_FRAME_TYPE_CONTROL`.
const FRAME_TYPE_CONTROL: u8 = 0x00;

/// C: `FPORT_FRAME_TYPE_TELEMETRY_REQUEST`.
const FRAME_TYPE_TELEMETRY_REQUEST: u8 = 0x01;

/// C: `FPORT_FRAME_PAYLOAD_LENGTH_CONTROL`
/// (`sizeof(uint8_t) + sizeof(fportControlData_t)`).
const PAYLOAD_LENGTH_CONTROL: usize = 25;

/// C: `FPORT_FRAME_PAYLOAD_LENGTH_TELEMETRY_REQUEST`
/// (`sizeof(uint8_t) + sizeof(smartPortPayload_t)`).
const PAYLOAD_LENGTH_TELEMETRY_REQUEST: usize = 8;

/// C: `FPORT_FRAME_ID_NULL`.
const FRAME_ID_NULL: u8 = 0x00;
/// C: `FPORT_FRAME_ID_DATA`.
const FRAME_ID_DATA: u8 = 0x10;
/// C: `FPORT_FRAME_ID_READ`.
const FRAME_ID_READ: u8 = 0x30;
/// C: `FPORT_FRAME_ID_WRITE`.
const FRAME_ID_WRITE: u8 = 0x31;

/// C: `FPORT_TELEMETRY_MAX_CONSECUTIVE_TELEMETRY_FRAMES`.
const MAX_CONSECUTIVE_TELEMETRY_FRAMES: u8 = 2;

/// C: `drivers/time.h`: `cmpTimeUs`.
fn cmp_time_us(current: u32, start: u32) -> i32 {
    current.wrapping_sub(start) as i32
}

/// C: `frsky_crc.c`: `frskyCheckSumStep` / `frskyCheckSumFini`.
/// Summe als `uint16_t`, dann uebertragen, bis das Ergebnis `<= 0xFF`
/// ist; das Ergebnis ist `0xFF - Summe`.
fn frsky_checksum(data: &[u8]) -> u8 {
    let mut checksum: u16 = 0;
    for byte in data {
        checksum = checksum.wrapping_add(*byte as u16);
    }
    while checksum > 0xFF {
        checksum = (checksum & 0xFF) + (checksum >> 8);
    }
    (0xFFu16 - checksum) as u8
}

/// C: `frskyCheckSumIsGood`: die Pruefsumme muss `0` ergeben.
fn checksum_is_good(data: &[u8]) -> bool {
    frsky_checksum(data) == 0
}

/// C: `fportBuffer_t`.
#[derive(Clone, Copy, Default)]
struct Buffer {
    data: [u8; BUFFER_SIZE],
    length: u8,
    frame_start_time_us: u32,
}

pub struct Fport {
    /// C: `rxBuffer`.
    buffers: [Buffer; NUM_BUFFERS],
    /// C: `rxBufferWriteIndex`.
    write_index: usize,
    /// C: `rxBufferReadIndex`.
    read_index: usize,
    /// C: `framePosition` (lokal in `fportDataReceive`).
    frame_position: usize,
    /// C: `escapedCharacter` (lokal in `fportDataReceive`).
    escaped_character: bool,
    /// C: `frameStartAt` (lokal in `fportDataReceive`).
    frame_start_at: u32,
    /// C: `telemetryFrame` (lokal in `fportDataReceive`).
    telemetry_frame: bool,
    /// C: `lastTelemetryFrameReceivedUs`.
    last_telemetry_frame_received_us: u32,
    /// C: `hasTelemetryRequest` (lokal in `fportFrameStatus`).
    /// `telemetryEnabled` wird im Oracle durch
    /// `initSmartPortTelemetryExternal` zu `true` gesetzt, daher
    /// muessen Telemetrie-Anfragen wie im C gehandhabt werden.
    has_telemetry_request: bool,
    /// C: `rxDrivenFrameRate` (lokal in `fportFrameStatus`).
    rx_driven_frame_rate: bool,
    /// C: `consecutiveTelemetryFrameCount` (lokal in `fportFrameStatus`).
    consecutive_telemetry_frame_count: u8,
    /// C: `mspPayload` (nicht NULL nach READ/WRITE-Anfragen).
    /// `smartPortPayloadContainsMSP` prueft `frameId` 0x30/0x31,
    /// die nur durch READ/WRITE gesetzt werden; daher reicht ein
    /// bool. Ohne `rcProcessFrameFn` wird das Feld nie zurueckgesetzt.
    msp_payload: bool,
    /// C: `rxRuntimeState->channelData` (`SBUS_MAX_CHANNEL`).
    channel_data: [u16; Fport::CHANNELS],
    /// C: `rxRuntimeState->lastRcFrameTimeUs` (Rahmenstart des letzten
    /// guten Rahmens).
    last_rc_frame_time_us: u32,
    /// C: `lastRcFrameReceivedMs` (Millisekunden; 0 = kein Rahmen).
    last_rc_frame_received: Option<u32>,
}

impl Fport {
    /// C: `SBUS_MAX_CHANNEL`.
    pub const CHANNELS: usize = 18;

    /// C: `fportRxInit` / `sbusChannelsInit`: Startwerte
    /// `(16 * midrc) / 10 - 1408` fuer alle Kanale.
    pub fn new(cfg: &RxConfig) -> Self {
        let mut channel_data = [0u16; Self::CHANNELS];
        for slot in channel_data.iter_mut() {
            *slot = ((16 * cfg.midrc as i32) / 10 - 1408) as u16;
        }
        Self {
            buffers: [Buffer::default(); NUM_BUFFERS],
            write_index: 0,
            read_index: 0,
            frame_position: 0,
            escaped_character: false,
            frame_start_at: 0,
            telemetry_frame: false,
            last_telemetry_frame_received_us: 0,
            has_telemetry_request: false,
            rx_driven_frame_rate: false,
            consecutive_telemetry_frame_count: 0,
            msp_payload: false,
            channel_data,
            last_rc_frame_time_us: 0,
            last_rc_frame_received: None,
        }
    }

    /// C: `fportRxInit`: `FPORT_BAUDRATE` (115200), `MODE_RXTX`,
    /// `FPORT_PORT_OPTIONS` (= `SERIAL_STOPBITS_1 | SERIAL_PARITY_NO`),
    /// Invertierung nach `serialrx_inverted`, `SERIAL_BIDIR` nach
    /// `halfDuplex`.
    pub fn settings(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: BAUDRATE,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: cfg.halfDuplex != 0,
            push_pull: false,
        }
    }

    /// C: `fportDataReceive`.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        if self.frame_position > 1 && cmp_time_us(now_us, self.frame_start_at) > FRAME_TIMEOUT_US {
            self.frame_position = 0;
        }

        if b == FRAME_MARKER {
            if self.frame_position > 1 {
                let next_write = (self.write_index + 1) % NUM_BUFFERS;
                if next_write != self.read_index {
                    if let Some(buf) = self.buffers.get_mut(self.write_index) {
                        buf.length = (self.frame_position - 1) as u8;
                    }
                    self.write_index = next_write;
                }
                if self.telemetry_frame {
                    self.last_telemetry_frame_received_us = now_us;
                    self.telemetry_frame = false;
                }
                self.escaped_character = false;
            }
            self.frame_start_at = now_us;
            self.frame_position = 1;
            if let Some(buf) = self.buffers.get_mut(self.write_index) {
                buf.frame_start_time_us = now_us;
            }
        } else if self.frame_position > 0 {
            if self.frame_position > BUFFER_SIZE {
                self.frame_position = 0;
            } else {
                let mut val = b;
                if self.escaped_character {
                    val ^= ESCAPE_MASK;
                    self.escaped_character = false;
                } else if val == ESCAPE_CHAR {
                    self.escaped_character = true;
                    return;
                }
                if self.frame_position == 2 && val == FRAME_TYPE_TELEMETRY_REQUEST {
                    self.telemetry_frame = true;
                }
                if let Some(buf) = self.buffers.get_mut(self.write_index) {
                    if let Some(slot) = buf.data.get_mut(self.frame_position - 1) {
                        *slot = val;
                    }
                }
                self.frame_position += 1;
            }
        }
    }

    /// C: `fportFrameStatus`.
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8 {
        let mut result = status::PENDING;

        if self.read_index != self.write_index {
            let buffer = self
                .buffers
                .get(self.read_index)
                .copied()
                .unwrap_or(Buffer::default());
            let buffer_length = buffer.length as i32;
            let frame_length = *buffer.data.first().unwrap_or(&0) as i32;
            if frame_length == buffer_length - 2 {
                let length = buffer_length as usize;
                let data = buffer.data.get(..length).unwrap_or(&[]);
                if checksum_is_good(data) {
                    let frame_type = *buffer.data.get(1).unwrap_or(&0);
                    match frame_type {
                        FRAME_TYPE_CONTROL => {
                            if frame_length as usize == PAYLOAD_LENGTH_CONTROL {
                                let mut channels = [0u8; 23];
                                if let Some(slice) = buffer.data.get(2..25) {
                                    channels.copy_from_slice(slice);
                                }
                                result = decode_channels(&channels, &mut self.channel_data);
                                let rssi = *buffer.data.get(25).unwrap_or(&0) as i32;
                                link.rssi = Some(Report::Filtered(scale_range(
                                    rssi,
                                    0,
                                    100,
                                    0,
                                    crate::frame::RSSI_MAX as i32,
                                )
                                    as u16));
                                self.last_rc_frame_received = Some(now_us - now_us % 1000);
                                if result & (status::FAILSAFE | status::DROPPED) == 0 {
                                    self.last_rc_frame_time_us = buffer.frame_start_time_us;
                                }
                            }
                        }
                        FRAME_TYPE_TELEMETRY_REQUEST => match *buffer.data.get(2).unwrap_or(&0) {
                            FRAME_ID_DATA
                                if frame_length as usize == PAYLOAD_LENGTH_TELEMETRY_REQUEST =>
                            {
                                self.rx_driven_frame_rate = true;
                                self.has_telemetry_request = true;
                            }
                            FRAME_ID_NULL
                                if frame_length as usize == PAYLOAD_LENGTH_TELEMETRY_REQUEST =>
                            {
                                if !self.rx_driven_frame_rate {
                                    if self.consecutive_telemetry_frame_count
                                        >= MAX_CONSECUTIVE_TELEMETRY_FRAMES
                                        && !self.msp_payload
                                    {
                                        self.consecutive_telemetry_frame_count = 0;
                                    } else {
                                        self.has_telemetry_request = true;
                                        self.consecutive_telemetry_frame_count =
                                            self.consecutive_telemetry_frame_count.wrapping_add(1);
                                    }
                                }
                            }
                            FRAME_ID_READ | FRAME_ID_WRITE
                                if frame_length as usize == PAYLOAD_LENGTH_TELEMETRY_REQUEST =>
                            {
                                self.msp_payload = true;
                            }
                            _ => {}
                        },
                        _ => {
                            // Unbekannter Rahmentyp, Ergebnis bleibt PENDING.
                        }
                    }
                }
            }
            self.read_index = (self.read_index + 1) % NUM_BUFFERS;
        }

        if (self.msp_payload || self.has_telemetry_request)
            && cmp_time_us(now_us, self.last_telemetry_frame_received_us)
                >= MIN_TELEMETRY_RESPONSE_DELAY_US
        {
            self.has_telemetry_request = false;
            result = (result & !status::PENDING) | status::PROCESSING_REQUIRED;
        }

        // Gerechnet in µs ab der vollen Millisekunde: gleich wie C mit `millis()`, auch wenn `micros()` überläuft
        if self
            .last_rc_frame_received
            .is_some_and(|at| now_us.wrapping_sub(at) >= (MAX_TELEMETRY_AGE_MS + 1) * 1000)
        {
            link.rssi = Some(Report::Direct(0));
            self.last_rc_frame_received = None;
        }

        result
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
