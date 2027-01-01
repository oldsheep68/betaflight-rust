// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/init.c, src/main/io/vtx.c, vtx_smartaudio.c, vtx_tramp.c
// und src/main/osd/osd_elements.c (`osdElementVtxChannel`)

//! Videosender im laufenden Betrieb: wählt das Gerät nach `vtx_type`, nennt die Einstellungen der
//! Schnittstelle und verbindet die Bausteine aus `bf_io::vtx` mit dem Regler.
//!
//! Angeschlossen sind SmartAudio und Tramp an einem UART. Offen: MSP-VTX, Spektrum-VTX, SoftSerial,
//! RTC6705, der Taster (`handleVTXControlButton`) und das CMS.
//!
//! Wie C (`vtxTableInit`) gilt eine Kopie der Tabelle vom Start; Änderungen an `vtxtable` wirken erst
//! mit dem Speichern.

use bf_common::sbuf::Writer;
use bf_config::gen_pg::{VtxConfig, VtxSettingsConfig, VtxTableConfig};
use bf_config::pg::Config;
use bf_hal_api::serial::Serial;
use bf_io::vtx::common::VtxCommon;
use bf_io::vtx::control::{init_settings, Step, VtxControl, VtxState};
use bf_io::vtx::smartaudio::SmartAudio;
use bf_io::vtx::table::VtxTable;
use bf_io::vtx::tramp::Tramp;
use bf_io::vtx::{VtxDevice, VtxInput};

/// C: `VTXDEV_SMARTAUDIO` (src/main/drivers/vtx_common.h:54)
const VTXDEV_SMARTAUDIO: u8 = 3;
/// C: `VTXDEV_TRAMP` (src/main/drivers/vtx_common.h:55)
const VTXDEV_TRAMP: u8 = 4;
/// C: `VTXDEV_UNKNOWN` (src/main/drivers/vtx_common.h:57)
pub const VTXDEV_UNKNOWN: u8 = 0xFF;
/// C: `VTX_STATUS_PIT_MODE`, `VTX_STATUS_LOCKED` (src/main/drivers/vtx_common.h:89)
const STATUS_PIT_MODE: u32 = 1 << 0;
const STATUS_LOCKED: u32 = 1 << 1;
/// C: `SERIAL_PORT_USART1` (src/main/io/serial.h); UART1..6 tragen 51..56.
const PORT_UART1: i8 = 51;
/// Platz für die Antwort auf `MSP2_GET_VTX_DEVICE_STATUS`; höchstens 54 Byte.
pub const STATUS_LEN: usize = 64;

/// Wie die Schnittstelle zu öffnen ist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortSettings {
    /// 1..=6
    pub id: u8,
    pub baud: u32,
    pub two_stop_bits: bool,
    /// C: `SERIAL_BIDIR`
    pub half_duplex: bool,
    /// C: `SERIAL_BIDIR_PP`
    pub push_pull: bool,
    /// C: `SERIAL_PULL_SMARTAUDIO`
    pub smart_audio: bool,
}

/// `None`: kein Videosender an einem freien UART eingestellt. `taken` ist der UART, den der Empfänger
/// schon belegt; C öffnet ihn dann nicht ein zweites Mal (`openSerialPort`, src/main/io/serial.c).
///
/// SmartAudio läuft wie in C immer im Eindrahtbetrieb, `vtx_halfduplex` gilt nur für Tramp.
///
/// C: src/main/io/vtx_smartaudio.c:691 (`vtxSmartAudioInit`), vtx_tramp.c:650 (`vtxTrampInit`)
pub fn port_settings(cfg: &Config, taken: Option<u8>) -> Option<PortSettings> {
    let settings = cfg.get::<VtxSettingsConfig>();
    let id = u8::try_from(settings.vtx_uart.checked_sub(PORT_UART1)?)
        .ok()?
        .checked_add(1)?;
    if !(1..=6).contains(&id) || taken == Some(id) {
        return None;
    }
    match settings.vtx_type {
        VTXDEV_SMARTAUDIO => Some(PortSettings {
            id,
            baud: 4800,
            two_stop_bits: true,
            half_duplex: true,
            push_pull: true,
            smart_audio: true,
        }),
        VTXDEV_TRAMP => Some(PortSettings {
            id,
            baud: 9600,
            two_stop_bits: false,
            half_duplex: cfg.get::<VtxConfig>().halfDuplex != 0,
            push_pull: false,
            smart_audio: false,
        }),
        _ => None,
    }
}

/// Aufträge von App und Befehlszeile an den laufenden Videosender.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VtxRequest {
    /// Pit-Modus aus `MSP_SET_VTX_CONFIG`
    pub pit_mode: Option<u8>,
    /// Gespeichert: Tabelle neu übernehmen. C: `vtxTableInit` nach `writeEEPROM` (msp.c:484)
    pub reload_table: bool,
    /// `exit noreboot`: Einstellungen der Befehlszeile übernehmen, C liest sie ohnehin direkt.
    pub sync_settings: bool,
}

/// Zustand des Geräts für die App.
#[derive(Clone, Copy, Debug)]
pub struct Report {
    /// C: `vtxCommonGetDeviceType`
    pub kind: u8,
    /// C: `vtxStatus & VTX_STATUS_PIT_MODE`
    pub pit: bool,
    /// C: `vtxCommonDeviceIsReady`
    pub ready: bool,
    /// Antwort auf `MSP2_GET_VTX_DEVICE_STATUS`
    pub status: [u8; STATUS_LEN],
    pub status_len: u8,
}

/// Texte des OSD-Elements. Vorgabe: wie ohne Gerät, alles `?`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub band_letter: u8,
    channel: [u8; 4],
    power: [u8; 4],
    channel_len: u8,
    power_len: u8,
    pub pit_mode: bool,
    pub locked: bool,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            band_letter: b'?',
            channel: *b"?\0\0\0",
            power: *b"?\0\0\0",
            channel_len: 1,
            power_len: 1,
            pit_mode: false,
            locked: false,
        }
    }
}

impl Shown {
    pub fn channel(&self) -> &[u8] {
        self.channel
            .get(..self.channel_len.into())
            .unwrap_or_default()
    }

    pub fn power(&self) -> &[u8] {
        self.power.get(..self.power_len.into()).unwrap_or_default()
    }
}

fn text(from: &[u8]) -> ([u8; 4], u8) {
    let mut to = [0; 4];
    let mut len = 0;
    for (slot, byte) in to.iter_mut().zip(from) {
        *slot = *byte;
        len += 1;
    }
    (to, len)
}

enum Device {
    SmartAudio(SmartAudio),
    Tramp(Tramp),
}

impl Device {
    fn get(&self) -> &dyn VtxDevice {
        match self {
            Self::SmartAudio(d) => d,
            Self::Tramp(d) => d,
        }
    }

    fn get_mut(&mut self) -> &mut dyn VtxDevice {
        match self {
            Self::SmartAudio(d) => d,
            Self::Tramp(d) => d,
        }
    }
}

/// Der angemeldete Videosender mit seinem Ablauf.
pub struct Vtx {
    device: Device,
    control: VtxControl,
    table: VtxTableConfig,
}

impl Vtx {
    /// Das Gerät nach `vtx_type`; die Schnittstelle stellt der Aufrufer. Der zweite Wert ist `true`,
    /// wenn `vtxInit` die Einstellungen geändert hat und sie zu speichern sind.
    ///
    /// C: src/main/fc/init.c:886
    pub fn new(cfg: &mut Config) -> Option<(Self, bool)> {
        let device = match cfg.get::<VtxSettingsConfig>().vtx_type {
            VTXDEV_SMARTAUDIO => Device::SmartAudio(SmartAudio::new().with_leading_zero()),
            VTXDEV_TRAMP => Device::Tramp(Tramp::new()),
            _ => return None,
        };
        let table = *cfg.get::<VtxTableConfig>();
        let save = init_settings(cfg.get_mut::<VtxSettingsConfig>(), &VtxTable::new(&table));
        let vtx = Self {
            device,
            control: VtxControl::new(),
            table,
        };
        Some((vtx, save))
    }

    /// C: src/main/io/vtx.c:253 (`vtxUpdate`); den Fall `cliMode` prüft der Aufrufer.
    pub fn update(
        &mut self,
        cfg: &Config,
        state: &VtxState,
        control_disabled: bool,
        (now_us, now_ms): (u32, u32),
        port: &mut dyn Serial,
    ) {
        let table = VtxTable::new(&self.table);
        let input = VtxInput {
            now_us,
            now_ms,
            control_disabled,
            table: &table,
        };
        self.control.update(
            cfg.get::<VtxSettingsConfig>(),
            state,
            &input,
            self.device.get_mut(),
            port,
        );
    }

    /// Schalterbedingungen. C: src/main/io/vtx_control.c:108 (`vtxUpdateActivatedChannel`)
    pub fn apply_switches(
        &mut self,
        cfg: &mut Config,
        armed: bool,
        active: &dyn Fn(u8, u8, u8) -> bool,
    ) {
        let mut settings = *cfg.get::<VtxSettingsConfig>();
        self.control
            .apply_switches(&mut settings, cfg.get::<VtxConfig>(), armed, active);
        *cfg.get_mut::<VtxSettingsConfig>() = settings;
    }

    /// Knüppelbefehl. C: src/main/io/vtx_control.c:76
    pub fn step(&mut self, cfg: &mut Config, armed: bool, step: Step) {
        let table = VtxTable::new(&self.table);
        self.control
            .step(cfg.get_mut::<VtxSettingsConfig>(), &table, armed, step);
    }

    /// C: src/main/msp/msp.c:3912
    pub fn set_pit_mode(&mut self, on: u8) {
        let pit = self.device.get().status().unwrap_or(0) & STATUS_PIT_MODE != 0;
        if pit != (on != 0) {
            self.device.get_mut().set_pit_mode(on);
        }
    }

    pub fn reload_table(&mut self, cfg: &Config) {
        self.table = *cfg.get::<VtxTableConfig>();
    }

    /// C: src/main/msp/msp.c:1397 und 2270
    pub fn report(&self) -> Report {
        let dev = self.device.get();
        let table = VtxTable::new(&self.table);
        let mut status = [0; STATUS_LEN];
        let common: &VtxCommon = self.control.common();
        let mut out = Writer::new(&mut status);
        common.serialize_status(dev, &table, &mut out);
        let status_len = out.len() as u8;
        Report {
            kind: dev.kind(),
            pit: dev.status().unwrap_or(0) & STATUS_PIT_MODE != 0,
            ready: dev.is_ready(),
            status,
            status_len,
        }
    }

    /// C: src/main/osd/osd_elements.c:1996 (`osdElementVtxChannel`)
    pub fn shown(&self, cfg: &Config) -> Shown {
        let settings = cfg.get::<VtxSettingsConfig>();
        let dev = self.device.get();
        let table = VtxTable::new(&self.table);
        let (mut band, mut channel) = (settings.band, settings.channel);
        if band == 0 {
            // Direkt eingestellte Frequenz
            (band, channel) = table.band_and_channel(settings.freq);
        }
        let status = dev.status().unwrap_or(0);
        let mut power = settings.power;
        if settings.lowPowerDisarm != 0 {
            if let Some(index) = dev.power_index(&table) {
                power = index;
            }
        }
        let (channel, channel_len) = text(table.channel_name(channel));
        let (power, power_len) = text(table.power_name(power));
        Shown {
            band_letter: table.band_letter(band),
            channel,
            power,
            channel_len,
            power_len,
            pit_mode: status & STATUS_PIT_MODE != 0,
            locked: status & STATUS_LOCKED != 0,
        }
    }
}
