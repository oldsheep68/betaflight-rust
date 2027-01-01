// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Befehle `vtx` und `vtxtable` samt ihren Abschnitten in `dump` und `diff`.
//! Band, Kanal und Leistung zählen ab 1, 0 bedeutet unverändert
//! (`cli.c:3525` ff.).

use crate::beeper::channel_range;
use crate::print::Out;
use crate::section::{atoi, count_error, errorf_line, next_arg, printf_line, range_error, Dump};
use bf_config::gen_pg::{VtxConfig, VtxTableConfig};
use bf_config::pg::Config;
use core::fmt::{self, Write};

pub type H = Option<&'static str>;

/// C: `MAX_CHANNEL_ACTIVATION_CONDITION_COUNT` (`src/main/io/vtx_control.h:32`)
const MAX_CHANNEL_ACTIVATION_CONDITION_COUNT: i32 = 10;

/// C: `MAX_AUX_CHANNEL_COUNT` (`src/main/rx/rx.h:84`)
const MAX_AUX_CHANNEL_COUNT: i32 = 14;

/// C: `CHANNEL_RANGE_MIN` (`src/main/fc/rc_modes.h:103`)
const CHANNEL_RANGE_MIN: i32 = 900;

/// C: `VTX_TABLE_MAX_BANDS` / `VTX_TABLE_MAX_CHANNELS` /
/// `VTX_TABLE_MAX_POWER_LEVELS` (`src/main/drivers/vtx_table.h:20` ff.,
/// SITL-Build mit `USE_VTX_TABLE`)
const VTX_TABLE_MAX_BANDS: usize = 8;
const VTX_TABLE_MAX_CHANNELS: usize = 8;
const VTX_TABLE_MAX_POWER_LEVELS: usize = 8;

/// C: `VTX_TABLE_BAND_NAME_LENGTH` (`src/main/drivers/vtx_table.h:27`)
const VTX_TABLE_BAND_NAME_LENGTH: usize = 8;

/// C: `VTX_TABLE_POWER_LABEL_LENGTH` (`src/main/drivers/vtx_table.h:28`)
const VTX_TABLE_POWER_LABEL_LENGTH: usize = 3;

/// C: `VTX_TABLE_CHANNEL_NAME_LENGTH` (`src/main/drivers/vtx_table.h:29`)
const VTX_TABLE_CHANNEL_NAME_LENGTH: usize = 1;

/// C: `MODE_STEP_TO_CHANNEL_VALUE` (`src/main/fc/rc_modes.h:106`)
fn step_to_channel_value(step: u8) -> u32 {
    CHANNEL_RANGE_MIN as u32 + 25 * u32::from(step)
}

/// C: `vtxChannelActivationCondition_t`
/// (`src/main/io/vtx_control.h:41` ff.):
/// `(auxChannelIndex, band, channel, power, range_startStep, range_endStep)`.
type Cond = (u8, u8, u8, u8, u8, u8);

/// C: Zugriff auf `vtxChannelActivationConditions[i]`.
fn cond_get(c: &VtxConfig, i: usize) -> Cond {
    match i {
        0 => (
            c.vtxChannelActivationConditions_0_auxChannelIndex,
            c.vtxChannelActivationConditions_0_band,
            c.vtxChannelActivationConditions_0_channel,
            c.vtxChannelActivationConditions_0_power,
            c.vtxChannelActivationConditions_0_range_startStep,
            c.vtxChannelActivationConditions_0_range_endStep,
        ),
        1 => (
            c.vtxChannelActivationConditions_1_auxChannelIndex,
            c.vtxChannelActivationConditions_1_band,
            c.vtxChannelActivationConditions_1_channel,
            c.vtxChannelActivationConditions_1_power,
            c.vtxChannelActivationConditions_1_range_startStep,
            c.vtxChannelActivationConditions_1_range_endStep,
        ),
        2 => (
            c.vtxChannelActivationConditions_2_auxChannelIndex,
            c.vtxChannelActivationConditions_2_band,
            c.vtxChannelActivationConditions_2_channel,
            c.vtxChannelActivationConditions_2_power,
            c.vtxChannelActivationConditions_2_range_startStep,
            c.vtxChannelActivationConditions_2_range_endStep,
        ),
        3 => (
            c.vtxChannelActivationConditions_3_auxChannelIndex,
            c.vtxChannelActivationConditions_3_band,
            c.vtxChannelActivationConditions_3_channel,
            c.vtxChannelActivationConditions_3_power,
            c.vtxChannelActivationConditions_3_range_startStep,
            c.vtxChannelActivationConditions_3_range_endStep,
        ),
        4 => (
            c.vtxChannelActivationConditions_4_auxChannelIndex,
            c.vtxChannelActivationConditions_4_band,
            c.vtxChannelActivationConditions_4_channel,
            c.vtxChannelActivationConditions_4_power,
            c.vtxChannelActivationConditions_4_range_startStep,
            c.vtxChannelActivationConditions_4_range_endStep,
        ),
        5 => (
            c.vtxChannelActivationConditions_5_auxChannelIndex,
            c.vtxChannelActivationConditions_5_band,
            c.vtxChannelActivationConditions_5_channel,
            c.vtxChannelActivationConditions_5_power,
            c.vtxChannelActivationConditions_5_range_startStep,
            c.vtxChannelActivationConditions_5_range_endStep,
        ),
        6 => (
            c.vtxChannelActivationConditions_6_auxChannelIndex,
            c.vtxChannelActivationConditions_6_band,
            c.vtxChannelActivationConditions_6_channel,
            c.vtxChannelActivationConditions_6_power,
            c.vtxChannelActivationConditions_6_range_startStep,
            c.vtxChannelActivationConditions_6_range_endStep,
        ),
        7 => (
            c.vtxChannelActivationConditions_7_auxChannelIndex,
            c.vtxChannelActivationConditions_7_band,
            c.vtxChannelActivationConditions_7_channel,
            c.vtxChannelActivationConditions_7_power,
            c.vtxChannelActivationConditions_7_range_startStep,
            c.vtxChannelActivationConditions_7_range_endStep,
        ),
        8 => (
            c.vtxChannelActivationConditions_8_auxChannelIndex,
            c.vtxChannelActivationConditions_8_band,
            c.vtxChannelActivationConditions_8_channel,
            c.vtxChannelActivationConditions_8_power,
            c.vtxChannelActivationConditions_8_range_startStep,
            c.vtxChannelActivationConditions_8_range_endStep,
        ),
        9 => (
            c.vtxChannelActivationConditions_9_auxChannelIndex,
            c.vtxChannelActivationConditions_9_band,
            c.vtxChannelActivationConditions_9_channel,
            c.vtxChannelActivationConditions_9_power,
            c.vtxChannelActivationConditions_9_range_startStep,
            c.vtxChannelActivationConditions_9_range_endStep,
        ),
        _ => (0, 0, 0, 0, 0, 0),
    }
}

/// C: Schreiben von `vtxChannelActivationConditions[i]`.
fn cond_set(c: &mut VtxConfig, i: usize, v: Cond) {
    match i {
        0 => {
            c.vtxChannelActivationConditions_0_auxChannelIndex = v.0;
            c.vtxChannelActivationConditions_0_band = v.1;
            c.vtxChannelActivationConditions_0_channel = v.2;
            c.vtxChannelActivationConditions_0_power = v.3;
            c.vtxChannelActivationConditions_0_range_startStep = v.4;
            c.vtxChannelActivationConditions_0_range_endStep = v.5;
        }
        1 => {
            c.vtxChannelActivationConditions_1_auxChannelIndex = v.0;
            c.vtxChannelActivationConditions_1_band = v.1;
            c.vtxChannelActivationConditions_1_channel = v.2;
            c.vtxChannelActivationConditions_1_power = v.3;
            c.vtxChannelActivationConditions_1_range_startStep = v.4;
            c.vtxChannelActivationConditions_1_range_endStep = v.5;
        }
        2 => {
            c.vtxChannelActivationConditions_2_auxChannelIndex = v.0;
            c.vtxChannelActivationConditions_2_band = v.1;
            c.vtxChannelActivationConditions_2_channel = v.2;
            c.vtxChannelActivationConditions_2_power = v.3;
            c.vtxChannelActivationConditions_2_range_startStep = v.4;
            c.vtxChannelActivationConditions_2_range_endStep = v.5;
        }
        3 => {
            c.vtxChannelActivationConditions_3_auxChannelIndex = v.0;
            c.vtxChannelActivationConditions_3_band = v.1;
            c.vtxChannelActivationConditions_3_channel = v.2;
            c.vtxChannelActivationConditions_3_power = v.3;
            c.vtxChannelActivationConditions_3_range_startStep = v.4;
            c.vtxChannelActivationConditions_3_range_endStep = v.5;
        }
        4 => {
            c.vtxChannelActivationConditions_4_auxChannelIndex = v.0;
            c.vtxChannelActivationConditions_4_band = v.1;
            c.vtxChannelActivationConditions_4_channel = v.2;
            c.vtxChannelActivationConditions_4_power = v.3;
            c.vtxChannelActivationConditions_4_range_startStep = v.4;
            c.vtxChannelActivationConditions_4_range_endStep = v.5;
        }
        5 => {
            c.vtxChannelActivationConditions_5_auxChannelIndex = v.0;
            c.vtxChannelActivationConditions_5_band = v.1;
            c.vtxChannelActivationConditions_5_channel = v.2;
            c.vtxChannelActivationConditions_5_power = v.3;
            c.vtxChannelActivationConditions_5_range_startStep = v.4;
            c.vtxChannelActivationConditions_5_range_endStep = v.5;
        }
        6 => {
            c.vtxChannelActivationConditions_6_auxChannelIndex = v.0;
            c.vtxChannelActivationConditions_6_band = v.1;
            c.vtxChannelActivationConditions_6_channel = v.2;
            c.vtxChannelActivationConditions_6_power = v.3;
            c.vtxChannelActivationConditions_6_range_startStep = v.4;
            c.vtxChannelActivationConditions_6_range_endStep = v.5;
        }
        7 => {
            c.vtxChannelActivationConditions_7_auxChannelIndex = v.0;
            c.vtxChannelActivationConditions_7_band = v.1;
            c.vtxChannelActivationConditions_7_channel = v.2;
            c.vtxChannelActivationConditions_7_power = v.3;
            c.vtxChannelActivationConditions_7_range_startStep = v.4;
            c.vtxChannelActivationConditions_7_range_endStep = v.5;
        }
        8 => {
            c.vtxChannelActivationConditions_8_auxChannelIndex = v.0;
            c.vtxChannelActivationConditions_8_band = v.1;
            c.vtxChannelActivationConditions_8_channel = v.2;
            c.vtxChannelActivationConditions_8_power = v.3;
            c.vtxChannelActivationConditions_8_range_startStep = v.4;
            c.vtxChannelActivationConditions_8_range_endStep = v.5;
        }
        9 => {
            c.vtxChannelActivationConditions_9_auxChannelIndex = v.0;
            c.vtxChannelActivationConditions_9_band = v.1;
            c.vtxChannelActivationConditions_9_channel = v.2;
            c.vtxChannelActivationConditions_9_power = v.3;
            c.vtxChannelActivationConditions_9_range_startStep = v.4;
            c.vtxChannelActivationConditions_9_range_endStep = v.5;
        }
        _ => {}
    }
}

/// C: `printVtx` (`cli.c:3471` ff.). Zeile:
/// `vtx %u %u %u %u %u %u %u` mit Index, aux, band, channel, power und
/// den beiden Bereichsschritten als Kanalwerte.
#[inline(never)]
pub fn print_vtx(d: &mut Dump, cfg: &Config, mut h: H) {
    h = d.heading(h, false);
    let config = cfg.get::<VtxConfig>();
    for i in 0..MAX_CHANNEL_ACTIVATION_CONDITION_COUNT as usize {
        let cur = cond_get(config, i);
        let mut equals_default = false;
        if let Some(def) = d.default_of::<VtxConfig>(cfg, 0) {
            let dcond = cond_get(&def, i);
            equals_default = cur == dcond;
            h = d.heading(h, !equals_default);
            d.default_line(
                equals_default,
                format_args!(
                    "vtx {i} {} {} {} {} {} {}",
                    dcond.0,
                    dcond.1,
                    dcond.2,
                    dcond.3,
                    step_to_channel_value(dcond.4),
                    step_to_channel_value(dcond.5)
                ),
            );
        }
        d.line(
            equals_default,
            format_args!(
                "vtx {i} {} {} {} {} {} {}",
                cur.0,
                cur.1,
                cur.2,
                cur.3,
                step_to_channel_value(cur.4),
                step_to_channel_value(cur.5)
            ),
        );
    }
}

/// C: `cliVtx` (`cli.c:3525` ff.). Leere Zeile: `printVtx` ohne
/// Standardwerte. Sonst Index, aux, band, channel, power und zwei
/// Bereichsargumente; bei `validArgumentCount != 6` wird die Bedingung
/// genullt und der Fehler `INVALID ARGUMENT COUNT` gezeigt.
#[inline(never)]
pub fn cmd_vtx(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        let mut d = Dump::command(out);
        print_vtx(&mut d, cfg, None);
        return;
    }
    // Grenzen aus der aktuellen VtxTableConfig, wie in C vor dem Parsen
    // gelesen (`cli.c:3532` ff.).
    let table = cfg.get::<VtxTableConfig>();
    let max_band = i32::from(table.bands);
    let max_channel = i32::from(table.channels);
    let max_power = i32::from(table.powerLevels);

    let i = atoi(args);
    if (0..MAX_CHANNEL_ACTIVATION_CONDITION_COUNT).contains(&i) {
        let mut cond = cond_get(cfg.get::<VtxConfig>(), i as usize);
        let mut valid = 0u8;
        let mut ptr: Option<&str> = args.get(1..);
        // auxChannelIndex
        if let Some(p) = ptr.and_then(|r| next_arg(r)) {
            ptr = Some(p);
            let val = atoi(p);
            if (0..MAX_AUX_CHANNEL_COUNT).contains(&val) {
                cond.0 = val as u8;
                valid += 1;
            }
        }
        // band
        if let Some(p) = ptr.and_then(|r| next_arg(r)) {
            ptr = Some(p);
            let val = atoi(p);
            if (0..=max_band).contains(&val) {
                cond.1 = val as u8;
                valid += 1;
            }
        }
        // channel
        if let Some(p) = ptr.and_then(|r| next_arg(r)) {
            ptr = Some(p);
            let val = atoi(p);
            if (0..=max_channel).contains(&val) {
                cond.2 = val as u8;
                valid += 1;
            }
        }
        // power
        if let Some(p) = ptr.and_then(|r| next_arg(r)) {
            ptr = Some(p);
            let val = atoi(p);
            if (0..=max_power).contains(&val) {
                cond.3 = val as u8;
                valid += 1;
            }
        }
        // Bereich
        let (_rest, start, end, range_valid) = channel_range(ptr);
        if let Some(s) = start {
            cond.4 = s;
        }
        if let Some(e) = end {
            cond.5 = e;
        }
        valid += range_valid;
        if valid != 6 {
            cond_set(cfg.get_mut::<VtxConfig>(), i as usize, (0, 0, 0, 0, 0, 0));
            count_error(out, name);
            return;
        }
        cond_set(cfg.get_mut::<VtxConfig>(), i as usize, cond);
        printf_line(
            out,
            format_args!(
                "vtx {i} {} {} {} {} {} {}",
                cond.0,
                cond.1,
                cond.2,
                cond.3,
                step_to_channel_value(cond.4),
                step_to_channel_value(cond.5)
            ),
        );
    } else {
        range_error(
            out,
            name,
            "INDEX",
            0,
            MAX_CHANNEL_ACTIVATION_CONDITION_COUNT - 1,
        );
    }
}

/// C: `strtok_r` mit Delimiter `" "` (`cli.c:3761` ff.): Trennt an
/// Leerzeichen, ueberspringt fuehrende Leerzeichen, leere Tokens
/// werden uebersprungen.
struct Tokens<'a> {
    rest: &'a str,
}

impl<'a> Tokens<'a> {
    fn new(rest: &'a str) -> Self {
        Self { rest }
    }

    fn next(&mut self) -> Option<&'a str> {
        let rest = self.rest.trim_start_matches(' ');
        if rest.is_empty() {
            self.rest = "";
            return None;
        }
        let end = rest.find(' ').unwrap_or(rest.len());
        let tok = rest.get(..end).unwrap_or("");
        self.rest = rest.get(end..).unwrap_or("");
        Some(tok)
    }
}

/// C: `strncpy` bis zum NUL, dann Auffuellen mit Leerzeichen und
/// Abschluss mit 0 (`vtxTableStrncpyWithPad`, `drivers/vtx_table.c:32`).
/// `dst` muss `length + 1` Bytes lang sein.
fn strncpy_with_pad(dst: &mut [u8], src: &[u8], length: usize) {
    let mut written = 0usize;
    for b in src.iter() {
        if written >= length || *b == 0 {
            break;
        }
        if let Some(slot) = dst.get_mut(written) {
            *slot = *b;
        }
        written += 1;
    }
    while written < length {
        if let Some(slot) = dst.get_mut(written) {
            *slot = b' ';
        }
        written += 1;
    }
    if let Some(slot) = dst.get_mut(length) {
        *slot = 0;
    }
}

/// C: `vtxTableConfigClearChannels` (`drivers/vtx_table.c:49`):
/// Frequenzen ab `channels` nullen.
fn clear_channels(table: &mut VtxTableConfig, band: usize, channels: usize) {
    for ch in channels..VTX_TABLE_MAX_CHANNELS {
        if let Some(slot) = table.frequency.get_mut(band * VTX_TABLE_MAX_CHANNELS + ch) {
            *slot = 0;
        }
    }
}

/// C: `vtxTableConfigClearChannelNames` (`drivers/vtx_table.c:60`):
/// Kanalnamen auf `"1"`..`"8"` zuruecksetzen.
fn clear_channel_names(table: &mut VtxTableConfig) {
    for ch in 0..VTX_TABLE_MAX_CHANNELS {
        if let Some(digit) = table
            .channelNames
            .get_mut(ch * (VTX_TABLE_CHANNEL_NAME_LENGTH + 1))
        {
            *digit = b'1' + ch as u8;
        }
        if let Some(zero) = table
            .channelNames
            .get_mut(ch * (VTX_TABLE_CHANNEL_NAME_LENGTH + 1) + 1)
        {
            *zero = 0;
        }
    }
}

/// C: `vtxTableConfigClearBand` (`drivers/vtx_table.c:70`): Frequenzen
/// nullen, Kanalnamen zuruecksetzen, Bandname auf `"BAND%d"`,
/// Bandbuchstabe auf `'1' + band`, `isFactoryBand` auf false.
fn clear_band(table: &mut VtxTableConfig, band: usize) {
    clear_channels(table, band, 0);
    clear_channel_names(table);
    // C: `tfp_sprintf(buf, "BAND%d", band + 1)` (`drivers/vtx_table.c:84`)
    let mut temp = [0u8; VTX_TABLE_BAND_NAME_LENGTH + 1];
    temp[0] = b'B';
    temp[1] = b'A';
    temp[2] = b'N';
    temp[3] = b'D';
    temp[4] = b'0' + band as u8 + 1;
    if let Some(row) = table.bandNames.get_mut(
        band * (VTX_TABLE_BAND_NAME_LENGTH + 1)
            ..band * (VTX_TABLE_BAND_NAME_LENGTH + 1) + VTX_TABLE_BAND_NAME_LENGTH + 1,
    ) {
        strncpy_with_pad(row, &temp, VTX_TABLE_BAND_NAME_LENGTH);
    }
    if let Some(slot) = table.bandLetters.get_mut(band) {
        *slot = b'1' + band as u8;
    }
    if let Some(slot) = table.isFactoryBand.get_mut(band) {
        *slot = 0;
    }
}

/// C: `vtxTableConfigClearPowerValues` (`drivers/vtx_table.c:86`):
/// Leistungsstufen ab `start` nullen.
fn clear_power_values(table: &mut VtxTableConfig, start: usize) {
    for i in start..VTX_TABLE_MAX_POWER_LEVELS {
        if let Some(slot) = table.powerValues.get_mut(i) {
            *slot = 0;
        }
    }
}

/// C: `vtxTableConfigClearPowerLabels` (`drivers/vtx_table.c:96`):
/// Leistungsnamen ab `start` auf `"LV%d"` zuruecksetzen.
fn clear_power_labels(table: &mut VtxTableConfig, start: usize) {
    for i in start..VTX_TABLE_MAX_POWER_LEVELS {
        // C: `tfp_sprintf(buf, "LV%d", i)` (`drivers/vtx_table.c:104`)
        let temp: [u8; VTX_TABLE_POWER_LABEL_LENGTH + 1] = [b'L', b'V', b'0' + i as u8, 0];
        if let Some(row) = table.powerLabels.get_mut(
            i * (VTX_TABLE_POWER_LABEL_LENGTH + 1)
                ..i * (VTX_TABLE_POWER_LABEL_LENGTH + 1) + VTX_TABLE_POWER_LABEL_LENGTH + 1,
        ) {
            strncpy_with_pad(row, &temp, VTX_TABLE_POWER_LABEL_LENGTH);
        }
    }
}

/// C: `strcasecmp` auf einem NUL-abgeschlossenen Bytefeld.
fn c_str_eq_ignore_case(a: &[u8], b: &[u8]) -> bool {
    let mut i = 0usize;
    loop {
        let ab = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        if ab == 0 || bb == 0 {
            return ab == bb;
        }
        if !ab.eq_ignore_ascii_case(&bb) {
            return false;
        }
        i += 1;
    }
}

/// C: `bandNames[band]` als `%s` (`printVtxTableBand`, `cli.c:3800` ff.):
/// Bytes bis zum ersten NUL.
struct BandName<'a> {
    table: &'a VtxTableConfig,
    band: usize,
}

impl fmt::Display for BandName<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(seg) = self.table.bandNames.get(
            self.band * (VTX_TABLE_BAND_NAME_LENGTH + 1)
                ..self.band * (VTX_TABLE_BAND_NAME_LENGTH + 1) + VTX_TABLE_BAND_NAME_LENGTH + 1,
        ) {
            for &b in seg {
                if b == 0 {
                    break;
                }
                f.write_char(b as char)?;
            }
        }
        Ok(())
    }
}

/// C: `strcasecmp` auf `bandNames[band]`.
fn band_name_eq(a: &VtxTableConfig, b: &VtxTableConfig, band: usize) -> bool {
    let seg_a = a.bandNames.get(
        band * (VTX_TABLE_BAND_NAME_LENGTH + 1)
            ..band * (VTX_TABLE_BAND_NAME_LENGTH + 1) + VTX_TABLE_BAND_NAME_LENGTH + 1,
    );
    let seg_b = b.bandNames.get(
        band * (VTX_TABLE_BAND_NAME_LENGTH + 1)
            ..band * (VTX_TABLE_BAND_NAME_LENGTH + 1) + VTX_TABLE_BAND_NAME_LENGTH + 1,
    );
    match (seg_a, seg_b) {
        (Some(a), Some(b)) => c_str_eq_ignore_case(a, b),
        _ => false,
    }
}

/// C: `strcasecmp` auf einem Leistungslabel (`printVtxTablePowerLabels`).
fn power_label_eq(a: &VtxTableConfig, b: &VtxTableConfig, i: usize) -> bool {
    let seg_a = a.powerLabels.get(
        i * (VTX_TABLE_POWER_LABEL_LENGTH + 1)
            ..i * (VTX_TABLE_POWER_LABEL_LENGTH + 1) + VTX_TABLE_POWER_LABEL_LENGTH + 1,
    );
    let seg_b = b.powerLabels.get(
        i * (VTX_TABLE_POWER_LABEL_LENGTH + 1)
            ..i * (VTX_TABLE_POWER_LABEL_LENGTH + 1) + VTX_TABLE_POWER_LABEL_LENGTH + 1,
    );
    match (seg_a, seg_b) {
        (Some(a), Some(b)) => c_str_eq_ignore_case(a, b),
        _ => false,
    }
}

/// C: `formatVtxTableBandFrequency` (`cli.c:3728` ff.): `" FACTORY"` bzw.
/// `" CUSTOM "` gefolgt von `" %4d"` je Kanal.
struct BandFreq<'a> {
    table: &'a VtxTableConfig,
    band: usize,
    channels: usize,
}

impl fmt::Display for BandFreq<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self
            .table
            .isFactoryBand
            .get(self.band)
            .copied()
            .unwrap_or(0)
            != 0
        {
            f.write_str(" FACTORY")?;
        } else {
            f.write_str(" CUSTOM ")?;
        }
        for ch in 0..self.channels {
            let v = self
                .table
                .frequency
                .get(self.band * VTX_TABLE_MAX_CHANNELS + ch)
                .copied()
                .unwrap_or(0);
            f.write_fmt(format_args!(" {:4}", v))?;
        }
        Ok(())
    }
}

/// C: `printVtxTablePowerValues`: `" %d"` je Stufe.
struct PowerValues<'a> {
    table: &'a VtxTableConfig,
    count: usize,
}

impl fmt::Display for PowerValues<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for i in 0..self.count {
            if let Some(v) = self.table.powerValues.get(i) {
                f.write_fmt(format_args!(" {v}"))?;
            }
        }
        Ok(())
    }
}

/// C: `printVtxTablePowerLabels`: `" "` plus Label je Stufe, bis zum
/// ersten Leerzeichen bzw. NUL (`cli.c:3940` ff.).
struct PowerLabels<'a> {
    table: &'a VtxTableConfig,
    count: usize,
}

impl fmt::Display for PowerLabels<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for i in 0..self.count {
            f.write_str(" ")?;
            if let Some(seg) = self.table.powerLabels.get(
                i * (VTX_TABLE_POWER_LABEL_LENGTH + 1)
                    ..i * (VTX_TABLE_POWER_LABEL_LENGTH + 1) + VTX_TABLE_POWER_LABEL_LENGTH + 1,
            ) {
                for &b in seg {
                    if b == b' ' || b == 0 {
                        break;
                    }
                    f.write_char(b as char)?;
                }
            }
        }
        Ok(())
    }
}

/// C: `printVtxTable` (`cli.c:3761` ff.): Abschnitte `bands`,
/// `channels`, je Band `band %d %s %c%s`, `powerlevels`,
/// `powervalues` und `powerlabels`. `equalsDefault` aus `memcmp` bzw.
/// `strcasecmp`; bei Bändern ueber alle `VTX_TABLE_MAX_CHANNELS`
/// Frequenzen, bei `powerlabels` ueber alle `VTX_TABLE_MAX_POWER_LEVELS`.
#[inline(never)]
pub fn print_vtxtable(d: &mut Dump, cfg: &Config, mut h: H) {
    h = d.heading(h, false);
    let current = *cfg.get::<VtxTableConfig>();
    let def = d.default_of::<VtxTableConfig>(cfg, 0);

    // bands
    let mut equals = false;
    if let Some(def) = def {
        equals = def.bands == current.bands;
        h = d.heading(h, !equals);
        d.default_line(equals, format_args!("vtxtable bands {}", def.bands));
    }
    d.line(equals, format_args!("vtxtable bands {}", current.bands));

    // channels
    let mut equals = false;
    if let Some(def) = def {
        equals = def.channels == current.channels;
        h = d.heading(h, !equals);
        d.default_line(equals, format_args!("vtxtable channels {}", def.channels));
    }
    d.line(
        equals,
        format_args!("vtxtable channels {}", current.channels),
    );

    // je Band
    for band in 0..current.bands as usize {
        let mut equals = false;
        if let Some(def) = def {
            let mut freq_eq = true;
            for ch in 0..VTX_TABLE_MAX_CHANNELS {
                let a = current
                    .frequency
                    .get(band * VTX_TABLE_MAX_CHANNELS + ch)
                    .copied()
                    .unwrap_or(0);
                let b = def
                    .frequency
                    .get(band * VTX_TABLE_MAX_CHANNELS + ch)
                    .copied()
                    .unwrap_or(0);
                if a != b {
                    freq_eq = false;
                }
            }
            equals = band_name_eq(&current, &def, band)
                && current.bandLetters.get(band).copied().unwrap_or(0)
                    == def.bandLetters.get(band).copied().unwrap_or(0)
                && freq_eq;
            h = d.heading(h, !equals);
            d.default_line(
                equals,
                format_args!(
                    "vtxtable band {} {} {}{}",
                    band + 1,
                    BandName { table: &def, band },
                    def.bandLetters.get(band).copied().unwrap_or(0) as char,
                    BandFreq {
                        table: &def,
                        band,
                        channels: def.channels as usize
                    }
                ),
            );
        }
        d.line(
            equals,
            format_args!(
                "vtxtable band {} {} {}{}",
                band + 1,
                BandName {
                    table: &current,
                    band
                },
                current.bandLetters.get(band).copied().unwrap_or(0) as char,
                BandFreq {
                    table: &current,
                    band,
                    channels: current.channels as usize
                }
            ),
        );
    }

    // powerlevels
    let mut equals = false;
    if let Some(def) = def {
        equals = def.powerLevels == current.powerLevels;
        h = d.heading(h, !equals);
        d.default_line(
            equals,
            format_args!("vtxtable powerlevels {}", def.powerLevels),
        );
    }
    d.line(
        equals,
        format_args!("vtxtable powerlevels {}", current.powerLevels),
    );

    // powervalues
    let mut equals = false;
    if let Some(def) = def {
        equals = current.powerValues == def.powerValues;
        h = d.heading(h, !equals);
        d.default_line(
            equals,
            format_args!(
                "vtxtable powervalues{}",
                PowerValues {
                    table: &def,
                    count: VTX_TABLE_MAX_POWER_LEVELS
                }
            ),
        );
    }
    d.line(
        equals,
        format_args!(
            "vtxtable powervalues{}",
            PowerValues {
                table: &current,
                count: current.powerLevels as usize
            }
        ),
    );

    // powerlabels
    let mut equals = false;
    if let Some(def) = def {
        let mut labels_eq = true;
        for i in 0..VTX_TABLE_MAX_POWER_LEVELS {
            if !power_label_eq(&current, &def, i) {
                labels_eq = false;
            }
        }
        equals = labels_eq;
        let _ = d.heading(h, !equals);
        d.default_line(
            equals,
            format_args!(
                "vtxtable powerlabels{}",
                PowerLabels {
                    table: &def,
                    count: VTX_TABLE_MAX_POWER_LEVELS
                }
            ),
        );
    }
    d.line(
        equals,
        format_args!(
            "vtxtable powerlabels{}",
            PowerLabels {
                table: &current,
                count: current.powerLevels as usize
            }
        ),
    );
}

/// C: `cliVtxTable` (`cli.c:3761` ff.). Subbefehle `bands`, `channels`,
/// `powerlevels`, `powervalues`, `powerlabels` und `band` (alle
/// Fall-insensitiv); ohne Argument `printVtxTable` mit `HIDE_UNUSED`
/// (ohne Wirkung, die Abschnitte filtern nichts aus).
#[inline(never)]
pub fn cmd_vtxtable(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    let mut tokens = Tokens::new(args);
    let Some(first) = tokens.next() else {
        let mut d = Dump::command(out);
        print_vtxtable(&mut d, cfg, None);
        return;
    };
    let table = cfg.get_mut::<VtxTableConfig>();

    if first.eq_ignore_ascii_case("bands") {
        // C: atoi(NULL) bei fehlendem Wert (UB); hier ohne Ausgabe.
        if let Some(tok) = tokens.next() {
            let bands = atoi(tok);
            if (0..=VTX_TABLE_MAX_BANDS as i32).contains(&bands) {
                let old_bands = table.bands as usize;
                if bands < old_bands as i32 {
                    for i in bands as usize..old_bands {
                        clear_band(table, i);
                    }
                }
                table.bands = bands as u8;
            } else {
                range_error(out, name, "BAND COUNT", 0, VTX_TABLE_MAX_BANDS as i32);
            }
        }
    } else if first.eq_ignore_ascii_case("channels") {
        // C: atoi(NULL) bei fehlendem Wert (UB); hier ohne Ausgabe.
        if let Some(tok) = tokens.next() {
            let channels = atoi(tok);
            if (0..=VTX_TABLE_MAX_CHANNELS as i32).contains(&channels) {
                let old_channels = table.channels as usize;
                if channels < old_channels as i32 {
                    for band in 0..VTX_TABLE_MAX_BANDS {
                        clear_channels(table, band, channels as usize);
                    }
                }
                table.channels = channels as u8;
            } else {
                range_error(out, name, "CHANNEL COUNT", 0, VTX_TABLE_MAX_CHANNELS as i32);
            }
        }
    } else if first.eq_ignore_ascii_case("powerlevels") {
        // C: kein Wert -> keine Ausgabe (`cli.c:3788` ff.).
        if let Some(tok) = tokens.next() {
            let levels = atoi(tok);
            if (0..=VTX_TABLE_MAX_POWER_LEVELS as i32).contains(&levels) {
                let old_levels = table.powerLevels as usize;
                if levels < old_levels as i32 {
                    clear_power_values(table, levels as usize);
                    clear_power_labels(table, levels as usize);
                }
                table.powerLevels = levels as u8;
            } else {
                range_error(
                    out,
                    name,
                    "POWER LEVEL COUNT",
                    0,
                    VTX_TABLE_MAX_POWER_LEVELS as i32,
                );
            }
        }
    } else if first.eq_ignore_ascii_case("powervalues") {
        let levels = table.powerLevels as usize;
        let mut power = [0u16; VTX_TABLE_MAX_POWER_LEVELS];
        let mut count = 0usize;
        while count < levels {
            let Some(tok) = tokens.next() else {
                break;
            };
            if let Some(slot) = power.get_mut(count) {
                *slot = atoi(tok) as u16;
            }
            count += 1;
        }
        if count < levels {
            errorf_line(
                out,
                name,
                format_args!("NOT ENOUGH VALUES (EXPECTED {})", levels),
            );
            return;
        }
        if tokens.next().is_some() {
            errorf_line(
                out,
                name,
                format_args!("TOO MANY VALUES (EXPECTED {})", levels),
            );
            return;
        }
        for i in 0..VTX_TABLE_MAX_POWER_LEVELS {
            if let Some(slot) = table.powerValues.get_mut(i) {
                *slot = power.get(i).copied().unwrap_or(0);
            }
        }
    } else if first.eq_ignore_ascii_case("powerlabels") {
        let levels = table.powerLevels as usize;
        let mut label = [[0u8; VTX_TABLE_POWER_LABEL_LENGTH + 1]; VTX_TABLE_MAX_POWER_LEVELS];
        let mut count = 0usize;
        while count < levels {
            let Some(tok) = tokens.next() else {
                break;
            };
            if let Some(row) = label.get_mut(count) {
                for (i, b) in tok.bytes().take(VTX_TABLE_POWER_LABEL_LENGTH).enumerate() {
                    if let Some(slot) = row.get_mut(i) {
                        *slot = b.to_ascii_uppercase();
                    }
                }
            }
            count += 1;
        }
        if count < levels {
            errorf_line(
                out,
                name,
                format_args!("NOT ENOUGH LABELS (EXPECTED {})", levels),
            );
            return;
        }
        if tokens.next().is_some() {
            errorf_line(
                out,
                name,
                format_args!("TOO MANY LABELS (EXPECTED {})", levels),
            );
            return;
        }
        for i in 0..count {
            let src: &[u8] = label.get(i).map_or(&[][..], |row| row);
            if let Some(row) = table.powerLabels.get_mut(
                i * (VTX_TABLE_POWER_LABEL_LENGTH + 1)
                    ..i * (VTX_TABLE_POWER_LABEL_LENGTH + 1) + VTX_TABLE_POWER_LABEL_LENGTH + 1,
            ) {
                strncpy_with_pad(row, src, VTX_TABLE_POWER_LABEL_LENGTH);
            }
        }
    } else if first.eq_ignore_ascii_case("band") {
        // C: ohne Bandnummer keine Ausgabe (`cli.c:3920` ff.).
        let Some(tok) = tokens.next() else {
            return;
        };
        let bands = table.bands as i32;
        let band = atoi(tok) - 1;
        if band < 0 || band >= bands {
            range_error(out, name, "BAND NUMBER", 1, bands);
            return;
        }
        // C: ohne Bandname keine Ausgabe (`cli.c:3940` ff.).
        let Some(tok) = tokens.next() else {
            return;
        };
        // Bandname: strncpy bis 8, dann Grossbuchstaben (`cli.c:3945` ff.).
        let mut bandname = [0u8; VTX_TABLE_BAND_NAME_LENGTH + 1];
        for (i, b) in tok.bytes().take(VTX_TABLE_BAND_NAME_LENGTH).enumerate() {
            if let Some(slot) = bandname.get_mut(i) {
                *slot = b.to_ascii_uppercase();
            }
        }
        // C: ohne Bandbuchstabe keine Ausgabe (`cli.c:3960` ff.).
        let Some(tok) = tokens.next() else {
            return;
        };
        let letter = tok.bytes().next().map_or(0, |b| b.to_ascii_uppercase());
        let channels = table.channels as i32;
        let mut bandfreq = [0u16; VTX_TABLE_MAX_CHANNELS];
        let mut is_factory = false;
        let mut channel = 0i32;
        loop {
            if channel >= channels {
                break;
            }
            let Some(tok) = tokens.next() else {
                break;
            };
            if channel == 0 && !tok.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
                // C: Flag FACTORY / CUSTOM. Der anschliessende
                // `bandfreq[channel] = atoi(tok)` mit `channel -= 1`
                // schreibt in C vor das Feld (UB); hier wird der
                // Flag-Token ohne Frequenz uebernommen.
                if tok.eq_ignore_ascii_case("FACTORY") {
                    is_factory = true;
                } else if tok.eq_ignore_ascii_case("CUSTOM") {
                    is_factory = false;
                } else {
                    errorf_line(
                        out,
                        name,
                        format_args!("INVALID FACTORY FLAG {} (EXPECTED FACTORY OR CUSTOM)", tok),
                    );
                    return;
                }
                continue;
            }
            let freq = atoi(tok);
            if freq < 0 {
                errorf_line(out, name, format_args!("INVALID FREQUENCY {}", tok));
                return;
            }
            if let Some(slot) = bandfreq.get_mut(channel as usize) {
                *slot = freq as u16;
            }
            channel += 1;
        }
        if channel < channels {
            errorf_line(
                out,
                name,
                format_args!("NOT ENOUGH FREQUENCIES (EXPECTED {})", channels),
            );
            return;
        }
        if tokens.next().is_some() {
            errorf_line(
                out,
                name,
                format_args!("TOO MANY FREQUENCIES (EXPECTED {})", channels),
            );
            return;
        }
        if let Some(row) = table.bandNames.get_mut(
            band as usize * (VTX_TABLE_BAND_NAME_LENGTH + 1)
                ..band as usize * (VTX_TABLE_BAND_NAME_LENGTH + 1) + VTX_TABLE_BAND_NAME_LENGTH + 1,
        ) {
            strncpy_with_pad(row, &bandname, VTX_TABLE_BAND_NAME_LENGTH);
        }
        if let Some(slot) = table.bandLetters.get_mut(band as usize) {
            *slot = letter;
        }
        for i in 0..channel {
            if let Some(slot) = table
                .frequency
                .get_mut(band as usize * VTX_TABLE_MAX_CHANNELS + i as usize)
            {
                *slot = bandfreq.get(i as usize).copied().unwrap_or(0);
            }
        }
        if let Some(slot) = table.isFactoryBand.get_mut(band as usize) {
            *slot = if is_factory { 1 } else { 0 };
        }
    } else {
        errorf_line(out, name, format_args!("INVALID SUBCOMMAND {}", first));
    }
}
