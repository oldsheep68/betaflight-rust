// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

//! Befehl `dma`: Peripherie oder Pin, Nummer oder Pin, dann
//! Anzeige, `list`, `none` oder eine Zahl.

use crate::dma::{periph_code, print_dma, print_periph, print_pin, timer_code, Spec};
use crate::print::{print_line, print_linefeed, Out};
use crate::resource::{parse_pin, pin_exists, Pin};
use crate::section::{atoi, errorf_line, printf_line, Dump};
use crate::timer::configured;
use bf_config::gen_pg::TimerIOConfig;
use bf_config::gen_tables::{DmaoptEntry, DMAOPT_ENTRIES};
use bf_config::pg::{find, Config};
use core::fmt;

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

/// C: `optToString` (`src/main/cli/cli.c:7561`): `DMA_OPT_UNUSED`
/// wird zu `NONE`, sonst die Zahl.
pub struct OptString(pub i8);

impl fmt::Display for OptString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == -1 {
            write!(f, "NONE")
        } else {
            write!(f, "{}", self.0)
        }
    }
}

/// C: `getDmaOptDisplayNumber` (`src/main/cli/cli.c:7587`). Ohne
/// `TIMUP`-Eintraege ist die Anzeige-Nummer `index + 1`
/// (`resourceIndexToInput` mit Basis 1).
fn display_number(_entry: &DmaoptEntry, index: usize) -> i32 {
    index as i32 + 1
}

/// C: `displayNumberToDmaOptIndex` (`src/main/cli/cli.c:7599`):
/// negative Anzeige-Nummer oder Index ausserhalb `max_index`
/// ergibt `None` (`-1` in C).
fn display_number_to_index(entry: &DmaoptEntry, disp_num: i32) -> Option<usize> {
    if disp_num < 0 {
        return None;
    }
    let index = disp_num - 1;
    if index < 0 || index >= entry.max_index as i32 {
        return None;
    }
    Some(index as usize)
}

/// C: `dmaGetChannelSpecByPeripheral` (`src/platform/STM32/dma_reqmap_mcu.c:1098`).
/// Der C-Code uebergibt `int` an `int8_t opt` und schneidet still
/// ab; hier wird die `i8`-Reichweite vorher explizit geprueft
/// (`300` wird nicht als `44` gelesen).
fn periph_opt_valid(entry: &DmaoptEntry, index: usize, opt: i32) -> bool {
    if !(i32::from(i8::MIN) <= opt && opt <= i32::from(i8::MAX)) {
        return false;
    }
    periph_code(entry.device, index, opt as i8).is_some()
}

/// C: `dmaGetChannelSpecByTimerValue`
/// (`src/platform/STM32/dma_reqmap_mcu.c:1150`), mit derselben
/// expliziten `i8`-Reichweite wie bei der Peripherie.
fn timer_opt_valid(hw: &bf_config::gen_tables::TimerHw, opt: i32) -> bool {
    if !(i32::from(i8::MIN) <= opt && opt <= i32::from(i8::MAX)) {
        return false;
    }
    timer_code(hw, opt as i8).is_some()
}

/// C: `*optaddr` in `cliDmaopt` (`src/main/cli/cli.c:7871`):
/// `stride * index + offset` in der Gruppe `entry->pgn`.
fn read_periph(cfg: &Config, entry: &DmaoptEntry, index: usize) -> i8 {
    if let Some(idx) = find(entry.pgn) {
        if let Some(byte) = cfg
            .bytes(idx)
            .get(entry.offset as usize + entry.stride as usize * index)
        {
            return *byte as i8;
        }
    }
    -1
}

/// C: `*optaddr = optval` in `cliDmaopt` (`src/main/cli/cli.c:7950`).
fn set_periph(cfg: &mut Config, entry: &DmaoptEntry, index: usize, opt: i8) {
    if let Some(idx) = find(entry.pgn) {
        cfg.set_u8(
            idx,
            entry.offset as usize + entry.stride as usize * index,
            opt as u8,
        );
    }
}

/// Erste `TimerIOConfig`-Zeile mit diesem `ioTag`
/// (C: `timerIoConfigByTag`, `dmaoptByTag`).
fn pin_entry_pos(cfg: &Config, tag: u8) -> Option<usize> {
    (0..cfg.count::<TimerIOConfig>()).find(|&i| cfg.get_at::<TimerIOConfig>(i).ioTag == tag)
}

/// C: `showDma` (`src/main/cli/cli.c:7454`). In diesem Port gibt es
/// keine Laufzeit-Belegung: Ueberschrift, 20 `-`, keine Eintraege.
fn show_dma(out: &mut dyn Out) {
    print_linefeed(out);
    print_line(out, "Currently active DMA:");
    for _ in 0..20 {
        out.put(b'-');
    }
    print_linefeed(out);
}

/// C: `cliDma` (`src/main/cli/cli.c:7985`): `show`-Praefix oder
/// `cliDmaopt`.
#[inline(never)]
pub fn cmd_dma(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if !args.is_empty() && prefix_match(args, "show") {
        show_dma(out);
        return;
    }
    dma_opt(cfg, out, name, args);
}

/// C: `cliDmaopt` (`src/main/cli/cli.c:7810`).
fn dma_opt(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    let Some((first, rest)) = next_token(args) else {
        // Kein erstes Wort: `printDmaopt(DUMP_MASTER | HIDE_UNUSED, NULL)`.
        let mut d = Dump {
            out,
            diff: false,
            show_defaults: false,
            hide_unused: true,
            with_defaults: false,
        };
        print_dma(&mut d, cfg, None);
        return;
    };
    if first.eq_ignore_ascii_case("list") {
        errorf_line(out, name, format_args!("NOT IMPLEMENTED YET"));
        return;
    }

    // Letzter Treffer gewinnt (`strcasecmp`, ohne `break`).
    let mut entry: Option<&DmaoptEntry> = None;
    for candidate in DMAOPT_ENTRIES.iter() {
        if first.eq_ignore_ascii_case(candidate.name) {
            entry = Some(candidate);
        }
    }
    let is_pin = first.eq_ignore_ascii_case("pin");
    if entry.is_none() && !is_pin {
        errorf_line(out, name, format_args!("BAD DEVICE: {}", first));
        return;
    }

    let Some((second, rest)) = next_token(rest) else {
        if entry.is_some() {
            errorf_line(out, name, format_args!("BAD INDEX: ''"));
        } else {
            errorf_line(out, name, format_args!("INVALID PIN: ''"));
        }
        return;
    };

    // Peripherie: Anzeige-Nummer -> Index, Wert lesen.
    // Pin: Pin pruefen, Timer suchen, Wert lesen.
    let (orgval, entry_index, tag, hw) = if let Some(entry) = entry {
        let Some(index) = display_number_to_index(entry, atoi(second)) else {
            errorf_line(out, name, format_args!("BAD INDEX: '{}'", second));
            return;
        };
        (read_periph(cfg, entry, index), index, 0u8, None)
    } else {
        let Some(tag) = parse_pin(second) else {
            errorf_line(out, name, format_args!("INVALID PIN: '{}'", second));
            return;
        };
        if !pin_exists(tag) {
            errorf_line(out, name, format_args!("INVALID PIN: '{}'", second));
            return;
        }
        // C liest `timer->tim` ueber einen Nullzeiger, wenn kein
        // Timer eingerichtet ist (F-020). Hier: `INVALID PIN`.
        // C-FIX(F-020)
        let Some(hw) = configured(cfg, tag) else {
            errorf_line(out, name, format_args!("INVALID PIN: '{}'", second));
            return;
        };
        let orgval = pin_entry_pos(cfg, tag)
            .map(|pos| cfg.get_at::<TimerIOConfig>(pos).dmaopt)
            .unwrap_or(-1);
        (orgval, 0usize, tag, Some(hw))
    };

    let Some((third, _rest)) = next_token(rest) else {
        let mut d = Dump::command(out);
        if let Some(entry) = entry {
            print_periph(&mut d, entry, entry_index, orgval, true, false);
        } else if let Some(hw) = hw {
            print_pin(&mut d, tag, Some(hw), orgval, true, false);
        }
        return;
    };

    if third.eq_ignore_ascii_case("list") {
        if let Some(entry) = entry {
            let mut opt = 0i32;
            while let Some(code) = periph_code(entry.device, entry_index, opt as i8) {
                printf_line(out, format_args!("# {}: {}", opt, Spec(code)));
                opt += 1;
            }
        } else if let Some(hw) = hw {
            let mut opt = 0i32;
            while let Some(code) = timer_code(hw, opt as i8) {
                printf_line(out, format_args!("# {}: {}", opt, Spec(code)));
                opt += 1;
            }
        }
        return;
    }

    let optval: i32 = if third.eq_ignore_ascii_case("none") {
        -1
    } else {
        atoi(third)
    };
    if !third.eq_ignore_ascii_case("none") {
        let valid = if let Some(entry) = entry {
            periph_opt_valid(entry, entry_index, optval)
        } else if let Some(hw) = hw {
            timer_opt_valid(hw, optval)
        } else {
            false
        };
        if !valid {
            if let Some(entry) = entry {
                errorf_line(
                    out,
                    name,
                    format_args!(
                        "INVALID DMA OPTION FOR {} {}: '{}'",
                        entry.name,
                        display_number(entry, entry_index),
                        third
                    ),
                );
            } else {
                errorf_line(
                    out,
                    name,
                    format_args!("INVALID DMA OPTION FOR PIN {}: '{}'", Pin(tag), third),
                );
            }
            return;
        }
    }

    if optval != i32::from(orgval) {
        if let Some(entry) = entry {
            set_periph(cfg, entry, entry_index, optval as i8);
            printf_line(
                out,
                format_args!(
                    "# dma {} {}: changed from {} to {}",
                    entry.name,
                    display_number(entry, entry_index),
                    OptString(orgval),
                    OptString(optval as i8)
                ),
            );
        } else if let Some(pos) = pin_entry_pos(cfg, tag) {
            cfg.get_at_mut::<TimerIOConfig>(pos).dmaopt = optval as i8;
            printf_line(
                out,
                format_args!(
                    "# dma pin {}: changed from {} to {}",
                    Pin(tag),
                    OptString(orgval),
                    OptString(optval as i8)
                ),
            );
        }
    } else if let Some(entry) = entry {
        printf_line(
            out,
            format_args!(
                "# dma {} {}: no change: {}",
                entry.name,
                display_number(entry, entry_index),
                OptString(orgval)
            ),
        );
    } else {
        printf_line(
            out,
            format_args!("# dma {}: no change: {}", Pin(tag), OptString(orgval)),
        );
    }
}
