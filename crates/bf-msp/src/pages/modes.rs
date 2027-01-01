// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Schalter und Anpassungen

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{AdjustmentRanges, ModeActivationConditions};
use bf_config::gen_tables::BOXES;
use bf_config::pg::Config;

use super::{u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h:106 (`MSP_MODE_RANGES`)
pub const MSP_MODE_RANGES: u16 = 34;
/// C: msp_protocol.h:107 (`MSP_SET_MODE_RANGE`)
pub const MSP_SET_MODE_RANGE: u16 = 35;
/// C: msp_protocol.h:124 (`MSP_ADJUSTMENT_RANGES`)
pub const MSP_ADJUSTMENT_RANGES: u16 = 52;
/// C: msp_protocol.h:125 (`MSP_SET_ADJUSTMENT_RANGE`)
pub const MSP_SET_ADJUSTMENT_RANGE: u16 = 53;
/// C: msp_protocol.h:267 (`MSP_MODE_RANGES_EXTRA`)
pub const MSP_MODE_RANGES_EXTRA: u16 = 238;

/// C: src/main/fc/rc_modes.h:99
const MAX_MODE_ACTIVATION_CONDITION_COUNT: usize = 20;
/// C: src/main/fc/rc_adjustments.h:83
const MAX_ADJUSTMENT_RANGE_COUNT: usize = 30;
/// C: src/main/rx/rx.h:84 (`MAX_SUPPORTED_RC_CHANNEL_COUNT - NON_AUX_CHANNEL_COUNT` = 18 - 4)
const MAX_AUX_CHANNEL_COUNT: u8 = 14;
/// C: src/main/fc/rc_modes.h:108 (`(CHANNEL_RANGE_MAX - CHANNEL_RANGE_MIN) / 25` = (2100-900)/25)
const MAX_MODE_RANGE_STEP: u8 = 48;
/// C: src/main/fc/rc_modes.h:93 (`MODELOGIC_AND`)
const MODELOGIC_AND: u8 = 1;
/// C: src/main/fc/rc_adjustments.h:63 (`ADJUSTMENT_FUNCTION_COUNT`)
const ADJUSTMENT_FUNCTION_COUNT: u8 = 34;

/// C: `findBoxByBoxId` (msp_box.c:115)
fn find_box_by_box_id(box_id: u8) -> Option<&'static bf_config::gen_tables::BoxInfo> {
    BOXES.iter().find(|b| b.id == box_id)
}

/// C: `findBoxByPermanentId` (msp_box.c:125)
fn find_box_by_permanent_id(permanent_id: u8) -> Option<&'static bf_config::gen_tables::BoxInfo> {
    BOXES.iter().find(|b| b.permanent_id == permanent_id)
}

/// C: `mspProcessOutCommand` (msp.c:1529-1565)
pub fn reply(
    cmd: u16,
    _r: &mut Reader,
    _live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        MSP_MODE_RANGES => {
            for i in 0..MAX_MODE_ACTIVATION_CONDITION_COUNT {
                let mac = cfg.get_at::<ModeActivationConditions>(i);
                let box_info = find_box_by_box_id(mac.modeId);
                w.u8(box_info.map_or(0, |b| b.permanent_id));
                w.u8(mac.auxChannelIndex);
                w.u8(mac.range_startStep);
                w.u8(mac.range_endStep);
            }
        }
        MSP_MODE_RANGES_EXTRA => {
            w.u8(MAX_MODE_ACTIVATION_CONDITION_COUNT as u8);
            for i in 0..MAX_MODE_ACTIVATION_CONDITION_COUNT {
                let mac = cfg.get_at::<ModeActivationConditions>(i);
                let box_info = find_box_by_box_id(mac.modeId);
                let linked_box = find_box_by_box_id(mac.linkedTo);
                w.u8(box_info.map_or(0, |b| b.permanent_id));
                w.u8(mac.modeLogic);
                w.u8(linked_box.map_or(0, |b| b.permanent_id));
            }
        }
        MSP_ADJUSTMENT_RANGES => {
            for i in 0..MAX_ADJUSTMENT_RANGE_COUNT {
                let adj = cfg.get_at::<AdjustmentRanges>(i);
                w.u8(0); // was adjRange->adjustmentIndex
                w.u8(adj.auxChannelIndex);
                w.u8(adj.range_startStep);
                w.u8(adj.range_endStep);
                w.u8(adj.adjustmentConfig);
                w.u8(adj.auxSwitchChannelIndex);
                w.u16(adj.adjustmentCenter);
                w.u16(adj.adjustmentScale);
            }
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand` (msp.c:3155-3213)
pub fn set(cmd: u16, r: &mut Reader, _live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_MODE_RANGE => Some(set_mode_range(r, cfg)),
        MSP_SET_ADJUSTMENT_RANGE => Some(set_adjustment_range(r, cfg)),
        _ => None,
    }
}

/// C: `MSP_SET_MODE_RANGE` (msp.c:3155-3184): Was vor einem `return MSP_RESULT_ERROR`
/// schon geschrieben wurde, bleibt geschrieben.
fn set_mode_range(r: &mut Reader, cfg: &mut Config) -> MspResult {
    let i = r.u8();
    if i as usize >= MAX_MODE_ACTIVATION_CONDITION_COUNT {
        return MspResult::Error;
    }
    let permanent_id = r.u8();
    let box_info = find_box_by_permanent_id(permanent_id);
    let aux_channel_index = r.u8();
    if box_info.is_none() || aux_channel_index >= MAX_AUX_CHANNEL_COUNT {
        return MspResult::Error;
    }
    let box_id = box_info.map_or(0, |b| b.id);
    let mac = cfg.get_at_mut::<ModeActivationConditions>(i as usize);
    mac.modeId = box_id;
    mac.auxChannelIndex = aux_channel_index;
    mac.range_startStep = u8_in(r, 0, MAX_MODE_RANGE_STEP);
    mac.range_endStep = u8_in(r, 0, MAX_MODE_RANGE_STEP);
    if r.remaining() != 0 {
        mac.modeLogic = u8_in(r, 0, MODELOGIC_AND);
        let linked_permanent_id = r.u8();
        let linked_box = find_box_by_permanent_id(linked_permanent_id);
        if linked_box.is_none() {
            return MspResult::Error;
        }
        mac.linkedTo = linked_box.map_or(0, |b| b.id);
    }
    // rcControlsInit() ist Laufzeitzustand, ändern nicht die PG-Konfiguration.
    MspResult::Ack
}

/// C: `MSP_SET_ADJUSTMENT_RANGE` (msp.c:3186-3213): erst alles prüfen, dann übernehmen.
fn set_adjustment_range(r: &mut Reader, cfg: &mut Config) -> MspResult {
    let i = r.u8();
    if i as usize >= MAX_ADJUSTMENT_RANGE_COUNT {
        return MspResult::Error;
    }
    r.u8(); // was adjRange->adjustmentIndex
    let aux_channel_index = r.u8();
    let start_step = u8_in(r, 0, MAX_MODE_RANGE_STEP);
    let end_step = u8_in(r, 0, MAX_MODE_RANGE_STEP);
    let adjustment_config = r.u8();
    let aux_switch_channel_index = r.u8();
    if aux_channel_index >= MAX_AUX_CHANNEL_COUNT
        || adjustment_config >= ADJUSTMENT_FUNCTION_COUNT
        || aux_switch_channel_index >= MAX_AUX_CHANNEL_COUNT
    {
        return MspResult::Error;
    }
    let adj = cfg.get_at_mut::<AdjustmentRanges>(i as usize);
    adj.auxChannelIndex = aux_channel_index;
    adj.range_startStep = start_step;
    adj.range_endStep = end_step;
    adj.adjustmentConfig = adjustment_config;
    adj.auxSwitchChannelIndex = aux_switch_channel_index;
    if r.remaining() >= 4 {
        adj.adjustmentCenter = r.u16();
        adj.adjustmentScale = r.u16();
    }
    // activeAdjustmentRangeReset() ist Laufzeitzustand, ändern nicht die PG-Konfiguration.
    MspResult::Ack
}
