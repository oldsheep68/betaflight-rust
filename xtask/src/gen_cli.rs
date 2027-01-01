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
            eprintln!("gen-cli: {e}");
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
    let cli_dir = root.join("spec/contracts/cli");
    let pg_index = parse_toml(&root.join("spec/contracts/pg/index.toml"))?;
    let pg_info = parse_pg_index(&pg_index)?;

    let lookup = parse_lookup(&cli_dir.join("lookup.toml"))?;
    let mut values = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(&cli_dir).map_err(|e| format!("{}: {e}", cli_dir.display()))? {
        let path = entry
            .map_err(|e| format!("{}: {e}", cli_dir.display()))?
            .path();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if name.as_deref() == Some("lookup.toml")
            || !name.as_deref().is_some_and(|n| n.ends_with(".toml"))
        {
            continue;
        }
        files.push(path);
    }
    files.sort();
    for path in &files {
        parse_cli_file(path, &pg_info, &mut values)?;
    }
    if values.is_empty() {
        return Err("spec/contracts/cli: keine Werte".to_string());
    }
    values.sort_by_key(|v| v.index);
    for pair in values.windows(2) {
        if pair[0].index == pair[1].index {
            return Err(format!(
                "{}: Parameter {}: doppelter index {}",
                pair[1].path.display(),
                pair[1].name,
                pair[1].index
            ));
        }
    }
    assign_identifier_kinds(&mut values);
    // Lookup-Verweise muessen auf vorhandene Tabellen zeigen.
    for value in &values {
        if let ModeData::Lookup(table) = value.mode {
            if table as usize >= lookup.len() {
                return Err(format!(
                    "{}: Parameter {}: lookup-Tabelle {table} existiert nicht",
                    value.path.display(),
                    value.name
                ));
            }
        }
    }

    let mut generated = String::new();
    generated.push_str("// SPDX-License-Identifier: GPL-3.0-or-later\n");
    generated.push_str("// Portiert aus Betaflight 2026.12.2, src/main/cli/settings.c\n\n");
    generated.push_str(
        "#[derive(Clone, Copy, PartialEq, Debug)]\npub enum VarType {\n    U8,\n    I8,\n    U16,\n    I16,\n    U32,\n    I32,\n}\n\n",
    );
    generated.push_str(
        "#[derive(Clone, Copy, PartialEq, Debug)]\npub enum Section {\n    Master,\n    Profile,\n    RateProfile,\n    BatteryProfile,\n    Hardware,\n}\n\n",
    );
    generated.push_str(
        "#[derive(Clone, Copy, PartialEq, Debug)]\npub enum Mode {\n    Direct { min: i64, max: i64 },\n    Lookup { table: u8 },\n    Array { len: u8 },\n    Bitset { bit: u8 },\n    String { min: u8, max: u8, flags: u8 },\n    Identifier { kind: u8 },\n}\n\n",
    );
    generated.push_str(
        "#[derive(Clone, Copy, PartialEq, Debug)]\npub struct CliValue {\n    pub name: &'static str,\n    pub ty: VarType,\n    pub section: Section,\n    pub mode: Mode,\n    pub pg: u8,\n    pub offset: u16,\n}\n\n",
    );
    generated.push_str(&format!(
        "pub static CLI_VALUES: [CliValue; {}] = [\n",
        values.len()
    ));
    for value in &values {
        generated.push_str(&format!(
            "    CliValue {{\n        name: {},\n        ty: VarType::{},\n        section: Section::{},\n        mode: {},\n        pg: {},\n        offset: {},\n    }},\n",
            escape(value.name.as_str()),
            var_type_name(&value.ty),
            section_name(&value.section),
            mode_expr(&value.mode),
            value.pg,
            value.offset
        ));
    }
    generated.push_str("];\n\n");
    generated.push_str(&format!(
        "pub static LOOKUP: [&[&str]; {}] = [\n",
        lookup.len()
    ));
    for table in &lookup {
        let items: Vec<String> = table.values.iter().map(|v| escape(v.as_str())).collect();
        generated.push_str(&format!("    &[{}],\n", items.join(", ")));
    }
    generated.push_str("];\n");

    let formatted = format_with_rustfmt(&generated)?;
    let out_path = root.join("crates/bf-config/src/gen_cli.rs");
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
        println!("gen-cli: {} geschrieben", out_path.display());
    }
    Ok(())
}

fn find_root() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("aktuelles Verzeichnis: {e}"))?;
    for ancestor in cwd.ancestors() {
        if ancestor.join("spec/contracts/cli/lookup.toml").is_file()
            && ancestor.join("crates/bf-config/src/gen_cli.rs").exists()
        {
            return Ok(ancestor.to_path_buf());
        }
    }
    Err("Workspace-Wurzel (spec/contracts/cli/lookup.toml) nicht gefunden".to_string())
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

fn get_i64(value: &toml::Value, key: &str) -> Result<i64, String> {
    value
        .get(key)
        .and_then(toml::Value::as_integer)
        .ok_or(format!("fehlendes oder nicht-Integer-Feld {key}"))
}

fn get_u(value: &toml::Value, key: &str) -> Result<usize, String> {
    match value.get(key).and_then(toml::Value::as_integer) {
        Some(n) if n >= 0 => Ok(n as usize),
        _ => Err(format!("fehlendes oder ungültiges Feld {key}")),
    }
}

fn get_u8(value: &toml::Value, key: &str) -> Result<u8, String> {
    let n = get_u(value, key)?;
    u8::try_from(n).map_err(|_| format!("Feld {key} passt nicht in u8"))
}

fn get_u16(value: &toml::Value, key: &str) -> Result<u16, String> {
    let n = get_u(value, key)?;
    u16::try_from(n).map_err(|_| format!("Feld {key} passt nicht in u16"))
}

struct PgInfo {
    pos: usize,
    pgn: usize,
    element_size: usize,
    length: usize,
}

fn parse_pg_index(index: &toml::Value) -> Result<HashMap<String, PgInfo>, String> {
    let entries = index
        .get("pg")
        .and_then(toml::Value::as_array)
        .ok_or("spec/contracts/pg/index.toml: kein Feld pg")?;
    let mut map: HashMap<String, PgInfo> = HashMap::new();
    for (pos, entry) in entries.iter().enumerate() {
        let label = "spec/contracts/pg/index.toml";
        let name = get_str(entry, "name").map_err(|e| format!("{label}: {e}"))?;
        let pgn = get_u(entry, "pgn").map_err(|e| format!("{label}: {e}"))?;
        let length = get_u(entry, "length").map_err(|e| format!("{label}: {e}"))?;
        let element_size = get_u(entry, "element_size").map_err(|e| format!("{label}: {e}"))?;
        if map
            .insert(
                name.clone(),
                PgInfo {
                    pos,
                    pgn,
                    element_size,
                    length,
                },
            )
            .is_some()
        {
            return Err(format!("{label}: doppelte Gruppe {name}"));
        }
    }
    if map.is_empty() {
        return Err("spec/contracts/pg/index.toml: keine Gruppen".to_string());
    }
    Ok(map)
}

struct LookupTable {
    index: usize,
    name: String,
    values: Vec<String>,
}

fn parse_lookup(path: &Path) -> Result<Vec<LookupTable>, String> {
    let label = path.display().to_string();
    let value = parse_toml(path)?;
    let table = value
        .as_table()
        .ok_or(format!("{label}: kein TOML-Tabellenobjekt"))?;
    for key in table.keys() {
        if key != "tables" {
            return Err(format!("{label}: unbekannter Schlüssel {key}"));
        }
    }
    let raw_tables = value
        .get("tables")
        .and_then(toml::Value::as_array)
        .ok_or(format!("{label}: fehlendes Feld tables"))?;
    let mut tables: Vec<LookupTable> = Vec::new();
    for raw in raw_tables {
        let index = get_u(raw, "index").map_err(|e| format!("{label}: {e}"))?;
        let name = get_str(raw, "name").map_err(|e| format!("{label}: {e}"))?;
        let raw_values = raw
            .get("values")
            .and_then(toml::Value::as_array)
            .ok_or(format!("{label}: Tabelle {name}: fehlendes Feld values"))?;
        let mut values: Vec<String> = Vec::new();
        for item in raw_values {
            values.push(
                item.as_str()
                    .map(ToOwned::to_owned)
                    .ok_or(format!("{label}: Tabelle {name}: Wert ist kein String"))?,
            );
        }
        let keys = raw
            .as_table()
            .ok_or(format!("{label}: Tabelle {name}: kein Tabellenobjekt"))?;
        for key in keys.keys() {
            if !matches!(key.as_str(), "index" | "name" | "values") {
                return Err(format!(
                    "{label}: Tabelle {name}: unbekannter Schlüssel {key}"
                ));
            }
        }
        tables.push(LookupTable {
            index,
            name,
            values,
        });
    }
    tables.sort_by_key(|t| t.index);
    for (expected, table) in tables.iter().enumerate() {
        if table.index != expected {
            return Err(format!(
                "{label}: Tabelle {} hat index {}, erwartet {expected}",
                table.name, table.index
            ));
        }
    }
    if tables.is_empty() {
        return Err(format!("{label}: keine Tabellen"));
    }
    Ok(tables)
}

enum IdentifierKind {
    Int(u8),
    Text(String),
}

enum ModeData {
    Direct { min: i64, max: i64 },
    Lookup(u8),
    Array(u8),
    Bitset(u8),
    String { min: u8, max: u8, flags: u8 },
    Identifier(IdentifierKind),
}

struct CliEntry {
    path: PathBuf,
    index: usize,
    name: String,
    ty: String,
    section: String,
    mode: ModeData,
    pg: u8,
    offset: u16,
}

fn parse_cli_file(
    path: &Path,
    pg_info: &HashMap<String, PgInfo>,
    values: &mut Vec<CliEntry>,
) -> Result<(), String> {
    let label = path.display().to_string();
    let value = parse_toml(path)?;
    let top = value
        .as_table()
        .ok_or(format!("{label}: kein TOML-Tabellenobjekt"))?;
    for key in top.keys() {
        if !matches!(key.as_str(), "pgn" | "pg" | "values") {
            return Err(format!("{label}: unbekannter Schlüssel {key}"));
        }
    }
    let pgn = get_u(&value, "pgn").map_err(|e| format!("{label}: {e}"))?;
    let pg_name = get_str(&value, "pg").map_err(|e| format!("{label}: {e}"))?;
    let info = pg_info
        .get(&pg_name)
        .ok_or(format!("{label}: Gruppe {pg_name} fehlt in pg/index.toml"))?;
    if info.pgn != pgn {
        return Err(format!(
            "{label}: pgn {pgn} passt nicht zu pg/index.toml ({})",
            info.pgn
        ));
    }
    let pg_pos = u8::try_from(info.pos)
        .map_err(|_| format!("{label}: pg-Index {} passt nicht in u8", info.pos))?;
    let raw_values = value
        .get("values")
        .and_then(toml::Value::as_array)
        .ok_or(format!("{label}: fehlendes Feld values"))?;
    for raw in raw_values {
        let entry = parse_cli_value(path, raw, &pg_name, info, pg_pos)?;
        values.push(entry);
    }
    Ok(())
}

fn parse_cli_value(
    path: &Path,
    raw: &toml::Value,
    pg_name: &str,
    info: &PgInfo,
    pg_pos: u8,
) -> Result<CliEntry, String> {
    let label = path.display().to_string();
    // Der Parametername steht in Fehlern, auch wenn andere Felder fehlen.
    let name = match raw.get("name").and_then(toml::Value::as_str) {
        Some(n) => n.to_string(),
        None => return Err(format!("{label}: Wert ohne gültigen Namen")),
    };
    let err = |msg: String| format!("{label}: Parameter {name}: {msg}");
    let table = raw
        .as_table()
        .ok_or_else(|| err("kein Tabellenobjekt".to_string()))?;
    let index = get_u(raw, "index").map_err(&err)?;
    let ty = get_str(raw, "type").map_err(&err)?;
    if !matches!(ty.as_str(), "u8" | "i8" | "u16" | "i16" | "u32" | "i32") {
        return Err(err(format!("unbekannter Typ {ty}")));
    }
    let section = get_str(raw, "section").map_err(&err)?;
    if !matches!(
        section.as_str(),
        "master" | "profile" | "rateprofile" | "battery_profile" | "hardware"
    ) {
        return Err(err(format!("unbekannte Section {section}")));
    }
    let mode_name = get_str(raw, "mode").map_err(&err)?;
    let offset = get_u16(raw, "offset").map_err(&err)?;
    // `field` wird im Vertrag nur zur Kontrolle geführt; es landet nicht in der Tabelle.
    let field = get_str(raw, "field").map_err(&err)?;
    let _ = field;

    let mode = match mode_name.as_str() {
        "direct" => {
            let min = get_i64(raw, "min").map_err(&err)?;
            let max = get_i64(raw, "max").map_err(&err)?;
            if min > max {
                return Err(err(format!("min {min} > max {max}")));
            }
            let (lo, hi) = type_range(&ty);
            if !(lo <= min && max <= hi) {
                return Err(err(format!(
                    "Grenzen {min}..{max} liegen nicht im Typbereich {lo}..{hi}"
                )));
            }
            ModeData::Direct { min, max }
        }
        "lookup" => ModeData::Lookup(get_u8(raw, "table").map_err(&err)?),
        "array" => {
            let len = get_u8(raw, "length").map_err(&err)?;
            if len == 0 {
                return Err(err("length ist 0".to_string()));
            }
            ModeData::Array(len)
        }
        "bitset" => {
            let bit = get_u8(raw, "bit").map_err(&err)?;
            let bits = match ty.as_str() {
                "u8" | "i8" => 8,
                "u16" | "i16" => 16,
                "u32" | "i32" => 32,
                _ => return Err(err(format!("unbekannter Typ {ty}"))),
            };
            if bit as usize >= bits {
                return Err(err(format!("bit {bit} passt nicht in Typ {ty}")));
            }
            ModeData::Bitset(bit)
        }
        "string" => {
            let min = get_u8(raw, "min_len").map_err(&err)?;
            let max = get_u8(raw, "max_len").map_err(&err)?;
            let flags = get_u8(raw, "flags").map_err(&err)?;
            if min > max {
                return Err(err(format!("min_len {min} > max_len {max}")));
            }
            ModeData::String { min, max, flags }
        }
        "identifier" => {
            let kind = match raw.get("identifier_kind") {
                Some(v) => match v.as_integer() {
                    Some(n) if (0..=255).contains(&n) => IdentifierKind::Int(n as u8),
                    Some(_) => return Err(err("identifier_kind passt nicht in u8".to_string())),
                    None => match v.as_str() {
                        Some(s) => IdentifierKind::Text(s.to_string()),
                        None => {
                            return Err(err(
                                "identifier_kind ist weder Integer noch Text".to_string()
                            ))
                        }
                    },
                },
                None => return Err(err("fehlendes Feld identifier_kind".to_string())),
            };
            ModeData::Identifier(kind)
        }
        _ => return Err(err(format!("unbekannter mode {mode_name}"))),
    };

    let allowed_extra: &[&str] = match mode_name.as_str() {
        "direct" => &["min", "max"],
        "lookup" => &["table"],
        "array" => &["length"],
        "bitset" => &["bit"],
        "string" => &["min_len", "max_len", "flags"],
        "identifier" => &["identifier_kind"],
        _ => &[],
    };
    for key in table.keys() {
        let known = matches!(
            key.as_str(),
            "index" | "name" | "type" | "section" | "mode" | "offset" | "field"
        ) || allowed_extra.contains(&key.as_str());
        if !known {
            return Err(err(format!("unbekannter Schlüssel {key}")));
        }
    }
    // Pflicht-Schlüssel je mode wurden oben gelesen; Basis-Schlüssel sind hier geprüft.
    for key in [
        "index", "name", "type", "section", "mode", "offset", "field",
    ] {
        if !table.contains_key(key) {
            return Err(err(format!("fehlendes Feld {key}")));
        }
    }

    // Profil-Parameter liegen innerhalb eines Elements; die übrigen innerhalb
    // der ganzen Gruppe (length * element_size).
    let size = match &mode {
        ModeData::Array(len) => *len as usize * scalar_size(&ty),
        ModeData::String { max, .. } => *max as usize,
        _ => scalar_size(&ty),
    };
    let limit = if matches!(
        section.as_str(),
        "profile" | "rateprofile" | "battery_profile"
    ) {
        info.element_size
    } else {
        info.element_size * info.length
    };
    if offset as usize + size > limit {
        return Err(err(format!(
            "offset {offset} + Größe {size} überschreitet Gruppe {pg_name} ({limit})"
        )));
    }

    Ok(CliEntry {
        path: path.to_path_buf(),
        index,
        name,
        ty,
        section,
        mode,
        pg: pg_pos,
        offset,
    })
}

fn type_range(ty: &str) -> (i64, i64) {
    match ty {
        "u8" => (0, 255),
        "i8" => (-128, 127),
        "u16" => (0, 65_535),
        "i16" => (-32_768, 32_767),
        "u32" => (0, 4_294_967_295),
        "i32" => (-2_147_483_648, 2_147_483_647),
        _ => (0, 0),
    }
}

fn scalar_size(ty: &str) -> usize {
    match ty {
        "u8" | "i8" => 1,
        "u16" | "i16" => 2,
        "u32" | "i32" => 4,
        _ => 0,
    }
}

fn assign_identifier_kinds(values: &mut [CliEntry]) {
    let mut seen: Vec<String> = Vec::new();
    for value in values.iter_mut() {
        if let ModeData::Identifier(IdentifierKind::Text(text)) = &mut value.mode {
            let kind = match seen.iter().position(|s| s == text) {
                Some(k) => k as u8,
                None => {
                    let k = seen.len() as u8;
                    seen.push(text.clone());
                    k
                }
            };
            value.mode = ModeData::Identifier(IdentifierKind::Int(kind));
        }
    }
}

fn var_type_name(ty: &str) -> &'static str {
    match ty {
        "u8" => "U8",
        "i8" => "I8",
        "u16" => "U16",
        "i16" => "I16",
        "u32" => "U32",
        "i32" => "I32",
        _ => "U8",
    }
}

fn section_name(section: &str) -> &'static str {
    match section {
        "master" => "Master",
        "profile" => "Profile",
        "rateprofile" => "RateProfile",
        "battery_profile" => "BatteryProfile",
        "hardware" => "Hardware",
        _ => "Master",
    }
}

fn mode_expr(mode: &ModeData) -> String {
    match mode {
        ModeData::Direct { min, max } => format!("Mode::Direct {{ min: {min}, max: {max} }}"),
        ModeData::Lookup(table) => format!("Mode::Lookup {{ table: {table} }}"),
        ModeData::Array(len) => format!("Mode::Array {{ len: {len} }}"),
        ModeData::Bitset(bit) => format!("Mode::Bitset {{ bit: {bit} }}"),
        ModeData::String { min, max, flags } => {
            format!("Mode::String {{ min: {min}, max: {max}, flags: {flags} }}")
        }
        ModeData::Identifier(IdentifierKind::Int(kind)) => {
            format!("Mode::Identifier {{ kind: {kind} }}")
        }
        ModeData::Identifier(IdentifierKind::Text(text)) => {
            // Nur noch nach assign_identifier_kinds aufgerufen; Text gilt hier als Fehler.
            let _ = text;
            "Mode::Identifier { kind: 0 }".to_string()
        }
    }
}

fn escape(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn format_with_rustfmt(content: &str) -> Result<String, String> {
    let tmp = std::env::temp_dir().join(format!(
        "gen_cli-{}-{}.rs",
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
