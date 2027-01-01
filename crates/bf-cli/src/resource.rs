// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c und src/main/drivers/resource.c

//! Befehl `resource` und Abschnitt `resources` in `dump` und `diff`:
//! welche Pin für welche Funktion belegt ist.

use crate::print::{print, print_line, print_linefeed, Out};
use crate::section::{atoi, errorf_line, parse_error, printf, printf_line, range_error, Dump};
use bf_config::gen_tables::{OWNER_NAMES, RESOURCES};
use bf_config::pg::{find, Config};
use core::fmt;

/// Pin als Tag: Port `(tag >> 4) - 1`, Pin `tag & 15`.
/// C: `DEFIO_TAG_MAKE` und die Ausgabe `%c%02d`.
pub struct Pin(pub u8);

impl fmt::Display for Pin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let port = (self.0 >> 4).saturating_sub(1);
        write!(f, "{}{:02}", (b'A' + port) as char, self.0 & 15)
    }
}

/// Laufzeit-Belegung eines Pins (C: `ioRecs[i]`).
pub struct PinOwner {
    pub tag: u8,
    pub owner: u8,
    pub index: u8,
}

/// C: `getOwnerName` in `src/main/drivers/resource.c`.
fn owner_name(owner: u8) -> &'static str {
    OWNER_NAMES
        .get(owner as usize)
        .copied()
        .unwrap_or("INVALID")
}

/// C: `RESOURCE_VALUE_MAX_INDEX(x)`: `x == 0 ? 1 : x`.
fn max_count(max_index: u8) -> usize {
    if max_index == 0 {
        1
    } else {
        max_index as usize
    }
}

/// C: `resourceIndexToInput` in `src/main/drivers/resource.c`.
/// Auf diesem Build ist `USE_RESOURCE_INDEX_FROM_ZERO` nicht definiert,
/// die Basis ist überall 1.
pub fn index_to_input(_owner: u8, index: usize) -> i32 {
    (index as i32).saturating_add(1)
}

/// C: `resourceInputToIndex` in `src/main/drivers/resource.c`.
pub fn input_to_index(_owner: u8, input: i32) -> i32 {
    input.saturating_sub(1)
}

/// C: `strToPin` in `src/main/cli/cli.c`. `NONE` ist Tag 0.
/// Erkennt `A` bis `I` (Gross- und Kleinschreibung), danach eine
/// ganze Zahl wie `strtol`; der Rest des Textes wird ignoriert.
pub fn parse_pin(text: &str) -> Option<u8> {
    if text.eq_ignore_ascii_case("NONE") {
        return Some(0);
    }
    let first = text.as_bytes().first()?;
    let port = match first {
        b'a'..=b'i' => first - b'a',
        b'A'..=b'I' => first - b'A',
        _ => return None,
    };
    let rest = &text[1..];
    let rest = rest.trim_start_matches([' ', '\t', '\r', '\n', '\x0b', '\x0c']);
    let (negative, digits) = match rest.as_bytes().first() {
        Some(b'-') => (true, &rest[1..]),
        Some(b'+') => (false, &rest[1..]),
        _ => (false, rest),
    };
    let mut value: i64 = 0;
    let mut seen = false;
    for b in digits.bytes().take_while(u8::is_ascii_digit) {
        seen = true;
        value = value.saturating_mul(10).saturating_add(i64::from(b - b'0'));
    }
    if !seen {
        return None;
    }
    let pin = if negative { -value } else { value };
    if !(0..16).contains(&pin) {
        return None;
    }
    Some(((port + 1) << 4) | pin as u8)
}

/// C: `IOGetByTag`. Auf der STM32F405 sind die Ports A bis F mit
/// je 16 Pins belegt (`TARGET_IO_PORTA` bis `TARGET_IO_PORTF` = `0xffff`).
pub fn pin_exists(tag: u8) -> bool {
    (1..=6).contains(&(tag >> 4))
}

/// Pinwert einer Tabellenzeile und Index.
fn tag_at(cfg: &Config, row: &bf_config::gen_tables::Resource, index: usize) -> Option<u8> {
    let idx = find(row.pgn)?;
    cfg.bytes(idx)
        .get(row.offset as usize + row.stride as usize * index)
        .copied()
}

/// Pinwert einer Tabellenzeile und Index setzen.
fn set_tag(cfg: &mut Config, row: &bf_config::gen_tables::Resource, index: usize, tag: u8) {
    if let Some(idx) = find(row.pgn) {
        if let Some(slot) = cfg
            .bytes_mut(idx)
            .get_mut(row.offset as usize + row.stride as usize * index)
        {
            *slot = tag;
        }
    }
}

/// C: `printResourceOwner` in `src/main/cli/cli.c` (ohne Zeilenende).
fn print_resource_owner(out: &mut dyn Out, row: &bf_config::gen_tables::Resource, index: usize) {
    print(out, owner_name(row.owner));
    if row.max_index > 0 {
        printf(out, format_args!(" {}", index_to_input(row.owner, index)));
    }
}

/// C: `printResource` in `src/main/cli/cli.c`. `h` ist die Ueberschrift
/// (`"resources"` im Dump, `None` beim Einzelbefehl).
#[inline(never)]
pub fn print_resource(d: &mut Dump, cfg: &Config, h: Option<&'static str>) {
    let mut h = h;
    for row in RESOURCES.iter() {
        let Some(idx) = find(row.pgn) else {
            continue;
        };
        let mut default_buf = [0u8; 1024];
        let default_ok = d.with_defaults && cfg.default_bytes(idx, &mut default_buf);
        for index in 0..max_count(row.max_index) {
            let pos = row.offset as usize + row.stride as usize * index;
            let io_tag = cfg.bytes(idx).get(pos).copied().unwrap_or(0);
            let default_tag = if default_ok {
                default_buf.get(pos).copied().unwrap_or(0)
            } else {
                0
            };
            let equal = default_ok && io_tag == default_tag;
            h = d.heading(h, !equal);
            if default_ok {
                if default_tag != 0 {
                    d.default_line(
                        equal,
                        format_args!(
                            "resource {} {} {}",
                            owner_name(row.owner),
                            index_to_input(row.owner, index),
                            Pin(default_tag)
                        ),
                    );
                } else {
                    d.default_line(
                        equal,
                        format_args!(
                            "resource {} {} NONE",
                            owner_name(row.owner),
                            index_to_input(row.owner, index)
                        ),
                    );
                }
            }
            if io_tag != 0 {
                d.line(
                    equal,
                    format_args!(
                        "resource {} {} {}",
                        owner_name(row.owner),
                        index_to_input(row.owner, index),
                        Pin(io_tag)
                    ),
                );
            } else if !d.hide_unused {
                d.line(
                    equal,
                    format_args!(
                        "resource {} {} NONE",
                        owner_name(row.owner),
                        index_to_input(row.owner, index)
                    ),
                );
            }
        }
    }
}

/// C: `resourceCheck` in `src/main/cli/cli.c`: Duplikate in
/// Tabellenreihenfolge melden; nur die gleiche Art wird freigegeben.
fn resource_check(
    cfg: &mut Config,
    out: &mut dyn Out,
    resource_index: usize,
    index: usize,
    tag: u8,
) {
    for (r, row) in RESOURCES.iter().enumerate() {
        for i in 0..max_count(row.max_index) {
            if tag_at(cfg, row, i) != Some(tag) {
                continue;
            }
            if r == resource_index && i == index {
                continue;
            }
            let cleared = if r == resource_index {
                set_tag(cfg, row, i, 0);
                true
            } else {
                false
            };
            printf(
                out,
                format_args!("\r\nNOTE: {} already assigned to ", Pin(tag)),
            );
            print_resource_owner(out, row, i);
            if cleared {
                print(out, ". ");
                print_resource_owner(out, row, i);
                print(out, " disabled");
            }
            print_line(out, ".");
        }
    }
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

/// C: `cliResource` in `src/main/cli/cli.c`. `owners` sind die
/// laufenden Belegungen (`ioRecs`).
#[inline(never)]
pub fn cmd_resource(
    cfg: &mut Config,
    owners: &[PinOwner],
    out: &mut dyn Out,
    name: &str,
    args: &str,
) {
    let Some((first, rest)) = next_token(args) else {
        let mut d = Dump {
            out,
            diff: false,
            show_defaults: false,
            hide_unused: true,
            with_defaults: false,
        };
        print_resource(&mut d, cfg, None);
        return;
    };
    if first.eq_ignore_ascii_case("show") {
        print_line(
            out,
            "Currently active IO resource assignments:\r\n(reboot to update)",
        );
        for _ in 0..20 {
            out.put(b'-');
        }
        print_linefeed(out);
        for owner in owners {
            printf(
                out,
                format_args!("# resource {}: {}", Pin(owner.tag), owner_name(owner.owner)),
            );
            if owner.index > 0 {
                printf(
                    out,
                    format_args!(
                        " {}",
                        index_to_input(owner.owner, (owner.index - 1) as usize)
                    ),
                );
            }
            print_linefeed(out);
        }
        // C: `all` ruft `cliTimer`/`cliDma` auf; das gehoert zu T-725/T-732.
        // Hier bleibt der zweite Befehl ohne Wirkung.
        return;
    }
    let Some(resource_index) = RESOURCES
        .iter()
        .position(|row| first.eq_ignore_ascii_case(owner_name(row.owner)))
    else {
        errorf_line(
            out,
            name,
            format_args!("INVALID RESOURCE NAME: '{}'", first),
        );
        return;
    };
    let row = &RESOURCES[resource_index];
    let mut index = 0usize;
    let mut pin_token: Option<&str> = None;
    let mut rest = rest;
    if let Some((token, after)) = next_token(rest) {
        let have_index = token.as_bytes().first().is_some_and(u8::is_ascii_digit);
        if row.max_index > 0 || have_index {
            let count = max_count(row.max_index);
            let candidate = if have_index {
                input_to_index(row.owner, atoi(token))
            } else {
                -1
            };
            if !have_index || candidate < 0 || (candidate as usize) >= count {
                range_error(
                    out,
                    name,
                    "INDEX",
                    index_to_input(row.owner, 0),
                    index_to_input(row.owner, count - 1),
                );
                return;
            }
            index = candidate as usize;
            rest = after;
            pin_token = next_token(rest).map(|(token, _)| token);
        } else {
            pin_token = Some(token);
        }
    }
    let Some(pin_text) = pin_token else {
        let tag = tag_at(cfg, row, index).unwrap_or(0);
        if tag != 0 {
            printf_line(
                out,
                format_args!(
                    "# resource {} {} {}",
                    owner_name(row.owner),
                    index_to_input(row.owner, index),
                    Pin(tag)
                ),
            );
        } else {
            printf_line(
                out,
                format_args!(
                    "# resource {} {} NONE",
                    owner_name(row.owner),
                    index_to_input(row.owner, index)
                ),
            );
        }
        return;
    };
    let Some(tag) = parse_pin(pin_text) else {
        errorf_line(
            out,
            name,
            format_args!("Failed to parse '{}' as pin", pin_text),
        );
        return;
    };
    if tag == 0 {
        set_tag(cfg, row, index, 0);
        print_line(out, "Resource is freed");
        return;
    }
    if !pin_exists(tag) {
        parse_error(out, name);
        return;
    }
    set_tag(cfg, row, index, tag);
    resource_check(cfg, out, resource_index, index, tag);
    printf_line(out, format_args!("\r\nResource is set to {}", Pin(tag)));
}
