// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

//! Abschnitt `dma`: Zuordnung von DMA-Optionen fuer Peripherie und
//! Timer-Pins (`printDmaopt`).

use crate::resource::Pin;
use crate::section::Dump;
use crate::timer::timer_hw;
use bf_config::gen_pg::TimerIOConfig;
use bf_config::gen_tables::{DmaoptEntry, TimerHw, DMAOPT_ENTRIES, PERIPH_DMA, TIMER_DMA};
use bf_config::pg::{find, Config};
use core::fmt;

/// C: `DMA_OPT_UNUSED` in `src/main/drivers/dma_reqmap.h`.
const DMA_OPT_UNUSED: i8 = -1;

/// C: `DMASPEC_FORMAT_STRING` (`DMA%d Stream %d Channel %d`).
/// Controller: `code >> 12`, Stream: `(code >> 8) & 15`, Channel: `code & 255`.
pub struct Spec(pub u16);

impl fmt::Display for Spec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "DMA{} Stream {} Channel {}",
            self.0 >> 12,
            (self.0 >> 8) & 15,
            self.0 & 255
        )
    }
}

/// C: `dmaGetChannelSpecByPeripheral` in `src/platform/STM32/dma_reqmap_mcu.c`.
/// `device` ist der Wert von `dmaPeripheral_e` (`PERIPH_DMA`), `index` der
/// Peripherie-Index, `opt` die DMA-Option. Code 0 bedeutet: Option fehlt.
pub fn periph_code(device: u8, index: usize, opt: i8) -> Option<u16> {
    if !(0..2).contains(&opt) {
        return None;
    }
    for entry in PERIPH_DMA.iter() {
        if entry.device == device && entry.index as usize == index {
            let code = entry.codes.get(opt as usize)?;
            return if *code != 0 { Some(*code) } else { None };
        }
    }
    None
}

/// C: `dmaGetChannelSpecByTimerValue` in `src/platform/STM32/dma_reqmap_mcu.c`.
/// Code 0 bedeutet: Option fehlt.
pub fn timer_code(hw: &TimerHw, opt: i8) -> Option<u16> {
    if !(0..3).contains(&opt) {
        return None;
    }
    for entry in TIMER_DMA.iter() {
        if entry.tim == hw.tim && entry.channel == hw.channel {
            let code = entry.codes.get(opt as usize)?;
            return if *code != 0 { Some(*code) } else { None };
        }
    }
    None
}

/// C: `printPeripheralDmaoptDetails`. Die Anzeigennummer ist
/// `getDmaOptDisplayNumber` (`resourceIndexToInput`, Basis 1, da
/// `USE_RESOURCE_INDEX_FROM_ZERO` auf STM32 nicht gesetzt ist).
/// Die Erklaerungszeile folgt den eigenen Regeln: sie wird mit `equal`
/// gedruckt, auch wenn die erste Zeile unterdrueckt wurde.
#[inline(never)]
pub fn print_periph(
    d: &mut Dump,
    entry: &DmaoptEntry,
    index: usize,
    opt: i8,
    equal: bool,
    defaults_line: bool,
) {
    let ui_index = index + 1;
    if opt != DMA_OPT_UNUSED {
        if defaults_line {
            d.default_line(
                equal,
                format_args!("dma {} {} {}", entry.name, ui_index, opt),
            );
        } else {
            d.line(
                equal,
                format_args!("dma {} {} {}", entry.name, ui_index, opt),
            );
        }
        if let Some(code) = periph_code(entry.device, index, opt) {
            if defaults_line {
                d.default_line(
                    equal,
                    format_args!("# {} {}: {}", entry.name, ui_index, Spec(code)),
                );
            } else {
                d.line(
                    equal,
                    format_args!("# {} {}: {}", entry.name, ui_index, Spec(code)),
                );
            }
        }
    } else if !d.hide_unused {
        if defaults_line {
            d.default_line(equal, format_args!("dma {} {} NONE", entry.name, ui_index));
        } else {
            d.line(equal, format_args!("dma {} {} NONE", entry.name, ui_index));
        }
    }
}

/// C: `printTimerDmaoptDetails`. Die Erklaerungszeile wird nur gedruckt,
/// wenn die erste Zeile gedruckt wurde (`printDetails`), und zwar mit
/// `equal == false`.
#[inline(never)]
pub fn print_pin(
    d: &mut Dump,
    tag: u8,
    hw: Option<&TimerHw>,
    opt: i8,
    equal: bool,
    defaults_line: bool,
) {
    if opt != DMA_OPT_UNUSED {
        let printed = if defaults_line {
            d.default_line(equal, format_args!("dma pin {} {}", Pin(tag), opt))
        } else {
            d.line(equal, format_args!("dma pin {} {}", Pin(tag), opt))
        };
        if printed {
            if let Some(hw) = hw {
                if let Some(code) = timer_code(hw, opt) {
                    if defaults_line {
                        d.default_line(false, format_args!("# pin {}: {}", Pin(tag), Spec(code)));
                    } else {
                        d.line(false, format_args!("# pin {}: {}", Pin(tag), Spec(code)));
                    }
                }
            }
        }
    } else if !d.hide_unused {
        if defaults_line {
            d.default_line(equal, format_args!("dma pin {} NONE", Pin(tag)));
        } else {
            d.line(equal, format_args!("dma pin {} NONE", Pin(tag)));
        }
    }
}

/// C: `printPeripheralDmaopt`. Ohne Standardwerte (`!d.with_defaults`)
/// ist der Standardwert `DMA_OPT_UNUSED`.
fn print_peripheral(
    d: &mut Dump,
    cfg: &Config,
    entry: &DmaoptEntry,
    index: usize,
    heading: Option<&'static str>,
) -> Option<&'static str> {
    let Some(idx) = find(entry.pgn) else {
        return heading;
    };
    let pos = entry.offset as usize + entry.stride as usize * index;
    let current = cfg
        .bytes(idx)
        .get(pos)
        .copied()
        .map(|b| b as i8)
        .unwrap_or(DMA_OPT_UNUSED);
    let mut default_buf = [0u8; 1024];
    let default_ok = d.with_defaults && cfg.default_bytes(idx, &mut default_buf);
    let default_opt = if default_ok {
        default_buf
            .get(pos)
            .copied()
            .map(|b| b as i8)
            .unwrap_or(DMA_OPT_UNUSED)
    } else {
        DMA_OPT_UNUSED
    };
    let equal = current == default_opt;
    let heading = d.heading(heading, !equal);
    if default_ok {
        print_periph(d, entry, index, default_opt, equal, true);
    }
    print_periph(d, entry, index, current, equal, false);
    heading
}

/// C: `printTimerDmaopt`. Der Standardwert wird aus der ersten
/// Standard-Einstellung mit gleichem `ioTag` gesucht.
fn print_timer_dmaopt(
    d: &mut Dump,
    cfg: &Config,
    i: usize,
    tags_in_use: &mut [bool; 256],
    heading: Option<&'static str>,
) -> Option<&'static str> {
    let current = cfg.get_at::<TimerIOConfig>(i);
    let io_tag = current.ioTag;
    if io_tag == 0 {
        return heading;
    }
    let hw = timer_hw(io_tag, current.index);
    let dmaopt = current.dmaopt;
    let mut default_dmaopt = DMA_OPT_UNUSED;
    let mut equals_default = default_dmaopt == dmaopt;
    if d.with_defaults {
        for j in 0..cfg.count::<TimerIOConfig>() {
            if let Some(default) = d.default_of::<TimerIOConfig>(cfg, j) {
                if default.ioTag == io_tag {
                    default_dmaopt = default.dmaopt;
                    equals_default = default_dmaopt == dmaopt
                        && (default.index == current.index || dmaopt == DMA_OPT_UNUSED);
                    // C-FIX(F-019): C setzt tagsInUse[index] statt [i].
                    if let Some(slot) = tags_in_use.get_mut(j) {
                        *slot = true;
                    }
                    break;
                }
            }
        }
    }
    let heading = d.heading(heading, !equals_default);
    if d.with_defaults {
        print_pin(d, io_tag, hw, default_dmaopt, equals_default, true);
    }
    print_pin(d, io_tag, hw, dmaopt, equals_default, false);
    heading
}

/// C: `printDmaopt`. `h` ist die Ueberschrift (`"dma"` im Dump, `None`
/// beim Einzelbefehl).
#[inline(never)]
pub fn print_dma(d: &mut Dump, cfg: &Config, h: Option<&'static str>) {
    let mut heading = d.heading(h, false);
    for entry in DMAOPT_ENTRIES.iter() {
        for index in 0..entry.max_index as usize {
            heading = print_peripheral(d, cfg, entry, index, heading);
        }
    }
    let count = cfg.count::<TimerIOConfig>();
    let mut tags_in_use = [false; 256];
    for i in 0..count {
        heading = print_timer_dmaopt(d, cfg, i, &mut tags_in_use, heading);
    }
    if d.with_defaults {
        for i in 0..count {
            let Some(default) = d.default_of::<TimerIOConfig>(cfg, i) else {
                continue;
            };
            let in_use = tags_in_use.get(i).copied().unwrap_or(false);
            if !in_use && default.ioTag != 0 && default.dmaopt != DMA_OPT_UNUSED {
                heading = d.heading(heading, true);
                print_pin(
                    d,
                    default.ioTag,
                    timer_hw(default.ioTag, default.index),
                    default.dmaopt,
                    false,
                    true,
                );
                print_pin(
                    d,
                    default.ioTag,
                    timer_hw(default.ioTag, default.index),
                    DMA_OPT_UNUSED,
                    false,
                    false,
                );
            }
        }
    }
}
