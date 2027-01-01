// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Befehl `timer` und Abschnitt `timer` in `dump` und `diff`:
//! welcher Timer einen Pin bedient.

use crate::print::{print_line, print_linefeed, Out};
use crate::resource::{parse_pin, pin_exists, Pin};
use crate::section::{atoi, errorf_line, parse_error, printf, printf_line, Dump};
use bf_config::gen_pg::TimerIOConfig;
use bf_config::gen_tables::{TimerHw, TIMER_HW};
use bf_config::pg::Config;

/// C: `TIMER_OUTPUT_N_CHANNEL` (`src/main/drivers/timer.h:94`).
const TIMER_OUTPUT_N_CHANNEL: u8 = 1 << 1;

/// C: `timerNumbers` (`src/platform/STM32/timer_hal.c:228`): `USED_TIMERS`
/// des F405 ist `TIM_N(1)` bis `TIM_N(14)` in aufsteigender Reihenfolge.
/// `timerGetNumberByIndex` gibt ausserhalb `0` zurueck.
const USED_TIMER_NUMBERS: [i8; 14] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];

/// C: `timerGetNumberByIndex` (`src/platform/STM32/timer_hal.c:291`).
fn timer_number_by_index(index: usize) -> i8 {
    match USED_TIMER_NUMBERS.get(index) {
        Some(&number) => number,
        None => 0,
    }
}

/// C: `strncasecmp` mit der Laenge des Arguments: nur die ersten `len` Zeichen
/// zaehlen, `len` darf die Laenge des Vergleichswortes nicht ueberschreiten.
fn prefix_match(text: &str, pattern: &str) -> bool {
    text.len() <= pattern.len() && text.eq_ignore_ascii_case(&pattern[..text.len()])
}

/// Naechstes Wort wie `strtok_r` mit ` ` als Trennzeichen:
/// fuehrende und wiederholte Leerzeichen werden uebersprungen.
fn next_token(text: &str) -> Option<(&str, &str)> {
    let trimmed = text.trim_start_matches(' ');
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.find(' ') {
        Some(at) => Some((&trimmed[..at], &trimmed[at..])),
        None => Some((trimmed, "")),
    }
}

/// C: `timerGetByTagAndIndex` (`src/main/drivers/timer_common.c:46`).
/// `index` ab 1: der `index`-te Eintrag in `TIMER_HW` mit diesem `tag`,
/// Reihenfolge der Tabelle beibehalten.
pub fn timer_hw(tag: u8, index: u8) -> Option<&'static TimerHw> {
    if tag == 0 || index == 0 {
        return None;
    }
    let mut seen = 0u8;
    for entry in &TIMER_HW {
        if entry.tag == tag {
            seen = seen.wrapping_add(1);
            if seen == index {
                return Some(entry);
            }
        }
    }
    None
}

/// C: `timerGetConfiguredByTag` (`src/main/drivers/timer_common.c`):
/// erstes `timerIOConfig`-Element mit diesem `tag`, dann
/// `timerGetByTagAndIndex(ioTag, index)`.
pub fn configured(cfg: &Config, tag: u8) -> Option<&'static TimerHw> {
    for i in 0..cfg.count::<TimerIOConfig>() {
        let entry = cfg.get_at::<TimerIOConfig>(i);
        if entry.ioTag == tag {
            return timer_hw(tag, entry.index);
        }
    }
    None
}

/// C: `printTimerDetails` (`src/main/cli/cli.c:7988`). Bei ungueligem
/// `timerIndex` greift C auf einen Nullzeiger zu; hier bleibt die Zeile aus.
fn print_timer_details(
    d: &mut Dump,
    tag: u8,
    timer_index: u8,
    is_default: bool,
    equals_default: bool,
) {
    if timer_index > 0 {
        let Some(timer) = timer_hw(tag, timer_index) else {
            return;
        };
        let shown = if is_default {
            d.default_line(
                equals_default,
                format_args!("timer {} AF{}", Pin(tag), timer.af),
            )
        } else {
            d.line(
                equals_default,
                format_args!("timer {} AF{}", Pin(tag), timer.af),
            )
        };
        if shown {
            let detail = format_args!(
                "# pin {}: TIM{} CH{}{} (AF{})",
                Pin(tag),
                timer.tim,
                timer.channel / 4 + 1,
                if timer.output & TIMER_OUTPUT_N_CHANNEL != 0 {
                    "N"
                } else {
                    ""
                },
                timer.af
            );
            if is_default {
                d.default_line(false, detail);
            } else {
                d.line(false, detail);
            }
        }
    } else {
        if is_default {
            d.default_line(equals_default, format_args!("timer {} NONE", Pin(tag)));
        } else {
            d.line(equals_default, format_args!("timer {} NONE", Pin(tag)));
        }
    }
}

/// C: `printTimer` (`src/main/cli/cli.c:8010`). `d.with_defaults` ist
/// `isReadingConfigFromCopy()`: Standardwerte vorhanden.
#[inline(never)]
pub fn print_timer(d: &mut Dump, cfg: &Config, h: Option<&'static str>) {
    let mut heading = d.heading(h, false);
    let count = cfg.count::<TimerIOConfig>();
    let mut tags_in_use = [false; 256];
    for i in 0..count {
        let entry = cfg.get_at::<TimerIOConfig>(i);
        let io_tag = entry.ioTag;
        if io_tag == 0 {
            continue;
        }
        let timer_index = entry.index;

        let mut default_timer_index = 0u8;
        if d.with_defaults {
            for j in 0..count {
                if let Some(default) = d.default_of::<TimerIOConfig>(cfg, j) {
                    if default.ioTag == io_tag {
                        default_timer_index = default.index;
                        if let Some(slot) = tags_in_use.get_mut(j) {
                            *slot = true;
                        }
                        break;
                    }
                }
            }
        }

        let equals_default = default_timer_index == timer_index;
        heading = d.heading(heading, !equals_default);
        if d.with_defaults && default_timer_index != 0 {
            print_timer_details(d, io_tag, default_timer_index, true, equals_default);
        }
        print_timer_details(d, io_tag, timer_index, false, equals_default);
    }

    if d.with_defaults {
        for i in 0..count {
            let Some(default) = d.default_of::<TimerIOConfig>(cfg, i) else {
                continue;
            };
            let in_use = tags_in_use.get(i).copied().unwrap_or(false);
            if !in_use && default.ioTag != 0 {
                // C: `cliPrintSectionHeading(DO_DIFF, true, …)` — auch beim `dump`.
                heading = d.heading(heading, true);
                print_timer_details(d, default.ioTag, default.index, true, false);
                print_timer_details(d, default.ioTag, 0, false, false);
            }
        }
    }
}

/// C: `showTimers` (`src/main/cli/cli.c:8111`). Zur Laufzeit ist noch
/// nichts belegt, also `TIMn: FREE` fuer jeden Timer.
fn show_timers(out: &mut dyn Out) {
    print_linefeed(out);
    print_line(out, "Currently active Timers:");
    for _ in 0..23 {
        out.put(b'-');
    }
    print_linefeed(out);
    for i in 0..USED_TIMER_NUMBERS.len() {
        let number = timer_number_by_index(i);
        if number == 0 {
            break;
        }
        printf(out, format_args!("TIM{}:", number));
        print_line(out, " FREE");
    }
}

/// C: `alternateFunctionToString` (`src/main/cli/cli.c:8076`): `None` fuer
/// keinen Timer, sonst die `AF`-Nummer.
fn alternate_function(tag: u8, index: i32) -> Option<u8> {
    if index < 0 {
        return None;
    }
    timer_hw(tag, (index + 1) as u8).map(|timer| timer.af)
}

/// C: `cliTimer` (`src/main/cli/cli.c:8150`). `map` gibt es auf dem F405
/// nicht (`USE_TIMER_MAP_PRINT` undefined).
#[inline(never)]
pub fn cmd_timer(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        let mut d = Dump::command(out);
        print_timer(&mut d, cfg, None);
        return;
    } else if prefix_match(args, "list") {
        errorf_line(out, name, format_args!("NOT IMPLEMENTED YET"));
        return;
    } else if prefix_match(args, "show") {
        show_timers(out);
        return;
    }

    let Some((first, rest)) = next_token(args) else {
        parse_error(out, name);
        return;
    };
    let Some(io_tag) = parse_pin(first) else {
        parse_error(out, name);
        return;
    };
    if !pin_exists(io_tag) {
        errorf_line(out, name, format_args!("PIN NOT USED ON BOARD."));
        return;
    }

    let count = cfg.count::<TimerIOConfig>();
    let mut timer_io_index: i32 = -1;
    let mut is_existing = false;
    /* find existing entry, or go for next available */
    for i in 0..count {
        let entry = cfg.get_at::<TimerIOConfig>(i);
        if entry.ioTag == io_tag {
            timer_io_index = i as i32;
            is_existing = true;
            break;
        }
        /* first available empty slot */
        if timer_io_index < 0 && entry.ioTag == 0 {
            timer_io_index = i as i32;
        }
    }
    if timer_io_index < 0 {
        errorf_line(out, name, format_args!("PIN TIMER MAP FULL."));
        return;
    }
    let index = timer_io_index as usize;

    let Some((second, _rest)) = next_token(rest) else {
        let mut d = Dump::command(out);
        print_timer_details(
            &mut d,
            io_tag,
            cfg.get_at::<TimerIOConfig>(index).index,
            false,
            false,
        );
        return;
    };

    let mut timer_index: i32 = -1;
    if second.eq_ignore_ascii_case("list") {
        /* output the list of available options */
        let mut i = 0usize;
        while let Some(timer) = timer_hw(io_tag, (i + 1) as u8) {
            printf_line(
                out,
                format_args!(
                    "# AF{}: TIM{} CH{}{}",
                    timer.af,
                    timer.tim,
                    timer.channel / 4 + 1,
                    if timer.output & TIMER_OUTPUT_N_CHANNEL != 0 {
                        "N"
                    } else {
                        ""
                    }
                ),
            );
            i += 1;
        }
        return;
    } else if second
        .as_bytes()
        .get(..2)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"af"))
    {
        let af_text: &str = second.get(2..).unwrap_or_default();
        let alternate_function = atoi(af_text);
        let mut found = false;
        let mut i = 0usize;
        while let Some(timer) = timer_hw(io_tag, (i + 1) as u8) {
            if i32::from(timer.af) == alternate_function {
                timer_index = i as i32;
                found = true;
                break;
            }
            i += 1;
        }
        if !found {
            errorf_line(
                out,
                name,
                format_args!(
                    "INVALID ALTERNATE FUNCTION FOR {}: '{}'",
                    Pin(io_tag),
                    second
                ),
            );
            return;
        }
    } else if !second.eq_ignore_ascii_case("none") {
        errorf_line(
            out,
            name,
            format_args!("INVALID TIMER OPTION FOR {}: '{}'", Pin(io_tag), second),
        );
        return;
    }

    let old_timer_index = if is_existing {
        cfg.get_at::<TimerIOConfig>(index).index as i32 - 1
    } else {
        -1
    };
    let entry = cfg.get_at_mut::<TimerIOConfig>(index);
    entry.ioTag = if timer_index == -1 { 0 } else { io_tag };
    entry.index = (timer_index + 1) as u8;
    entry.dmaopt = -1;

    let opt = alternate_function(io_tag, timer_index);
    let org = alternate_function(io_tag, old_timer_index);
    if timer_index == old_timer_index {
        match org {
            Some(af) => printf_line(
                out,
                format_args!("# timer {}: no change: AF{}", Pin(io_tag), af),
            ),
            None => printf_line(
                out,
                format_args!("# timer {}: no change: NONE", Pin(io_tag)),
            ),
        }
    } else {
        match (org, opt) {
            (Some(old), Some(new)) => printf_line(
                out,
                format_args!(
                    "# timer {}: changed from AF{} to AF{}",
                    Pin(io_tag),
                    old,
                    new
                ),
            ),
            (Some(old), None) => printf_line(
                out,
                format_args!("# timer {}: changed from AF{} to NONE", Pin(io_tag), old),
            ),
            (None, Some(new)) => printf_line(
                out,
                format_args!("# timer {}: changed from NONE to AF{}", Pin(io_tag), new),
            ),
            (None, None) => printf_line(
                out,
                format_args!("# timer {}: changed from NONE to NONE", Pin(io_tag)),
            ),
        }
    }
}
