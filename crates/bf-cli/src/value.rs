// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use crate::print::{print, print_line, print_linefeed, Out};
use bf_config::gen_cli::{CliValue, Mode, Section, VarType, CLI_VALUES};
use bf_config::gen_pg::PG_META;
use bf_config::lookup::lookup;
use bf_config::pg::Config;

/// C: src/main/cli/cli.c:556 (`getMinMax`) – in der Rust-Tabelle sind
/// `min` / `max` bereits vereinheitlicht, daher wird hier nur der
/// numerische Wert gelesen.
/// C: src/main/cli/cli.c:575 (`sprintValuePointer`) und
/// src/main/cli/cli.c:717 (`printValuePointer`).
/// `cmd` ist der Befehlsname für die Fehlermeldung (`cmdName`).
pub fn write_value(out: &mut dyn Out, cmd: &str, v: &CliValue, bytes: &[u8], full: bool) {
    print_value(out, v, bytes);
    if matches!(v.mode, Mode::Array { .. }) {
        return;
    }
    let value = read_value(bytes, v.ty);
    let mut corrupted = false;
    match v.mode {
        Mode::Direct { min, max } => match v.ty {
            VarType::U32 => {
                if value > max {
                    corrupted = true;
                } else if full {
                    print(out, " 0 ");
                    put_decimal(out, max);
                }
            }
            VarType::I32 => {
                // C-COMPAT(F-007): C gibt bei `VAR_INT32` und `full`
                // ` 0 %u` aus statt ` %d %d` mit `-max` bis `max`.
                // In der vereinheitlichten Tabelle ist `max` der
                // `d32Max`-Wert; die Untergrenze wird wie im C
                // als 0 ausgedruckt.
                if value > max || value < -max {
                    corrupted = true;
                } else if full {
                    print(out, " 0 ");
                    put_decimal(out, max);
                }
            }
            _ => {
                if value < min || value > max {
                    corrupted = true;
                } else if full {
                    print(out, " ");
                    put_decimal(out, min);
                    print(out, " ");
                    put_decimal(out, max);
                }
            }
        },
        Mode::Lookup { table } => {
            if lookup_entry(table, value).is_none() {
                corrupted = true;
            }
        }
        Mode::Identifier { .. } => {
            corrupted = serial_port_name(value).is_none();
        }
        Mode::Bitset { .. } | Mode::String { .. } => {}
        Mode::Array { .. } => {}
    }
    if corrupted {
        print_linefeed(out);
        print(out, "###ERROR IN ");
        print(out, cmd);
        print(out, ": CORRUPTED CONFIG: ");
        print(out, v.name);
        print(out, " = ");
        put_decimal(out, value as i32 as i64); // C: `int value` mit %d
        print(out, "###");
    }
}

/// C: src/main/io/serial.c:165 (`serialPortNames`) und
/// `serialPortIdentifiers`, Werte aus der Original-Firmware STM32F405;
/// `NONE` nach `serialIdentifierName`. Einzige `identifierLookups`-Tabelle.
pub(crate) const SERIAL_PORTS: [(i8, &str); 8] = [
    (-1, "NONE"),
    (20, "VCP"),
    (51, "UART1"),
    (52, "UART2"),
    (53, "UART3"),
    (54, "UART4"),
    (55, "UART5"),
    (56, "UART6"),
];

fn serial_port_name(value: i64) -> Option<&'static str> {
    SERIAL_PORTS
        .iter()
        .find(|(id, _)| i64::from(*id) == value)
        .map(|(_, name)| *name)
}

/// C: src/main/io/serial.c:306 (`serialIdentifierFromName`)
pub(crate) fn serial_port_from_name(name: &str) -> Option<i8> {
    SERIAL_PORTS
        .iter()
        .find(|(_, port)| port.eq_ignore_ascii_case(name))
        .map(|(id, _)| *id)
}

/// C: src/main/cli/cli.c:986 (`cliPrintVarRange`)
pub fn write_range(out: &mut dyn Out, v: &CliValue) {
    match v.mode {
        Mode::Direct { min, max } => match v.ty {
            VarType::U32 => {
                print(out, "Allowed range: 0 - ");
                put_decimal(out, max);
                print_linefeed(out);
            }
            _ => {
                print(out, "Allowed range: ");
                put_decimal(out, min);
                print(out, " - ");
                put_decimal(out, max);
                print_linefeed(out);
            }
        },
        Mode::Lookup { table } => {
            print(out, "Allowed values: ");
            if let Some(entries) = lookup(table as usize) {
                let mut first = true;
                for entry in entries {
                    if !entry.is_empty() {
                        if !first {
                            print(out, ", ");
                        }
                        print(out, entry);
                        first = false;
                    }
                }
            }
            print_linefeed(out);
        }
        Mode::Array { len } => {
            print(out, "Array length: ");
            put_decimal(out, len as i64);
            print_linefeed(out);
        }
        Mode::String { min, max, .. } => {
            print(out, "String length: ");
            put_decimal(out, min as i64);
            print(out, " - ");
            put_decimal(out, max as i64);
            print_linefeed(out);
        }
        Mode::Bitset { .. } => {
            print_line(out, "Allowed values: OFF, ON");
        }
        Mode::Identifier { .. } => {}
    }
}

/// C: src/main/cli/cli.c:794 (`valuePtrEqualsDefault`)
/// `cur` und `def` beginnen am Wert-Offset. Die Maske gilt nur
/// fuer unsignierte Typen; signierte Typen werden wie im C
/// ohne Maske verglichen.
pub fn equals_default(v: &CliValue, cur: &[u8], def: &[u8]) -> bool {
    let element_count = match v.mode {
        Mode::Array { len } => len as usize,
        _ => 1,
    };
    let mask: u32 = match v.mode {
        Mode::Bitset { bit } if bit < 32 => 1u32 << bit,
        _ => 0xffff_ffff,
    };
    let size = type_size(v.ty);
    let mut result = true;
    for i in 0..element_count {
        let start = i * size;
        let cur_elem = match cur.get(start..start + size) {
            Some(s) if s.len() == size => s,
            _ => return false,
        };
        let def_elem = match def.get(start..start + size) {
            Some(s) if s.len() == size => s,
            _ => return false,
        };
        let equal = match v.ty {
            VarType::U8 => {
                let c = match cur_elem.first() {
                    Some(&b) => b,
                    None => return false,
                };
                let d = match def_elem.first() {
                    Some(&b) => b,
                    None => return false,
                };
                (c as u32 & mask) == (d as u32 & mask)
            }
            VarType::I8 => read_i8(cur_elem) == read_i8(def_elem),
            VarType::U16 => {
                (read_u16(cur_elem) as u32 & mask) == (read_u16(def_elem) as u32 & mask)
            }
            VarType::I16 => read_i16(cur_elem) == read_i16(def_elem),
            VarType::U32 => (read_u32(cur_elem) & mask) == (read_u32(def_elem) & mask),
            VarType::I32 => read_i32(cur_elem) == read_i32(def_elem),
        };
        result = result && equal;
    }
    result
}

/// C: src/main/cli/cli.c:5018 (`cliProfile`), 5034 (`cliRateProfile`)
/// und 5089 (`cliBatteryProfile`) mit leerem Argument.
pub struct Profiles {
    pub pid: u8,
    pub rate: u8,
    pub battery: u8,
}

/// C: src/main/cli/cli.c:5310 (`cliGet`).
/// Suche ist `strcasestr` (Teiltext, ohne Gross-/Kleinschreibung);
/// ein leerer Suchbegriff trifft jeden Eintrag. Der Default kommt
/// aus einer zweiten, zurueckgesetzten Kopie der einen betroffenen
/// Gruppe auf dem Stapel (hoechstens 1 KiB), nicht aus einer
/// Kopie der ganzen Konfiguration. Fehlt ein Standardwert
/// (`Config::default_bytes` liefert `false`, z. B. eine
/// `Function`-Gruppe ohne Board), ist er unbekannt: keine
/// "Default value"-Zeile, auch wenn die Gruppe geladen ist.
/// `cmd` ist der Befehlsname: `set` ohne `=` ruft `cliGet` mit `set` auf.
#[inline(never)]
pub fn cmd_get(cfg: &Config, prof: &Profiles, out: &mut dyn Out, cmd: &str, args: &str) {
    let mut matched = 0usize;
    for v in CLI_VALUES.iter() {
        if !contains_case_insensitive(v.name, args) {
            continue;
        }
        if matched > 0 {
            print_linefeed(out);
        }
        print(out, v.name);
        print(out, " = ");
        let offset = value_offset(v, prof);
        let group_bytes = cfg.bytes(v.pg as usize);
        let cur_slice = match group_bytes.get(offset..) {
            Some(s) => s,
            None => &[],
        };
        write_value(out, cmd, v, cur_slice, false);
        print_linefeed(out);
        match v.section {
            Section::Profile => {
                print(out, "profile ");
                put_decimal(out, prof.pid as i64);
                print_linefeed(out);
            }
            Section::RateProfile => {
                print(out, "rateprofile ");
                put_decimal(out, prof.rate as i64);
                print_linefeed(out);
            }
            Section::BatteryProfile => {
                print(out, "battery_profile ");
                put_decimal(out, prof.battery as i64);
                print_linefeed(out);
            }
            Section::Master | Section::Hardware => {}
        }
        write_range(out, v);
        if let Some(default_buf) = default_group_buffer(cfg, v.pg as usize) {
            let def_slice = match default_buf.get(offset..) {
                Some(s) => s,
                None => &[],
            };
            if !equals_default(v, cur_slice, def_slice) {
                print(out, "Default value: ");
                write_value(out, cmd, v, def_slice, false);
                print_linefeed(out);
            }
        }
        matched += 1;
    }
    if matched == 0 {
        // C: cliPrintErrorLinef(cmdName, "INVALID NAME: %s", cmdline)
        print(out, "###ERROR IN ");
        print(out, cmd);
        print(out, ": INVALID NAME: ");
        print(out, args);
        print(out, "###");
        print_linefeed(out);
    }
}

/// C: src/main/cli/cli.c:575 (`sprintValuePointer`)
fn print_value(out: &mut dyn Out, v: &CliValue, bytes: &[u8]) {
    if let Mode::Array { len } = v.mode {
        let size = type_size(v.ty);
        for i in 0..len as usize {
            let elem = match bytes.get(i * size..) {
                Some(s) => s,
                None => &[],
            };
            let value = read_value(elem, v.ty);
            // C: VAR_UINT32 mit %u, sonst %d – der Wert ist bereits
            // als i64 gelesen; die Formatwahl ist hier gleich.
            put_decimal(out, value);
            if i + 1 < len as usize {
                out.put(b',');
            }
        }
        out.flush();
        return;
    }
    let value = read_value(bytes, v.ty);
    match v.mode {
        Mode::Direct { .. } => {
            put_decimal(out, value);
        }
        Mode::Identifier { .. } => {
            print(out, serial_port_name(value).unwrap_or_default());
        }
        Mode::Lookup { table } => {
            if let Some(entry) = lookup_entry(table, value) {
                print(out, entry);
            } else {
                out.flush();
            }
        }
        Mode::Bitset { bit } => {
            let mask = if bit < 32 { 1u32 << bit } else { 0 };
            if (value as u32 & mask) != 0 {
                print(out, "ON");
            } else {
                print(out, "OFF");
            }
        }
        Mode::String { max, .. } => {
            let mut s_len = 0usize;
            while s_len < max as usize {
                match bytes.get(s_len) {
                    Some(&b) if b != 0 => s_len += 1,
                    _ => break,
                }
            }
            if s_len == 0 {
                print(out, "-");
            } else {
                if let Some(text) = bytes.get(..s_len) {
                    for &b in text {
                        out.put(b);
                    }
                    out.flush();
                }
            }
        }
        Mode::Array { .. } => {}
    }
}

/// C: src/main/cli/cli.c:916 (`getValueOffset`)
pub(crate) fn value_offset(v: &CliValue, prof: &Profiles) -> usize {
    let elem_size = match PG_META.get(v.pg as usize) {
        Some(meta) => meta.elem_size as usize,
        None => 0,
    };
    match v.section {
        Section::Master | Section::Hardware => v.offset as usize,
        Section::Profile => v.offset as usize + elem_size * prof.pid as usize,
        Section::RateProfile => v.offset as usize + elem_size * prof.rate as usize,
        Section::BatteryProfile => v.offset as usize + elem_size * prof.battery as usize,
    }
}

/// Zurueckgesetzte Kopie einer Gruppe aus `Config::default_bytes`
/// (Vorlage, Nullen, `BASE_DEFAULTS` bzw. Board-Patches). Die
/// groesste Gruppe ist 936 Byte, der Puffer ist 1 KiB. `None`,
/// wenn die Konfiguration keinen Standardwert fuer die Gruppe hat.
pub(crate) fn default_group_buffer(cfg: &Config, idx: usize) -> Option<[u8; 1024]> {
    let mut buf = [0u8; 1024];
    if cfg.default_bytes(idx, &mut buf) {
        Some(buf)
    } else {
        None
    }
}

fn contains_case_insensitive(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let hay = haystack.as_bytes();
    let ndl = needle.as_bytes();
    if ndl.len() > hay.len() {
        return false;
    }
    for start in 0..=(hay.len() - ndl.len()) {
        if let Some(window) = hay.get(start..start + ndl.len()) {
            if window.len() == ndl.len()
                && window
                    .iter()
                    .zip(ndl.iter())
                    .all(|(x, y)| x.eq_ignore_ascii_case(y))
            {
                return true;
            }
        }
    }
    false
}

pub(crate) fn type_size(ty: VarType) -> usize {
    match ty {
        VarType::U8 | VarType::I8 => 1,
        VarType::U16 | VarType::I16 => 2,
        VarType::U32 | VarType::I32 => 4,
    }
}

fn read_i8(bytes: &[u8]) -> i8 {
    match bytes.first() {
        Some(&b) => b as i8,
        None => 0,
    }
}

pub(crate) fn read_u16(bytes: &[u8]) -> u16 {
    let lo = match bytes.first() {
        Some(&b) => b,
        None => 0,
    };
    let hi = match bytes.get(1) {
        Some(&b) => b,
        None => 0,
    };
    u16::from_le_bytes([lo, hi])
}

fn read_i16(bytes: &[u8]) -> i16 {
    read_u16(bytes) as i16
}

pub(crate) fn read_u32(bytes: &[u8]) -> u32 {
    let mut buf = [0u8; 4];
    for (i, slot) in buf.iter_mut().enumerate() {
        if let Some(&b) = bytes.get(i) {
            *slot = b;
        }
    }
    u32::from_le_bytes(buf)
}

fn read_i32(bytes: &[u8]) -> i32 {
    read_u32(bytes) as i32
}

fn read_value(bytes: &[u8], ty: VarType) -> i64 {
    match ty {
        VarType::U8 => match bytes.first() {
            Some(&b) => b as i64,
            None => 0,
        },
        VarType::I8 => read_i8(bytes) as i64,
        VarType::U16 => read_u16(bytes) as i64,
        VarType::I16 => read_i16(bytes) as i64,
        VarType::U32 => read_u32(bytes) as i64,
        VarType::I32 => read_i32(bytes) as i64,
    }
}

fn lookup_entry(table: u8, value: i64) -> Option<&'static str> {
    let entries = lookup(table as usize)?;
    if value < 0 || value >= entries.len() as i64 {
        return None;
    }
    let entry = entries.get(value as usize)?;
    if entry.is_empty() {
        None
    } else {
        Some(entry)
    }
}

/// Dezimalzahl ohne `format!`, ueber `Out::put`.
pub(crate) fn put_decimal(out: &mut dyn Out, value: i64) {
    if value < 0 {
        out.put(b'-');
    }
    let mut n = value.unsigned_abs();
    let mut buf = [0u8; 20];
    let mut len = 0usize;
    if n == 0 {
        buf[0] = b'0';
        len = 1;
    } else {
        while n > 0 {
            buf[len] = b'0' + (n % 10) as u8;
            len += 1;
            n /= 10;
        }
    }
    for i in (0..len).rev() {
        if let Some(&b) = buf.get(i) {
            out.put(b);
        }
    }
    out.flush();
}
