// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/sumh.c
//! SUMH-Empfänger (Graupner): fester Rahmen von 21 Byte, Beginn
//! 0xA8, 8 Kanäle zu je 2 Byte ab Offset 3 und ein Nullbyte an
//! Position 19. Das letzte Byte (Position 20) wird im Original
//! nicht geprüft. Die Rahmenzeit wird nie gesetzt (immer 0).

use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, SerialSettings};

/// C: `SUMH_BAUDRATE`.
const SUMH_BAUDRATE: u32 = 115_200;

/// C: `SUMH_MAX_CHANNEL_COUNT`.
const SUMH_MAX_CHANNEL_COUNT: usize = 8;

/// C: `SUMH_FRAME_SIZE`.
const SUMH_FRAME_SIZE: usize = 21;

/// C: `SUMH_FRAME_SIZE - 1`.
const SUMH_LAST_POSITION: u8 = (SUMH_FRAME_SIZE - 1) as u8;

/// C: `SUMH_FRAME_SIZE - 2`.
const SUMH_ZERO_POSITION: usize = SUMH_FRAME_SIZE - 2;

/// Zeitgrenze in µs (`sumh.c:74`), mit `u32` gerechnet.
const TIME_LIMIT_US: u32 = 5000;

pub struct Sumh {
    /// C: `sumhFrameDone`.
    frame_done: bool,
    /// C: `sumhFrame[SUMH_FRAME_SIZE]`.
    frame: [u8; SUMH_FRAME_SIZE],
    /// C: `sumhChannels[SUMH_MAX_CHANNEL_COUNT]`.
    channels: [u32; SUMH_MAX_CHANNEL_COUNT],
    /// C: `sumhTimeLast` (statisch in `sumhDataReceive`).
    time_last: u32,
    /// C: `sumhFramePosition` (statisch in `sumhDataReceive`).
    frame_position: u8,
}

impl Sumh {
    /// C: `SUMH_MAX_CHANNEL_COUNT`.
    pub const CHANNELS: usize = SUMH_MAX_CHANNEL_COUNT;

    /// C: `sumhInit` (`sumh.c:121`): alle statischen Werte sind 0.
    pub fn new(_cfg: &RxConfig) -> Self {
        Self {
            frame_done: false,
            frame: [0; SUMH_FRAME_SIZE],
            channels: [0; SUMH_MAX_CHANNEL_COUNT],
            time_last: 0,
            frame_position: 0,
        }
    }

    /// C: `sumhInit` (`sumh.c:121`): `SUMH_BAUDRATE`, `MODE_RX`
    /// (die Leitung ist im Orakel nicht geteilt), `SERIAL_INVERTED`
    /// nach `serialrx_inverted`. `SERIAL_BIDIR` wird hier nicht
    /// gesetzt.
    pub fn settings(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: SUMH_BAUDRATE,
            tx: false,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: false,
            push_pull: false,
        }
    }

    /// C: `sumhDataReceive` (`sumh.c:63`). Pausen: `micros()` ist
    /// hier `now_us`; die Zeitdifferenz läuft mit `u32`
    /// (`wrapping_sub`). Nach dem letzten Byte bleibt die
    /// Position stehen, bis eine Lücke über 5000 µs kommt.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        let interval = now_us.wrapping_sub(self.time_last);
        self.time_last = now_us;
        if interval > TIME_LIMIT_US {
            self.frame_position = 0;
        }

        if let Some(slot) = self.frame.get_mut(self.frame_position as usize) {
            *slot = b;
        }
        if self.frame_position == SUMH_LAST_POSITION {
            // FIXME at this point the value of 'c' is unused and un tested, what should it be, is it important?
            self.frame_done = true;
        } else {
            self.frame_position = self.frame_position.wrapping_add(1);
        }
    }

    /// C: `sumhFrameStatus` (`sumh.c:87`). Die Rahmenzeit wird
    /// nie gesetzt. Negative Werte der Rechnung sind in C nicht
    /// definiert; hier sättigt `as u32` auf 0. `now_us` wird im
    /// Original nicht benutzt; der Bericht bleibt unverändert.
    pub fn status(&mut self, _now_us: u32, _link: &mut LinkReport) -> u8 {
        if !self.frame_done {
            return status::PENDING;
        }

        self.frame_done = false;

        if !(*self.frame.first().unwrap_or(&0) == 0xA8
            && *self.frame.get(SUMH_ZERO_POSITION).unwrap_or(&0) == 0)
        {
            return status::PENDING;
        }

        for channel_index in 0..SUMH_MAX_CHANNEL_COUNT {
            let high = *self.frame.get((channel_index << 1) + 3).unwrap_or(&0);
            let low = *self.frame.get((channel_index << 1) + 4).unwrap_or(&0);
            let value = (((high as u32) << 8) + low as u32) as f32 / 6.4 - 375.0;
            if let Some(slot) = self.channels.get_mut(channel_index) {
                *slot = value as u32;
            }
        }
        status::COMPLETE
    }

    /// C: `sumhReadRawRC` (`sumh.c:110`). Kanäle ausserhalb der
    /// Kanäle geben 0.0 und lösen nie einen Panic aus.
    pub fn raw(&self, ch: usize) -> f32 {
        match self.channels.get(ch) {
            Some(&value) => value as f32,
            None => 0.0,
        }
    }

    /// C: `rxRuntimeState->lastRcFrameTimeUs` wird von SUMH nie
    /// gesetzt (immer 0).
    pub fn frame_time_us(&self) -> u32 {
        0
    }
}
