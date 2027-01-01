// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use crate::print::{print, print_error_line, print_line, print_linefeed, Out};
use crate::value::{
    cmd_get, put_decimal, read_u16, read_u32, serial_port_from_name, type_size, value_offset,
    write_range, write_value, Profiles,
};
use bf_config::gen_cli::{CliValue, Mode, VarType, CLI_VALUES, LOOKUP};
use bf_config::pg::{Config, PgState};

/// C: src/main/cli/cli.c:5490 (`cliSet`).
/// `set` ohne `=` ruft `cliGet` auf; leerer Text oder `*` listet alle
/// Werte. Ein `=`-Wert wird nach der Namenssuche je nach Modus
/// geprueft und geschrieben; bei Erfolg wird der neue Wert gedruckt,
/// sonst `INVALID VALUE` plus der gueltige Bereich. Parameter in
/// `Unported`-Gruppen werden abgelehnt.
#[inline(never)]
pub fn cmd_set(cfg: &mut Config, prof: &Profiles, out: &mut dyn Out, args: &str) {
    if args.is_empty() || args == "*" {
        print_line(out, "Current settings: ");
        let full = args.len() == 1;
        for v in CLI_VALUES.iter() {
            print(out, v.name);
            print(out, " = ");
            let offset = value_offset(v, prof);
            let bytes = match cfg.bytes(v.pg as usize).get(offset..) {
                Some(s) => s,
                None => &[],
            };
            write_value(out, "set", v, bytes, full);
            print_linefeed(out);
        }
        return;
    }

    let Some(eq_pos) = args.find('=') else {
        cmd_get(cfg, prof, out, "set", args);
        return;
    };

    // C: src/main/cli/cli.c:5356 (`getWordLength`): Leerzeichen
    // vor dem `=` werden abgeschnitten.
    let mut name_end = eq_pos;
    while name_end > 0 && args.as_bytes().get(name_end - 1) == Some(&b' ') {
        name_end -= 1;
    }
    let name_slice = &args[..name_end];

    // C: src/main/cli/cli.c:1136 (`skipSpace`): nur ' ' hinter dem `=`.
    let mut value_start = eq_pos + 1;
    while args.as_bytes().get(value_start) == Some(&b' ') {
        value_start += 1;
    }
    let value_str = &args[value_start..];

    // C: src/main/cli/cli.c:5365 (`cliGetSettingIndex`): exakte
    // Suche ohne Gross-/Kleinschreibung, Laenge muss stimmen.
    let Some(v) = CLI_VALUES
        .iter()
        .find(|v| v.name.len() == name_slice.len() && v.name.eq_ignore_ascii_case(name_slice))
    else {
        // C: cliPrintErrorLinef(cmdName, ERROR_INVALID_NAME, cmdline)
        print(out, "###ERROR IN ");
        print(out, "set");
        print(out, ": INVALID NAME: ");
        print(out, args);
        print(out, "###");
        print_linefeed(out);
        return;
    };

    // Vorgabe der Aufgabe: Unported-Gruppen sind nicht verfuegbar.
    if cfg.state(v.pg as usize) == PgState::Unported {
        print_error_line(out, "set", "NOT AVAILABLE IN THIS BUILD");
        return;
    }

    let offset = value_offset(v, prof);
    let mut changed = false;
    {
        let group = cfg.bytes_mut(v.pg as usize);
        if let Some(field) = group.get_mut(offset..) {
            changed = try_set(field, v, value_str, out);
        }
    }

    let bytes = match cfg.bytes(v.pg as usize).get(offset..) {
        Some(s) => s,
        None => &[],
    };
    if changed {
        print(out, v.name);
        print(out, " set to ");
        write_value(out, "set", v, bytes, false);
    } else {
        print_error_line(out, "set", "INVALID VALUE");
        write_range(out, v);
    }
}

/// C: src/main/cli/cli.c:5530 (`cliSet`, Modus-Zweige).
/// Schreibt nur bei gueltigem Wert.
fn try_set(dst: &mut [u8], v: &CliValue, value_str: &str, out: &mut dyn Out) -> bool {
    match v.mode {
        Mode::Direct { min, max } => match v.ty {
            VarType::U32 => {
                let value = strtoul(value_str.as_bytes(), 0).map_or(0, |(_, n)| n);
                if value as i64 <= max {
                    set_scalar(dst, v, value);
                    true
                } else {
                    false
                }
            }
            VarType::I32 => {
                // C: symmetrisch: `value <= d32Max && value >= -d32Max`;
                // in der vereinheitlichten Tabelle ist `max` der d32Max.
                let value = strtol(value_str.as_bytes(), 0).map_or(0, |(_, n)| n);
                if (value as i64) <= max && (value as i64) >= -max {
                    set_scalar(dst, v, value as u32);
                    true
                } else {
                    false
                }
            }
            _ => {
                let value = strtol(value_str.as_bytes(), 0).map_or(0, |(_, n)| n);
                if (value as i64) >= min && (value as i64) <= max {
                    set_scalar(dst, v, value as u32);
                    true
                } else {
                    false
                }
            }
        },
        Mode::Lookup { table } => lookup_set(dst, v, value_str, table),
        Mode::Bitset { .. } => lookup_set(dst, v, value_str, 0), // C: TABLE_OFF_ON
        Mode::Identifier { .. } => match serial_port_from_name(value_str) {
            Some(id) => {
                set_scalar(dst, v, id as u32);
                true
            }
            None => false,
        },
        Mode::Array { len } => parse_array_value(value_str, v, dst, len),
        Mode::String { min, max, flags } => set_string(dst, value_str, min, max, flags, out),
    }
}

/// C: src/main/cli/cli.c:5585 (`cliSet`, MODE_LOOKUP / MODE_BITSET).
/// Der Eintrag muss ganz, ohne Gross-/Kleinschreibung, passen;
/// leere Eintraege werden uebersprungen.
fn lookup_set(dst: &mut [u8], v: &CliValue, value_str: &str, table: u8) -> bool {
    let Some(entries) = LOOKUP.get(table as usize) else {
        return false;
    };
    for (index, entry) in entries.iter().enumerate() {
        if !entry.is_empty() && entry.eq_ignore_ascii_case(value_str) {
            set_scalar(dst, v, index as u32);
            return true;
        }
    }
    false
}

/// C: src/main/cli/cli.c:1047 (`cliSetVar`).
/// Bitsets setzen oder loeschen nur das Bit; alle anderen Modi
/// schreiben den Wert abgeschnitten in der Breite des Typs.
/// In C gibt es fuer Bitsets keinen Fall fuer I8/I16: dort wird
/// nichts geschrieben (der Aufrufer meldet trotzdem Erfolg).
fn set_scalar(dst: &mut [u8], v: &CliValue, value: u32) {
    if let Mode::Bitset { bit } = v.mode {
        let mask: u32 = if bit < 32 { 1u32 << bit } else { 0 };
        let current = read_scalar(dst, v.ty);
        let work = if value != 0 {
            current | mask
        } else {
            current & !mask
        };
        match v.ty {
            VarType::U8 | VarType::U16 | VarType::U32 | VarType::I32 => {
                write_scalar(dst, v.ty, work);
            }
            VarType::I8 | VarType::I16 => {}
        }
        return;
    }
    write_scalar(dst, v.ty, value);
}

fn read_scalar(dst: &[u8], ty: VarType) -> u32 {
    match ty {
        VarType::U8 | VarType::I8 => match dst.first() {
            Some(&b) => b as u32,
            None => 0,
        },
        VarType::U16 | VarType::I16 => read_u16(dst) as u32,
        VarType::U32 | VarType::I32 => read_u32(dst),
    }
}

fn write_scalar(dst: &mut [u8], ty: VarType, value: u32) {
    match ty {
        VarType::U8 | VarType::I8 => {
            if let Some(slot) = dst.first_mut() {
                *slot = value as u8;
            }
        }
        VarType::U16 | VarType::I16 => {
            if let Some(slot) = dst.get_mut(..2) {
                slot.copy_from_slice(&(value as u16).to_le_bytes());
            }
        }
        VarType::U32 | VarType::I32 => {
            if let Some(slot) = dst.get_mut(..4) {
                slot.copy_from_slice(&value.to_le_bytes());
            }
        }
    }
}

/// C: src/main/cli/cli.c:5380 (`cliParseArrayValue`).
/// Fehlende, zu viele oder ungueltige Elemente machen den
/// gesamten Wert ungueltig; erst nach der vollstaendigen
/// Prufung wird geschrieben.
fn parse_array_value(val_str: &str, v: &CliValue, dst: &mut [u8], array_len: u8) -> bool {
    if val_str.is_empty() {
        return false;
    }
    if array_len > 50 {
        return false; // C: tempValues[50]
    }
    let bytes = val_str.as_bytes();
    let mut temps: [u32; 50] = [0; 50];
    let mut element_count = 0usize;
    let mut p = 0usize;
    while p < bytes.len() {
        while bytes.get(p) == Some(&b' ') {
            p += 1;
        }
        if p >= bytes.len() {
            break;
        }
        if bytes.get(p) == Some(&b',') {
            return false; // leere Token
        }
        if element_count >= array_len as usize {
            return false; // zu viele Elemente
        }
        let token = match v.ty {
            VarType::U8 | VarType::U16 | VarType::U32 => {
                if bytes.get(p) == Some(&b'-') {
                    return false; // negatives bei unsignierten Typen
                }
                strtoul(bytes, p)
            }
            // Mit 32-Bit-`long` ist die Prüfung auf INT32_MIN/MAX nie falsch.
            _ => strtol(bytes, p).map(|(end, value)| (end, value as u32)),
        };
        let Some((endptr, value)) = token else {
            return false;
        };
        if let Some(slot) = temps.get_mut(element_count) {
            *slot = value;
        }
        let mut end = endptr;
        while bytes.get(end) == Some(&b' ') {
            end += 1;
        }
        // C: `*endptr != ',' && *endptr != '\0'`; `end == len`
        // ist das Stringende.
        if end < bytes.len() && bytes.get(end) != Some(&b',') {
            return false; // Rest nach der Zahl
        }
        element_count += 1;
        if bytes.get(end) == Some(&b',') {
            p = end + 1;
        } else {
            p = end;
            break;
        }
    }
    if element_count != array_len as usize {
        return false;
    }
    if p > 0 && bytes.get(p - 1) == Some(&b',') {
        return false; // abschliessendes Komma
    }
    // Bereich je Zieltyp pruefen, bevor geschrieben wird.
    for i in 0..array_len as usize {
        let Some(temp) = temps.get(i) else {
            return false;
        };
        match v.ty {
            VarType::U8 => {
                if *temp > u8::MAX as u32 {
                    return false;
                }
            }
            VarType::I8 => {
                let sv = *temp as i32;
                if sv < i8::MIN as i32 || sv > i8::MAX as i32 {
                    return false;
                }
            }
            VarType::U16 => {
                if *temp > u16::MAX as u32 {
                    return false;
                }
            }
            VarType::I16 => {
                let sv = *temp as i32;
                if sv < i16::MIN as i32 || sv > i16::MAX as i32 {
                    return false;
                }
            }
            VarType::U32 | VarType::I32 => {}
        }
    }
    let size = type_size(v.ty);
    if dst.len() < (array_len as usize) * size {
        return false;
    }
    for (slot, temp) in dst
        .chunks_exact_mut(size)
        .zip(&temps)
        .take(array_len as usize)
    {
        write_scalar(slot, v.ty, *temp);
    }
    true
}

/// C: src/main/cli/cli.c:5620 (`cliSet`, MODE_STRING).
/// `WRITEONCE` (1) erlaubt nur Schreiben bei leerem oder
/// gleichem Inhalt; `-` loescht den String. Bei zu langer
/// Eingabe wird der C-Fehlertext sofort gedruckt, danach
/// meldet der Aufrufer noch `INVALID VALUE`.
fn set_string(
    dst: &mut [u8],
    value_str: &str,
    min: u8,
    max: u8,
    flags: u8,
    out: &mut dyn Out,
) -> bool {
    let val_ptr = value_str; // Leerzeichen am Anfang hat `cmd_set` schon entfernt
    let len = val_ptr.len();
    let current_len = dst.iter().position(|&b| b == 0).unwrap_or(dst.len());
    let same = current_len >= len && dst.get(..len) == Some(val_ptr.as_bytes());
    let updatable = (flags & 1) == 0 || current_len == 0 || same;
    if updatable && len > 0 && len <= max as usize {
        // C: memset(ptr, 0, max)
        for i in 0..max as usize {
            if let Some(slot) = dst.get_mut(i) {
                *slot = 0;
            }
        }
        // C: `len >= min && strncmp(valPtr, emptyName, len)` mit
        // emptyName "-": nur ein einzelnes "-" wird nicht kopiert.
        if len >= min as usize && !(len == 1 && val_ptr == "-") {
            if let (Some(field), Some(src)) = (dst.get_mut(..len), val_ptr.as_bytes().get(..len)) {
                field.copy_from_slice(src);
            }
        }
        true
    } else {
        // C: "STRING MUST BE 1-%d CHARACTERS OR '-' FOR EMPTY", max
        print(out, "###ERROR IN ");
        print(out, "set");
        print(out, ": STRING MUST BE 1-");
        put_decimal(out, max as i64);
        print(out, " CHARACTERS OR '-' FOR EMPTY###");
        print_linefeed(out);
        false
    }
}

fn skip_ws(bytes: &[u8], mut idx: usize) -> usize {
    while matches!(
        bytes.get(idx),
        Some(&b' ') | Some(&b'\t') | Some(&b'\n') | Some(&0x0b) | Some(&0x0c) | Some(&b'\r')
    ) {
        idx += 1;
    }
    idx
}

/// Gemeinsamer Teil von `atoi`, `strtol` und `strtoul`: Leerraum, Vorzeichen,
/// Ziffern. Ergebnis: Ende der Zahl, negativ, Betrag (sättigt).
/// `None`, wenn keine Ziffer da ist.
fn scan_number(bytes: &[u8], start: usize) -> Option<(usize, bool, u64)> {
    let mut idx = skip_ws(bytes, start);
    let negative = bytes.get(idx) == Some(&b'-');
    if negative || bytes.get(idx) == Some(&b'+') {
        idx += 1;
    }
    let first_digit = idx;
    let mut magnitude = 0u64;
    while let Some(b @ b'0'..=b'9') = bytes.get(idx) {
        magnitude = magnitude
            .saturating_mul(10)
            .saturating_add((b - b'0') as u64);
        idx += 1;
    }
    (idx > first_digit).then_some((idx, negative, magnitude))
}

/// C: `strtol` auf dem STM32 (`long` hat 32 Bit): sättigt auf den Bereich
/// von `i32`. `atoi` verhält sich in newlib gleich.
fn strtol(bytes: &[u8], start: usize) -> Option<(usize, i32)> {
    let (end, negative, magnitude) = scan_number(bytes, start)?;
    let magnitude = magnitude.min(1 << 31) as i64;
    let value = if negative { -magnitude } else { magnitude };
    Some((end, value.min(i32::MAX as i64) as i32))
}

/// C: `strtoul` auf dem STM32 (`unsigned long` hat 32 Bit): sättigt auf
/// `u32::MAX`, ein Minus davor negiert modulo 2^32.
fn strtoul(bytes: &[u8], start: usize) -> Option<(usize, u32)> {
    let (end, negative, magnitude) = scan_number(bytes, start)?;
    let value = match u32::try_from(magnitude) {
        Ok(m) if negative => m.wrapping_neg(),
        Ok(m) => m,
        Err(_) => u32::MAX,
    };
    Some((end, value))
}
