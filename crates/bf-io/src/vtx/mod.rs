// SPDX-License-Identifier: GPL-3.0-or-later
//! Steuerung des Videosenders.

pub mod common;
pub mod control;
pub mod msp;
pub mod smartaudio;
pub mod spektrum;
pub mod table;
pub mod tramp;

use bf_common::sbuf::Writer;
use bf_config::gen_pg::VtxConfig;
use bf_hal_api::serial::Serial;
use table::VtxTable;

/// Was ein Durchgang des Videosenders von aussen braucht.
pub struct VtxInput<'a> {
    pub now_us: u32,
    pub now_ms: u32,
    /// C: `IS_RC_MODE_ACTIVE(BOXVTXCONTROLDISABLE)`
    pub control_disabled: bool,
    pub table: &'a VtxTable<'a>,
}

/// Ein Videosender. C: src/main/drivers/vtx_common.h (`vtxVTable_t`)
///
/// Die Einstellungen werden nur vorgemerkt, `process` überträgt sie.
pub trait VtxDevice {
    /// C: `vtxDevType_e`: 3 SmartAudio, 4 Tramp, 5 MSP
    fn kind(&self) -> u8;
    fn is_ready(&self) -> bool;
    fn process(&mut self, input: &VtxInput, port: &mut dyn Serial);

    /// `band` und `channel` ab 1
    fn set_band_and_channel(&mut self, table: &VtxTable, band: u8, channel: u8);
    /// `index` ab 1, 0 heisst unbekannt
    fn set_power_by_index(&mut self, table: &VtxTable, index: u8);
    fn set_pit_mode(&mut self, on: u8);
    /// MHz
    fn set_frequency(&mut self, freq: u16);

    /// `None`, wo C `false` liefert. (0, 0): freie Frequenz
    fn band_and_channel(&self, table: &VtxTable) -> Option<(u8, u8)>;
    fn power_index(&self, table: &VtxTable) -> Option<u8>;
    fn frequency(&self, table: &VtxTable) -> Option<u16>;
    /// Bit 0: Pit-Modus, Bit 1: gesperrt. C: `VTX_STATUS_PIT_MODE`, `VTX_STATUS_LOCKED`
    fn status(&self) -> Option<u32>;
    /// Vom Gerät gemeldete Stufen (Gerätewert, mW); liefert die Anzahl.
    fn power_levels(&self, levels: &mut [u16; 8], powers: &mut [u16; 8]) -> u8;
    /// C: `serializeCustomDeviceStatus`; ohne eigene Angaben ein Byte 0
    fn custom_status(&self, out: &mut Writer) {
        out.u8(0);
    }
}

/// Schalterstellung, die Band, Kanal oder Leistung wählt; 0 heisst unverändert.
/// C: `vtxChannelActivationCondition_t`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Condition {
    /// C: `auxChannelIndex`, 0 ist AUX1
    pub aux: u8,
    pub band: u8,
    pub channel: u8,
    pub power: u8,
    /// C: `range.startStep`, `range.endStep`
    pub start: u8,
    pub end: u8,
}

/// C: `MAX_CHANNEL_ACTIVATION_CONDITION_COUNT`
pub const CONDITIONS: usize = 10;

/// C: `vtxConfig()->vtxChannelActivationConditions[i]`; ab 10 leer
pub fn condition(c: &VtxConfig, i: usize) -> Condition {
    match i {
        0 => Condition {
            aux: c.vtxChannelActivationConditions_0_auxChannelIndex,
            band: c.vtxChannelActivationConditions_0_band,
            channel: c.vtxChannelActivationConditions_0_channel,
            power: c.vtxChannelActivationConditions_0_power,
            start: c.vtxChannelActivationConditions_0_range_startStep,
            end: c.vtxChannelActivationConditions_0_range_endStep,
        },
        1 => Condition {
            aux: c.vtxChannelActivationConditions_1_auxChannelIndex,
            band: c.vtxChannelActivationConditions_1_band,
            channel: c.vtxChannelActivationConditions_1_channel,
            power: c.vtxChannelActivationConditions_1_power,
            start: c.vtxChannelActivationConditions_1_range_startStep,
            end: c.vtxChannelActivationConditions_1_range_endStep,
        },
        2 => Condition {
            aux: c.vtxChannelActivationConditions_2_auxChannelIndex,
            band: c.vtxChannelActivationConditions_2_band,
            channel: c.vtxChannelActivationConditions_2_channel,
            power: c.vtxChannelActivationConditions_2_power,
            start: c.vtxChannelActivationConditions_2_range_startStep,
            end: c.vtxChannelActivationConditions_2_range_endStep,
        },
        3 => Condition {
            aux: c.vtxChannelActivationConditions_3_auxChannelIndex,
            band: c.vtxChannelActivationConditions_3_band,
            channel: c.vtxChannelActivationConditions_3_channel,
            power: c.vtxChannelActivationConditions_3_power,
            start: c.vtxChannelActivationConditions_3_range_startStep,
            end: c.vtxChannelActivationConditions_3_range_endStep,
        },
        4 => Condition {
            aux: c.vtxChannelActivationConditions_4_auxChannelIndex,
            band: c.vtxChannelActivationConditions_4_band,
            channel: c.vtxChannelActivationConditions_4_channel,
            power: c.vtxChannelActivationConditions_4_power,
            start: c.vtxChannelActivationConditions_4_range_startStep,
            end: c.vtxChannelActivationConditions_4_range_endStep,
        },
        5 => Condition {
            aux: c.vtxChannelActivationConditions_5_auxChannelIndex,
            band: c.vtxChannelActivationConditions_5_band,
            channel: c.vtxChannelActivationConditions_5_channel,
            power: c.vtxChannelActivationConditions_5_power,
            start: c.vtxChannelActivationConditions_5_range_startStep,
            end: c.vtxChannelActivationConditions_5_range_endStep,
        },
        6 => Condition {
            aux: c.vtxChannelActivationConditions_6_auxChannelIndex,
            band: c.vtxChannelActivationConditions_6_band,
            channel: c.vtxChannelActivationConditions_6_channel,
            power: c.vtxChannelActivationConditions_6_power,
            start: c.vtxChannelActivationConditions_6_range_startStep,
            end: c.vtxChannelActivationConditions_6_range_endStep,
        },
        7 => Condition {
            aux: c.vtxChannelActivationConditions_7_auxChannelIndex,
            band: c.vtxChannelActivationConditions_7_band,
            channel: c.vtxChannelActivationConditions_7_channel,
            power: c.vtxChannelActivationConditions_7_power,
            start: c.vtxChannelActivationConditions_7_range_startStep,
            end: c.vtxChannelActivationConditions_7_range_endStep,
        },
        8 => Condition {
            aux: c.vtxChannelActivationConditions_8_auxChannelIndex,
            band: c.vtxChannelActivationConditions_8_band,
            channel: c.vtxChannelActivationConditions_8_channel,
            power: c.vtxChannelActivationConditions_8_power,
            start: c.vtxChannelActivationConditions_8_range_startStep,
            end: c.vtxChannelActivationConditions_8_range_endStep,
        },
        9 => Condition {
            aux: c.vtxChannelActivationConditions_9_auxChannelIndex,
            band: c.vtxChannelActivationConditions_9_band,
            channel: c.vtxChannelActivationConditions_9_channel,
            power: c.vtxChannelActivationConditions_9_power,
            start: c.vtxChannelActivationConditions_9_range_startStep,
            end: c.vtxChannelActivationConditions_9_range_endStep,
        },
        _ => Condition::default(),
    }
}
