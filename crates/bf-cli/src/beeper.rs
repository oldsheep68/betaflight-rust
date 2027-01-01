// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Befehle `beeper`, `beacon` und `aux` samt ihren Abschnitten in `dump` und `diff`.
//! `channel_range` ist die gemeinsame Bereichs-Umschreibung fuer `aux`, `adjrange` und `vtx`.

use crate::print::{print, print_linefeed, Out};
use crate::section::{atoi, errorf_line, next_arg, printf, printf_line, range_error, Dump};
use bf_config::gen_pg::{BeeperConfig, ModeActivationConditions};
use bf_config::gen_tables::{BEEPER_TABLE, BOXES};
use bf_config::pg::Config;

pub type H = Option<&'static str>;

/// C: `BEEPER_GET_FLAG` (`src/main/io/beeper.h:55`)
const fn beeper_flag(mode: u8) -> u32 {
    1 << (mode - 1)
}

/// C: `BEEPER_ALLOWED_MODES` (`src/main/io/beeper.h:68`)
const BEEPER_ALLOWED_MODES: u32 = beeper_flag(1)
    | beeper_flag(2)
    | beeper_flag(3)
    | beeper_flag(4)
    | beeper_flag(5)
    | beeper_flag(6)
    | beeper_flag(7)
    | beeper_flag(8)
    | beeper_flag(9)
    | beeper_flag(10)
    | beeper_flag(11)
    | beeper_flag(12)
    | beeper_flag(13)
    | beeper_flag(14)
    | beeper_flag(15)
    | beeper_flag(16)
    | beeper_flag(17)
    | beeper_flag(18)
    | beeper_flag(19)
    | beeper_flag(20)
    | beeper_flag(21)
    | beeper_flag(22)
    | beeper_flag(23);

/// C: `DSHOT_BEACON_ALLOWED_MODES` (`src/main/io/beeper.h:94`)
const DSHOT_BEACON_ALLOWED_MODES: u32 = beeper_flag(2) | beeper_flag(10);

/// C: `BEEPER_ALL` (`src/main/io/beeper.h:64`); letzter Eintrag der `beeperTable`.
const BEEPER_ALL_MODE: u8 = 24;

/// C: `MAX_MODE_ACTIVATION_CONDITION_COUNT` (`src/main/fc/rc_modes.h:99`)
const MAX_MODE_ACTIVATION_CONDITION_COUNT: usize = 20;

/// C: `MODELOGIC_OR` / `MODELOGIC_AND` (`src/main/fc/rc_modes.h:92`)
const MODELOGIC_OR: i32 = 0;
const MODELOGIC_AND: i32 = 1;

/// C: `MAX_AUX_CHANNEL_COUNT` (`src/main/rx/rx.h:84`)
const MAX_AUX_CHANNEL_COUNT: i32 = 14;

/// C: `CHANNEL_RANGE_MIN` / `CHANNEL_RANGE_MAX` (`src/main/fc/rc_modes.h:103`)
const CHANNEL_RANGE_MIN: i32 = 900;
const CHANNEL_RANGE_MAX: i32 = 2100;

/// C: `MIN_MODE_RANGE_STEP` / `MAX_MODE_RANGE_STEP` (`src/main/fc/rc_modes.h:110`)
const MIN_MODE_RANGE_STEP: i32 = 0;
const MAX_MODE_RANGE_STEP: i32 = (CHANNEL_RANGE_MAX - CHANNEL_RANGE_MIN) / 25;

/// C: `CHANNEL_VALUE_TO_STEP` (`src/main/fc/rc_modes.h:107`)
fn channel_value_to_step(value: i32) -> i32 {
    (value.clamp(CHANNEL_RANGE_MIN, CHANNEL_RANGE_MAX) - CHANNEL_RANGE_MIN) / 25
}

/// C: `MODE_STEP_TO_CHANNEL_VALUE` (`src/main/fc/rc_modes.h:106`)
fn step_to_channel_value(step: u8) -> u32 {
    CHANNEL_RANGE_MIN as u32 + 25 * u32::from(step)
}

/// C: `beeperModeMaskForTableIndex` (`src/main/io/beeper.c:570`)
fn beeper_mask(entry: &bf_config::gen_tables::BeeperEntry) -> u32 {
    if entry.mode == 0 {
        0
    } else {
        beeper_flag(entry.mode)
    }
}

/// C: `strncasecmp(a, b, strlen(a))`: nur die ersten `a.len()` Zeichen vergleichen.
fn prefix_match(arg: &str, name: &str) -> bool {
    arg.len() <= name.len() && arg.eq_ignore_ascii_case(&name[..arg.len()])
}

/// C: `findBoxByBoxId` (`src/main/msp/msp_box.c:115`)
fn find_box_by_box_id(id: u8) -> Option<&'static bf_config::gen_tables::BoxInfo> {
    BOXES.iter().find(|b| b.id == id)
}

/// C: `findBoxByPermanentId` (`src/main/msp/msp_box.c:128`)
fn find_box_by_permanent_id(id: u8) -> Option<&'static bf_config::gen_tables::BoxInfo> {
    BOXES.iter().find(|b| b.permanent_id == id)
}

/// C: `isModeActivationConditionConfigured` (`src/main/fc/rc_modes.c:256`):
/// `memcmp` der beiden Strukturen; hier Feldvergleich.
fn is_configured(mac: &ModeActivationConditions, other: &ModeActivationConditions) -> bool {
    mac.modeId != other.modeId
        || mac.auxChannelIndex != other.auxChannelIndex
        || mac.range_startStep != other.range_startStep
        || mac.range_endStep != other.range_endStep
        || mac.modeLogic != other.modeLogic
        || mac.linkedTo != other.linkedTo
}

/// C: `processChannelRangeArgs` (`cli.c:1182`): zwei Kanalwerte als Schritte,
/// nur im Bereich `MIN_MODE_RANGE_STEP` bis `MAX_MODE_RANGE_STEP`.
/// Liefert `(Rest, Start, Ende, Anzahl gueltiger Argumente)`.
pub fn channel_range(args: Option<&str>) -> (Option<&str>, Option<u8>, Option<u8>, u8) {
    let mut rest = args;
    let mut start = None;
    let mut end = None;
    let mut valid = 0u8;
    for arg_index in 0..2 {
        rest = match rest {
            Some(ptr) => next_arg(ptr),
            None => None,
        };
        if let Some(ptr) = rest {
            let val = channel_value_to_step(atoi(ptr));
            if (MIN_MODE_RANGE_STEP..=MAX_MODE_RANGE_STEP).contains(&val) {
                if arg_index == 0 {
                    start = Some(val as u8);
                } else {
                    end = Some(val as u8);
                }
                valid += 1;
            }
        }
    }
    (rest, start, end, valid)
}

/// C: `printBeeper` (`cli.c:4254`), Aufrufe `cli.c:8581` (`beeper`) und
/// `cli.c:8584` (`beacon`). Die Standardzeile zeigt den Zustand ohne
/// Minus, die Dump-Zeile den entgegengesetzten.
fn print_beeper_inner(d: &mut Dump, cfg: &Config, mut h: H, name: &'static str, allowed: u32) {
    h = d.heading(h, false);
    let current = cfg.get::<BeeperConfig>();
    let off_flags = if name == "beacon" {
        current.dshotBeaconOffFlags
    } else {
        current.beeper_off_flags
    };
    let default_flags = d.default_of::<BeeperConfig>(cfg, 0).map(|c| {
        if name == "beacon" {
            c.dshotBeaconOffFlags
        } else {
            c.beeper_off_flags
        }
    });
    for entry in BEEPER_TABLE.iter().take(BEEPER_TABLE.len() - 1) {
        let mask = beeper_mask(entry);
        if mask & allowed != 0 {
            let equals_default =
                default_flags.is_some_and(|default| (off_flags ^ default) & mask == 0);
            let entry_name = entry.name;
            let on = off_flags & mask != 0;
            let default_text = if on {
                format_args!("{name} {entry_name}")
            } else {
                format_args!("{name} -{entry_name}")
            };
            d.default_line(equals_default, default_text);
            h = d.heading(h, !equals_default);
            let dump_text = if on {
                format_args!("{name} -{entry_name}")
            } else {
                format_args!("{name} {entry_name}")
            };
            d.line(equals_default, dump_text);
        }
    }
}

/// C: `printBeeper` (`cli.c:4254`), Aufruf `cli.c:8581`
#[inline(never)]
pub fn print_beeper(d: &mut Dump, cfg: &Config, h: H) {
    print_beeper_inner(d, cfg, h, "beeper", BEEPER_ALLOWED_MODES);
}

/// C: `printBeeper` (`cli.c:4254`), Aufruf `cli.c:8584`
#[inline(never)]
pub fn print_beacon(d: &mut Dump, cfg: &Config, h: H) {
    print_beeper_inner(d, cfg, h, "beacon", DSHOT_BEACON_ALLOWED_MODES);
}

/// C: `processBeeperCommand` (`cli.c:4283`)
fn process_beeper_command(
    out: &mut dyn Out,
    name: &str,
    cmdline: &str,
    off_flags: &mut u32,
    allowed: u32,
) {
    if cmdline.is_empty() {
        print(out, "Disabled:");
        let mut i = 0usize;
        loop {
            if i == BEEPER_TABLE.len() - 1 {
                if *off_flags == 0 {
                    print(out, "  none");
                }
                break;
            }
            if beeper_mask(&BEEPER_TABLE[i]) & *off_flags != 0 {
                printf(out, format_args!("  {}", BEEPER_TABLE[i].name));
            }
            i += 1;
        }
        print_linefeed(out);
    } else if prefix_match(cmdline, "list") {
        print(out, "Available:");
        for entry in &BEEPER_TABLE {
            if beeper_mask(entry) & allowed != 0 {
                printf(out, format_args!(" {}", entry.name));
            }
        }
        print_linefeed(out);
    } else {
        let mut rest = cmdline;
        let mut remove = false;
        if rest.starts_with('-') {
            remove = true;
            rest = &rest[1..];
        }
        let mut i = 0usize;
        loop {
            if i == BEEPER_TABLE.len() {
                errorf_line(out, name, format_args!("INVALID NAME: {rest}"));
                break;
            }
            if prefix_match(rest, BEEPER_TABLE[i].name)
                && beeper_mask(&BEEPER_TABLE[i]) & (allowed | beeper_flag(BEEPER_ALL_MODE)) != 0
            {
                if remove {
                    if i == BEEPER_TABLE.len() - 1 {
                        *off_flags = allowed;
                    } else {
                        *off_flags |= beeper_mask(&BEEPER_TABLE[i]);
                    }
                    print(out, "Disabled");
                } else {
                    if i == BEEPER_TABLE.len() - 1 {
                        *off_flags = 0;
                    } else {
                        *off_flags &= !beeper_mask(&BEEPER_TABLE[i]);
                    }
                    print(out, "Enabled");
                }
                printf_line(out, format_args!(" {}", BEEPER_TABLE[i].name));
                break;
            }
            i += 1;
        }
    }
}

/// C: `cliBeeper` (`cli.c:4341`)
#[inline(never)]
pub fn cmd_beeper(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    let config = cfg.get_mut::<BeeperConfig>();
    process_beeper_command(
        out,
        name,
        args,
        &mut config.beeper_off_flags,
        BEEPER_ALLOWED_MODES,
    );
}

/// C: `cliBeacon` (`cli.c:4335`)
#[inline(never)]
pub fn cmd_beacon(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    let config = cfg.get_mut::<BeeperConfig>();
    process_beeper_command(
        out,
        name,
        args,
        &mut config.dshotBeaconOffFlags,
        DSHOT_BEACON_ALLOWED_MODES,
    );
}

/// C: `printAux` (`cli.c:1328`), Aufruf `cli.c:8598`
#[inline(never)]
pub fn print_aux(d: &mut Dump, cfg: &Config, mut h: H) {
    h = d.heading(h, false);
    for i in 0..MAX_MODE_ACTIVATION_CONDITION_COUNT {
        let mac = cfg.get_at::<ModeActivationConditions>(i);
        let mut equals_default = false;
        if let Some(def) = d.default_of::<ModeActivationConditions>(cfg, i) {
            equals_default = !is_configured(mac, &def);
            h = d.heading(h, !equals_default);
            if let Some(b) = find_box_by_box_id(def.modeId) {
                let linked = find_box_by_box_id(def.linkedTo).map_or(0, |b| b.permanent_id);
                d.default_line(
                    equals_default,
                    format_args!(
                        "aux {i} {} {} {} {} {} {linked}",
                        b.permanent_id,
                        def.auxChannelIndex,
                        step_to_channel_value(def.range_startStep),
                        step_to_channel_value(def.range_endStep),
                        def.modeLogic
                    ),
                );
            }
        }
        if let Some(b) = find_box_by_box_id(mac.modeId) {
            let linked = find_box_by_box_id(mac.linkedTo).map_or(0, |b| b.permanent_id);
            d.line(
                equals_default,
                format_args!(
                    "aux {i} {} {} {} {} {} {linked}",
                    b.permanent_id,
                    mac.auxChannelIndex,
                    step_to_channel_value(mac.range_startStep),
                    step_to_channel_value(mac.range_endStep),
                    mac.modeLogic
                ),
            );
        }
    }
}

/// C: `cliAux` (`cli.c:1370`)
#[inline(never)]
pub fn cmd_aux(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        let mut d = Dump::command(out);
        print_aux(&mut d, cfg, None);
        return;
    }
    let i = atoi(args);
    if i >= 0 && (i as usize) < MAX_MODE_ACTIVATION_CONDITION_COUNT {
        let mac = cfg.get_at_mut::<ModeActivationConditions>(i as usize);
        let mut valid = 0u8;
        // C: `ptr` ist `NULL` nach einem fehlenden `nextArg`; hier `None`.
        let mut ptr: Option<&str> = Some(args.get(1..).unwrap_or(""));
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            ptr = Some(p);
            if let Some(b) = find_box_by_permanent_id(atoi(p) as u8) {
                mac.modeId = b.id;
                valid += 1;
            }
        }
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            ptr = Some(p);
            let val = atoi(p);
            if (0..MAX_AUX_CHANNEL_COUNT).contains(&val) {
                mac.auxChannelIndex = val as u8;
                valid += 1;
            }
        }
        let (rest, start, end, range_valid) = channel_range(ptr);
        if let Some(start) = start {
            mac.range_startStep = start;
        }
        if let Some(end) = end {
            mac.range_endStep = end;
        }
        valid += range_valid;
        ptr = rest;
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            ptr = Some(p);
            let val = atoi(p);
            if val == MODELOGIC_OR || val == MODELOGIC_AND {
                mac.modeLogic = val as u8;
                valid += 1;
            }
        }
        if let Some(p) = next_arg(ptr.unwrap_or("")) {
            if let Some(b) = find_box_by_permanent_id(atoi(p) as u8) {
                mac.linkedTo = b.id;
                valid += 1;
            }
        }
        if valid == 4 {
            mac.modeLogic = MODELOGIC_OR as u8;
            mac.linkedTo = 0;
        } else if valid == 5 {
            mac.linkedTo = 0;
        } else if valid != 6 {
            *mac = ModeActivationConditions {
                modeId: 0,
                auxChannelIndex: 0,
                range_startStep: 0,
                range_endStep: 0,
                modeLogic: 0,
                linkedTo: 0,
            };
        }
        let mode = find_box_by_box_id(mac.modeId).map_or(0, |b| b.permanent_id);
        let linked = find_box_by_box_id(mac.linkedTo).map_or(0, |b| b.permanent_id);
        printf_line(
            out,
            format_args!(
                "aux {i} {mode} {} {} {} {} {linked}",
                mac.auxChannelIndex,
                step_to_channel_value(mac.range_startStep),
                step_to_channel_value(mac.range_endStep),
                mac.modeLogic
            ),
        );
    } else {
        range_error(
            out,
            name,
            "INDEX",
            0,
            MAX_MODE_ACTIVATION_CONDITION_COUNT as i32 - 1,
        );
    }
}
