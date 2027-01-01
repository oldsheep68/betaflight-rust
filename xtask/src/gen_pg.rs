// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// `args[0]` ist der Name des Unterbefehls, `args[1]` darf `--check` sein.
pub fn run(args: &[String]) -> ExitCode {
    match generate(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gen-pg: {e}");
            ExitCode::FAILURE
        }
    }
}

fn generate(args: &[String]) -> Result<(), String> {
    let check = match args.get(1) {
        Some(arg) if arg == "--check" => true,
        Some(arg) => return Err(format!("unbekannte Option: {arg}")),
        None => false,
    };
    if args.len() > 2 {
        return Err("zu viele Argumente".to_string());
    }
    let root = find_root()?;
    let contracts_dir = root.join("spec/contracts/pg");
    let index_value = parse_toml(&contracts_dir.join("index.toml"))?;
    let entries = index_value
        .get("pg")
        .and_then(toml::Value::as_array)
        .ok_or("index.toml: kein Feld pg")?;

    let mut contracts: HashMap<String, (PathBuf, toml::Value)> = HashMap::new();
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in
        fs::read_dir(&contracts_dir).map_err(|e| format!("{}: {e}", contracts_dir.display()))?
    {
        let path = entry
            .map_err(|e| format!("{}: {e}", contracts_dir.display()))?
            .path();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if name.as_deref() == Some("index.toml")
            || !name.as_deref().is_some_and(|n| n.ends_with(".toml"))
        {
            continue;
        }
        files.push(path);
    }
    files.sort();
    for path in &files {
        let value = parse_toml(path)?;
        let name = get_str(&value, "name").map_err(|e| format!("{}: {e}", path.display()))?;
        if contracts
            .insert(name.clone(), (path.clone(), value))
            .is_some()
        {
            return Err(format!("{}: doppelte Gruppe {name}", path.display()));
        }
    }

    let mut generated = String::new();
    generated.push_str("// SPDX-License-Identifier: GPL-3.0-or-later\n");
    generated.push_str("// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c\n");
    // `non_snake_case` ist am Modul in lib.rs erlaubt; die Datei braucht
    // keine innere Attributzeile (Clippy: duplicated_attributes).
    generated.push('\n');
    generated.push_str(
        "pub enum ResetKind {\n    Template(&'static [u8]),\n    Zero,\n    Function,\n}\n\n",
    );
    generated.push_str(
        "pub struct PgMeta {\n    pub pgn: u16,\n    pub version: u8,\n    pub name: &'static str,\n    pub count: u8,\n    pub elem_size: u16,\n    pub offset: u16,\n    pub reset: ResetKind,\n}\n\n",
    );

    let mut metas: Vec<String> = Vec::new();
    let mut offset: usize = 0;
    for entry in entries {
        let name = get_str(entry, "name").map_err(|e| format!("index.toml: {e}"))?;
        let pgn = get_u(entry, "pgn").map_err(|e| format!("index.toml: {e}"))?;
        let version = get_u(entry, "version").map_err(|e| format!("index.toml: {e}"))?;
        let length = get_u(entry, "length").map_err(|e| format!("index.toml: {e}"))?;
        let element_size = get_u(entry, "element_size").map_err(|e| format!("index.toml: {e}"))?;
        let reset = get_str(entry, "reset").map_err(|e| format!("index.toml: {e}"))?;
        let (path, contract) = contracts
            .get(&name)
            .ok_or(format!("index.toml: keine Vertragdatei fuer {name}"))?;
        validate_contract(path, contract, entry)?;

        emit_struct(&mut generated, path, contract, &name)?;
        let reset_expr = reset_expr(path, contract, &name, length, element_size, &reset)?;
        metas.push(format!(
            "    PgMeta {{\n        pgn: {pgn},\n        version: {version},\n        name: \"{name}\",\n        count: {length},\n        elem_size: {element_size},\n        offset: {offset},\n        reset: {reset_expr},\n    }},\n"
        ));
        offset = align4(offset + length * element_size);
    }
    if entries.is_empty() {
        return Err("index.toml: keine Gruppen".to_string());
    }
    // Die ausgerichtete Summe aller Gruppen wird als PG_RAM_SIZE ausgegeben.

    generated.push_str(
        "/// Reihenfolge wie im EEPROM-Abbild (index.toml). offset = Position in PgRam.\n",
    );
    generated.push_str(&format!(
        "pub static PG_META: [PgMeta; {}] = [\n",
        entries.len()
    ));
    for meta in &metas {
        generated.push_str(meta);
    }
    generated.push_str("];\n\n");
    generated.push_str(&format!("pub const PG_RAM_SIZE: usize = {offset};\n"));

    let formatted = format_with_rustfmt(&generated)?;
    let out_path = root.join("crates/bf-config/src/gen_pg.rs");
    if check {
        let existing =
            fs::read_to_string(&out_path).map_err(|e| format!("{}: {e}", out_path.display()))?;
        if existing != formatted {
            return Err(format!(
                "{} weicht von der erzeugten Datei ab",
                out_path.display()
            ));
        }
    } else {
        fs::write(&out_path, &formatted).map_err(|e| format!("{}: {e}", out_path.display()))?;
        println!("gen-pg: {} geschrieben", out_path.display());
    }
    Ok(())
}

fn find_root() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("aktuelles Verzeichnis: {e}"))?;
    for ancestor in cwd.ancestors() {
        if ancestor.join("spec/contracts/pg/index.toml").is_file()
            && ancestor.join("crates/bf-config/src/gen_pg.rs").exists()
        {
            return Ok(ancestor.to_path_buf());
        }
    }
    Err("Workspace-Wurzel (spec/contracts/pg/index.toml) nicht gefunden".to_string())
}

fn parse_toml(path: &Path) -> Result<toml::Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn get_str(value: &toml::Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(toml::Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or(format!("fehlendes oder nicht-String-Feld {key}"))
}

fn get_u(value: &toml::Value, key: &str) -> Result<usize, String> {
    match value.get(key).and_then(toml::Value::as_integer) {
        Some(n) if n >= 0 => Ok(n as usize),
        _ => Err(format!("fehlendes oder ungültiges Feld {key}")),
    }
}

fn validate_contract(
    path: &Path,
    contract: &toml::Value,
    entry: &toml::Value,
) -> Result<(), String> {
    let label = path.display().to_string();
    for key in ["name", "pgn", "version", "length", "element_size", "reset"] {
        let index_value = entry
            .get(key)
            .ok_or(format!("index.toml: fehlendes Feld {key}"))?;
        let contract_value = contract
            .get(key)
            .ok_or(format!("{label}: fehlendes Feld {key}"))?;
        if index_value != contract_value {
            return Err(format!("{label}: {key} passt nicht zu index.toml"));
        }
    }
    let length = get_u(contract, "length").map_err(|e| format!("{label}: {e}"))?;
    let element_size = get_u(contract, "element_size").map_err(|e| format!("{label}: {e}"))?;
    let total = get_u(contract, "total_size").map_err(|e| format!("{label}: {e}"))?;
    if total != length * element_size {
        return Err(format!(
            "{label}: total_size {total} != length * element_size"
        ));
    }
    Ok(())
}

struct Field {
    offset: usize,
    name: String,
    ty: String,
    dim: Option<Vec<usize>>,
    byte_size: usize,
}

fn base_type(ty: &str) -> Option<(&'static str, usize)> {
    match ty {
        "u8" => Some(("u8", 1)),
        "i8" => Some(("i8", 1)),
        "bool" => Some(("u8", 1)),
        "u16" => Some(("u16", 2)),
        "i16" => Some(("i16", 2)),
        "u32" => Some(("u32", 4)),
        "i32" => Some(("i32", 4)),
        "f32" => Some(("f32", 4)),
        _ => None,
    }
}

fn parse_fields(path: &Path, contract: &toml::Value) -> Result<Vec<Field>, String> {
    let label = path.display().to_string();
    let raw_fields = contract
        .get("fields")
        .and_then(toml::Value::as_array)
        .ok_or(format!("{label}: fehlendes Feld fields"))?;
    let mut fields: Vec<Field> = Vec::new();
    for raw in raw_fields {
        let offset = get_u(raw, "offset").map_err(|e| format!("{label}: {e}"))?;
        let name = get_str(raw, "name").map_err(|e| format!("{label}: {e}"))?;
        let ty = get_str(raw, "type").map_err(|e| format!("{label}: {e}"))?;
        let (rust_ty, base_size) =
            base_type(&ty).ok_or(format!("{label}: Feld {name}: unbekannter Typ {ty}"))?;
        let _ = rust_ty;
        let dim = match raw.get("dim") {
            Some(values) => {
                let dims = values
                    .as_array()
                    .ok_or(format!("{label}: Feld {name}: dim ist kein Array"))?;
                let mut dims_usize: Vec<usize> = Vec::new();
                for d in dims {
                    let n = d
                        .as_integer()
                        .filter(|n| *n > 0)
                        .ok_or(format!("{label}: Feld {name}: ungültige dim"))?;
                    dims_usize.push(n as usize);
                }
                if dims_usize.is_empty() {
                    return Err(format!("{label}: Feld {name}: leere dim"));
                }
                Some(dims_usize)
            }
            None => None,
        };
        let product = dim
            .as_ref()
            .map(|dims| {
                dims.iter()
                    .fold(1usize, |acc, n| acc.checked_mul(*n).unwrap_or(0))
            })
            .unwrap_or(1);
        if product == 0 {
            return Err(format!("{label}: Feld {name}: dim überläuft"));
        }
        fields.push(Field {
            offset,
            name,
            ty,
            dim,
            byte_size: base_size * product,
        });
    }
    Ok(fields)
}

/// Ein `.raw`-Array ist eine Union-Ansicht desselben Speicherbereichs wie die
/// folgenden Skalarfelder. Rust-Strukturen können keine überlappenden Felder
/// haben; die Skalarfelder tragen den Speicher, die `.raw`-Ansicht wird
/// ausgelassen, wenn die folgenden Felder ihren Bereich vollständig decken.
fn is_raw_alias(fields: &[Field], index: usize, element_size: usize) -> bool {
    let field = &fields[index];
    if !field.name.ends_with(".raw") {
        return false;
    }
    let end = field.offset + field.byte_size;
    if end > element_size {
        return false;
    }
    for byte in field.offset..end {
        let covered = fields
            .iter()
            .skip(index + 1)
            .any(|f| byte >= f.offset && byte < f.offset + f.byte_size);
        if !covered {
            return false;
        }
    }
    true
}

fn flatten_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        match ch {
            '.' => out.push('_'),
            '[' => out.push('_'),
            ']' => {}
            _ => out.push(ch),
        }
    }
    out
}

fn is_keyword(name: &str) -> bool {
    matches!(
        name,
        "as" | "break"
            | "const"
            | "continue"
            | "crate"
            | "else"
            | "enum"
            | "extern"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "async"
            | "await"
            | "dyn"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
            | "macro"
            | "override"
            | "priv"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
            | "try"
            | "gen"
    )
}

fn rust_field_name(name: &str) -> String {
    if is_keyword(name) {
        format!("r#{name}")
    } else {
        name.to_string()
    }
}

fn rust_type(field: &Field) -> String {
    let (rust_ty, _) = base_type(&field.ty).unwrap_or(("u8", 1));
    match &field.dim {
        Some(dims) => {
            let product = dims.iter().fold(1usize, |acc, n| acc * *n);
            format!("[{rust_ty}; {product}]")
        }
        None => rust_ty.to_string(),
    }
}

fn emit_struct(
    out: &mut String,
    path: &Path,
    contract: &toml::Value,
    name: &str,
) -> Result<(), String> {
    let label = path.display().to_string();
    let element_size = get_u(contract, "element_size").map_err(|e| format!("{label}: {e}"))?;
    let fields = parse_fields(path, contract)?;
    let type_name = format!(
        "{}{}",
        name.chars().next().unwrap_or('?').to_ascii_uppercase(),
        &name[1..]
    );
    // Felder in Vertragsreihenfolge; Pads füllen jede Lücke bis element_size.
    let mut emitted: Vec<(String, String, usize)> = Vec::new(); // (Feldname, Typ, Offset)
    let mut cursor: usize = 0;
    for (index, field) in fields.iter().enumerate() {
        if is_raw_alias(&fields, index, element_size) {
            continue;
        }
        if field.offset < cursor {
            return Err(format!(
                "{label}: Feld {} überlappt Offset {cursor}",
                field.name
            ));
        }
        if field.offset > cursor {
            emitted.push((
                format!("_pad{cursor}"),
                format!("[u8; {}]", field.offset - cursor),
                cursor,
            ));
        }
        emitted.push((
            rust_field_name(&flatten_name(&field.name)),
            rust_type(field),
            field.offset,
        ));
        cursor = field.offset + field.byte_size;
    }
    if cursor < element_size {
        emitted.push((
            format!("_pad{cursor}"),
            format!("[u8; {}]", element_size - cursor),
            cursor,
        ));
        cursor = element_size;
    }
    if cursor != element_size {
        return Err(format!(
            "{label}: Struktur endet bei {cursor}, erwartet {element_size}"
        ));
    }

    out.push_str(&format!(
        "#[repr(C)]\n#[derive(Clone, Copy)]\npub struct {type_name} {{\n"
    ));
    for (field_name, ty, _offset) in &emitted {
        out.push_str(&format!("    pub {field_name}: {ty},\n"));
    }
    out.push_str("}\n");
    out.push_str(&format!(
        "const _: () = assert!(core::mem::size_of::<{type_name}>() == {element_size});\n"
    ));
    for (field_name, _ty, offset) in &emitted {
        out.push_str(&format!(
            "const _: () = assert!(core::mem::offset_of!({type_name}, {field_name}) == {offset});\n"
        ));
    }
    out.push('\n');
    Ok(())
}

fn reset_expr(
    path: &Path,
    contract: &toml::Value,
    name: &str,
    length: usize,
    element_size: usize,
    reset: &str,
) -> Result<String, String> {
    let label = path.display().to_string();
    match reset {
        "template" => {
            let hex = get_str(contract, "reset_bytes").map_err(|e| format!("{label}: {e}"))?;
            let total = length * element_size;
            if hex.len() != total * 2 {
                return Err(format!(
                    "{label}: Feld {name}: reset_bytes hat { } Hex-Zeichen, erwartet {}",
                    hex.len(),
                    total * 2
                ));
            }
            let mut bytes: Vec<u8> = Vec::new();
            let mut chars = hex.chars();
            while let (Some(hi), Some(lo)) = (chars.next(), chars.next()) {
                let byte = u8::from_str_radix(&format!("{hi}{lo}"), 16)
                    .map_err(|_| format!("{label}: Feld {name}: ungültiges reset_bytes"))?;
                bytes.push(byte);
            }
            if bytes.len() != total {
                return Err(format!("{label}: Feld {name}: reset_bytes zu kurz"));
            }
            let rendered: Vec<String> = bytes.iter().map(|b| format!("0x{b:02x}")).collect();
            Ok(format!("ResetKind::Template(&[{}])", rendered.join(", ")))
        }
        "zero" => Ok("ResetKind::Zero".to_string()),
        "function" => Ok("ResetKind::Function".to_string()),
        _ => Err(format!("{label}: Feld {name}: unbekanntes reset {reset}")),
    }
}

fn align4(x: usize) -> usize {
    x.div_ceil(4) * 4
}

fn format_with_rustfmt(content: &str) -> Result<String, String> {
    let tmp = std::env::temp_dir().join(format!(
        "gen_pg-{}-{}.rs",
        std::process::id(),
        content.len()
    ));
    fs::write(&tmp, content).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let result = Command::new("rustfmt")
        .arg("--edition")
        .arg("2021")
        .arg(&tmp)
        .status();
    let formatted = match result {
        Ok(status) if status.success() => {
            fs::read_to_string(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?
        }
        Ok(status) => {
            let _ = fs::remove_file(&tmp);
            return Err(format!("rustfmt: Exit-Status {status}"));
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(format!("rustfmt: {e}"));
        }
    };
    let _ = fs::remove_file(&tmp);
    Ok(formatted)
}
