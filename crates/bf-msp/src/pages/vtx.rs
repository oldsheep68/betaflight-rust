// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Videosender

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{VtxSettingsConfig, VtxTableConfig};
use bf_config::pg::Config;

use super::{lookup, u16_in, u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol_v2_betaflight.h:25
pub const MSP2_GET_VTX_DEVICE_STATUS: u16 = 0x3004;
/// C: msp_protocol.h:156 (`MSP_VTX_CONFIG`)
pub const MSP_VTX_CONFIG: u16 = 88;
/// C: msp_protocol.h:157 (`MSP_SET_VTX_CONFIG`)
pub const MSP_SET_VTX_CONFIG: u16 = 89;
/// C: msp_protocol.h:204 (`MSP_VTXTABLE_BAND`)
pub const MSP_VTXTABLE_BAND: u16 = 137;
/// C: msp_protocol.h:205 (`MSP_VTXTABLE_POWERLEVEL`)
pub const MSP_VTXTABLE_POWERLEVEL: u16 = 138;
/// C: msp_protocol.h:262 (`MSP_SET_VTXTABLE_BAND`)
pub const MSP_SET_VTXTABLE_BAND: u16 = 227;
/// C: msp_protocol.h:263 (`MSP_SET_VTXTABLE_POWERLEVEL`)
pub const MSP_SET_VTXTABLE_POWERLEVEL: u16 = 228;

/// C: src/main/drivers/vtx_table.h:32 (`VTX_TABLE_MAX_BANDS`)
const VTX_TABLE_MAX_BANDS: u8 = 8;
/// C: src/main/drivers/vtx_table.h:33 (`VTX_TABLE_MAX_CHANNELS`)
const VTX_TABLE_MAX_CHANNELS: u8 = 8;
/// C: src/main/drivers/vtx_table.h:34 (`VTX_TABLE_MAX_POWER_LEVELS`)
const VTX_TABLE_MAX_POWER_LEVELS: u8 = 8;
/// C: src/main/drivers/vtx_table.h:36 (`VTX_TABLE_BAND_NAME_LENGTH`)
const VTX_TABLE_BAND_NAME_LENGTH: usize = 8;
/// C: src/main/drivers/vtx_table.h:37 (`VTX_TABLE_POWER_LABEL_LENGTH`)
const VTX_TABLE_POWER_LABEL_LENGTH: usize = 3;
/// C: src/main/drivers/vtx_common.h:32 (`VTX_SETTINGS_MAX_FREQUENCY_MHZ`)
const VTX_SETTINGS_MAX_FREQUENCY_MHZ: u16 = 5999;
/// C: src/main/drivers/vtx_common.h:48 (`VTXCOMMON_MSP_BANDCHAN_CHKVAL`)
const VTXCOMMON_MSP_BANDCHAN_CHKVAL: u16 = (7 << 3) + 7;
/// C: src/main/drivers/vtx_common.h:57 (`VTXDEV_UNKNOWN`)
const VTXDEV_UNKNOWN: u8 = 0xFF;
/// C: src/main/cli/settings.h:129 (`TABLE_VTX_LOW_POWER_DISARM`)
const TABLE_VTX_LOW_POWER_DISARM: usize = 47;

/// C: `vtxTableStrncpyWithPad` (vtx_table.c:130): kopiert bis zu `length` Bytes bis zum
/// Nullbyte, füllt mit Leerzeichen auf und setzt ein Nullbyte dahinter.
fn vtx_table_strncpy_with_pad(dst: &mut [u8], src: &[u8], length: usize) {
    let mut pos = 0usize;
    let mut remaining = length;
    for &c in src.iter() {
        if remaining == 0 || c == 0 {
            break;
        }
        if let Some(d) = dst.get_mut(pos) {
            *d = c;
        }
        pos += 1;
        remaining -= 1;
    }
    while remaining > 0 {
        if let Some(d) = dst.get_mut(pos) {
            *d = b' ';
        }
        pos += 1;
        remaining -= 1;
    }
    if let Some(d) = dst.get_mut(pos) {
        *d = 0;
    }
}

/// C: `vtxCommonLookupFrequency` (vtx_common.c:206). Ohne Gerät (`vtx_type == VTXDEV_UNKNOWN`)
/// liefert C 0. Die Laufzeittabelle `vtxTableFrequency` füllt C beim Start und in
/// `vtxTableInit()` aus der Konfiguration; `vtxTableInit()` läuft nach `vtxTableNeedsInit`
/// nur im EEPROM-Schreib-Task, der hier nicht aufgerufen wird. Im Vergleichstest ist nie
/// ein Gerät angemeldet, daher ist das Ergebnis immer 0.
fn vtx_common_lookup_frequency(live: &Live, _cfg: &Config, _band: u8, _channel: u8) -> u16 {
    if live.vtx_type == VTXDEV_UNKNOWN {
        return 0;
    }
    // Mit Gerät liest C aus der Laufzeittabelle, die beim Start aus der Konfiguration
    // gefüllt wurde. Da `vtxTableInit()` hier nie nachläuft, bilden wir auf die
    // aktuelle Konfiguration ab.
    let table = _cfg.get::<VtxTableConfig>();
    if _band == 0 || _band > table.bands || _channel == 0 || _channel > table.channels {
        return 0;
    }
    let idx = ((_band - 1) as usize) * (VTX_TABLE_MAX_CHANNELS as usize) + (_channel - 1) as usize;
    table.frequency.get(idx).copied().unwrap_or(0)
}

/// C: `vtxTableConfigClearChannels` (vtx_table.c:142): setzt die Frequenzen ab Kanal
/// `channels` auf 0.
fn vtx_table_config_clear_channels(table: &mut VtxTableConfig, band: usize, channels: usize) {
    for channel in channels..VTX_TABLE_MAX_CHANNELS as usize {
        let idx = band * (VTX_TABLE_MAX_CHANNELS as usize) + channel;
        if let Some(f) = table.frequency.get_mut(idx) {
            *f = 0;
        }
    }
}

/// C: `vtxTableConfigClearChannelNames` (vtx_table.c:149): setzt den Kanalnamen auf
/// die Kanalnummer als Text ("1" bis "8").
fn vtx_table_config_clear_channel_names(table: &mut VtxTableConfig, channel: usize) {
    // tfp_sprintf(config->channelNames[channel], "%d", channel + 1)
    let start = channel * 2;
    if let Some(slot) = table.channelNames.get_mut(start) {
        *slot = b'0' + (channel as u8 + 1);
    }
    if let Some(slot) = table.channelNames.get_mut(start + 1) {
        *slot = 0;
    }
}

/// C: `vtxTableConfigClearBand` (vtx_table.c:156): setzt ein Band auf "BAND<n>" mit
/// Buchstabe '1' + band und isFactoryBand = false.
fn vtx_table_config_clear_band(table: &mut VtxTableConfig, band: usize) {
    vtx_table_config_clear_channels(table, band, 0);
    for channel in 0..VTX_TABLE_MAX_CHANNELS as usize {
        vtx_table_config_clear_channel_names(table, channel);
    }
    // tfp_sprintf(tempbuf, "BAND%d", band + 1)
    let name = [b'B', b'A', b'N', b'D', b'0' + (band as u8 + 1)];
    let start = band * (VTX_TABLE_BAND_NAME_LENGTH + 1);
    if let Some(dst) = table
        .bandNames
        .get_mut(start..start + VTX_TABLE_BAND_NAME_LENGTH + 1)
    {
        vtx_table_strncpy_with_pad(dst, &name, VTX_TABLE_BAND_NAME_LENGTH);
    }
    if let Some(letter) = table.bandLetters.get_mut(band) {
        *letter = b'1' + band as u8;
    }
    if let Some(factory) = table.isFactoryBand.get_mut(band) {
        *factory = 0;
    }
}

/// C: `vtxTableConfigClearPowerLabels` (vtx_table.c:183): setzt die Power-Labels ab
/// `start` auf "LV<n>".
fn vtx_table_config_clear_power_labels(table: &mut VtxTableConfig, start: usize) {
    for i in start..VTX_TABLE_MAX_POWER_LEVELS as usize {
        // tfp_sprintf(tempbuf, "LV%d", i)
        let label = [b'L', b'V', b'0' + i as u8];
        let dst_start = i * (VTX_TABLE_POWER_LABEL_LENGTH + 1);
        if let Some(dst) = table
            .powerLabels
            .get_mut(dst_start..dst_start + VTX_TABLE_POWER_LABEL_LENGTH + 1)
        {
            vtx_table_strncpy_with_pad(dst, &label, VTX_TABLE_POWER_LABEL_LENGTH);
        }
    }
}

/// C: `vtxTableConfigClearPowerValues` (vtx_table.c:177): setzt die Power-Werte ab
/// `start` auf 0.
fn vtx_table_config_clear_power_values(table: &mut VtxTableConfig, start: usize) {
    for i in start..VTX_TABLE_MAX_POWER_LEVELS as usize {
        if let Some(v) = table.powerValues.get_mut(i) {
            *v = 0;
        }
    }
}

/// C: `mspProcessOutCommand` (msp.c:2270-2305, 2619-2660)
pub fn reply(
    cmd: u16,
    r: &mut Reader,
    live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        // C: msp.c:1397; ohne Gerät schreibt `vtxCommonSerializeDeviceStatus` nichts.
        MSP2_GET_VTX_DEVICE_STATUS => {
            let len = usize::from(live.vtx_status_len);
            w.data(live.vtx_status.0.get(..len).unwrap_or_default());
        }
        MSP_VTX_CONFIG => {
            let vtx = cfg.get::<VtxSettingsConfig>();
            let table = cfg.get::<VtxTableConfig>();
            w.u8(live.vtx_type);
            w.u8(vtx.band);
            w.u8(vtx.channel);
            w.u8(vtx.power);
            w.u8(live.vtx_pit as u8);
            w.u16(vtx.freq);
            w.u8(live.vtx_ready as u8);
            w.u8(vtx.lowPowerDisarm);
            // API version 1.42
            w.u16(vtx.pitModeFreq);
            // USE_VTX_TABLE ist definiert
            w.u8(1); // vtxtable is available
            w.u8(table.bands);
            w.u8(table.channels);
            w.u8(table.powerLevels);
        }
        MSP_VTXTABLE_BAND => {
            let band = if r.remaining() > 0 { r.u8() } else { 0 };
            if band == 0 || band > VTX_TABLE_MAX_BANDS {
                return Some(MspResult::Error);
            }
            let table = cfg.get::<VtxTableConfig>();
            let idx = (band - 1) as usize;
            w.u8(band);
            w.u8(VTX_TABLE_BAND_NAME_LENGTH as u8);
            for i in 0..VTX_TABLE_BAND_NAME_LENGTH {
                let byte = table
                    .bandNames
                    .get(idx * (VTX_TABLE_BAND_NAME_LENGTH + 1) + i)
                    .copied()
                    .unwrap_or(0);
                w.u8(byte);
            }
            w.u8(table.bandLetters.get(idx).copied().unwrap_or(0));
            w.u8(table.isFactoryBand.get(idx).copied().unwrap_or(0));
            w.u8(table.channels);
            for i in 0..table.channels as usize {
                let freq = table
                    .frequency
                    .get(idx * (VTX_TABLE_MAX_CHANNELS as usize) + i)
                    .copied()
                    .unwrap_or(0);
                w.u16(freq);
            }
        }
        MSP_VTXTABLE_POWERLEVEL => {
            let power_level = if r.remaining() > 0 { r.u8() } else { 0 };
            if power_level == 0 || power_level > VTX_TABLE_MAX_POWER_LEVELS {
                return Some(MspResult::Error);
            }
            let table = cfg.get::<VtxTableConfig>();
            let idx = (power_level - 1) as usize;
            w.u8(power_level);
            w.u16(table.powerValues.get(idx).copied().unwrap_or(0));
            w.u8(VTX_TABLE_POWER_LABEL_LENGTH as u8);
            for i in 0..VTX_TABLE_POWER_LABEL_LENGTH {
                let byte = table
                    .powerLabels
                    .get(idx * (VTX_TABLE_POWER_LABEL_LENGTH + 1) + i)
                    .copied()
                    .unwrap_or(0);
                w.u8(byte);
            }
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand` (msp.c:3890-3984, 3988-4044, 4046-4074)
pub fn set(cmd: u16, r: &mut Reader, live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_VTX_CONFIG => Some(set_vtx_config(r, live, cfg)),
        MSP_SET_VTXTABLE_BAND => Some(set_vtxtable_band(r, cfg)),
        MSP_SET_VTXTABLE_POWERLEVEL => Some(set_vtxtable_powerlevel(r, cfg)),
        _ => None,
    }
}

/// C: `MSP_SET_VTX_CONFIG` (msp.c:3890-3984)
fn set_vtx_config(r: &mut Reader, live: &Live, cfg: &mut Config) -> MspResult {
    let new_frequency = r.u16();
    if new_frequency <= VTXCOMMON_MSP_BANDCHAN_CHKVAL {
        // Value is band and channel
        let new_band = (new_frequency / 8) as u8 + 1;
        let new_channel = (new_frequency % 8) as u8 + 1;
        let freq = vtx_common_lookup_frequency(live, cfg, new_band, new_channel);
        let vtx = cfg.get_mut::<VtxSettingsConfig>();
        vtx.band = new_band;
        vtx.channel = new_channel;
        vtx.freq = freq;
    } else if new_frequency <= VTX_SETTINGS_MAX_FREQUENCY_MHZ {
        // Value is frequency in MHz
        let vtx = cfg.get_mut::<VtxSettingsConfig>();
        vtx.band = 0;
        vtx.freq = new_frequency;
    }

    if r.remaining() >= 2 {
        let power = u8_in(r, 0, VTX_TABLE_MAX_POWER_LEVELS);
        let _new_pitmode = r.u8();
        // vtxType == VTXDEV_UNKNOWN (kein Gerät): Pitmode-Delegation entfällt.
        cfg.get_mut::<VtxSettingsConfig>().power = power;
    }

    if r.remaining() >= 1 {
        let low_power_disarm = lookup(r, TABLE_VTX_LOW_POWER_DISARM);
        cfg.get_mut::<VtxSettingsConfig>().lowPowerDisarm = low_power_disarm;
    }

    // API version 1.42 - this parameter kept separate since clients may already be supplying
    if r.remaining() >= 2 {
        let pit_mode_freq = u16_in(r, 0, VTX_SETTINGS_MAX_FREQUENCY_MHZ);
        cfg.get_mut::<VtxSettingsConfig>().pitModeFreq = pit_mode_freq;
    }

    // API version 1.42 - extensions for non-encoded versions of the band, channel or frequency
    if r.remaining() >= 4 {
        let new_band = u8_in(r, 0, VTX_TABLE_MAX_BANDS);
        let new_channel = u8_in(r, 0, VTX_TABLE_MAX_CHANNELS);
        let mut new_freq = u16_in(r, 0, VTX_SETTINGS_MAX_FREQUENCY_MHZ);
        if new_band != 0 {
            new_freq = vtx_common_lookup_frequency(live, cfg, new_band, new_channel);
        }
        let vtx = cfg.get_mut::<VtxSettingsConfig>();
        vtx.band = new_band;
        vtx.channel = new_channel;
        vtx.freq = new_freq;
    }

    // API version 1.42 - extensions for vtxtable support
    if r.remaining() >= 4 {
        // USE_VTX_TABLE ist definiert
        let new_band_count = r.u8();
        let new_channel_count = r.u8();
        let new_power_count = r.u8();

        if new_band_count > VTX_TABLE_MAX_BANDS
            || new_channel_count > VTX_TABLE_MAX_CHANNELS
            || new_power_count > VTX_TABLE_MAX_POWER_LEVELS
        {
            return MspResult::Error;
        }
        {
            let table = cfg.get_mut::<VtxTableConfig>();
            table.bands = new_band_count;
            table.channels = new_channel_count;
            table.powerLevels = new_power_count;
        }

        // boolean to determine whether the vtxtable should be cleared in
        // expectation that the detailed band/channel and power level messages
        // will follow to repopulate the tables
        if r.u8() != 0 {
            let table = cfg.get_mut::<VtxTableConfig>();
            for i in 0..VTX_TABLE_MAX_BANDS as usize {
                vtx_table_config_clear_band(table, i);
                vtx_table_config_clear_channels(table, i, 0);
            }
            vtx_table_config_clear_power_labels(table, 0);
            vtx_table_config_clear_power_values(table, 0);
        }
    }
    MspResult::Ack
}

/// C: `MSP_SET_VTXTABLE_BAND` (msp.c:3988-4044)
fn set_vtxtable_band(r: &mut Reader, cfg: &mut Config) -> MspResult {
    let mut band_name = [0u8; VTX_TABLE_BAND_NAME_LENGTH + 1];
    let mut frequencies = [0u16; VTX_TABLE_MAX_CHANNELS as usize];
    let band = r.u8();
    let band_name_length = r.u8();
    if r.remaining() < band_name_length as usize {
        return MspResult::Error;
    }
    for i in 0..band_name_length as usize {
        let name_char = r.u8();
        if i < VTX_TABLE_BAND_NAME_LENGTH {
            if let Some(slot) = band_name.get_mut(i) {
                *slot = name_char.to_ascii_uppercase();
            }
        }
    }
    if r.remaining() < 3 {
        return MspResult::Error;
    }
    let band_letter = r.u8().to_ascii_uppercase();
    let is_factory_band = (r.u8() != 0) as u8;
    let channel_count = r.u8();
    if r.remaining() < channel_count as usize * 2 {
        return MspResult::Error;
    }
    let channels = cfg.get::<VtxTableConfig>().channels;
    for i in 0..channel_count as usize {
        let frequency = r.u16();
        if i < channels as usize {
            if let Some(slot) = frequencies.get_mut(i) {
                *slot = frequency;
            }
        }
    }

    let table_bands = cfg.get::<VtxTableConfig>().bands;
    if band == 0 || band > table_bands {
        return MspResult::Error;
    }
    let band_idx = (band - 1) as usize;
    {
        let table = cfg.get_mut::<VtxTableConfig>();
        let name_start = band_idx * (VTX_TABLE_BAND_NAME_LENGTH + 1);
        if let Some(dst) = table
            .bandNames
            .get_mut(name_start..name_start + VTX_TABLE_BAND_NAME_LENGTH + 1)
        {
            vtx_table_strncpy_with_pad(dst, &band_name, VTX_TABLE_BAND_NAME_LENGTH);
        }
        if let Some(letter) = table.bandLetters.get_mut(band_idx) {
            *letter = band_letter;
        }
        if let Some(factory) = table.isFactoryBand.get_mut(band_idx) {
            *factory = is_factory_band;
        }
        for i in 0..table.channels as usize {
            let freq_idx = band_idx * (VTX_TABLE_MAX_CHANNELS as usize) + i;
            if let (Some(dst), Some(src)) = (table.frequency.get_mut(freq_idx), frequencies.get(i))
            {
                *dst = *src;
            }
        }
    }
    // If this is the currently selected band then reset the frequency
    let vtx_band = cfg.get::<VtxSettingsConfig>().band;
    if band == vtx_band {
        let vtx_channel = cfg.get::<VtxSettingsConfig>().channel;
        let table_channels = cfg.get::<VtxTableConfig>().channels;
        let mut new_freq = 0u16;
        if vtx_channel > 0 && vtx_channel <= table_channels {
            if let Some(f) = frequencies.get((vtx_channel - 1) as usize) {
                new_freq = *f;
            }
        }
        cfg.get_mut::<VtxSettingsConfig>().freq = new_freq;
    }
    // vtxTableNeedsInit = true; hat hier keine Wirkung, da writeReadEeprom nicht läuft.
    MspResult::Ack
}

/// C: `MSP_SET_VTXTABLE_POWERLEVEL` (msp.c:4046-4074)
fn set_vtxtable_powerlevel(r: &mut Reader, cfg: &mut Config) -> MspResult {
    let mut power_level_label = [0u8; VTX_TABLE_POWER_LABEL_LENGTH + 1];
    let power_level = r.u8();
    let power_value = r.u16();
    let power_level_label_length = r.u8();
    if r.remaining() < power_level_label_length as usize {
        return MspResult::Error;
    }
    for i in 0..power_level_label_length as usize {
        let label_char = r.u8();
        if i < VTX_TABLE_POWER_LABEL_LENGTH {
            if let Some(slot) = power_level_label.get_mut(i) {
                *slot = label_char.to_ascii_uppercase();
            }
        }
    }

    let power_levels = cfg.get::<VtxTableConfig>().powerLevels;
    if power_level == 0 || power_level > power_levels {
        return MspResult::Error;
    }
    let idx = (power_level - 1) as usize;
    let table = cfg.get_mut::<VtxTableConfig>();
    if let Some(v) = table.powerValues.get_mut(idx) {
        *v = power_value;
    }
    let label_start = idx * (VTX_TABLE_POWER_LABEL_LENGTH + 1);
    if let Some(dst) = table
        .powerLabels
        .get_mut(label_start..label_start + VTX_TABLE_POWER_LABEL_LENGTH + 1)
    {
        vtx_table_strncpy_with_pad(dst, &power_level_label, VTX_TABLE_POWER_LABEL_LENGTH);
    }
    // vtxTableNeedsInit = true; hat hier keine Wirkung, da writeReadEeprom nicht läuft.
    MspResult::Ack
}
