// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/xbus.c
//! XBUS-Empfänger (JR): Mode B und RJ01.
//!
//! Mode B: Startbyte `0xA1` (27 Byte, 12 Kanäle) oder `0xA2`
//! (35 Byte, 16 Kanäle, nur die ersten 12 benutzt), danach
//! Kanäle zu je 2 Byte (hohes Byte zuerst) und eine CCITT-
//! Prüfsumme über den Rahmen ohne die letzten 2 Byte.
//! RJ01: 33 Byte, `0xA1` gefolgt von der Länge 30, dann ein
//! eingebetteter Mode-B-Rahmen (27 Byte ab Offset 3) und eine
//! äußere Dallas-One-Wire-Prüfsumme über alle Bytes bis zum
//! letzten. Nach einem vollständigen Mode-B-Rahmen läuft die
//! C-`switch` ohne `break` weiter in die RJ01-Prüfung: Nur
//! wenn an Stelle 1 die Länge 30 steht und die äußere
//! Prüfsumme passt, wird der eingebettete Rahmen neu
//! entpackt. Die Rahmenzeit wird nie gesetzt (immer 0).

use bf_common::crc::crc16_ccitt_update;
use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, SerialSettings};

/// C: `SERIALRX_XBUS_MODE_B` (`rx.h:65`).
const SERIALRX_XBUS_MODE_B: u8 = 5;

/// C: `SERIALRX_XBUS_MODE_B_RJ01` (`rx.h:66`).
const SERIALRX_XBUS_MODE_B_RJ01: u8 = 6;

/// C: `XBUS_CHANNEL_COUNT` (`xbus.h:28`).
const XBUS_CHANNEL_COUNT: usize = 12;

/// C: `XBUS_RJ01_CHANNEL_COUNT` (`xbus.h:29`).
const XBUS_RJ01_CHANNEL_COUNT: usize = 12;

/// C: `XBUS_FRAME_SIZE_A1` (`xbus.h:31`).
const XBUS_FRAME_SIZE_A1: u8 = 27;

/// C: `XBUS_FRAME_SIZE_A2` (`xbus.h:32`).
const XBUS_FRAME_SIZE_A2: u8 = 35;

/// C: `XBUS_RJ01_FRAME_SIZE` (`xbus.h:34`).
const XBUS_RJ01_FRAME_SIZE: u8 = 33;

/// C: `XBUS_RJ01_MESSAGE_LENGTH` (`xbus.h:35`).
const XBUS_RJ01_MESSAGE_LENGTH: u8 = 30;

/// C: `XBUS_RJ01_OFFSET_BYTES` (`xbus.h:36`).
const XBUS_RJ01_OFFSET_BYTES: u8 = 3;

/// C: `XBUS_BAUDRATE` (`xbus.h:38`).
const XBUS_BAUDRATE: u32 = 115_200;

/// C: `XBUS_RJ01_BAUDRATE` (`xbus.h:39`).
const XBUS_RJ01_BAUDRATE: u32 = 250_000;

/// C: `XBUS_MAX_FRAME_TIME` (`xbus.h:40`).
const XBUS_MAX_FRAME_TIME: u32 = 8000;

/// C: `XBUS_START_BYTE_A1` (`xbus.h:42`).
const XBUS_START_BYTE_A1: u8 = 0xA1;

/// C: `XBUS_START_BYTE_A2` (`xbus.h:43`).
const XBUS_START_BYTE_A2: u8 = 0xA2;

/// C: `XBUS_CONVERT_TO_USEC` (`xbus.h:46`): `800 + ((V * 1400) >> 12)`.
/// `V` ist `uint16_t`, die Rechnung läuft in `int`, danach
/// wird der Wert als `uint16_t` gespeichert; kein Klammern.
fn convert_to_usec(value: u16) -> u16 {
    (800 + ((value as i32 * 1400) >> 12)) as u16
}

/// C: `xBusRj01CRC8` (`xbus.c:45`): Dallas-One-Wire-Prüfsumme
/// mit 8 Iterationen. Der Aufrufer übergibt die bisherige
/// Prüfsumme als `in_data` und das Rahmenbyte als `seed`.
fn rj01_crc8(in_data: u8, seed: u8) -> u8 {
    let mut seed = seed;
    let mut in_data = in_data;
    for _ in 0..8 {
        let temp = (seed ^ in_data) & 0x01;
        if temp == 0 {
            seed >>= 1;
        } else {
            seed ^= 0x18;
            seed >>= 1;
            seed |= 0x80;
        }
        in_data >>= 1;
    }
    seed
}

pub struct Xbus {
    /// C: `xBusFrameReceived`.
    frame_received: bool,
    /// C: `xBusDataIncoming` (statisch in `xBusDataReceive`).
    data_incoming: bool,
    /// C: `xBusFramePosition` (statisch in `xBusDataReceive`).
    frame_position: u8,
    /// C: `xBusFrameLength` (statisch in `xBusDataReceive`).
    frame_length: u8,
    /// C: `xBusChannelCount`.
    channel_count: u8,
    /// C: `xBusProvider`.
    provider: u8,
    /// C: `xBusFrame[XBUS_FRAME_SIZE_A2]`.
    frame: [u8; XBUS_FRAME_SIZE_A2 as usize],
    /// C: `xBusChannelData[XBUS_CHANNEL_COUNT]`.
    channel_data: [u16; XBUS_CHANNEL_COUNT],
    /// C: `xBusTimeLast` (statisch in `xBusDataReceive`).
    time_last: u32,
    /// C: `xBusTimeInterval` (statisch in `xBusDataReceive`).
    time_interval: u32,
}

impl Xbus {
    /// C: `XBUS_CHANNEL_COUNT` / `XBUS_RJ01_CHANNEL_COUNT`.
    pub const CHANNELS: usize = XBUS_CHANNEL_COUNT;

    /// C: `xBusInit` (`xbus.c:154`): Mode B (`0xA1` 27 Byte,
    /// 115200) und RJ01 (`0xA1` 33 Byte, 250000), jeweils
    /// 12 Kanäle. Für andere Provider bleibt der C-Initial-
    /// zustand (Länge und Kanalzahl 0).
    pub fn new(_cfg: &RxConfig, provider: u8) -> Self {
        let (frame_length, channel_count) = match provider {
            SERIALRX_XBUS_MODE_B => (XBUS_FRAME_SIZE_A1, XBUS_CHANNEL_COUNT as u8),
            SERIALRX_XBUS_MODE_B_RJ01 => (XBUS_RJ01_FRAME_SIZE, XBUS_RJ01_CHANNEL_COUNT as u8),
            _ => (0, 0),
        };
        Self {
            frame_received: false,
            data_incoming: false,
            frame_position: 0,
            frame_length,
            channel_count,
            provider,
            frame: [0; XBUS_FRAME_SIZE_A2 as usize],
            channel_data: [0; XBUS_CHANNEL_COUNT],
            time_last: 0,
            time_interval: 0,
        }
    }

    /// C: `xBusInit` (`xbus.c:154`): Baudrate nach dem
    /// Provider aus der Konfiguration (RJ01 250000, sonst
    /// Mode B 115200), `MODE_RX` (die Leitung ist im Orakel
    /// nicht geteilt), `SERIAL_INVERTED` nach
    /// `serialrx_inverted`, `SERIAL_BIDIR` nach `halfDuplex`.
    pub fn settings(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: if cfg.serialrx_provider == SERIALRX_XBUS_MODE_B_RJ01 {
                XBUS_RJ01_BAUDRATE
            } else {
                XBUS_BAUDRATE
            },
            tx: false,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: cfg.halfDuplex != 0,
            push_pull: false,
        }
    }

    /// C: `xBusDataReceive` (`xbus.c:120`). `microsISR()` ist
    /// `now_us`; die Zeitdifferenz läuft mit `wrapping_sub`
    /// über `u32`. Nach einer Pause über 8000 µs beginnt
    /// der Rahmen von vorne. Nach einem vollständigen Rahmen
    /// folgt der Fallthrough von Mode B in die RJ01-Prüfung.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        self.time_interval = now_us.wrapping_sub(self.time_last);
        self.time_last = now_us;
        if self.time_interval > XBUS_MAX_FRAME_TIME {
            self.frame_position = 0;
            self.data_incoming = false;
        }
        if self.frame_position == 0 {
            if b == XBUS_START_BYTE_A1 {
                self.data_incoming = true;
                self.frame_length = if self.provider == SERIALRX_XBUS_MODE_B_RJ01 {
                    XBUS_RJ01_FRAME_SIZE
                } else {
                    XBUS_FRAME_SIZE_A1
                };
            } else if b == XBUS_START_BYTE_A2 && self.provider == SERIALRX_XBUS_MODE_B {
                self.data_incoming = true;
                self.frame_length = XBUS_FRAME_SIZE_A2;
            }
        }
        if self.data_incoming {
            if let Some(slot) = self.frame.get_mut(self.frame_position as usize) {
                *slot = b;
            }
            self.frame_position = self.frame_position.wrapping_add(1);
        }
        if self.frame_position == self.frame_length {
            match self.provider {
                SERIALRX_XBUS_MODE_B => {
                    self.unpack_mode_b(0, self.frame_length);
                    self.unpack_rj01();
                }
                SERIALRX_XBUS_MODE_B_RJ01 => {
                    self.unpack_rj01();
                }
                _ => {}
            }
            self.data_incoming = false;
            self.frame_position = 0;
        }
    }

    /// C: `xBusFrameStatus` (`xbus.c:140`): ohne fertigen
    /// Rahmen `PENDING`, sonst Flag löschen und `COMPLETE`.
    /// Die Rahmenzeit wird hier nie gesetzt.
    pub fn status(&mut self, _now_us: u32, _link: &mut LinkReport) -> u8 {
        if !self.frame_received {
            return status::PENDING;
        }
        self.frame_received = false;
        status::COMPLETE
    }

    /// C: `xBusReadRawRC` (`xbus.c:149`): Kanalwerte in µs,
    /// `0` für `chan >= channelCount`.
    pub fn raw(&self, ch: usize) -> f32 {
        if ch >= self.channel_count as usize {
            return 0.0;
        }
        f32::from(*self.channel_data.get(ch).unwrap_or(&0))
    }

    /// C: `rxRuntimeState->lastRcFrameTimeUs`: XBUS setzt
    /// diese nie, also immer 0.
    pub fn frame_time_us(&self) -> u32 {
        0
    }

    /// C: `xBusUnpackModeBFrame` (`xbus.c:75`): CCITT-
    /// Prüfsumme über `offset .. offset + frame_length - 2`,
    /// Vergleich mit den letzten 2 Byte (hohes Byte zuerst).
    /// Bei Erfolg: `channelCount` Kanäle ab `offset + 1`,
    /// Schritt 2, Umwandlung mit `XBUS_CONVERT_TO_USEC`.
    fn unpack_mode_b(&mut self, offset: u8, frame_length: u8) {
        let offset_usize = offset as usize;
        let frame_length_usize = frame_length as usize;
        if frame_length_usize < 2 {
            return;
        }
        let Some(data) = self
            .frame
            .get(offset_usize..offset_usize + frame_length_usize - 2)
        else {
            return;
        };
        let in_crc = crc16_ccitt_update(0, data);
        let crc_high = *self
            .frame
            .get(offset_usize + frame_length_usize - 2)
            .unwrap_or(&0);
        let crc_low = *self
            .frame
            .get(offset_usize + frame_length_usize - 1)
            .unwrap_or(&0);
        if in_crc != ((crc_high as u16) << 8) + (crc_low as u16) {
            return;
        }
        for i in 0..self.channel_count {
            let frame_addr = offset_usize + 1 + i as usize * 2;
            let Some(high) = self.frame.get(frame_addr) else {
                return;
            };
            let Some(low) = self.frame.get(frame_addr + 1) else {
                return;
            };
            let value = ((*high as u16) << 8) + (*low as u16);
            if let Some(slot) = self.channel_data.get_mut(i as usize) {
                *slot = convert_to_usec(value);
            }
        }
        self.frame_received = true;
    }

    /// C: `xBusUnpackRJ01Frame` (`xbus.c:100`): nur bei
    /// Länge 30 an Stelle 1 und passender äußerer
    /// Dallas-Prüfsumme; dann den eingebetteten Mode-B-
    /// Rahmen ab Offset 3 mit 27 Byte entpacken.
    fn unpack_rj01(&mut self) {
        if *self.frame.get(1).unwrap_or(&0) != XBUS_RJ01_MESSAGE_LENGTH {
            return;
        }
        let frame_length = self.frame_length as usize;
        if frame_length == 0 {
            return;
        }
        let mut outer_crc = 0u8;
        for i in 0..frame_length - 1 {
            outer_crc = rj01_crc8(outer_crc, *self.frame.get(i).unwrap_or(&0));
        }
        if outer_crc != *self.frame.get(frame_length - 1).unwrap_or(&0) {
            return;
        }
        self.unpack_mode_b(XBUS_RJ01_OFFSET_BYTES, XBUS_FRAME_SIZE_A1);
    }
}
