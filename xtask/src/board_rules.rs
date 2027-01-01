// SPDX-License-Identifier: GPL-3.0-or-later

use crate::config_h::Defines;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub type Groups = BTreeMap<u16, Vec<u8>>;

fn read_toml(path: &Path) -> Result<toml::Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn decode_hex(hex: &str, context: &str) -> Result<Vec<u8>, String> {
    let bytes = hex.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(format!("{context}: ungerade Hex-Länge {hex:?}"));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let hi = char::from(bytes[i])
            .to_digit(16)
            .ok_or_else(|| format!("{context}: ungültiges Hex-Zeichen {hex:?}"))?;
        let lo = char::from(bytes[i + 1])
            .to_digit(16)
            .ok_or_else(|| format!("{context}: ungültiges Hex-Zeichen {hex:?}"))?;
        out.push((hi * 16 + lo) as u8);
        i += 2;
    }
    Ok(out)
}

fn get_str(value: &toml::Value, key: &str, context: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(toml::Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("{context}: Feld {key} fehlt oder ist kein String"))
}

fn get_int(value: &toml::Value, key: &str, context: &str) -> Result<i64, String> {
    value
        .get(key)
        .and_then(toml::Value::as_integer)
        .ok_or_else(|| format!("{context}: Feld {key} fehlt oder ist keine Zahl"))
}

fn get_at(value: &toml::Value, name: &str) -> Result<(u16, usize), String> {
    let arr = value
        .get("at")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| format!("Makro {name}: Feld at fehlt"))?;
    if arr.len() != 2 {
        return Err(format!(
            "Makro {name}: at hat {len} Einträge",
            len = arr.len()
        ));
    }
    let pgn = arr
        .first()
        .and_then(toml::Value::as_integer)
        .ok_or_else(|| format!("Makro {name}: at[0] ist keine Zahl"))?;
    let offset = arr
        .get(1)
        .and_then(toml::Value::as_integer)
        .ok_or_else(|| format!("Makro {name}: at[1] ist keine Zahl"))?;
    if pgn < 0 || pgn > u16::MAX as i64 || offset < 0 {
        return Err(format!("Makro {name}: at = [{pgn}, {offset}] ungültig"));
    }
    Ok((pgn as u16, offset as usize))
}

fn write_bytes(
    groups: &mut Groups,
    pgn: u16,
    offset: usize,
    bytes: &[u8],
    macro_name: &str,
    raw: &str,
) -> Result<(), String> {
    let group = groups
        .get_mut(&pgn)
        .ok_or_else(|| format!("Makro {macro_name}: Gruppe {pgn} nicht vorhanden"))?;
    if offset + bytes.len() > group.len() {
        return Err(format!(
            "Makro {macro_name}: Offset {offset} + {n} Bytes übersteigt Gruppe {pgn} ({len} Bytes)",
            n = bytes.len(),
            len = group.len()
        ));
    }
    for (j, byte) in bytes.iter().enumerate() {
        let cell = group
            .get_mut(offset + j)
            .ok_or_else(|| format!("Makro {macro_name}: Gruppe {pgn} zu kurz"))?;
        *cell = *byte;
    }
    let _ = raw;
    Ok(())
}

fn write_byte(
    groups: &mut Groups,
    pgn: u16,
    offset: usize,
    byte: u8,
    macro_name: &str,
    raw: &str,
) -> Result<(), String> {
    write_bytes(groups, pgn, offset, &[byte], macro_name, raw)
}

pub fn base_groups(root: &Path) -> Result<Groups, String> {
    let pg_dir = root.join("spec/contracts/pg");
    let entries = fs::read_dir(&pg_dir).map_err(|e| format!("{}: {e}", pg_dir.display()))?;
    let mut infos: Vec<(u16, String, usize, Option<Vec<u8>>)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", pg_dir.display()))?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.ends_with(".toml") || !name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        let value = read_toml(&path)?;
        let pgn = get_int(&value, "pgn", &format!("{}", path.display()))? as u16;
        let reset = get_str(&value, "reset", &format!("{}", path.display()))?;
        let total_size = get_int(&value, "total_size", &format!("{}", path.display()))? as usize;
        let reset_bytes = match value.get("reset_bytes") {
            Some(v) => Some(decode_hex(
                v.as_str()
                    .ok_or_else(|| format!("{}: reset_bytes ist kein String", path.display()))?,
                &format!("{}", path.display()),
            )?),
            None => None,
        };
        infos.push((pgn, reset, total_size, reset_bytes));
    }
    infos.sort_by_key(|(pgn, _, _, _)| *pgn);

    let base_value = read_toml(&root.join("spec/contracts/defaults/base.toml"))?;
    let base_arr = base_value
        .get("group")
        .and_then(toml::Value::as_array)
        .ok_or("base.toml: Feld group fehlt")?;
    let mut base_map: BTreeMap<u16, Vec<u8>> = BTreeMap::new();
    for item in base_arr {
        let pgn = get_int(item, "pgn", "base.toml")? as u16;
        let bytes = decode_hex(
            get_str(item, "bytes", "base.toml")?.as_str(),
            &format!("base.toml PGN {pgn}"),
        )?;
        if base_map.insert(pgn, bytes).is_some() {
            return Err(format!("base.toml: PGN {pgn} doppelt"));
        }
    }

    let mut groups: Groups = BTreeMap::new();
    for (pgn, reset, total_size, reset_bytes) in infos {
        let bytes = match reset.as_str() {
            "template" => {
                let bytes = reset_bytes.ok_or_else(|| format!("PGN {pgn}: reset_bytes fehlt"))?;
                if bytes.len() != total_size {
                    return Err(format!(
                        "PGN {pgn}: reset_bytes hat {n} Bytes, total_size ist {total_size}",
                        n = bytes.len()
                    ));
                }
                bytes
            }
            "zero" => vec![0; total_size],
            "function" => {
                let bytes = base_map
                    .get(&pgn)
                    .ok_or_else(|| format!("PGN {pgn}: fehlt in base.toml"))?
                    .clone();
                if bytes.len() != total_size {
                    return Err(format!(
                        "PGN {pgn}: base.toml hat {n} Bytes, total_size ist {total_size}",
                        n = bytes.len()
                    ));
                }
                bytes
            }
            _ => return Err(format!("PGN {pgn}: unbekannter reset {reset:?}")),
        };
        groups.insert(pgn, bytes);
    }
    for pgn in base_map.keys() {
        if !groups.contains_key(pgn) {
            return Err(format!("base.toml: PGN {pgn} ohne pg-Vertrag"));
        }
    }
    Ok(groups)
}

fn parse_number(name: &str, raw: &str) -> Result<i64, String> {
    let mut text = raw.trim();
    if text.ends_with('u') || text.ends_with('U') {
        text = &text[..text.len() - 1];
    }
    if text.is_empty() {
        return Err(format!("Makro {name}: Wert {raw:?} ist leer"));
    }
    let (negative, rest) = match text.strip_prefix('-') {
        Some(r) => (true, r),
        _ => match text.strip_prefix('+') {
            Some(r) => (false, r),
            _ => (false, text),
        },
    };
    if rest.is_empty() {
        return Err(format!("Makro {name}: Wert {raw:?} ungültig"));
    }
    let value = if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        if hex.is_empty() {
            return Err(format!("Makro {name}: Wert {raw:?} ungültig"));
        }
        i64::from_str_radix(hex, 16)
    } else {
        rest.parse::<i64>()
    }
    .map_err(|_| format!("Makro {name}: Wert {raw:?} ist keine Zahl"))?;
    Ok(if negative { -value } else { value })
}

fn parse_u8_value(name: &str, raw: &str) -> Result<u8, String> {
    if raw.trim().is_empty() {
        return Ok(1);
    }
    let value = parse_number(name, raw)?;
    u8::try_from(value).map_err(|_| format!("Makro {name}: Wert {raw:?} passt nicht in u8"))
}

fn parse_i8_value(name: &str, raw: &str) -> Result<i8, String> {
    if raw.trim().is_empty() {
        return Ok(1);
    }
    let value = parse_number(name, raw)?;
    i8::try_from(value).map_err(|_| format!("Makro {name}: Wert {raw:?} passt nicht in i8"))
}

fn parse_pin(name: &str, raw: &str) -> Result<u8, String> {
    let text = raw.trim();
    if text == "NONE" {
        return Ok(0);
    }
    let bytes = text.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'P' || !bytes[1].is_ascii_uppercase() {
        return Err(format!("Makro {name}: Wert {raw:?} ist kein Pin"));
    }
    let port = (bytes[1] - b'A') as usize;
    let digits = &text[2..];
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("Makro {name}: Wert {raw:?} ist kein Pin"));
    }
    let nr = digits
        .parse::<usize>()
        .map_err(|_| format!("Makro {name}: Wert {raw:?} ist kein Pin"))?;
    if nr > 15 || (port + 1) << 4 > 255 {
        return Err(format!("Makro {name}: Wert {raw:?} ist kein Pin"));
    }
    Ok((((port + 1) << 4) | nr) as u8)
}

fn parse_indexed(name: &str, raw: &str, prefix: &str) -> Result<u8, String> {
    let text = raw.trim();
    let digits = text
        .strip_prefix(prefix)
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
        .ok_or_else(|| format!("Makro {name}: Wert {raw:?} unbekannt"))?;
    let value = digits
        .parse::<usize>()
        .map_err(|_| format!("Makro {name}: Wert {raw:?} unbekannt"))?;
    u8::try_from(value).map_err(|_| format!("Makro {name}: Wert {raw:?} passt nicht in u8"))
}

fn parse_port(name: &str, raw: &str) -> Result<i8, String> {
    let text = raw
        .trim()
        .strip_prefix("SERIAL_PORT_")
        .unwrap_or(raw.trim());
    match text {
        "NONE" => Ok(-1),
        "USB_VCP" => Ok(20),
        "SOFTSERIAL1" => Ok(30),
        "SOFTSERIAL2" => Ok(31),
        _ => {
            let (prefix, digits) = match text.strip_prefix("UART") {
                Some(d) => ("UART", d),
                _ => match text.strip_prefix("USART") {
                    Some(d) => ("USART", d),
                    _ => return Err(format!("Makro {name}: Wert {raw:?} unbekannt")),
                },
            };
            let _ = prefix;
            if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
                return Err(format!("Makro {name}: Wert {raw:?} unbekannt"));
            }
            let n = digits
                .parse::<i64>()
                .map_err(|_| format!("Makro {name}: Wert {raw:?} unbekannt"))?;
            let value = 50 + n;
            i8::try_from(value).map_err(|_| format!("Makro {name}: Wert {raw:?} passt nicht in i8"))
        }
    }
}

fn apply_macro(groups: &mut Groups, entry: &toml::Value, d: &Defines) -> Result<(), String> {
    let name = get_str(entry, "name", "Makro")?;
    let kind = get_str(entry, "kind", &format!("Makro {name}"))?;
    if !d.has(&name) {
        return Ok(());
    }
    let raw = match d.get(&name) {
        Some(v) => v.to_owned(),
        None => return Ok(()),
    };
    let (pgn, offset) = get_at(entry, &name)?;
    let mut main_bytes: Option<Vec<u8>> = None;

    match kind.as_str() {
        "pin" => {
            let byte = parse_pin(&name, &raw)?;
            main_bytes = Some(vec![byte]);
            write_byte(groups, pgn, offset, byte, &name, &raw)?;
        }
        "u8" => {
            let byte = parse_u8_value(&name, &raw)?;
            main_bytes = Some(vec![byte]);
            write_byte(groups, pgn, offset, byte, &name, &raw)?;
        }
        "i8" => {
            let value = parse_i8_value(&name, &raw)?;
            main_bytes = Some(vec![value as u8]);
            write_byte(groups, pgn, offset, value as u8, &name, &raw)?;
        }
        "u16" => {
            let value = parse_number(&name, &raw)?;
            let value = u16::try_from(value)
                .map_err(|_| format!("Makro {name}: Wert {raw:?} passt nicht in u16"))?;
            let bytes = value.to_le_bytes();
            main_bytes = Some(bytes.to_vec());
            write_bytes(groups, pgn, offset, &bytes, &name, &raw)?;
        }
        "i16" => {
            let value = parse_number(&name, &raw)?;
            let value = i16::try_from(value)
                .map_err(|_| format!("Makro {name}: Wert {raw:?} passt nicht in i16"))?;
            let bytes = value.to_le_bytes();
            main_bytes = Some(bytes.to_vec());
            write_bytes(groups, pgn, offset, &bytes, &name, &raw)?;
        }
        "i32" => {
            let value = parse_number(&name, &raw)?;
            let value = i32::try_from(value)
                .map_err(|_| format!("Makro {name}: Wert {raw:?} passt nicht in i32"))?;
            let bytes = value.to_le_bytes();
            main_bytes = Some(bytes.to_vec());
            write_bytes(groups, pgn, offset, &bytes, &name, &raw)?;
        }
        "flag" => {
            let value = get_int(entry, "value", &format!("Makro {name}"))?;
            let byte = u8::try_from(value)
                .map_err(|_| format!("Makro {name}: value {value} passt nicht in u8"))?;
            main_bytes = Some(vec![byte]);
            write_byte(groups, pgn, offset, byte, &name, &raw)?;
        }
        "or" => {
            let value = get_int(entry, "value", &format!("Makro {name}"))?;
            let byte = u8::try_from(value)
                .map_err(|_| format!("Makro {name}: value {value} passt nicht in u8"))?;
            let group = groups
                .get_mut(&pgn)
                .ok_or_else(|| format!("Makro {name}: Gruppe {pgn} nicht vorhanden"))?;
            let cell = group
                .get_mut(offset)
                .ok_or_else(|| format!("Makro {name}: Gruppe {pgn} zu kurz"))?;
            *cell |= byte;
        }
        "flagval" => {
            let trimmed = raw.trim();
            let byte = match trimmed {
                "" | "true" => 1,
                "false" => 0,
                _ => {
                    let value = parse_number(&name, &raw)?;
                    u8::try_from(value)
                        .map_err(|_| format!("Makro {name}: Wert {raw:?} passt nicht in u8"))?
                }
            };
            main_bytes = Some(vec![byte]);
            write_byte(groups, pgn, offset, byte, &name, &raw)?;
        }
        "spi" => {
            let byte = parse_indexed(&name, &raw, "SPI")?;
            main_bytes = Some(vec![byte]);
            write_byte(groups, pgn, offset, byte, &name, &raw)?;
        }
        "adc" => {
            let byte = parse_indexed(&name, &raw, "ADC")?;
            main_bytes = Some(vec![byte]);
            write_byte(groups, pgn, offset, byte, &name, &raw)?;
        }
        "i2c" => {
            let byte = parse_indexed(&name, &raw, "I2CDEV_")?;
            main_bytes = Some(vec![byte]);
            write_byte(groups, pgn, offset, byte, &name, &raw)?;
        }
        "enum" => {
            let values = entry
                .get("values")
                .and_then(toml::Value::as_table)
                .ok_or_else(|| format!("Makro {name}: Feld values fehlt"))?;
            let value = values
                .get(raw.trim())
                .and_then(toml::Value::as_integer)
                .ok_or_else(|| format!("Makro {name}: Wert {raw:?} unbekannt"))?;
            let byte = u8::try_from(value)
                .map_err(|_| format!("Makro {name}: Wert {raw:?} passt nicht in u8"))?;
            main_bytes = Some(vec![byte]);
            write_byte(groups, pgn, offset, byte, &name, &raw)?;
        }
        "port" => {
            let value = parse_port(&name, &raw)?;
            main_bytes = Some(vec![value as u8]);
            write_byte(groups, pgn, offset, value as u8, &name, &raw)?;
        }
        "str" => {
            let len = get_int(entry, "len", &format!("Makro {name}"))?;
            if len <= 0 {
                return Err(format!("Makro {name}: len {len} ungültig"));
            }
            let len = len as usize;
            let text = raw.trim();
            let text = if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
                &text[1..text.len() - 1]
            } else {
                text
            };
            let take = text.len().min(len - 1);
            let mut bytes: Vec<u8> = Vec::with_capacity(len);
            for i in 0..take {
                bytes.push(text.as_bytes().get(i).copied().unwrap_or(0));
            }
            while bytes.len() < len {
                bytes.push(0);
            }
            main_bytes = Some(bytes.clone());
            write_bytes(groups, pgn, offset, &bytes, &name, &raw)?;
        }
        _ => {
            return Err(format!(
                "Makro {name}: unbekannte Art {kind:?} (Wert {raw:?})"
            ))
        }
    }

    if let Some(also) = entry.get("also").and_then(toml::Value::as_array) {
        for item in also {
            let arr = item
                .as_array()
                .ok_or_else(|| format!("Makro {name}: also-Eintrag ist kein Array"))?;
            if arr.len() != 3 {
                return Err(format!(
                    "Makro {name}: also-Eintrag hat {n} Einträge",
                    n = arr.len()
                ));
            }
            let p = arr
                .first()
                .and_then(toml::Value::as_integer)
                .ok_or_else(|| format!("Makro {name}: also-PGN ungültig"))?;
            let o = arr
                .get(1)
                .and_then(toml::Value::as_integer)
                .ok_or_else(|| format!("Makro {name}: also-Offset ungültig"))?;
            let v = arr
                .get(2)
                .and_then(toml::Value::as_integer)
                .ok_or_else(|| format!("Makro {name}: also-Wert ungültig"))?;
            if p < 0 || p > u16::MAX as i64 || o < 0 {
                return Err(format!("Makro {name}: also = [{p}, {o}, {v}] ungültig"));
            }
            let byte = u8::try_from(v)
                .map_err(|_| format!("Makro {name}: also-Wert {v} passt nicht in u8"))?;
            write_byte(groups, p as u16, o as usize, byte, &name, &raw)?;
        }
    }
    if let Some(copy) = entry.get("copy").and_then(toml::Value::as_array) {
        let bytes = main_bytes
            .as_ref()
            .ok_or_else(|| format!("Makro {name}: copy ohne Hauptwert"))?;
        for item in copy {
            let arr = item
                .as_array()
                .ok_or_else(|| format!("Makro {name}: copy-Eintrag ist kein Array"))?;
            if arr.len() != 2 {
                return Err(format!(
                    "Makro {name}: copy-Eintrag hat {n} Einträge",
                    n = arr.len()
                ));
            }
            let p = arr
                .first()
                .and_then(toml::Value::as_integer)
                .ok_or_else(|| format!("Makro {name}: copy-PGN ungültig"))?;
            let o = arr
                .get(1)
                .and_then(toml::Value::as_integer)
                .ok_or_else(|| format!("Makro {name}: copy-Offset ungültig"))?;
            if p < 0 || p > u16::MAX as i64 || o < 0 {
                return Err(format!("Makro {name}: copy = [{p}, {o}] ungültig"));
            }
            write_bytes(groups, p as u16, o as usize, bytes, &name, &raw)?;
        }
    }
    Ok(())
}

fn resolve_pin_token(token: &str, d: &Defines) -> Result<u8, String> {
    let mut current = token.to_owned();
    for _ in 0..8 {
        if current == "NONE" || (current.len() >= 3 && current.starts_with('P')) {
            return parse_pin("TIMER_PIN_MAPPING", &current)
                .map_err(|_| format!("TIMER_PIN_MAPPING: Pin {token:?} unbekannt"));
        }
        match d.get(&current) {
            Some(next) if next != current => current = next.to_owned(),
            _ => return Err(format!("TIMER_PIN_MAPPING: Pin {token:?} unbekannt")),
        }
    }
    Err(format!(
        "TIMER_PIN_MAPPING: Pin {token:?} löst sich nicht auf"
    ))
}

fn apply_timer_pin_mapping(groups: &mut Groups, d: &Defines) -> Result<(), String> {
    let text = match d.get("TIMER_PIN_MAPPING") {
        Some(t) => t.to_owned(),
        None => return Ok(()),
    };
    let mut rest = &text[..];
    while let Some(start) = rest.find("TIMER_PIN_MAP(") {
        let after = &rest[start + "TIMER_PIN_MAP(".len()..];
        let end = after
            .find(')')
            .ok_or_else(|| format!("TIMER_PIN_MAPPING: Klammer nicht geschlossen in {text:?}"))?;
        let args: Vec<&str> = after[..end].split(',').collect();
        if args.len() != 4 {
            return Err(format!(
                "TIMER_PIN_MAPPING: TIMER_PIN_MAP hat {n} Argumente",
                n = args.len()
            ));
        }
        let index = parse_number("TIMER_PIN_MAPPING", args.first().copied().unwrap_or(""))?;
        let pin = resolve_pin_token(args.get(1).copied().unwrap_or("").trim(), d)?;
        let occurrence = parse_number("TIMER_PIN_MAPPING", args.get(2).copied().unwrap_or(""))?;
        let dma = parse_number("TIMER_PIN_MAPPING", args.get(3).copied().unwrap_or(""))?;
        let occurrence = u8::try_from(occurrence)
            .map_err(|_| format!("TIMER_PIN_MAPPING: occurrence {occurrence} passt nicht in u8"))?;
        let dma = i8::try_from(dma)
            .map_err(|_| format!("TIMER_PIN_MAPPING: dma {dma} passt nicht in i8"))?;
        let base = index
            .checked_mul(3)
            .ok_or_else(|| format!("TIMER_PIN_MAPPING: Index {index} ungültig"))?;
        if index < 0 {
            return Err(format!("TIMER_PIN_MAPPING: Index {index} ungültig"));
        }
        write_byte(groups, 534, base as usize, pin, "TIMER_PIN_MAPPING", "")?;
        write_byte(
            groups,
            534,
            (base + 1) as usize,
            occurrence,
            "TIMER_PIN_MAPPING",
            "",
        )?;
        write_byte(
            groups,
            534,
            (base + 2) as usize,
            dma as u8,
            "TIMER_PIN_MAPPING",
            "",
        )?;
        rest = &after[end + 1..];
    }
    Ok(())
}

fn write_i16_at(
    groups: &mut Groups,
    pgn: u16,
    offset: usize,
    value: i16,
    macro_name: &str,
) -> Result<(), String> {
    write_bytes(groups, pgn, offset, &value.to_le_bytes(), macro_name, "")
}

fn angle_value(d: &Defines, name: &str) -> Result<i16, String> {
    match d.get(name) {
        Some(raw) => {
            let value = parse_number(name, raw)?;
            let rounded = value.div_euclid(10) * 10;
            i16::try_from(rounded).map_err(|_| format!("{name}: Wert {raw:?} passt nicht in i16"))
        }
        None => Ok(0),
    }
}

fn apply_gyro(groups: &mut Groups, d: &Defines) -> Result<(), String> {
    if !d.has("GYRO_1_SPI_INSTANCE") {
        return Ok(());
    }
    let has_angles =
        d.has("GYRO_1_ALIGN_ROLL") || d.has("GYRO_1_ALIGN_PITCH") || d.has("GYRO_1_ALIGN_YAW");
    if has_angles {
        let roll = angle_value(d, "GYRO_1_ALIGN_ROLL")?;
        let pitch = angle_value(d, "GYRO_1_ALIGN_PITCH")?;
        let yaw = angle_value(d, "GYRO_1_ALIGN_YAW")?;
        write_byte(groups, 540, 7, 9, "GYRO_1_ALIGN", "")?;
        write_i16_at(groups, 540, 8, roll, "GYRO_1_ALIGN")?;
        write_i16_at(groups, 540, 10, pitch, "GYRO_1_ALIGN")?;
        write_i16_at(groups, 540, 12, yaw, "GYRO_1_ALIGN")?;
        return Ok(());
    }
    let align = d
        .get("GYRO_1_ALIGN")
        .map(|v| v.trim().to_owned())
        .unwrap_or_else(|| "CW0_DEG".to_owned());
    let value = match align.as_str() {
        "ALIGN_DEFAULT" => 0,
        "CW0_DEG" => 1,
        "CW90_DEG" => 2,
        "CW180_DEG" => 3,
        "CW270_DEG" => 4,
        "CW0_DEG_FLIP" => 5,
        "CW90_DEG_FLIP" => 6,
        "CW180_DEG_FLIP" => 7,
        "CW270_DEG_FLIP" => 8,
        "ALIGN_CUSTOM" => 9,
        _ => return Err(format!("GYRO_1_ALIGN: Wert {align:?} unbekannt")),
    };
    write_byte(groups, 540, 7, value, "GYRO_1_ALIGN", &align)?;
    if value == 0 {
        write_i16_at(groups, 540, 8, 0, "GYRO_1_ALIGN")?;
        write_i16_at(groups, 540, 10, 0, "GYRO_1_ALIGN")?;
        write_i16_at(groups, 540, 12, 0, "GYRO_1_ALIGN")?;
        return Ok(());
    }
    let n = (value - 1) as i32;
    let roll = 0i16;
    let pitch = if n & 4 != 0 { 1800 } else { 0 };
    let yaw = ((n & 3) * 900) as i16;
    write_i16_at(groups, 540, 8, roll, "GYRO_1_ALIGN")?;
    write_i16_at(groups, 540, 10, pitch, "GYRO_1_ALIGN")?;
    write_i16_at(groups, 540, 12, yaw, "GYRO_1_ALIGN")?;
    Ok(())
}

fn apply_barometer(groups: &mut Groups, d: &Defines) -> Result<(), String> {
    // C: `DEFAULT_BARO_DEVICE` (sensors/barometer.c:67), ohne Makro BARO_DEFAULT; Werte aus `baroSensor_e`
    let hardware = match d.get("DEFAULT_BARO_DEVICE") {
        None | Some("BARO_DEFAULT") => 0,
        Some("BARO_NONE") => 1,
        Some("BARO_MS5611") => 3,
        Some("BARO_BMP280") => 4,
        Some("BARO_QMP6988") => 6,
        Some("BARO_BMP388") => 7,
        Some("BARO_DPS310") => 8,
        Some(other) => return Err(format!("DEFAULT_BARO_DEVICE: {other} unbekannt")),
    };
    for device in ["DPS310", "BMP388", "BMP280", "MS5611", "QMP6988"] {
        let spi_name = format!("USE_BARO_SPI_{device}");
        let base_name = format!("USE_BARO_{device}");
        let is_spi = d.has(&spi_name);
        let is_i2c = d.has(&base_name) || (device == "DPS310" && d.has("USE_BARO_SPA06_003"));
        if !is_spi && !is_i2c {
            continue;
        }
        if is_spi {
            let spi = match d.get("BARO_SPI_INSTANCE") {
                Some(raw) => parse_indexed("BARO_SPI_INSTANCE", raw, "SPI")?,
                None => return Err("BARO_SPI_INSTANCE fehlt (Barometer über SPI)".to_owned()),
            };
            let pin = match d.get("BARO_CS_PIN") {
                Some(raw) => parse_pin("BARO_CS_PIN", raw)?,
                None => return Err("BARO_CS_PIN fehlt (Barometer über SPI)".to_owned()),
            };
            write_bytes(groups, 38, 0, &[2, spi, pin, 0, 0, hardware], &spi_name, "")?;
        } else {
            let i2c = match d.get("BARO_I2C_INSTANCE") {
                Some(raw) => parse_indexed("BARO_I2C_INSTANCE", raw, "I2CDEV_")?,
                None => 0,
            };
            let address = match d.get("DEFAULT_BARO_I2C_ADDRESS") {
                Some(raw) => {
                    let value = parse_number("DEFAULT_BARO_I2C_ADDRESS", raw)?;
                    u8::try_from(value).map_err(|_| {
                        format!("DEFAULT_BARO_I2C_ADDRESS: Wert {raw:?} passt nicht in u8")
                    })?
                }
                None => 0,
            };
            write_bytes(
                groups,
                38,
                0,
                &[1, 0, 0, i2c, address, hardware],
                &base_name,
                "",
            )?;
        }
        return Ok(());
    }
    Ok(())
}

fn apply_sdcard(groups: &mut Groups, d: &Defines) -> Result<(), String> {
    if !d.has("USE_SDCARD_SPI") && !d.has("SDCARD_SPI_INSTANCE") {
        return Ok(());
    }
    let spi = match d.get("SDCARD_SPI_INSTANCE") {
        Some(raw) => parse_indexed("SDCARD_SPI_INSTANCE", raw, "SPI")?,
        None => 0,
    };
    let pin = match d.get("SDCARD_SPI_CS_PIN") {
        Some(raw) => parse_pin("SDCARD_SPI_CS_PIN", raw)?,
        None => 0,
    };
    write_byte(groups, 511, 0, spi, "SDCARD_SPI_INSTANCE", "")?;
    write_byte(groups, 511, 2, pin, "SDCARD_SPI_CS_PIN", "")?;
    write_byte(
        groups,
        511,
        4,
        if spi != 0 && pin != 0 { 1 } else { 0 },
        "SDCARD_SPI_INSTANCE",
        "",
    )?;
    Ok(())
}

fn apply_msp(groups: &mut Groups, d: &Defines) -> Result<(), String> {
    let mut ports: Vec<i8> = Vec::new();
    for name in ["MSP_UART", "MSP_DISPLAYPORT_UART"] {
        if let Some(raw) = d.get(name) {
            let value = parse_port(name, raw)?;
            if value != -1 && value != 20 && !ports.contains(&value) {
                ports.push(value);
            }
        }
    }
    for (index, value) in ports.iter().enumerate() {
        write_byte(groups, 557, 2 + index, *value as u8, "MSP_UART", "")?;
    }
    Ok(())
}

pub fn board_groups(base: &Groups, table: &toml::Value, d: &Defines) -> Result<Groups, String> {
    let macros = table
        .get("macro")
        .and_then(toml::Value::as_array)
        .ok_or("board-macros.toml: Feld macro fehlt")?;
    let mut groups = base.clone();
    for entry in macros {
        apply_macro(&mut groups, entry, d)?;
    }
    apply_timer_pin_mapping(&mut groups, d)?;
    apply_gyro(&mut groups, d)?;
    apply_barometer(&mut groups, d)?;
    apply_sdcard(&mut groups, d)?;
    apply_msp(&mut groups, d)?;
    Ok(groups)
}

/// Liest eine Board-`config.h` und wendet die Tabelle darauf an.
pub fn board_groups_for_config(
    base: &Groups,
    table: &toml::Value,
    config: &Path,
) -> Result<Groups, String> {
    let text = fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let d = Defines::parse(&text);
    board_groups(base, table, &d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_root() -> std::path::PathBuf {
        let mut dir = std::env::current_dir().unwrap();
        loop {
            if dir.join("spec/contracts/defaults/base.toml").exists()
                && dir
                    .join("spec/contracts/golden/board-defaults.toml")
                    .exists()
            {
                return dir;
            }
            dir = dir.parent().unwrap().to_path_buf();
        }
    }

    fn run_table(table: &str, defines: &str) -> Result<Groups, String> {
        let base = base_groups(&find_root()).unwrap();
        let table_text = if table.trim().is_empty() {
            "macro = []".to_owned()
        } else {
            table
                .replace("[[macro]] ", "[[macro]]\n")
                .replace(" kind = ", "\nkind = ")
                .replace(" at = ", "\nat = ")
                .replace(" value = ", "\nvalue = ")
                .replace(" also = ", "\nalso = ")
                .replace(" copy = ", "\ncopy = ")
                .replace(" values = ", "\nvalues = ")
                .replace(" len = ", "\nlen = ")
        };
        let table: toml::Value = toml::from_str(&table_text).unwrap();
        let d = Defines::parse(defines);
        board_groups(&base, &table, &d)
    }

    fn byte(groups: &Groups, pgn: u16, offset: usize) -> u8 {
        *groups.get(&pgn).unwrap().get(offset).unwrap()
    }

    fn bytes(groups: &Groups, pgn: u16) -> Vec<u8> {
        groups.get(&pgn).unwrap().clone()
    }

    #[test]
    fn board_rules_base_groups() {
        let groups = base_groups(&find_root()).unwrap();
        assert_eq!(groups.len(), 98);
        assert_eq!(byte(&groups, 6, 8), 0);
        assert_eq!(groups.get(&534).unwrap().len(), 63);
    }

    #[test]
    fn board_rules_pin_valid_and_invalid() {
        let table = r#"[[macro]] name = "MOTOR1_PIN" kind = "pin" at = [6, 8]"#;
        let groups = run_table(table, "#define MOTOR1_PIN PB3").unwrap();
        assert_eq!(byte(&groups, 6, 8), 0x23);
        let groups = run_table(table, "#define MOTOR1_PIN NONE").unwrap();
        assert_eq!(byte(&groups, 6, 8), 0);
        let err = run_table(table, "#define MOTOR1_PIN XX").unwrap_err();
        assert!(err.contains("MOTOR1_PIN") && err.contains("XX"), "{err}");
    }

    #[test]
    fn board_rules_u8_valid_and_invalid() {
        let table = r#"[[macro]] name = "SYSTEM_HSE_MHZ" kind = "u8" at = [18, 13]"#;
        assert_eq!(
            byte(
                &run_table(table, "#define SYSTEM_HSE_MHZ 24").unwrap(),
                18,
                13
            ),
            24
        );
        assert_eq!(
            byte(&run_table(table, "#define SYSTEM_HSE_MHZ").unwrap(), 18, 13),
            1
        );
        assert_eq!(
            byte(
                &run_table(table, "#define SYSTEM_HSE_MHZ 0x18").unwrap(),
                18,
                13
            ),
            24
        );
        assert_eq!(
            byte(
                &run_table(table, "#define SYSTEM_HSE_MHZ 24U").unwrap(),
                18,
                13
            ),
            24
        );
        let err = run_table(table, "#define SYSTEM_HSE_MHZ 999").unwrap_err();
        assert!(
            err.contains("SYSTEM_HSE_MHZ") && err.contains("999"),
            "{err}"
        );
        let err = run_table(table, "#define SYSTEM_HSE_MHZ abc").unwrap_err();
        assert!(
            err.contains("SYSTEM_HSE_MHZ") && err.contains("abc"),
            "{err}"
        );
    }

    #[test]
    fn board_rules_i8_valid_and_invalid() {
        let table = r#"[[macro]] name = "UART1_TX_DMA_OPT" kind = "i8" at = [543, 0]"#;
        assert_eq!(
            byte(
                &run_table(table, "#define UART1_TX_DMA_OPT -1").unwrap(),
                543,
                0
            ),
            0xff
        );
        assert_eq!(
            byte(
                &run_table(table, "#define UART1_TX_DMA_OPT").unwrap(),
                543,
                0
            ),
            1
        );
        assert_eq!(
            byte(
                &run_table(table, "#define UART1_TX_DMA_OPT 0x02").unwrap(),
                543,
                0
            ),
            2
        );
        let err = run_table(table, "#define UART1_TX_DMA_OPT 200").unwrap_err();
        assert!(
            err.contains("UART1_TX_DMA_OPT") && err.contains("200"),
            "{err}"
        );
    }

    #[test]
    fn board_rules_u16_valid_and_invalid() {
        let table = r#"[[macro]] name = "I2C1_CLOCKSPEED" kind = "u16" at = [518, 4]"#;
        let groups = run_table(table, "#define I2C1_CLOCKSPEED 10000").unwrap();
        assert_eq!(&bytes(&groups, 518)[4..6], &[0x10, 0x27]);
        let err = run_table(table, "#define I2C1_CLOCKSPEED -1").unwrap_err();
        assert!(err.contains("I2C1_CLOCKSPEED"), "{err}");
    }

    #[test]
    fn board_rules_i16_valid_and_invalid() {
        let table = r#"[[macro]] name = "DEFAULT_CURRENT_METER_SCALE" kind = "i16" at = [256, 0]"#;
        let groups = run_table(table, "#define DEFAULT_CURRENT_METER_SCALE -18500").unwrap();
        assert_eq!(&bytes(&groups, 256)[0..2], &(-18500i16).to_le_bytes());
        let err = run_table(table, "#define DEFAULT_CURRENT_METER_SCALE 40000").unwrap_err();
        assert!(err.contains("DEFAULT_CURRENT_METER_SCALE"), "{err}");
    }

    #[test]
    fn board_rules_i32_valid_and_invalid() {
        let table = r#"[[macro]] name = "DEFAULT_ALIGN_BOARD_YAW" kind = "i32" at = [2, 8]"#;
        let groups = run_table(table, "#define DEFAULT_ALIGN_BOARD_YAW -45").unwrap();
        assert_eq!(&bytes(&groups, 2)[8..12], &(-45i32).to_le_bytes());
        let err = run_table(table, "#define DEFAULT_ALIGN_BOARD_YAW 3000000000").unwrap_err();
        assert!(err.contains("DEFAULT_ALIGN_BOARD_YAW"), "{err}");
    }

    #[test]
    fn board_rules_flag_and_or() {
        let flag = r#"[[macro]] name = "BEEPER_INVERTED" kind = "flag" at = [503, 1] value = 1 also = [[503, 2, 0]]"#;
        let groups = run_table(flag, "#define BEEPER_INVERTED").unwrap();
        assert_eq!(byte(&groups, 503, 1), 1);
        assert_eq!(byte(&groups, 503, 2), 0);
        let base = base_groups(&find_root()).unwrap();
        let groups = run_table(flag, "").unwrap();
        assert_eq!(byte(&groups, 503, 1), byte(&base, 503, 1));

        let or_table = r#"[[macro]] name = "LED0_INVERTED" kind = "or" at = [505, 3] value = 1"#;
        let groups = run_table(or_table, "#define LED0_INVERTED").unwrap();
        assert_eq!(byte(&groups, 505, 3), 1);
        let or2 = r#"[[macro]] name = "LED1_INVERTED" kind = "or" at = [505, 3] value = 2"#;
        let groups = run_table(or2, "#define LED1_INVERTED").unwrap();
        assert_eq!(byte(&groups, 505, 3), 2);
    }

    #[test]
    fn board_rules_flagval() {
        let table = r#"[[macro]] name = "YAW_MOTORS_REVERSED" kind = "flagval" at = [20, 1]"#;
        assert_eq!(
            byte(
                &run_table(table, "#define YAW_MOTORS_REVERSED").unwrap(),
                20,
                1
            ),
            1
        );
        assert_eq!(
            byte(
                &run_table(table, "#define YAW_MOTORS_REVERSED false").unwrap(),
                20,
                1
            ),
            0
        );
        assert_eq!(
            byte(
                &run_table(table, "#define YAW_MOTORS_REVERSED true").unwrap(),
                20,
                1
            ),
            1
        );
        assert_eq!(
            byte(
                &run_table(table, "#define YAW_MOTORS_REVERSED 2").unwrap(),
                20,
                1
            ),
            2
        );
        let err = run_table(table, "#define YAW_MOTORS_REVERSED abc").unwrap_err();
        assert!(err.contains("YAW_MOTORS_REVERSED"), "{err}");
    }

    #[test]
    fn board_rules_spi_adc_i2c() {
        let spi = r#"[[macro]] name = "GYRO_1_SPI_INSTANCE" kind = "spi" at = [540, 2] also = [[540, 1, 2]]"#;
        let groups = run_table(spi, "#define GYRO_1_SPI_INSTANCE SPI3").unwrap();
        assert_eq!(byte(&groups, 540, 2), 3);
        assert_eq!(byte(&groups, 540, 1), 2);
        let err = run_table(spi, "#define GYRO_1_SPI_INSTANCE NULL").unwrap_err();
        assert!(
            err.contains("GYRO_1_SPI_INSTANCE") && err.contains("NULL"),
            "{err}"
        );

        let adc = r#"[[macro]] name = "ADC_INSTANCE" kind = "adc" at = [510, 12] copy = [[510, 2], [510, 5], [510, 8], [510, 11]]"#;
        let groups = run_table(adc, "#define ADC_INSTANCE ADC2").unwrap();
        assert_eq!(byte(&groups, 510, 12), 2);
        assert_eq!(byte(&groups, 510, 2), 2);
        assert_eq!(byte(&groups, 510, 5), 2);
        let err = run_table(adc, "#define ADC_INSTANCE ADC").unwrap_err();
        assert!(err.contains("ADC_INSTANCE"), "{err}");

        let i2c = r#"[[macro]] name = "MAG_I2C_INSTANCE" kind = "i2c" at = [40, 3] also = [[40, 1, 0], [40, 2, 1]]"#;
        let groups = run_table(i2c, "#define MAG_I2C_INSTANCE I2CDEV_3").unwrap();
        assert_eq!(byte(&groups, 40, 3), 3);
        assert_eq!(byte(&groups, 40, 1), 0);
        assert_eq!(byte(&groups, 40, 2), 1);
        let err = run_table(i2c, "#define MAG_I2C_INSTANCE I2CDEV_X").unwrap_err();
        assert!(err.contains("MAG_I2C_INSTANCE"), "{err}");
    }

    #[test]
    fn board_rules_enum_and_port() {
        let en = r#"[[macro]] name = "DEFAULT_VOLTAGE_METER_SOURCE" kind = "enum" at = [11, 3] values = { VOLTAGE_METER_NONE = 0, VOLTAGE_METER_ADC = 1, VOLTAGE_METER_ESC = 2 }"#;
        assert_eq!(
            byte(
                &run_table(en, "#define DEFAULT_VOLTAGE_METER_SOURCE VOLTAGE_METER_ESC").unwrap(),
                11,
                3
            ),
            2
        );
        let err = run_table(en, "#define DEFAULT_VOLTAGE_METER_SOURCE FOO").unwrap_err();
        assert!(
            err.contains("DEFAULT_VOLTAGE_METER_SOURCE") && err.contains("FOO"),
            "{err}"
        );

        let port = r#"[[macro]] name = "SERIALRX_UART" kind = "port" at = [24, 50]"#;
        assert_eq!(
            byte(
                &run_table(port, "#define SERIALRX_UART SERIAL_PORT_UART1").unwrap(),
                24,
                50
            ),
            51
        );
        assert_eq!(
            byte(
                &run_table(port, "#define SERIALRX_UART SERIAL_PORT_USART1").unwrap(),
                24,
                50
            ),
            51
        );
        assert_eq!(
            byte(
                &run_table(port, "#define SERIALRX_UART SERIAL_PORT_NONE").unwrap(),
                24,
                50
            ),
            0xff
        );
        assert_eq!(
            byte(
                &run_table(port, "#define SERIALRX_UART SERIAL_PORT_USB_VCP").unwrap(),
                24,
                50
            ),
            20
        );
        assert_eq!(
            byte(
                &run_table(port, "#define SERIALRX_UART SERIAL_PORT_SOFTSERIAL1").unwrap(),
                24,
                50
            ),
            30
        );
        let err = run_table(port, "#define SERIALRX_UART SERIAL_PORT_FOO").unwrap_err();
        assert!(
            err.contains("SERIALRX_UART") && err.contains("FOO"),
            "{err}"
        );
    }

    #[test]
    fn board_rules_str() {
        let table = r#"[[macro]] name = "BOARD_NAME" kind = "str" at = [538, 37] len = 21"#;
        let groups = run_table(table, "#define BOARD_NAME JHEF405PRO").unwrap();
        assert_eq!(
            &bytes(&groups, 538)[37..58],
            b"JHEF405PRO\0\0\0\0\0\0\0\0\0\0\0"
        );
        let groups = run_table(table, "#define BOARD_NAME AAAAAAAAAAAAAAAAAAAAAAAA").unwrap();
        assert_eq!(&bytes(&groups, 538)[37..57], b"AAAAAAAAAAAAAAAAAAAA");
        assert_eq!(byte(&groups, 538, 57), 0);

        let id = r#"[[macro]] name = "TARGET_BOARD_IDENTIFIER" kind = "str" at = [18, 7] len = 6"#;
        let groups = run_table(id, r#"#define TARGET_BOARD_IDENTIFIER "STF4""#).unwrap();
        assert_eq!(&bytes(&groups, 18)[7..13], b"STF4\0\0");
    }

    #[test]
    fn board_rules_later_entry_overwrites() {
        // Zweiter Eintrag schreibt auf denselben Offset und gewinnt.
        let table = r#"[[macro]] name = "MOTOR1_PIN" kind = "pin" at = [6, 8]
[[macro]] name = "SERVO1_PIN" kind = "pin" at = [6, 8]"#;
        let groups = run_table(table, "#define MOTOR1_PIN PB3\n#define SERVO1_PIN PA1").unwrap();
        assert_eq!(byte(&groups, 6, 8), 0x11);
        let groups = run_table(table, "#define MOTOR1_PIN PB3").unwrap();
        assert_eq!(byte(&groups, 6, 8), 0x23);
        // Absent macro changes nothing.
        let base = base_groups(&find_root()).unwrap();
        let groups = run_table(table, "").unwrap();
        assert_eq!(byte(&groups, 6, 8), byte(&base, 6, 8));
    }

    #[test]
    fn board_rules_timer_pin_mapping() {
        let table = "";
        let defines = "#define MOTOR1_PIN PB0\n#define TIMER_PIN_MAPPING \\\n    TIMER_PIN_MAP( 0, MOTOR1_PIN, 2,  0 ) \\\n    TIMER_PIN_MAP( 1, PA3 , 1, -1 )";
        let groups = run_table(table, defines).unwrap();
        assert_eq!(&bytes(&groups, 534)[0..6], &[0x20, 2, 0, 0x13, 1, 0xff]);
    }

    #[test]
    fn board_rules_gyro_alignment() {
        let table = "";
        let base = base_groups(&find_root()).unwrap();
        let groups = run_table(table, "#define GYRO_1_ALIGN CW90_DEG").unwrap();
        assert_eq!(byte(&groups, 540, 7), byte(&base, 540, 7));
        let groups = run_table(table, "#define GYRO_1_SPI_INSTANCE SPI1").unwrap();
        assert_eq!(byte(&groups, 540, 7), 1);
        assert_eq!(&bytes(&groups, 540)[8..14], &[0, 0, 0, 0, 0, 0]);
        let groups = run_table(
            table,
            "#define GYRO_1_SPI_INSTANCE SPI1\n#define GYRO_1_ALIGN CW90_DEG",
        )
        .unwrap();
        assert_eq!(byte(&groups, 540, 7), 2);
        assert_eq!(&bytes(&groups, 540)[12..14], &900i16.to_le_bytes());
        let groups = run_table(
            table,
            "#define GYRO_1_SPI_INSTANCE SPI1\n#define GYRO_1_ALIGN CW180_DEG_FLIP",
        )
        .unwrap();
        assert_eq!(byte(&groups, 540, 7), 7);
        assert_eq!(&bytes(&groups, 540)[10..12], &1800i16.to_le_bytes());
        assert_eq!(&bytes(&groups, 540)[12..14], &1800i16.to_le_bytes());
        let groups = run_table(
            table,
            "#define GYRO_1_SPI_INSTANCE SPI1\n#define GYRO_1_ALIGN ALIGN_DEFAULT",
        )
        .unwrap();
        assert_eq!(byte(&groups, 540, 7), 0);
        assert_eq!(&bytes(&groups, 540)[8..14], &[0, 0, 0, 0, 0, 0]);
        let groups = run_table(
            table,
            "#define GYRO_1_SPI_INSTANCE SPI1\n#define GYRO_1_ALIGN ALIGN_CUSTOM\n#define GYRO_1_ALIGN_YAW 450",
        )
        .unwrap();
        assert_eq!(byte(&groups, 540, 7), 9);
        assert_eq!(&bytes(&groups, 540)[12..14], &450i16.to_le_bytes());
        let groups = run_table(
            table,
            "#define GYRO_1_SPI_INSTANCE SPI1\n#define GYRO_1_ALIGN_YAW 459",
        )
        .unwrap();
        assert_eq!(byte(&groups, 540, 7), 9);
        assert_eq!(&bytes(&groups, 540)[12..14], &450i16.to_le_bytes());
        let groups = run_table(
            table,
            "#define GYRO_1_SPI_INSTANCE SPI1\n#define GYRO_1_ALIGN_PITCH 1800",
        )
        .unwrap();
        assert_eq!(byte(&groups, 540, 7), 9);
        assert_eq!(&bytes(&groups, 540)[10..12], &1800i16.to_le_bytes());
        assert_eq!(&bytes(&groups, 540)[12..14], &0i16.to_le_bytes());
        let err = run_table(
            table,
            "#define GYRO_1_SPI_INSTANCE SPI1\n#define GYRO_1_ALIGN FOO",
        )
        .unwrap_err();
        assert!(err.contains("GYRO_1_ALIGN") && err.contains("FOO"), "{err}");
    }

    #[test]
    fn board_rules_barometer() {
        let table = "";
        let base = base_groups(&find_root()).unwrap();
        let groups = run_table(table, "").unwrap();
        assert_eq!(bytes(&groups, 38), bytes(&base, 38));
        let groups = run_table(
            table,
            "#define USE_BARO_DPS310\n#define BARO_I2C_INSTANCE I2CDEV_1\n#define DEFAULT_BARO_I2C_ADDRESS 118",
        )
        .unwrap();
        assert_eq!(&bytes(&groups, 38)[0..6], &[1, 0, 0, 1, 118, 0]);
        let groups = run_table(
            table,
            "#define USE_BARO_SPI_BMP388\n#define BARO_SPI_INSTANCE SPI3\n#define BARO_CS_PIN PC4",
        )
        .unwrap();
        assert_eq!(&bytes(&groups, 38)[0..6], &[2, 3, 0x34, 0, 0, 0]);
        let groups = run_table(
            table,
            "#define USE_BARO_SPA06_003\n#define BARO_I2C_INSTANCE I2CDEV_2",
        )
        .unwrap();
        assert_eq!(&bytes(&groups, 38)[0..6], &[1, 0, 0, 2, 0, 0]);
        // BETAFPVF405: eingebaut, aber abgeschaltet
        let spi = "#define USE_BARO_SPI_DPS310\n#define BARO_SPI_INSTANCE SPI3\n#define BARO_CS_PIN PB3\n";
        for (device, hardware) in [("NONE", 1), ("DEFAULT", 0), ("BMP280", 4)] {
            let text = format!("{spi}#define DEFAULT_BARO_DEVICE BARO_{device}");
            let groups = run_table(table, &text).unwrap();
            assert_eq!(&bytes(&groups, 38)[0..6], &[2, 3, 0x23, 0, 0, hardware]);
        }
        assert!(run_table(table, &format!("{spi}#define DEFAULT_BARO_DEVICE BARO_X")).is_err());
        // Priority: DPS310 (I2C) before BMP388 (SPI).
        let groups = run_table(
            table,
            "#define USE_BARO_DPS310\n#define USE_BARO_SPI_BMP388\n#define BARO_SPI_INSTANCE SPI3\n#define BARO_CS_PIN PC4",
        )
        .unwrap();
        assert_eq!(&bytes(&groups, 38)[0..6], &[1, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn board_rules_sdcard() {
        let table = "";
        let groups = run_table(
            table,
            "#define USE_SDCARD_SPI\n#define SDCARD_SPI_INSTANCE SPI3\n#define SDCARD_SPI_CS_PIN PC9",
        )
        .unwrap();
        assert_eq!(byte(&groups, 511, 0), 3);
        assert_eq!(byte(&groups, 511, 2), 0x39);
        assert_eq!(byte(&groups, 511, 4), 1);
        let groups = run_table(table, "#define SDCARD_SPI_INSTANCE SPI2").unwrap();
        assert_eq!(byte(&groups, 511, 0), 2);
        assert_eq!(byte(&groups, 511, 2), 0);
        assert_eq!(byte(&groups, 511, 4), 0);
    }

    #[test]
    fn board_rules_msp_ports() {
        let table = "";
        let groups = run_table(
            table,
            "#define MSP_UART SERIAL_PORT_USART1\n#define MSP_DISPLAYPORT_UART SERIAL_PORT_UART3",
        )
        .unwrap();
        assert_eq!(byte(&groups, 557, 2), 51);
        assert_eq!(byte(&groups, 557, 3), 53);
        let groups = run_table(
            table,
            "#define MSP_UART SERIAL_PORT_USART1\n#define MSP_DISPLAYPORT_UART SERIAL_PORT_USART1",
        )
        .unwrap();
        assert_eq!(byte(&groups, 557, 2), 51);
        assert_eq!(byte(&groups, 557, 3), 0xff);
        let groups = run_table(
            table,
            "#define MSP_UART SERIAL_PORT_NONE\n#define MSP_DISPLAYPORT_UART SERIAL_PORT_USB_VCP",
        )
        .unwrap();
        assert_eq!(byte(&groups, 557, 2), 0xff);
    }

    #[test]
    fn board_rules_golden() {
        let root = find_root();
        let base = base_groups(&root).unwrap();
        let table = read_toml(&root.join("spec/contracts/defaults/board-macros.toml")).unwrap();
        let golden = read_toml(&root.join("spec/contracts/golden/board-defaults.toml")).unwrap();
        let boards = golden.get("board").and_then(toml::Value::as_array).unwrap();
        for board in boards {
            let name = board.get("name").and_then(toml::Value::as_str).unwrap();
            let config = board.get("config").and_then(toml::Value::as_str).unwrap();
            let text = fs::read_to_string(root.join(config)).unwrap();
            let d = Defines::parse(&text);
            let actual = board_groups(&base, &table, &d).unwrap();
            let expected_groups = board.get("groups").and_then(toml::Value::as_table).unwrap();
            for (pgn, actual_bytes) in &actual {
                let expected = match expected_groups.get(&pgn.to_string()) {
                    Some(v) => decode_hex(v.as_str().unwrap(), name).unwrap(),
                    None => base.get(pgn).unwrap().clone(),
                };
                if actual_bytes.len() != expected.len() {
                    panic!(
                        "Board {name}: Gruppe {pgn} Länge {a} != erwartet {e}",
                        a = actual_bytes.len(),
                        e = expected.len()
                    );
                }
                for (offset, actual_byte) in actual_bytes.iter().enumerate() {
                    let expected_byte = expected.get(offset).unwrap();
                    assert_eq!(
                        actual_byte, expected_byte,
                        "Board {name}: Gruppe {pgn} Offset {offset}: erwartet {expected_byte}, gefunden {actual_byte}",
                    );
                }
            }
        }
    }

    #[test]
    fn board_rules_all_f405_boards() {
        let root = find_root();
        let base = base_groups(&root).unwrap();
        let table = read_toml(&root.join("spec/contracts/defaults/board-macros.toml")).unwrap();
        let mut count = 0;
        let configs_dir = root.join("ref/betaflight/src/config/configs");
        let mut stack = vec![configs_dir];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.file_name().and_then(|n| n.to_str()) == Some("config.h") {
                    let text = fs::read_to_string(&path).unwrap();
                    let d = Defines::parse(&text);
                    if d.get("FC_TARGET_MCU") == Some("STM32F405") {
                        count += 1;
                        board_groups(&base, &table, &d)
                            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                    }
                }
            }
        }
        assert_eq!(count, 180);
    }
}
