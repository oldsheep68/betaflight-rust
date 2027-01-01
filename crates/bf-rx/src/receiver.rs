// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/rx.c und src/main/rx/msp.c
//! Auswahl des Empfängerprotokolls nach der Konfiguration.
//!
//! C: `rxInit` (`rx.c:321`) wählt anhand der Features den Empfänger
//! (hier: seriell vor MSP, PPM/PWM/SPI/UDP sind nicht portiert),
//! `serialRxInit` (`rx.c:241`) den seriellen Provider aus
//! `serialrx_provider`. Beides bündelt [`Receiver::new`]; die
//! Protokoll-Decoder stehen in den Geschwistermodulen. `None`
//! entspricht den C-Funktionen `nullReadRawRC`/`nullFrameStatus`.

use bf_config::gen_pg::RxConfig;
use bf_flight::shared::feature;

use crate::channels::PPM_RCVR_TIMEOUT;
use crate::crsf::Crsf;
use crate::fport::Fport;
use crate::frame::{status, LinkReport, SerialSettings};
use crate::ghst::Ghst;
use crate::ibus::Ibus;
use crate::sbus::Sbus;
use crate::spektrum::Spektrum;
use crate::srxl2::Srxl2;
use crate::sumd::Sumd;
use crate::sumh::Sumh;
use crate::xbus::Xbus;

/// C: `SERIALRX_SPEKTRUM2048` (`rx/rx.h:61`).
const SERIALRX_SPEKTRUM2048: u8 = 1;
/// C: `SERIALRX_SBUS` (`rx/rx.h:62`).
const SERIALRX_SBUS: u8 = 2;
/// C: `SERIALRX_SUMD` (`rx/rx.h:63`).
const SERIALRX_SUMD: u8 = 3;
/// C: `SERIALRX_SUMH` (`rx/rx.h:64`).
const SERIALRX_SUMH: u8 = 4;
/// C: `SERIALRX_XBUS_MODE_B` (`rx/rx.h:65`).
const SERIALRX_XBUS_MODE_B: u8 = 5;
/// C: `SERIALRX_XBUS_MODE_B_RJ01` (`rx/rx.h:66`).
const SERIALRX_XBUS_MODE_B_RJ01: u8 = 6;
/// C: `SERIALRX_IBUS` (`rx/rx.h:67`).
const SERIALRX_IBUS: u8 = 7;
/// C: `SERIALRX_CRSF` (`rx/rx.h:69`).
const SERIALRX_CRSF: u8 = 9;
/// C: `SERIALRX_SRXL` (`rx/rx.h:70`).
const SERIALRX_SRXL: u8 = 10;
/// C: `SERIALRX_FPORT` (`rx/rx.h:72`).
const SERIALRX_FPORT: u8 = 12;
/// C: `SERIALRX_SRXL2` (`rx/rx.h:73`).
const SERIALRX_SRXL2: u8 = 13;
/// C: `SERIALRX_GHST` (`rx/rx.h:74`).
const SERIALRX_GHST: u8 = 14;
/// C: `SERIALRX_SPEKTRUM1024` (`rx/rx.h:75`).
const SERIALRX_SPEKTRUM1024: u8 = 15;

/// C: `SERIAL_PORT_NONE` (`io/serial.h:86`).
const SERIAL_PORT_NONE: i8 = -1;

/// C: `MAX_SUPPORTED_RC_CHANNEL_COUNT` (`rx/rx.h:81`).
const MAX_SUPPORTED_RC_CHANNEL_COUNT: usize = 18;

/// C: `msp.c`: MSP-Empfänger (`rxMspInit`, `rxMspFrameReceive`,
/// `rxMspFrameStatus`, `rxMspReadRawRC`). Rahmen kommen nicht über
/// die serielle Schnittstelle, sondern über den MSP-Befehl
/// `MSP_SET_RAW_RC` (`msp/msp.c:3100`); [`MspRx::frame`] ist dessen
/// Aufruf. Nicht portiert ist der Override-Pfad
/// (`rxMspOverrideFrameStatus`, `rxMspIsRcChannelFresh`).
pub struct MspRx {
    /// C: `mspFrame` (`msp.c:36`).
    frame: [u16; MAX_SUPPORTED_RC_CHANNEL_COUNT],
    /// C: `rxMspFrameDone` (`msp.c:37`).
    frame_done: bool,
    /// C: `rxRuntimeState->lastRcFrameTimeUs` (gesetzt in
    /// `rxMspFrameStatus`).
    last_rc_frame_time_us: u32,
}

impl MspRx {
    /// C: `rxMspInit` (`msp.c:113`): Kanalzahl
    /// `MAX_SUPPORTED_RC_CHANNEL_COUNT`, noch kein Rahmen empfangen.
    fn new() -> Self {
        Self {
            frame: [0; MAX_SUPPORTED_RC_CHANNEL_COUNT],
            frame_done: false,
            last_rc_frame_time_us: 0,
        }
    }

    /// C: `rxMspFrameReceive` (`msp.c:61`): die ersten 18 Werte
    /// übernehmen, fehlende Kanäle auf 0 setzen. Werte über Kanal 18
    /// hinaus werden ignoriert; der MSP-Handler begrenzt die Kanalzahl
    /// auf 18 (`msp/msp.c:3104`), ein längerer Slice wäre in C ein
    /// Pufferüberlauf von `mspFrame`.
    pub fn frame(&mut self, channels_us: &[u16]) {
        for (i, slot) in self.frame.iter_mut().enumerate() {
            *slot = channels_us.get(i).copied().unwrap_or(0);
        }
        self.frame_done = true;
    }

    /// C: `rxMspFrameStatus` (`msp.c:90`): einmal `COMPLETE` je Rahmen,
    /// dabei `lastRcFrameTimeUs = micros()` (`now_us`).
    fn status(&mut self, now_us: u32) -> u8 {
        if !self.frame_done {
            return status::PENDING;
        }
        self.frame_done = false;
        self.last_rc_frame_time_us = now_us;
        status::COMPLETE
    }

    /// C: `rxMspReadRawRC` (`msp.c:52`): Kanalwert in µs. Außerhalb der
    /// 18 Kanäle 0 (C liest dort ohne Grenze, der Aufrufer bleibt unter
    /// `channelCount`).
    fn raw(&self, ch: usize) -> f32 {
        self.frame.get(ch).copied().unwrap_or(0) as f32
    }
}

/// Ein Empfänger nach der Konfiguration. C: `rxRuntimeState` mit den
/// Funktionszeigern `rcReadRawFn`, `rcFrameStatusFn`,
/// `rcProcessFrameFn` aus `rxInit` (`rx.c:321`).
pub enum Receiver {
    /// C: kein Empfänger gewählt oder Provider nicht vorhanden:
    /// `nullReadRawRC` (`rx.c:175`), `nullFrameStatus` (`rx.c:183`),
    /// `nullProcessFrame` (`rx.c:190`), 0 Kanäle.
    None,
    /// C: `SERIALRX_CRSF` → `crsfRxInit`.
    Crsf(Crsf),
    /// C: `SERIALRX_SBUS` → `sbusInit`.
    Sbus(Sbus),
    /// C: `SERIALRX_IBUS` → `ibusInit`.
    Ibus(Ibus),
    /// C: `SERIALRX_SUMD` → `sumdInit`.
    Sumd(Sumd),
    /// C: `SERIALRX_SUMH` → `sumhInit`.
    Sumh(Sumh),
    /// C: `SERIALRX_SPEKTRUM2048`/`SRXL`/`SPEKTRUM1024` → `spektrumInit`.
    Spektrum(Spektrum),
    /// C: `SERIALRX_SRXL2` → `srxl2RxInit`.
    Srxl2(Srxl2),
    /// C: `SERIALRX_GHST` → `ghstRxInit`.
    Ghst(Ghst),
    /// C: `SERIALRX_FPORT` → `fportRxInit`.
    Fport(Fport),
    /// C: `SERIALRX_XBUS_MODE_B`/`XBUS_MODE_B_RJ01` → `xBusInit`.
    Xbus(Xbus),
    /// C: `FEATURE_RX_MSP` → `rxMspInit` (`msp.c:113`).
    Msp(MspRx),
}

impl Receiver {
    /// C: `rxInit` (`rx.c:321`) und `serialRxInit` (`rx.c:241`):
    /// `FEATURE_RX_SERIAL` wählt den seriellen Provider aus
    /// `serialrx_provider`, sonst `FEATURE_RX_MSP` den MSP-Empfänger,
    /// sonst keinen. `rx_uart == SERIAL_PORT_NONE` ergibt `None`
    /// (C: die `…RxInit` brechen vor `openSerialPort` ab, `rxInit`
    /// setzt dann `nullReadRawRC`/`nullFrameStatus`).
    pub fn new(cfg: &RxConfig, features: u32, now_us: u32) -> Self {
        if features & feature::RX_SERIAL != 0 {
            Self::serial(cfg, now_us)
        } else if features & feature::RX_MSP != 0 {
            Receiver::Msp(MspRx::new())
        } else {
            Receiver::None
        }
    }

    /// C: `serialRxInit` (`rx.c:241`): Provider aus der Konfiguration.
    /// 0, 8 (Jeti), 11 (eigene), 16 (MAVLink) und alles andere fallen
    /// in C in den `default`-Zweig und bleiben unenabled.
    fn serial(cfg: &RxConfig, now_us: u32) -> Self {
        if cfg.rx_uart == SERIAL_PORT_NONE {
            return Receiver::None;
        }
        match cfg.serialrx_provider {
            SERIALRX_SPEKTRUM2048 | SERIALRX_SRXL | SERIALRX_SPEKTRUM1024 => {
                Receiver::Spektrum(Spektrum::new(cfg, cfg.serialrx_provider))
            }
            SERIALRX_SBUS => Receiver::Sbus(Sbus::new(cfg)),
            SERIALRX_SUMD => Receiver::Sumd(Sumd::new(cfg)),
            SERIALRX_SUMH => Receiver::Sumh(Sumh::new(cfg)),
            SERIALRX_XBUS_MODE_B | SERIALRX_XBUS_MODE_B_RJ01 => {
                Receiver::Xbus(Xbus::new(cfg, cfg.serialrx_provider))
            }
            SERIALRX_IBUS => Receiver::Ibus(Ibus::new(cfg)),
            SERIALRX_CRSF => Receiver::Crsf(Crsf::new(cfg)),
            SERIALRX_FPORT => Receiver::Fport(Fport::new(cfg)),
            SERIALRX_SRXL2 => Receiver::Srxl2(Srxl2::new(cfg, now_us)),
            SERIALRX_GHST => Receiver::Ghst(Ghst::new(cfg)),
            _ => Receiver::None,
        }
    }

    /// C: die `openSerialPort`-Aufrufe der `…RxInit`-Funktionen:
    /// Schnittstelleneinstellung des konfigurierten seriellen
    /// Providers. `None`: Provider nicht vorhanden (0, 8, 11, 16,
    /// andere) oder kein UART (`rx_uart == SERIAL_PORT_NONE`); dann
    /// öffnet C keinen Port.
    pub fn settings(cfg: &RxConfig) -> Option<SerialSettings> {
        if cfg.rx_uart == SERIAL_PORT_NONE {
            return None;
        }
        match cfg.serialrx_provider {
            SERIALRX_SPEKTRUM2048 | SERIALRX_SRXL | SERIALRX_SPEKTRUM1024 => {
                Some(Spektrum::settings(cfg))
            }
            SERIALRX_SBUS => Some(Sbus::settings(cfg)),
            SERIALRX_SUMD => Some(Sumd::settings(cfg)),
            SERIALRX_SUMH => Some(Sumh::settings(cfg)),
            SERIALRX_XBUS_MODE_B | SERIALRX_XBUS_MODE_B_RJ01 => Some(Xbus::settings(cfg)),
            SERIALRX_IBUS => Some(Ibus::settings(cfg)),
            SERIALRX_CRSF => Some(Crsf::settings(cfg)),
            SERIALRX_FPORT => Some(Fport::settings(cfg)),
            SERIALRX_SRXL2 => Some(Srxl2::settings(cfg)),
            SERIALRX_GHST => Some(Ghst::settings(cfg)),
            _ => None,
        }
    }

    /// C: `rxRuntimeState.channelCount`.
    pub fn channel_count(&self) -> usize {
        match self {
            Receiver::None => 0,
            Receiver::Crsf(_) => Crsf::CHANNELS,
            Receiver::Sbus(_) => Sbus::CHANNELS,
            Receiver::Ibus(_) => Ibus::CHANNELS,
            Receiver::Sumd(_) => Sumd::CHANNELS,
            Receiver::Sumh(_) => Sumh::CHANNELS,
            Receiver::Spektrum(s) => s.channel_count(),
            Receiver::Srxl2(_) => Srxl2::CHANNELS,
            Receiver::Ghst(_) => Ghst::CHANNELS,
            Receiver::Fport(_) => Fport::CHANNELS,
            Receiver::Xbus(_) => Xbus::CHANNELS,
            Receiver::Msp(_) => MAX_SUPPORTED_RC_CHANNEL_COUNT,
        }
    }

    /// C: Aufruf aus dem Empfangsinterrupt (`…DataReceive`); bei
    /// `None` und MSP (C: kein `openSerialPort`) ohne Wirkung.
    pub fn byte(&mut self, now_us: u32, b: u8) {
        match self {
            Receiver::None => {}
            Receiver::Crsf(s) => s.byte(now_us, b),
            Receiver::Sbus(s) => s.byte(now_us, b),
            Receiver::Ibus(s) => s.byte(now_us, b),
            Receiver::Sumd(s) => s.byte(now_us, b),
            Receiver::Sumh(s) => s.byte(now_us, b),
            Receiver::Spektrum(s) => s.byte(now_us, b),
            Receiver::Srxl2(s) => s.byte(now_us, b),
            Receiver::Ghst(s) => s.byte(now_us, b),
            Receiver::Fport(s) => s.byte(now_us, b),
            Receiver::Xbus(s) => s.byte(now_us, b),
            Receiver::Msp(_) => {}
        }
    }

    /// C: `srxl2Idle` (`srxl2.c`): nur SRXL2 hat einen
    /// Leerlauf-Handler, alle anderen ohne Wirkung.
    pub fn idle(&mut self, now_us: u32) {
        match self {
            Receiver::None => {}
            Receiver::Crsf(_) => {}
            Receiver::Sbus(_) => {}
            Receiver::Ibus(_) => {}
            Receiver::Sumd(_) => {}
            Receiver::Sumh(_) => {}
            Receiver::Spektrum(_) => {}
            Receiver::Srxl2(s) => s.idle(now_us),
            Receiver::Ghst(_) => {}
            Receiver::Fport(_) => {}
            Receiver::Xbus(_) => {}
            Receiver::Msp(_) => {}
        }
    }

    /// C: `rcFrameStatusFn` (`rxFrameState_e` als Bits).
    pub fn status(&mut self, now_us: u32, link: &mut LinkReport) -> u8 {
        match self {
            Receiver::None => status::PENDING,
            Receiver::Crsf(s) => s.status(now_us, link),
            Receiver::Sbus(s) => s.status(now_us, link),
            Receiver::Ibus(s) => s.status(now_us, link),
            Receiver::Sumd(s) => s.status(now_us, link),
            Receiver::Sumh(s) => s.status(now_us, link),
            Receiver::Spektrum(s) => s.status(now_us, link),
            Receiver::Srxl2(s) => s.status(now_us, link),
            Receiver::Ghst(s) => s.status(now_us, link),
            Receiver::Fport(s) => s.status(now_us, link),
            Receiver::Xbus(s) => s.status(now_us, link),
            Receiver::Msp(s) => s.status(now_us),
        }
    }

    /// C: `rcProcessFrameFn`: leitet nur an SRXL2
    /// (`srxl2ProcessFrame`, Antwort in `out`) und GHST
    /// (`ghstProcessFrame`) weiter; alle anderen schreiben nichts
    /// (C: `nullProcessFrame`, `rx.c:190`). Rückgabe: Zahl der Bytes
    /// in `out`.
    pub fn process(&mut self, now_us: u32, link: &mut LinkReport, out: &mut [u8; 80]) -> usize {
        match self {
            Receiver::None => 0,
            Receiver::Crsf(_) => 0,
            Receiver::Sbus(_) => 0,
            Receiver::Ibus(_) => 0,
            Receiver::Sumd(_) => 0,
            Receiver::Sumh(_) => 0,
            Receiver::Spektrum(_) => 0,
            Receiver::Srxl2(s) => s.process(now_us, out),
            Receiver::Ghst(s) => {
                s.process(link);
                0
            }
            Receiver::Fport(_) => 0,
            Receiver::Xbus(_) => 0,
            Receiver::Msp(_) => 0,
        }
    }

    /// C: `rcReadRawFn`: Kanalwert in µs; `None` liefert
    /// `PPM_RCVR_TIMEOUT` (`nullReadRawRC`, `rx.c:175`).
    pub fn raw(&self, ch: usize) -> f32 {
        match self {
            Receiver::None => PPM_RCVR_TIMEOUT,
            Receiver::Crsf(s) => s.raw(ch),
            Receiver::Sbus(s) => s.raw(ch),
            Receiver::Ibus(s) => s.raw(ch),
            Receiver::Sumd(s) => s.raw(ch),
            Receiver::Sumh(s) => s.raw(ch),
            Receiver::Spektrum(s) => s.raw(ch),
            Receiver::Srxl2(s) => s.raw(ch),
            Receiver::Ghst(s) => s.raw(ch),
            Receiver::Fport(s) => s.raw(ch),
            Receiver::Xbus(s) => s.raw(ch),
            Receiver::Msp(s) => s.raw(ch),
        }
    }

    /// C: `rxRuntimeState.lastRcFrameTimeUs` (0 = unbekannt).
    pub fn frame_time_us(&self) -> u32 {
        match self {
            Receiver::None => 0,
            Receiver::Crsf(s) => s.frame_time_us(),
            Receiver::Sbus(s) => s.frame_time_us(),
            Receiver::Ibus(s) => s.frame_time_us(),
            Receiver::Sumd(s) => s.frame_time_us(),
            Receiver::Sumh(s) => s.frame_time_us(),
            Receiver::Spektrum(s) => s.frame_time_us(),
            Receiver::Srxl2(s) => s.frame_time_us(),
            Receiver::Ghst(s) => s.frame_time_us(),
            Receiver::Fport(s) => s.frame_time_us(),
            Receiver::Xbus(s) => s.frame_time_us(),
            Receiver::Msp(s) => s.last_rc_frame_time_us,
        }
    }
}
