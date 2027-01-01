// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Befehle `adjrange`, `rxrange` und `rxfail` samt ihren Abschnitten in
//! `dump` und `diff`.

use crate::beeper::channel_range;
use crate::print::Out;
use crate::section::{
    atoi, count_error, errorf_line, next_arg, parse_error, printf_line, range_error, Dump,
};
use bf_config::gen_pg::{AdjustmentRanges, RxChannelRangeConfigs, RxFailsafeChannelConfigs};
use bf_config::pg::Config;

pub type H = Option<&'static str>;

/// C: `MAX_ADJUSTMENT_RANGE_COUNT` (`src/main/fc/rc_adjustments.h:78`)
const MAX_ADJUSTMENT_RANGE_COUNT: i32 = 30;

/// C: `ADJUSTMENT_FUNCTION_COUNT` (`src/main/fc/rc_adjustments.h`: letztes
/// Element der `adjustmentFunction_e`-Enumeration, 34)
const ADJUSTMENT_FUNCTION_COUNT: i32 = 34;

/// C: `MAX_AUX_CHANNEL_COUNT` (`src/main/rx/rx.h:84`):
/// `MAX_SUPPORTED_RC_CHANNEL_COUNT - NON_AUX_CHANNEL_COUNT`
const MAX_AUX_CHANNEL_COUNT: i32 = 14;

/// C: `NON_AUX_CHANNEL_COUNT` (`src/main/rx/rx.h:82`)
const NON_AUX_CHANNEL_COUNT: i32 = 4;

/// C: `MAX_SUPPORTED_RC_CHANNEL_COUNT` (`src/main/rx/rx.h:80`)
const MAX_SUPPORTED_RC_CHANNEL_COUNT: i32 = 18;

/// C: `PWM_PULSE_MIN` / `PWM_PULSE_MAX` (`src/main/rx/rx.h:42`)
const PWM_PULSE_MIN: i32 = 750;
const PWM_PULSE_MAX: i32 = 2250;

/// C: `PWM_RANGE_MIN` / `PWM_RANGE_MAX` (`src/main/rx/rx.h:33`)
const PWM_RANGE_MIN: i32 = 1000;
const PWM_RANGE_MAX: i32 = 2000;

/// C: `CHANNEL_RANGE_MIN` (`src/main/fc/rc_modes.h:103`)
const CHANNEL_RANGE_MIN: i32 = 900;

/// C: `MODE_STEP_TO_CHANNEL_VALUE` (`src/main/fc/rc_modes.h:106`)
fn step_to_channel_value(step: u8) -> u32 {
    CHANNEL_RANGE_MIN as u32 + 25 * u32::from(step)
}

/// C: `RX_FAILSAFE_MODE_AUTO` / `RX_FAILSAFE_MODE_HOLD` /
/// `RX_FAILSAFE_MODE_SET` / `RX_FAILSAFE_MODE_INVALID`
/// (`src/main/rx/rx.h:139`)
const RX_FAILSAFE_MODE_AUTO: u8 = 0;
const RX_FAILSAFE_MODE_HOLD: u8 = 1;
const RX_FAILSAFE_MODE_SET: u8 = 2;
const RX_FAILSAFE_MODE_INVALID: u8 = 3;

/// C: `rxFailsafeModeCharacters` (`cli.c:275`): `"ahs"`
/// und `rxFailsafeModesTable` (`cli.c:277`): Zeile 0 = Flugkanäle
/// (Auto, Hold, Set), Zeile 1 = Hilfskanäle (Invalid, Hold, Set).
const RX_FAILSAFE_MODE_CHARACTERS: [u8; 3] = [b'a', b'h', b's'];
const RX_FAILSAFE_MODES_TABLE: [[u8; 3]; 2] = [
    [
        RX_FAILSAFE_MODE_AUTO,
        RX_FAILSAFE_MODE_HOLD,
        RX_FAILSAFE_MODE_SET,
    ],
    [
        RX_FAILSAFE_MODE_INVALID,
        RX_FAILSAFE_MODE_HOLD,
        RX_FAILSAFE_MODE_SET,
    ],
];

/// C: `rxFailsafeModeCharacters[mode]` (`cli.c:1209`); Index 3 gibt
/// den Abschluss (`'\0'`) der Zeichenkette.
fn mode_char(mode: u8) -> char {
    RX_FAILSAFE_MODE_CHARACTERS
        .get(mode as usize)
        .map_or('\0', |b| *b as char)
}

/// C: `RXFAIL_STEP_TO_CHANNEL_VALUE` (`src/main/rx/rx.h:47`)
fn rxfail_step_to_channel_value(step: u8) -> i32 {
    PWM_PULSE_MIN + 25 * i32::from(step)
}

/// C: `MAX_RXFAIL_RANGE_STEP` (`src/main/rx/rx.h:49`)
const MAX_RXFAIL_RANGE_STEP: i32 = (PWM_PULSE_MAX - PWM_PULSE_MIN) / 25;

/// C: `CHANNEL_VALUE_TO_RXFAIL_STEP` (`src/main/rx/rx.h:48`) mit
/// `constrain` (`src/main/common/maths.h:175`)
fn channel_value_to_rxfail_step(value: u16) -> i32 {
    (i32::from(value).clamp(PWM_PULSE_MIN, PWM_PULSE_MAX) - PWM_PULSE_MIN) / 25
}

/// C: `printAdjustmentRange` (`cli.c:1899`)
#[inline(never)]
pub fn print_adjrange(d: &mut Dump, cfg: &Config, mut h: H) {
    h = d.heading(h, false);
    for i in 0..(MAX_ADJUSTMENT_RANGE_COUNT as usize) {
        let ar = cfg.get_at::<AdjustmentRanges>(i);
        let mut equals_default = false;
        if let Some(def) = d.default_of::<AdjustmentRanges>(cfg, i) {
            equals_default = ar.auxChannelIndex == def.auxChannelIndex
                && ar.range_startStep == def.range_startStep
                && ar.range_endStep == def.range_endStep
                && ar.adjustmentConfig == def.adjustmentConfig
                && ar.auxSwitchChannelIndex == def.auxSwitchChannelIndex
                && ar._pad5 == def._pad5
                && ar.adjustmentCenter == def.adjustmentCenter
                && ar.adjustmentScale == def.adjustmentScale;
            h = d.heading(h, !equals_default);
            d.default_line(
                equals_default,
                format_args!(
                    "adjrange {i} 0 {} {} {} {} {} {} {}",
                    def.auxChannelIndex,
                    step_to_channel_value(def.range_startStep),
                    step_to_channel_value(def.range_endStep),
                    def.adjustmentConfig,
                    def.auxSwitchChannelIndex,
                    def.adjustmentCenter,
                    def.adjustmentScale
                ),
            );
        }
        d.line(
            equals_default,
            format_args!(
                "adjrange {i} 0 {} {} {} {} {} {} {}",
                ar.auxChannelIndex,
                step_to_channel_value(ar.range_startStep),
                step_to_channel_value(ar.range_endStep),
                ar.adjustmentConfig,
                ar.auxSwitchChannelIndex,
                ar.adjustmentCenter,
                ar.adjustmentScale
            ),
        );
    }
}

/// C: `cliAdjustmentRange` (`cli.c:1933`)
#[inline(never)]
pub fn cmd_adjrange(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        let mut d = Dump::command(out);
        print_adjrange(&mut d, cfg, None);
        return;
    }
    let i = atoi(args);
    if (0..MAX_ADJUSTMENT_RANGE_COUNT).contains(&i) {
        let ar = cfg.get_at_mut::<AdjustmentRanges>(i as usize);
        let mut valid_argument_count = 0u8;
        // C: `ptr` nach `atoi(ptr++)`: erstes Zeichen uebersprungen.
        let mut ptr: Option<&str> = Some(args.get(1..).unwrap_or(""));
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            // Was: slot; wird nur behalten, um das Format zu erhalten.
            ptr = Some(p);
            valid_argument_count += 1;
        }
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            ptr = Some(p);
            let val = atoi(p);
            if (0..MAX_AUX_CHANNEL_COUNT).contains(&val) {
                ar.auxChannelIndex = val as u8;
                valid_argument_count += 1;
            }
        }
        let (rest, start, end, range_valid) = channel_range(ptr);
        if let Some(start) = start {
            ar.range_startStep = start;
        }
        if let Some(end) = end {
            ar.range_endStep = end;
        }
        valid_argument_count += range_valid;
        ptr = rest;
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            ptr = Some(p);
            let val = atoi(p);
            if (0..ADJUSTMENT_FUNCTION_COUNT).contains(&val) {
                ar.adjustmentConfig = val as u8;
                valid_argument_count += 1;
            }
        }
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            ptr = Some(p);
            let val = atoi(p);
            if (0..MAX_AUX_CHANNEL_COUNT).contains(&val) {
                ar.auxSwitchChannelIndex = val as u8;
                valid_argument_count += 1;
            }
        }
        if valid_argument_count != 6 {
            *ar = AdjustmentRanges {
                auxChannelIndex: 0,
                range_startStep: 0,
                range_endStep: 0,
                adjustmentConfig: 0,
                auxSwitchChannelIndex: 0,
                _pad5: [0; 1],
                adjustmentCenter: 0,
                adjustmentScale: 0,
            };
            count_error(out, name);
            return;
        }
        // Optionale Argumente
        ar.adjustmentCenter = 0;
        ar.adjustmentScale = 0;
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            ptr = Some(p);
            ar.adjustmentCenter = atoi(p) as u16;
        }
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            ar.adjustmentScale = atoi(p) as u16;
        }
        // `activeAdjustmentRangeReset()` wirkt auf den Laufzeitstatus,
        // nicht auf die Konfiguration; hier nicht im Umfang.
        printf_line(
            out,
            format_args!(
                "adjrange {i} 0 {} {} {} {} {} {} {}",
                ar.auxChannelIndex,
                step_to_channel_value(ar.range_startStep),
                step_to_channel_value(ar.range_endStep),
                ar.adjustmentConfig,
                ar.auxSwitchChannelIndex,
                ar.adjustmentCenter,
                ar.adjustmentScale
            ),
        );
    } else {
        range_error(out, name, "INDEX", 0, MAX_ADJUSTMENT_RANGE_COUNT - 1);
    }
}

/// C: `printRxRange` (`cli.c:2145`)
#[inline(never)]
pub fn print_rxrange(d: &mut Dump, cfg: &Config, mut h: H) {
    h = d.heading(h, false);
    for i in 0..(NON_AUX_CHANNEL_COUNT as usize) {
        let current = cfg.get_at::<RxChannelRangeConfigs>(i);
        let mut equals_default = false;
        if let Some(def) = d.default_of::<RxChannelRangeConfigs>(cfg, i) {
            equals_default = current.min == def.min && current.max == def.max;
            h = d.heading(h, !equals_default);
            d.default_line(
                equals_default,
                format_args!("rxrange {i} {} {}", def.min, def.max),
            );
        }
        d.line(
            equals_default,
            format_args!("rxrange {i} {} {}", current.min, current.max),
        );
    }
}

/// C: `cliRxRange` (`cli.c:2168`)
#[inline(never)]
pub fn cmd_rxrange(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        let mut d = Dump::command(out);
        print_rxrange(&mut d, cfg, None);
        return;
    } else if args.eq_ignore_ascii_case("reset") {
        // `resetAllRxChannelRangeConfigurations` (`src/main/rx/rx.c`):
        // volle Kalibrierung; keine Ausgabe.
        for i in 0..(NON_AUX_CHANNEL_COUNT as usize) {
            let channel_range = cfg.get_at_mut::<RxChannelRangeConfigs>(i);
            channel_range.min = PWM_RANGE_MIN as u16;
            channel_range.max = PWM_RANGE_MAX as u16;
        }
        return;
    }
    let i = atoi(args);
    if (0..NON_AUX_CHANNEL_COUNT).contains(&i) {
        let mut range_min = PWM_PULSE_MIN;
        let mut range_max = PWM_PULSE_MAX;
        let mut valid_argument_count = 0u8;
        let mut ptr: Option<&str> = Some(args);
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            ptr = Some(p);
            range_min = atoi(p);
            valid_argument_count += 1;
        }
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            range_max = atoi(p);
            valid_argument_count += 1;
        }
        if valid_argument_count != 2 {
            count_error(out, name);
        } else if !(PWM_PULSE_MIN..=PWM_PULSE_MAX).contains(&range_min)
            || !(PWM_PULSE_MIN..=PWM_PULSE_MAX).contains(&range_max)
        {
            range_error(out, name, "range min/max", PWM_PULSE_MIN, PWM_PULSE_MAX);
        } else {
            let channel_range = cfg.get_at_mut::<RxChannelRangeConfigs>(i as usize);
            channel_range.min = range_min as u16;
            channel_range.max = range_max as u16;
            printf_line(
                out,
                format_args!("rxrange {i} {} {}", channel_range.min, channel_range.max),
            );
        }
    } else {
        range_error(out, name, "CHANNEL", 0, NON_AUX_CHANNEL_COUNT - 1);
    }
}

/// C: `printRxFailsafe` (`cli.c:1209`)
#[inline(never)]
pub fn print_rxfail(d: &mut Dump, cfg: &Config, mut h: H) {
    h = d.heading(h, false);
    for channel in 0..(MAX_SUPPORTED_RC_CHANNEL_COUNT as usize) {
        let current = cfg.get_at::<RxFailsafeChannelConfigs>(channel);
        let require_value = current.mode == RX_FAILSAFE_MODE_SET;
        let mut equals_default = false;
        if let Some(def) = d.default_of::<RxFailsafeChannelConfigs>(cfg, channel) {
            equals_default = current.mode == def.mode && current.step == def.step;
            h = d.heading(h, !equals_default);
            if require_value {
                d.default_line(
                    equals_default,
                    format_args!(
                        "rxfail {channel} {} {}",
                        mode_char(def.mode),
                        rxfail_step_to_channel_value(def.step)
                    ),
                );
            } else {
                d.default_line(
                    equals_default,
                    format_args!("rxfail {channel} {}", mode_char(def.mode)),
                );
            }
        }
        if require_value {
            d.line(
                equals_default,
                format_args!(
                    "rxfail {channel} {} {}",
                    mode_char(current.mode),
                    rxfail_step_to_channel_value(current.step)
                ),
            );
        } else {
            d.line(
                equals_default,
                format_args!("rxfail {channel} {}", mode_char(current.mode)),
            );
        }
    }
}

/// C: `cliRxFailsafe` (`cli.c:1250`)
#[inline(never)]
pub fn cmd_rxfail(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        const CHANNEL_TEXTS: [&str; 18] = [
            "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
            "16", "17",
        ];
        for channel in 0..MAX_SUPPORTED_RC_CHANNEL_COUNT {
            let text = CHANNEL_TEXTS.get(channel as usize).map_or("", |s| *s);
            cmd_rxfail(cfg, out, name, text);
        }
        return;
    }
    // C: `uint8_t channel = atoi(ptr++)`: ueber 255 abgeschnitten.
    let channel = atoi(args) as u8;
    if i32::from(channel) < MAX_SUPPORTED_RC_CHANNEL_COUNT {
        let mut mode = cfg
            .get_at::<RxFailsafeChannelConfigs>(channel as usize)
            .mode;
        let mut require_value = mode == RX_FAILSAFE_MODE_SET;
        // C: `ptr` nach `atoi(ptr++)`: erstes Zeichen uebersprungen.
        let mut ptr: Option<&str> = Some(args.get(1..).unwrap_or(""));
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            ptr = Some(p);
            // `strchr` prueft nur das erste Zeichen; leere Eingabe ist kein Treffer.
            let requested = match p.as_bytes().first() {
                Some(b'a') => Some(0usize),
                Some(b'h') => Some(1usize),
                Some(b's') => Some(2usize),
                _ => None,
            };
            let type_index = if i32::from(channel) < NON_AUX_CHANNEL_COUNT {
                0usize
            } else {
                1usize
            };
            mode = match requested {
                Some(index) => RX_FAILSAFE_MODES_TABLE[type_index][index],
                None => RX_FAILSAFE_MODE_INVALID,
            };
            if mode == RX_FAILSAFE_MODE_INVALID {
                parse_error(out, name);
                return;
            }
            require_value = mode == RX_FAILSAFE_MODE_SET;
            if let Some(p) = next_arg(ptr.unwrap_or("")) {
                if !require_value {
                    parse_error(out, name);
                    return;
                }
                let value = channel_value_to_rxfail_step(atoi(p) as u16);
                if value > MAX_RXFAIL_RANGE_STEP {
                    errorf_line(out, name, format_args!("value out of range: {value}"));
                    return;
                }
                cfg.get_at_mut::<RxFailsafeChannelConfigs>(channel as usize)
                    .step = value as u8;
            } else if require_value {
                count_error(out, name);
                return;
            }
            cfg.get_at_mut::<RxFailsafeChannelConfigs>(channel as usize)
                .mode = mode;
        }
        let current = cfg.get_at::<RxFailsafeChannelConfigs>(channel as usize);
        if require_value {
            printf_line(
                out,
                format_args!(
                    "rxfail {channel} {} {}",
                    mode_char(current.mode),
                    rxfail_step_to_channel_value(current.step)
                ),
            );
        } else {
            printf_line(
                out,
                format_args!("rxfail {channel} {}", mode_char(current.mode)),
            );
        }
    } else {
        range_error(out, name, "CHANNEL", 0, MAX_SUPPORTED_RC_CHANNEL_COUNT - 1);
    }
}
