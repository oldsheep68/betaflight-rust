// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/vtx.c und src/main/io/vtx_control.c

//! Ablauf des Videosenders: überträgt Band, Kanal, Leistung und Pit-Modus an das Gerät
//! und wertet Schalter und Knüppelbefehle aus.
//!
//! Entfallene Zweige (Vorgabe): `cliMode` und das fehlende Gerät prüft der Aufrufer,
//! `vtxControlInputPoll` (Spektrum) sowie `vtxCycleBandOrChannel`, `vtxCyclePower` und
//! der Taster (RTC6705) entfallen. `VTX_SETTINGS_FREQCMD` ist mit SmartAudio, Tramp und
//! MSP immer definiert (src/main/drivers/vtx_common.h:42), die `#if`-Zweige darum hier
//! ohne Fallunterscheidung.

use bf_config::gen_pg::{VtxConfig, VtxSettingsConfig};
use bf_hal_api::serial::Serial;

use super::common::VtxCommon;
use super::table::VtxTable;
use super::{condition, VtxDevice, VtxInput, CONDITIONS};

/// C: `VTX_TABLE_DEFAULT_POWER` (src/main/drivers/vtx_table.h:53)
const VTX_TABLE_DEFAULT_POWER: u8 = 1;
/// C: `VTX_TABLE_MIN_USER_FREQ` (src/main/drivers/vtx_table.h:44)
const VTX_TABLE_MIN_USER_FREQ: u16 = 5000;
/// C: `VTX_LOW_POWER_DISARM_ALWAYS` (src/main/io/vtx.h:31)
const VTX_LOW_POWER_DISARM_ALWAYS: u8 = 1;
/// C: `VTX_LOW_POWER_DISARM_UNTIL_FIRST_ARM` (src/main/io/vtx.h:32)
const VTX_LOW_POWER_DISARM_UNTIL_FIRST_ARM: u8 = 2;
/// C: `VTX_STATUS_PIT_MODE` (src/main/drivers/vtx_common.h:89)
const VTX_STATUS_PIT_MODE: u32 = 1 << 0;

/// C: `vtxScheduleParams_e` (src/main/io/vtx.c:83-89)
const VTX_PARAM_POWER: u8 = 0;
const VTX_PARAM_BANDCHAN: u8 = 1;
const VTX_PARAM_PITMODE: u8 = 2;
const VTX_PARAM_CONFIRM: u8 = 3;
const VTX_PARAM_COUNT: u8 = 4;

/// Flugzustand für den Videosender
#[derive(Clone, Copy, Debug, Default)]
pub struct VtxState {
    /// C: `ARMING_FLAG(ARMED)`
    pub armed: bool,
    /// C: `ARMING_FLAG(WAS_EVER_ARMED)`
    pub ever_armed: bool,
    /// C: `failsafeIsActive()`
    pub failsafe: bool,
    /// C: `IS_RC_MODE_ACTIVE(BOXVTXPITMODE)`
    pub pit_switch: bool,
}

/// Übersteuerte Einstellungen. C: vtxGetSettings
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub band: u8,
    pub channel: u8,
    pub power: u8,
    pub freq: u16,
}

/// C: src/main/io/vtx.c:126 (`vtxGetSettings`)
pub fn effective_settings(cfg: &VtxSettingsConfig, state: &VtxState) -> Settings {
    let mut settings = Settings {
        band: cfg.band,
        channel: cfg.channel,
        power: cfg.power,
        freq: cfg.freq,
    };

    if state.pit_switch && cfg.pitModeFreq != 0 {
        settings.band = 0;
        settings.freq = cfg.pitModeFreq;
        settings.power = VTX_TABLE_DEFAULT_POWER;
    }

    if low_power_disarmed(cfg, state) {
        settings.power = VTX_TABLE_DEFAULT_POWER;
    }

    settings
}

/// C: src/main/io/vtx_msp.c:103 (`isLowPowerDisarmed`), auch für T-1236
pub fn low_power_disarmed(cfg: &VtxSettingsConfig, state: &VtxState) -> bool {
    !state.armed
        && !state.failsafe
        && (cfg.lowPowerDisarm == VTX_LOW_POWER_DISARM_ALWAYS
            || (cfg.lowPowerDisarm == VTX_LOW_POWER_DISARM_UNTIL_FIRST_ARM && !state.ever_armed))
}

/// Nach dem Start: Frequenz aus Band und Kanal, `pitModeFreq` mindestens 5000.
/// `true`: speichern (C ruft dann `saveConfigAndNotify`, das bleibt dem Aufrufer überlassen).
///
/// C: src/main/io/vtx.c:91 (`vtxInit`); den Fall ohne angemeldetes Gerät prüft der Aufrufer.
pub fn init_settings(cfg: &mut VtxSettingsConfig, table: &VtxTable) -> bool {
    let mut settings_updated = false;

    // sync frequency in parameter group when band/channel are specified
    let freq = table.frequency(cfg.band, cfg.channel);
    if cfg.band != 0 && freq != cfg.freq {
        cfg.freq = freq;
        settings_updated = true;
    }

    // constrain pit mode frequency
    if cfg.pitModeFreq != 0 {
        let constrained = cfg.pitModeFreq.max(VTX_TABLE_MIN_USER_FREQ);
        if constrained != cfg.pitModeFreq {
            cfg.pitModeFreq = constrained;
            settings_updated = true;
        }
    }

    settings_updated
}

/// Knüppelbefehl. C: `vtxIncrementBand`, `vtxDecrementBand`, `vtxIncrementChannel`,
/// `vtxDecrementChannel` (src/main/io/vtx_control.c:88-106)
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    BandUp,
    BandDown,
    ChannelUp,
    ChannelDown,
}

/// Ablaufsteuerung des Videosenders.
///
/// C hält den Zustand in Modul- und Funktionsvariablen: `currentSchedule` und
/// `prevPmSwitchState` (src/main/io/vtx.c:202, 255), `locked` (src/main/io/vtx_control.c:60)
/// sowie die gemerkte Band/Kanal-Wahl in `VtxCommon`. Hier sind sie Felder, der Aufrufer
/// besitzt die Struktur.
pub struct VtxControl {
    common: VtxCommon,
    /// C: `currentSchedule` (src/main/io/vtx.c:255)
    current_schedule: u8,
    /// C: `prevPmSwitchState` (src/main/io/vtx.c:202)
    prev_pm_switch_state: bool,
    /// Sperre nach dem ersten Scharfschalten, gilt bis zum Neustart.
    /// C: `locked` (src/main/io/vtx_control.c:60)
    locked: bool,
}

impl Default for VtxControl {
    fn default() -> Self {
        Self::new()
    }
}

impl VtxControl {
    pub fn new() -> Self {
        Self {
            common: VtxCommon::default(),
            current_schedule: VTX_PARAM_POWER,
            prev_pm_switch_state: false,
            locked: false,
        }
    }

    /// Ein Durchgang. Den Fall `cliMode` prüft der Aufrufer.
    ///
    /// C: src/main/io/vtx.c:253 (`vtxUpdate`)
    pub fn update(
        &mut self,
        cfg: &VtxSettingsConfig,
        state: &VtxState,
        input: &VtxInput,
        dev: &mut dyn VtxDevice,
        port: &mut dyn Serial,
    ) {
        let table = input.table;
        let starting_schedule = self.current_schedule;
        let update_pending = loop {
            let pending = match self.current_schedule {
                VTX_PARAM_POWER => self.process_power(cfg, state, table, dev),
                VTX_PARAM_BANDCHAN => {
                    if effective_settings(cfg, state).band != 0 {
                        self.process_band_and_channel(cfg, state, table, dev)
                    } else {
                        self.process_frequency(cfg, state, table, dev)
                    }
                }
                VTX_PARAM_PITMODE => self.process_pit_mode(cfg, state, dev),
                VTX_PARAM_CONFIRM => self.process_state_update(cfg, state, table, dev),
                _ => false,
            };
            self.current_schedule = (self.current_schedule + 1) % VTX_PARAM_COUNT;
            if pending || self.current_schedule == starting_schedule {
                break pending;
            }
        };

        // Ist der Videosender scharf und nichts offen, wird `process` nicht gerufen.
        if !state.armed || update_pending {
            dev.process(input, port);
        }
    }

    /// Schalterbedingungen anwenden; mehrere aktive gelten alle, die letzte schreibt zuletzt.
    /// `active(aux, start, end)` bildet C `isRangeActive` nach.
    /// Den Fall ohne angemeldetes Gerät prüft der Aufrufer (C: `vtxCommonDevice()`).
    ///
    /// C: src/main/io/vtx_control.c:108 (`vtxUpdateActivatedChannel`)
    pub fn apply_switches(
        &mut self,
        cfg: &mut VtxSettingsConfig,
        vtx: &VtxConfig,
        armed: bool,
        active: &dyn Fn(u8, u8, u8) -> bool,
    ) {
        if armed {
            self.locked = true;
        }

        // Wie updateActivatedModes() für die Modusbereiche gelten alle aktiven Bedingungen;
        // beim selben Feld gewinnt die höchste Nummer (letzter Schreibzugriff), damit sich
        // Band, Kanal und Leistung auf getrennte Schalter legen lassen.
        for index in 0..CONDITIONS {
            let cond = condition(vtx, index);
            if active(cond.aux, cond.start, cond.end) {
                if !self.locked {
                    if cond.band > 0 {
                        cfg.band = cond.band;
                    }
                    if cond.channel > 0 {
                        cfg.channel = cond.channel;
                    }
                }
                if cond.power > 0 {
                    cfg.power = cond.power;
                }
            }
        }
    }

    /// Knüppelbefehl. Den Fall ohne angemeldetes Gerät prüft der Aufrufer
    /// (C: `vtxCommonDevice()`).
    ///
    /// C-FIX(F-071): C zählt Band und Kanal ohne Grenze hoch und herunter (aus 5 wird 6,
    /// aus 0 wird 255). Hier bleibt der Wert zwischen 1 und der Zahl der Bänder und Kanäle
    /// der Tabelle; am Rand ändert sich nichts, bei leerer Tabelle ebenfalls nichts.
    ///
    /// C: src/main/io/vtx_control.c:76 (`vtxUpdateBandAndChannel`)
    pub fn step(&mut self, cfg: &mut VtxSettingsConfig, table: &VtxTable, armed: bool, step: Step) {
        if armed {
            self.locked = true;
        }
        if self.locked {
            return;
        }

        let (value, count, up) = match step {
            Step::BandUp => (&mut cfg.band, table.band_count(), true),
            Step::BandDown => (&mut cfg.band, table.band_count(), false),
            Step::ChannelUp => (&mut cfg.channel, table.channel_count(), true),
            Step::ChannelDown => (&mut cfg.channel, table.channel_count(), false),
        };
        if count == 0 {
            return;
        }
        *value = if up {
            value.saturating_add(1).min(count)
        } else {
            value.saturating_sub(1).max(1)
        };
    }

    pub fn common(&self) -> &VtxCommon {
        &self.common
    }

    /// C: src/main/io/vtx.c:154 (`vtxProcessBandAndChannel`)
    fn process_band_and_channel(
        &mut self,
        cfg: &VtxSettingsConfig,
        state: &VtxState,
        table: &VtxTable,
        dev: &mut dyn VtxDevice,
    ) -> bool {
        if !state.armed {
            if let Some((vtx_band, vtx_chan)) = self.common.band_and_channel(dev, table) {
                let settings = effective_settings(cfg, state);
                if vtx_band != settings.band || vtx_chan != settings.channel {
                    self.common
                        .set_band_and_channel(dev, table, settings.band, settings.channel);
                    return true;
                }
            }
        }
        false
    }

    /// C: src/main/io/vtx.c:171 (`vtxProcessFrequency`)
    fn process_frequency(
        &mut self,
        cfg: &VtxSettingsConfig,
        state: &VtxState,
        table: &VtxTable,
        dev: &mut dyn VtxDevice,
    ) -> bool {
        if !state.armed {
            if let Some(vtx_freq) = dev.frequency(table) {
                let settings = effective_settings(cfg, state);
                if vtx_freq != settings.freq {
                    self.common.set_frequency(dev, settings.freq);
                    return true;
                }
            }
        }
        false
    }

    /// C: src/main/io/vtx.c:187 (`vtxProcessPower`)
    fn process_power(
        &mut self,
        cfg: &VtxSettingsConfig,
        state: &VtxState,
        table: &VtxTable,
        dev: &mut dyn VtxDevice,
    ) -> bool {
        if let Some(vtx_power) = dev.power_index(table) {
            let settings = effective_settings(cfg, state);
            if vtx_power != settings.power {
                self.common.set_power_by_index(dev, table, settings.power);
                return true;
            }
        }
        false
    }

    /// C: src/main/io/vtx.c:200 (`vtxProcessPitMode`)
    fn process_pit_mode(
        &mut self,
        cfg: &VtxSettingsConfig,
        state: &VtxState,
        dev: &mut dyn VtxDevice,
    ) -> bool {
        if !state.armed {
            if let Some(vtx_status) = dev.status() {
                let curr_pm_switch_state = state.pit_switch;
                if curr_pm_switch_state != self.prev_pm_switch_state {
                    self.prev_pm_switch_state = curr_pm_switch_state;

                    if curr_pm_switch_state {
                        if cfg.pitModeFreq != 0 {
                            return false;
                        }
                        if vtx_status & VTX_STATUS_PIT_MODE == 0 {
                            dev.set_pit_mode(1);
                            return true;
                        }
                    } else if vtx_status & VTX_STATUS_PIT_MODE != 0 {
                        dev.set_pit_mode(0);
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Der Vergleich betrifft nur `band`, `channel`, `power` und `freq`; die übrigen Felder
    /// der C-Struktur sind in `vtxProcessStateUpdate` immer gleich (Vorgabe).
    ///
    /// C: src/main/io/vtx.c:235 (`vtxProcessStateUpdate`)
    fn process_state_update(
        &mut self,
        cfg: &VtxSettingsConfig,
        state: &VtxState,
        table: &VtxTable,
        dev: &mut dyn VtxDevice,
    ) -> bool {
        let settings = effective_settings(cfg, state);
        let mut band = settings.band;
        let mut channel = settings.channel;
        let mut power = settings.power;
        let mut freq = settings.freq;

        if settings.band != 0 {
            if let Some((b, c)) = self.common.band_and_channel(dev, table) {
                band = b;
                channel = c;
            }
        } else if let Some(f) = dev.frequency(table) {
            freq = f;
        }
        if let Some(p) = dev.power_index(table) {
            power = p;
        }

        (band, channel, power, freq)
            != (
                settings.band,
                settings.channel,
                settings.power,
                settings.freq,
            )
    }
}
