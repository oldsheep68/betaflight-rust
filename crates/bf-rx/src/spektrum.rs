// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/spektrum.c, src/main/io/spektrum_rssi.c
//! Spektrum-Empfänger (DSM2, DSMX, SRXL).
//!
//! C: src/main/rx/spektrum.c, src/main/rx/spektrum.h,
//! src/main/io/spektrum_rssi.c, src/main/io/spektrum_rssi.h,
//! src/main/io/spektrum_vtx_control.h.
//! Rahmen: 16 Byte ohne Sync- und Prüfbyte; 7 Slots zu je 2 Byte ab
//! Offset 3, in jedem Slot die Kanalnummer (obere Bits) und einen
//! 11-Bit- (2048) oder 10-Bit-Wert (1024). Die ersten zwei Byte
//! tragen Fade-Zähler und Systemtyp für die virtuelle RSSI.
//! Rückkanal und Videosteuerung sind umgesetzt: `enable_telemetry`
//! setzt `srxlEnabled` wie `spektrumInit` im Build mit
//! `USE_TELEMETRY_SRXL` (Oracle: `Fc::full`, Telemetrie-Feature an,
//! eigener Port), `write_telemetry` und `process` bilden
//! `srxlRxWriteTelemetryData` und `spektrumProcessFrame` ab, und ein
//! erkanntes Steuerwort meldet `take_vtx_control` einmal wie
//! `spektrumHandleVtxControl` (`vtxControl_ipc`). Ohne
//! `enable_telemetry` bleibt alles wie im Build ohne
//! `USE_TELEMETRY_SRXL`: keine Telemetrie-Anfrage, nie
//! `PROCESSING_REQUIRED`, echte dBm-RSSI aus.

use bf_config::gen_pg::RxConfig;

use crate::frame::{status, LinkReport, SerialSettings};

/// C: `SPEKTRUM_MAX_SUPPORTED_CHANNEL_COUNT`.
pub const MAX_SUPPORTED_CHANNEL_COUNT: usize = 12;

/// C: `SPEK_FRAME_SIZE`.
const FRAME_SIZE: usize = 16;

/// C: `SPEKTRUM_NEEDED_FRAME_INTERVAL`.
const NEEDED_FRAME_INTERVAL: i32 = 5000;

/// C: `SPEKTRUM_BAUDRATE`.
const BAUDRATE: u32 = 115_200;

/// C: `SERIALRX_SPEKTRUM2048`.
const PROVIDER_2048: u8 = 1;

/// C: `SERIALRX_SRXL`.
const PROVIDER_SRXL: u8 = 10;

/// C: `SERIALRX_SPEKTRUM1024`.
const PROVIDER_1024: u8 = 15;

/// C: `SPEKTRUM_DSM2_22`.
const DSM2_22: u8 = 0x01;

/// C: `SPEKTRUM_DSM2_11`.
const DSM2_11: u8 = 0x12;

/// C: `SPEKTRUM_DSMX_22`.
const DSMX_22: u8 = 0xa2;

/// C: `SPEKTRUM_DSMX_11`.
const DSMX_11: u8 = 0xb2;

/// C: `SPEKTRUM_RSSI_MAX`.
const RSSI_MAX: i8 = -42;

/// C: `SPEKTRUM_RSSI_MIN`.
const RSSI_MIN: i8 = -92;

/// C: `SPEKTRUM_RSSI_FADE_LIMIT`.
const RSSI_FADE_LIMIT: i8 = -100;

/// C: `SPEKTRUM_MAX_FADE_PER_SEC`.
const MAX_FADE_PER_SEC: i32 = 40;

/// C: `SPEKTRUM_FADE_REPORTS_PER_SEC`.
const FADE_REPORTS_PER_SEC: u32 = 2;

/// C: `SPEKTRUM_RSSI_LINK_LOSS_FADES`.
const LINK_LOSS_FADES: u8 = 5;

/// C: `SPEKTRUM_VTX_CONTROL_FRAME_MASK`.
const VTX_CONTROL_FRAME_MASK: u32 = 0xf000_f000;

/// C: `SPEKTRUM_VTX_CONTROL_FRAME`.
const VTX_CONTROL_FRAME: u32 = 0xe000_e000;

/// C: `SPEKTRUM_VTX_CONTROL_SIZE`.
const VTX_CONTROL_SIZE: usize = 4;

/// C: `SRXL_FRAME_OVERHEAD` (`rx/spektrum.h`).
const SRXL_FRAME_OVERHEAD: usize = 5;

/// C: `SRXL_FRAME_SIZE_MAX` (`rx/spektrum.h`): Grösse von `telemetryBuf`.
const TELEMETRY_BUF_SIZE: usize = FRAME_SIZE + SRXL_FRAME_OVERHEAD;

/// C: `SPEKTRUM_TELEMETRY_FRAME_DELAY_US` (`rx/spektrum.c:57`): Abstand
/// zwischen empfangenem RC-Rahmen und gesendem Telemetrierahmen.
const TELEMETRY_FRAME_DELAY_US: i32 = 1000;

/// C: `cmpTimeUs` (`common/time.h`).
fn cmp_time_us(current: u32, start: u32) -> i32 {
    current.wrapping_sub(start) as i32
}

/// C: `map` (`io/spektrum_rssi.c`): lineare Interpolation in
/// `int32_t`-Arithmetik, Division wie in C (Abschneiden zum Nullpunkt).
/// Öffentlich wie `dbm2range`, damit der Integrationstest die Funktion
/// gegen das statische C-`map` prüfen kann (im Unit-Test-Modul ist
/// `unsafe` durch `#![forbid(unsafe_code)]` verboten).
pub fn map(x: i32, in_min: i32, in_max: i32, out_min: i32, out_max: i32) -> i32 {
    (x - in_min) * (out_max - out_min) / (in_max - in_min) + out_min
}

/// C: `constrain` (`common/maths.h`).
fn constrain(amt: i32, low: i32, high: i32) -> i32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: `dBm2range` (`io/spektrum_rssi.c`): dBm in Prozent, mit
/// Interpolation zwischen den Tabellenpunkten. Öffentlich wie die
/// Hilfsfunktionen in `sbus.rs`, damit der Integrationstest jeden
/// Tabellenwert samt Nachbarwerten gegen das statische C-`dBm2range`
/// prüfen kann.
pub fn dbm2range(d_bm: i8) -> i8 {
    const TABLE: [(i8, u8); 13] = [
        (RSSI_MAX, 101),
        (-49, 100),
        (-56, 98),
        (-61, 95),
        (-66, 89),
        (-69, 83),
        (-71, 78),
        (-73, 72),
        (-74, 69),
        (-75, 66),
        (-76, 63),
        (-77, 60),
        (RSSI_MIN, 0),
    ];
    let mut retval: i32 = TABLE[0].1 as i32;
    let d_bm = constrain(d_bm as i32, RSSI_MIN as i32, RSSI_MAX as i32) as i8;
    for i in 1..TABLE.len() {
        if d_bm >= TABLE[i].0 {
            retval = map(
                d_bm as i32,
                TABLE[i - 1].0 as i32,
                TABLE[i].0 as i32,
                TABLE[i - 1].1 as i32,
                TABLE[i].1 as i32,
            );
            break;
        }
    }
    constrain(retval, 0, 100) as i8
}

pub struct Spektrum {
    /// C: `spek_chan_shift`.
    chan_shift: u8,
    /// C: `spek_chan_mask`.
    chan_mask: u8,
    /// C: `spekHiRes`.
    hi_res: bool,
    /// C: `resolution`.
    resolution: i32,
    /// C: `rxRuntimeState->channelCount`.
    channel_count: usize,
    /// C: `spekFrame`.
    frame: [u8; FRAME_SIZE],
    /// C: `spekFramePosition`.
    frame_position: usize,
    /// C: `spekTimeLast`.
    time_last: u32,
    /// C: `rcFrameComplete`.
    rc_frame_complete: bool,
    /// C: `spekChannelData`.
    channel_data: [u32; MAX_SUPPORTED_CHANNEL_COUNT],
    /// C: `rxRuntimeState->lastRcFrameTimeUs`.
    last_rc_frame_time_us: u32,
    /// C: `rssi_channel` (0 = aus; in der Konfiguration 1-basiert).
    rssi_channel: u8,
    /// C: `srxlEnabled` (durch `enable_telemetry` gesetzt, wie `spektrumInit`
    /// im Build mit `USE_TELEMETRY_SRXL`; steuert echte dBm-RSSI und
    /// Telemetrie-Anfrage).
    srxl_enabled: bool,
    /// C: `telemetryFrameRequestedUs` (static in `spektrumFrameStatus`;
    /// 0 = keine Anfrage).
    telemetry_frame_requested_us: u32,
    /// C: `telemetryBuf` (`USE_TELEMETRY_SRXL`).
    telemetry_buf: [u8; TELEMETRY_BUF_SIZE],
    /// C: `telemetryBufLen`.
    telemetry_buf_len: usize,
    /// C: `vtxControl_ipc` (`io/spektrum_vtx_control.c:144`), bis
    /// `take_vtx_control` abholt; ein neues Wort ersetzt ein altes.
    vtx_control: Option<u32>,
    /// C: `spek_last_rssi` (`io/spektrum_rssi.c`).
    last_rssi: i8,
    /// C: `spek_fade_count` (`io/spektrum_rssi.c`).
    fade_count: u8,
    /// C: `spektrumSatInternal` (`io/spektrum_rssi.c`).
    sat_internal: bool,
    /// C: `spek_fade_last_sec` (`io/spektrum_rssi.c`).
    fade_last_sec: u32,
    /// C: `spek_fade_last_sec_count` (`io/spektrum_rssi.c`).
    fade_last_sec_count: u16,
}

impl Spektrum {
    /// C: `SPEKTRUM_2048_CHANNEL_COUNT` (auch SRXL).
    pub const CHANNELS: usize = 12;

    /// C: `spektrumInit` (ohne Bind, Port und Telemetrie): 2048 und
    /// SRXL (Fallthrough) mit 11 Bit, 12 Kanälen; 1024 mit 10 Bit,
    /// 7 Kanälen. `rssi_channel` aus der Konfiguration minus 1
    /// (Überlauf bei 0), mindestens Kanalzahl heisst aus (`0`).
    pub fn new(cfg: &RxConfig, provider: u8) -> Self {
        let (chan_shift, chan_mask, hi_res, resolution, channel_count) = match provider {
            PROVIDER_2048 | PROVIDER_SRXL => (3, 0x07, true, 2048, 12),
            PROVIDER_1024 => (2, 0x03, false, 1024, 7),
            // C: `default: break` — die statischen Werte bleiben unverändert
            // (frischer Zustand: 0). Der Zweig ist im Oracle nicht
            // erreichbar: `serialRxInit` ruft `spektrumInit` nur für
            // 1/10/15 auf.
            _ => (0, 0, false, 0, 0),
        };
        let mut rssi_channel = cfg.rssi_channel.wrapping_sub(1);
        if rssi_channel as usize >= channel_count {
            rssi_channel = 0;
        }
        Self {
            chan_shift,
            chan_mask,
            hi_res,
            resolution,
            channel_count,
            frame: [0; FRAME_SIZE],
            frame_position: 0,
            time_last: 0,
            rc_frame_complete: false,
            channel_data: [0; MAX_SUPPORTED_CHANNEL_COUNT],
            last_rc_frame_time_us: 0,
            rssi_channel,
            srxl_enabled: false,
            telemetry_frame_requested_us: 0,
            telemetry_buf: [0; TELEMETRY_BUF_SIZE],
            telemetry_buf_len: 0,
            vtx_control: None,
            last_rssi: RSSI_MAX,
            fade_count: 0,
            sat_internal: true,
            fade_last_sec: 0,
            fade_last_sec_count: 0,
        }
    }

    /// C: `rxRuntimeState->channelCount`.
    pub fn channel_count(&self) -> usize {
        self.channel_count
    }

    /// C: `spektrumInit`: `SPEKTRUM_BAUDRATE`, `MODE_RX`
    /// (`portShared || srxlEnabled` ist hier `false`), `SERIAL_INVERTED`
    /// nach `serialrx_inverted`, `SERIAL_BIDIR` nach `halfDuplex`.
    /// Mit Rückkanal siehe [`Spektrum::settings_with_telemetry`].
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

    /// Wie [`Spektrum::settings`], mit Rückkanal: `MODE_RXTX` und
    /// `SERIAL_BIDIR` stehen, weil `srxlEnabled` gesetzt ist.
    /// C: `spektrumInit` (`rx/spektrum.c:391`, `srxlEnabled` nach
    /// `rx/spektrum.c:364`).
    pub fn settings_with_telemetry(cfg: &RxConfig) -> SerialSettings {
        SerialSettings {
            baud: BAUDRATE,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted: cfg.serialrx_inverted != 0,
            half_duplex: true,
            push_pull: false,
        }
    }

    /// Rückkanal einschalten. Nur für SERIALRX_SRXL mit eingeschalteter
    /// Telemetrie an einem eigenen Port.
    /// C: `srxlEnabled` (`rx/spektrum.c:364`).
    pub fn enable_telemetry(&mut self) {
        self.srxl_enabled = true;
    }

    /// C: `spektrumDataReceive`: `microsISR()` ist hier `now_us`.
    /// Nach einer Pause von mehr als `SPEKTRUM_NEEDED_FRAME_INTERVAL`
    /// beginnt der Rahmen wieder bei Position 0; beim 16. Byte wird
    /// `lastRcFrameTimeUs` gesetzt und der Rahmen als fertig markiert.
    /// Bytes nach einem fertigen Rahmen bleiben stehen, bis eine Pause
    /// den Zähler zurücksetzt.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        let interval = cmp_time_us(now_us, self.time_last);
        self.time_last = now_us;
        if interval > NEEDED_FRAME_INTERVAL {
            self.frame_position = 0;
        }
        if self.frame_position < FRAME_SIZE {
            if let Some(slot) = self.frame.get_mut(self.frame_position) {
                *slot = b;
            }
            self.frame_position += 1;
            if self.frame_position < FRAME_SIZE {
                self.rc_frame_complete = false;
            } else {
                self.last_rc_frame_time_us = now_us;
                self.rc_frame_complete = true;
            }
        }
    }

    /// C: `spektrumHandleRSSI` (`io/spektrum_rssi.c`): schreibt nur,
    /// wenn `rssi_channel` passt (nicht 0). Mit `srxl_enabled` (durch
    /// `enable_telemetry`) gilt die echte dBm-RSSI aus Byte 0, sonst
    /// die virtuelle RSSI aus den Fade-Zählern. `micros()` ist hier
    /// `now_us` (Zeitpunkt des `status`-Aufrufs).
    fn handle_rssi(&mut self, now_us: u32) {
        if self.srxl_enabled {
            // C: echte RSSI in dBm, nur von SRXL-Telemetrie-Empfängern.
            let mut rssi = self.frame[0] as i8;
            if rssi <= RSSI_FADE_LIMIT {
                // Ab -100 dBm zählt der Rahmen als Aussetzer; unter
                // LINK_LOSS_FADES wird der letzte gute Wert behalten,
                // danach gilt Linkverlust und das Minimum.
                self.fade_count = self.fade_count.wrapping_add(1);
                if self.fade_count < LINK_LOSS_FADES {
                    rssi = self.last_rssi;
                } else {
                    rssi = RSSI_MIN;
                }
            } else {
                self.fade_count = 0;
            }
            if self.rssi_channel != 0 {
                let value = map(dbm2range(rssi) as i32, 0, 100, 0, self.resolution) as u16;
                if let Some(slot) = self.channel_data.get_mut(self.rssi_channel as usize) {
                    *slot = value as u32;
                }
            }
            self.last_rssi = rssi;
            return;
        }

        // C: virtuelle RSSI aus den Fade-Zählern.
        let current_secs = now_us / 1000 / (1000 / FADE_REPORTS_PER_SEC);
        let fade;
        if self.sat_internal {
            // Interner Satellit (Bind 3, 5, 7, 9): Fade nur in Byte 0.
            fade = self.frame[0] as u16;
            let system = self.frame[1];
            // C prüft mit `|` statt `||`; die Wahrheitswerte sind gleich.
            // Der umschaltende Rahmen benutzt noch die interne Formel.
            if !(system == DSM2_22 || system == DSM2_11 || system == DSMX_22 || system == DSMX_11) {
                self.sat_internal = false;
            }
        } else {
            // Externer Satellit (Bind 4, 6, 8, 10): Fade als 16-Bit-Wert.
            fade = ((self.frame[0] as u16) << 8) + self.frame[1] as u16;
        }
        if self.fade_last_sec == 0 {
            // Erster Rahmen (Sentinel 0, siehe C).
            self.fade_last_sec_count = fade;
            self.fade_last_sec = current_secs;
        } else if self.fade_last_sec != current_secs {
            // Bei mehr als einer Sekunde Differenz wird die Rechnung
            // verworfen (vermutlich voller Signalverlust).
            if current_secs.wrapping_sub(self.fade_last_sec) == 1 && self.rssi_channel != 0 {
                let value = map(
                    fade as i32 - self.fade_last_sec_count as i32,
                    MAX_FADE_PER_SEC / FADE_REPORTS_PER_SEC as i32,
                    0,
                    0,
                    self.resolution,
                ) as u16;
                if let Some(slot) = self.channel_data.get_mut(self.rssi_channel as usize) {
                    *slot = value as u32;
                }
            }
            self.fade_last_sec_count = fade;
            self.fade_last_sec = current_secs;
        }
    }

    /// C: `spektrumFrameStatus` (`rx/spektrum.c:107`): bei einem fertigen
    /// Rahmen zuerst `spektrumHandleRSSI`, dann Kanaldaten; ein erkanntes
    /// VTX-Steuerwort (Kanaldaten 4 Byte kürzer) meldet
    /// [`Spektrum::take_vtx_control`]. Mit `srxl_enabled` merkt sich ein
    /// Rahmen ohne 0x80 in Byte 2 die Anfrage-Zeit; liegt Telemetrie
    /// bereit und sind `SPEKTRUM_TELEMETRY_FRAME_DELAY_US` verstrichen,
    /// fällt PENDING weg und PROCESSING_REQUIRED kommt dazu — auch in
    /// Aufrufen ohne neuen Rahmen. Der Bericht bleibt unverändert (RSSI
    /// läuft über den Kanal, nicht über `LinkReport`).
    pub fn status(&mut self, now_us: u32, _link: &mut LinkReport) -> u8 {
        let mut result = status::PENDING;
        if self.rc_frame_complete {
            self.rc_frame_complete = false;

            self.handle_rssi(now_us);

            // C: `spekFrame[SPEKTRUM_VTX_CONTROL_1..4]` = die letzten 4 Byte.
            let vtx_control = ((self.frame[FRAME_SIZE - 4] as u32) << 24)
                | ((self.frame[FRAME_SIZE - 3] as u32) << 16)
                | ((self.frame[FRAME_SIZE - 2] as u32) << 8)
                | self.frame[FRAME_SIZE - 1] as u32;
            let rc_data_size = if (vtx_control & VTX_CONTROL_FRAME_MASK) == VTX_CONTROL_FRAME
                && (self.frame[2] & 0x80) == 0
            {
                // C: `spektrumHandleVtxControl` (`rx/spektrum.c:137`).
                self.vtx_control = Some(vtx_control);
                FRAME_SIZE - VTX_CONTROL_SIZE
            } else {
                FRAME_SIZE
            };

            let mut b = 3;
            while b < rc_data_size {
                let channel = 0x0F & (self.frame[b - 1] >> self.chan_shift);
                if (channel as usize) < self.channel_count
                    && (channel as usize) < MAX_SUPPORTED_CHANNEL_COUNT
                    && (self.rssi_channel == 0 || channel != self.rssi_channel)
                {
                    if let Some(slot) = self.channel_data.get_mut(channel as usize) {
                        *slot = (((self.frame[b - 1] & self.chan_mask) as u32) << 8)
                            + self.frame[b] as u32;
                    }
                }
                b += 2;
            }

            // C: `rx/spektrum.c:155`: Anfrage nur mit Rückkanal und ohne
            // 0x80 in Byte 2; der Zeitstempel 0 heisst "keine Anfrage".
            if self.srxl_enabled && (self.frame[2] & 0x80) == 0 {
                self.telemetry_frame_requested_us = now_us;
            }
            result = status::COMPLETE;
        }

        // C: `rx/spektrum.c:163`: bereit liegende Telemetrie nach der
        // Wartezeit zum Senden freigeben.
        if self.telemetry_buf_len != 0
            && self.telemetry_frame_requested_us != 0
            && cmp_time_us(now_us, self.telemetry_frame_requested_us) >= TELEMETRY_FRAME_DELAY_US
        {
            self.telemetry_frame_requested_us = 0;
            result = (result & !status::PENDING) | status::PROCESSING_REQUIRED;
        }
        result
    }

    /// C: `srxlTelemetryBufferEmpty` (`rx/spektrum.c:325`).
    pub fn telemetry_empty(&self) -> bool {
        self.telemetry_buf_len == 0
    }

    /// Rahmen zum Senden bereitlegen, höchstens 21 Bytes.
    /// C: `srxlRxWriteTelemetryData` (`rx/spektrum.c:334`).
    pub fn write_telemetry(&mut self, frame: &[u8]) {
        let len = frame.len().min(TELEMETRY_BUF_SIZE);
        self.telemetry_buf[..len].copy_from_slice(&frame[..len]);
        self.telemetry_buf_len = len;
    }

    /// Nach PROCESSING_REQUIRED aufrufen; liefert die Länge.
    /// C: `spektrumProcessFrame` (`rx/spektrum.c:312`): schreibt den
    /// Puffer auf den Port und leert ihn.
    pub fn process(&mut self, out: &mut [u8; TELEMETRY_BUF_SIZE]) -> usize {
        if self.telemetry_buf_len == 0 {
            return 0;
        }
        let n = self.telemetry_buf_len;
        out[..n].copy_from_slice(&self.telemetry_buf[..n]);
        self.telemetry_buf_len = 0;
        n
    }

    /// Steuerwort für den Videosender, einmal gemeldet.
    /// C: `spektrumHandleVtxControl` (`io/spektrum_vtx_control.c:147`).
    pub fn take_vtx_control(&mut self) -> Option<u32> {
        self.vtx_control.take()
    }

    /// C: `spektrumReadRawRC`: 2048-Modus `0.5f * Wert + 988`,
    /// 1024-Modus `Wert + 988`; ausserhalb der Kanäle `0`.
    pub fn raw(&self, ch: usize) -> f32 {
        if ch >= self.channel_count {
            return 0.0;
        }
        let Some(value) = self.channel_data.get(ch) else {
            return 0.0;
        };
        if self.hi_res {
            0.5 * (*value as f32) + 988.0
        } else {
            *value as f32 + 988.0
        }
    }

    /// C: `rxRuntimeState->lastRcFrameTimeUs` (vom letzten Byte eines
    /// fertigen Rahmens; 0 = unbekannt).
    pub fn frame_time_us(&self) -> u32 {
        self.last_rc_frame_time_us
    }
}

#[cfg(test)]
mod tests {
    //! Tests gegen den C-Code im Build ohne `USE_TELEMETRY_SRXL`
    //! (`CReceiver::new`), in dem die Statics auf C-Seite von Hand
    //! gesetzt werden: der echte RSSI-Zweig (`srxl_enabled`, hier über
    //! das Feld statt über `enable_telemetry`) und die VTX-Erkennung
    //! (mit den echten Shifts führen die VTX-Bytes zu Kanalnummern
    //! >= channelCount und sind über `raw` nicht beobachtbar).
    use super::*;
    use bf_oracle_fc::flight::{test_config, CReceiver};

    /// Ein Byte in beide Decoder, danach Status, alle Kanäle und
    /// Rahmenzeit vergleichen.
    fn feed_byte(rx: &mut Spektrum, c: &CReceiver, link: &mut LinkReport, now: u32, b: u8) -> u8 {
        rx.byte(now, b);
        c.byte(u64::from(now), b);
        let rust_status = rx.status(now, link);
        let c_status = c.status();
        assert_eq!(rust_status, c_status, "Status nach Byte {b:#x} bei {now}");
        for ch in 0..Spektrum::CHANNELS {
            assert_eq!(
                rx.raw(ch).to_bits(),
                c.raw(ch as u8).to_bits(),
                "Kanal {ch} nach Byte {b:#x} bei {now}"
            );
        }
        assert_eq!(
            rx.frame_time_us(),
            c.frame_time(),
            "Rahmenzeit nach Byte {b:#x} bei {now}"
        );
        rust_status
    }

    /// Ein ganzer Rahmen mit `step` µs Abstand; liefert die Zeit des
    /// letzten Bytes. Der Rahmen muss fertig werden.
    fn feed_frame(
        rx: &mut Spektrum,
        c: &CReceiver,
        link: &mut LinkReport,
        start: u32,
        frame: &[u8; FRAME_SIZE],
        step: u32,
    ) -> u32 {
        let mut last = status::PENDING;
        for (i, b) in frame.iter().enumerate() {
            last = feed_byte(rx, c, link, start + i as u32 * step, *b);
        }
        assert_eq!(last, status::COMPLETE, "Rahmen ab {start} nicht fertig");
        start + (FRAME_SIZE as u32 - 1) * step
    }

    /// Paar mit aktivierter echter RSSI: Rust über das Feld
    /// (über die öffentliche Schnittstelle nicht erreichbar), C über
    /// das globale `srxlEnabled`. `rssi_channel_cfg` ist 1-basiert wie
    /// in der Konfiguration.
    fn srxl_pair(rssi_channel_cfg: u8) -> (Spektrum, CReceiver, LinkReport) {
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().rssi_channel = rssi_channel_cfg;
        let mut rx = Spektrum::new(cfg.get::<RxConfig>(), PROVIDER_2048);
        rx.srxl_enabled = true;
        let c = CReceiver::new(PROVIDER_2048, |cfg| {
            cfg.get_mut::<RxConfig>().rssi_channel = rssi_channel_cfg;
        });
        c.fc.write("srxlEnabled", true);
        (rx, c, LinkReport::default())
    }

    /// Rahmen mit freiem Byte 0 (dBm bzw. Fade) und Systemtyp; die
    /// Slots schreiben Kanal 0 mit Wert 0 (unauffällig).
    fn frame_with_first(b0: u8) -> [u8; FRAME_SIZE] {
        let mut frame = [0u8; FRAME_SIZE];
        frame[0] = b0;
        frame[1] = DSMX_22;
        frame
    }

    #[test]
    fn real_rssi_dbm_sweep_matches_c() {
        // Jeder mögliche Wert von Byte 0 (als int8_t dBm) in einem
        // Rahmen; beide Seiten laufen mit identischer Historie,
        // verglichen wird nach jedem Byte. Deckt die ganze dBm-Tabelle
        // samt Nachbarwerten, die Fade-Grenze und den Linkverlust ab.
        let (mut rx, c, mut link) = srxl_pair(3); // rssi_channel = Index 2
        let mut now = 1_000_000u32;
        let (mut seen_good, mut seen_fade, mut seen_link_loss) = (false, false, false);
        let mut distinct = std::collections::BTreeSet::new();
        for v in 0..=255u8 {
            let frame = frame_with_first(v);
            now = feed_frame(&mut rx, &c, &mut link, now, &frame, 120).wrapping_add(7000);
            distinct.insert(rx.raw(2).to_bits());
            if rx.channel_data[2] != 0 {
                seen_good = true;
            }
            if rx.fade_count > 0 {
                seen_fade = true;
            }
            if seen_good && rx.fade_count >= LINK_LOSS_FADES && rx.channel_data[2] == 0 {
                seen_link_loss = true;
            }
        }
        assert!(seen_good, "kein guter dBm-Wert geschrieben");
        assert!(seen_fade, "kein Fade gezählt");
        assert!(
            seen_link_loss,
            "kein Linkverlust nach {LINK_LOSS_FADES} Fades"
        );
        assert!(distinct.len() > 8, "zu wenige verschiedene RSSI-Werte");
    }

    #[test]
    fn real_rssi_fade_boundary_and_link_loss_matches_c() {
        // Fade-Grenze inklusiv (-100 zählt, -99 nicht), Behalten des
        // letzten guten Werts, Linkverlust ab dem 5. Fade, Reset durch
        // einen guten Rahmen.
        let (mut rx, c, mut link) = srxl_pair(3);
        let mut now = 1_000_000u32;
        // -42 (gut), -99 (gut, über der Grenze), -100/-101 (Fades),
        // -42 (Reset), dann 6 Fades, dann -42 (Reset).
        let sequence = [
            0xD6u8, 0x9D, 0x9C, 0x9B, 0xD6, 0x9C, 0x9C, 0x9C, 0x9C, 0x9C, 0x9C, 0xD6,
        ];
        let (mut seen_retention, mut seen_link_loss, mut seen_reset) = (false, false, false);
        for (i, b0) in sequence.iter().enumerate() {
            let frame = frame_with_first(*b0);
            now = feed_frame(&mut rx, &c, &mut link, now, &frame, 120).wrapping_add(7000);
            if (5..=9).contains(&i) && rx.fade_count >= 1 && rx.fade_count < LINK_LOSS_FADES {
                // Fades 1..4 nach dem guten Rahmen: alter Wert 2048 bleibt.
                assert_eq!(rx.channel_data[2], 2048, "Fade {} behält nicht", i);
                seen_retention = true;
            }
            if rx.fade_count >= LINK_LOSS_FADES && rx.channel_data[2] == 0 {
                seen_link_loss = true;
            }
            if *b0 == 0xD6 && i > 0 && rx.fade_count == 0 {
                seen_reset = true;
            }
        }
        assert!(seen_retention, "kein Behalten des letzten Werts");
        assert!(seen_link_loss, "kein Linkverlust");
        assert!(seen_reset, "kein Reset durch guten Rahmen");
    }

    #[test]
    fn real_rssi_disabled_channel_matches_c() {
        // Konfigurationswert 1 ergibt Index 0, und 0 gilt in C als
        // "aus": der echte RSSI-Zweig schreibt nie. Die Slots
        // schreiben hier Kanal 1, damit Kanal 0 beobachtbar bleibt.
        let (mut rx, c, mut link) = srxl_pair(1);
        let mut now = 1_000_000u32;
        for b0 in [0xD6u8, 0xA5, 0x9C, 0x00, 0xFF] {
            let mut frame = frame_with_first(b0);
            for head in [2usize, 4, 6, 8, 10, 12, 14] {
                frame[head] = 8; // Kanal 1 bei Shift 3
                frame[head + 1] = 0x55;
            }
            now = feed_frame(&mut rx, &c, &mut link, now, &frame, 120).wrapping_add(7000);
            assert_eq!(rx.channel_data[0], 0, "RSSI schrieb trotz aus bei {b0:#x}");
            assert_eq!(rx.channel_data[1], 0x55, "Slot-Wert fehlt bei {b0:#x}");
        }
    }

    #[test]
    fn vtx_control_branch_matches_c() {
        // Mit den echten Shifts (2/3) ergeben die VTX-Bytes 0xE? immer
        // Kanalnummern >= channelCount; die Erkennung ist über `raw`
        // dann nicht beobachtbar. Mit Shift 0 und Maske 0xFF auf
        // BEIDEN Seiten (C: Statics von Hand gesetzt) wird der Zweig
        // beobachtbar und gegen C geprüft.
        let cfg = test_config();
        let mut rx = Spektrum::new(cfg.get::<RxConfig>(), PROVIDER_2048);
        rx.chan_shift = 0;
        rx.chan_mask = 0xFF;
        let c = CReceiver::new(PROVIDER_2048, |_| ());
        c.fc.write("spektrum.c:spek_chan_shift", 0u8);
        c.fc.write("spektrum.c:spek_chan_mask", 0xFFu8);
        let mut link = LinkReport::default();
        let mut now = 1_000_000u32;

        // Slots 1..5 schreiben Kanäle 1..5; Slots 6/7 sind die
        // VTX-Bytes (Kanal 0 bei Shift 0). Byte 15 ist je Variante
        // verschieden, damit ein stehen gebliebener Wert aus der
        // Vorvariante auffällt.
        let base: [u8; FRAME_SIZE] = [
            0, DSMX_22, 1, 0x11, 2, 0x22, 3, 0x33, 4, 0x44, 5, 0x55, 0xE0, 0xAB, 0xE0, 0xCD,
        ];
        let mut recognized = 0;
        let mut full = 0;
        for (byte2, byte12, byte14, byte15, want_recognized) in [
            (1u8, 0xE0u8, 0xE0u8, 0xCDu8, true), // Maske passt, Bit 7 klar
            (0x81, 0xE0, 0xE0, 0xCE, false),     // Bit 7 gesetzt
            (1, 0xD0, 0xE0, 0xCF, false),        // Nibble von Byte 12 falsch
            (1, 0xE0, 0xD0, 0xD0, false),        // Nibble von Byte 14 falsch
        ] {
            let mut frame = base;
            frame[2] = byte2;
            frame[12] = byte12;
            frame[14] = byte14;
            frame[15] = byte15;
            now = feed_frame(&mut rx, &c, &mut link, now, &frame, 120).wrapping_add(7000);
            // Slot 5 (Byte 10/11) muss in allen Varianten geschrieben
            // haben, sonst lief die Schleife nicht.
            assert_eq!(rx.channel_data[5], 0x555, "Kanalschleife nicht gelaufen");
            if want_recognized {
                // Erkannt: die letzten beiden Slots wurden übersprungen.
                assert_eq!(rx.channel_data[0], 0, "VTX-Rahmen nicht erkannt");
                recognized += 1;
            } else {
                // Nicht erkannt: Slot 7 (Byte 14/15) schreibt Kanal 0
                // zuletzt.
                let want = ((byte14 as u32) << 8) | byte15 as u32;
                assert_eq!(rx.channel_data[0], want, "VTX-Erkennung falsch verneint");
                full += 1;
            }
        }
        assert_eq!(recognized, 1);
        assert_eq!(full, 3);
    }

    #[test]
    fn unknown_provider_keeps_zero_state() {
        // C: `spektrumInit` wird von `serialRxInit` nur für die
        // Provider 1/10/15 aufgerufen; sein `default`-Zweig ist im
        // Oracle nicht erreichbar und ein C-Vergleich unmöglich. Der
        // Rust-Zweig bildet "Statics unverändert" auf frischem Zustand
        // (alles 0) ab und ist hier gegen versehentliche Änderungen
        // abgesichert.
        let cfg = test_config();
        for provider in [0u8, 2, 99, 255] {
            let rx = Spektrum::new(cfg.get::<RxConfig>(), provider);
            assert_eq!(rx.channel_count(), 0, "Provider {provider}");
            assert_eq!(rx.chan_shift, 0, "Provider {provider}");
            assert_eq!(rx.chan_mask, 0, "Provider {provider}");
            assert!(!rx.hi_res, "Provider {provider}");
            assert_eq!(rx.resolution, 0, "Provider {provider}");
            assert_eq!(rx.rssi_channel, 0, "Provider {provider}");
            assert!(!rx.srxl_enabled, "Provider {provider}");
            for ch in 0..Spektrum::CHANNELS {
                assert_eq!(
                    rx.raw(ch).to_bits(),
                    0.0f32.to_bits(),
                    "Provider {provider}"
                );
            }
        }
    }
}
