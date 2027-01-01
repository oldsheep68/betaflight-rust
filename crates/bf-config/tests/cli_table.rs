// SPDX-License-Identifier: GPL-3.0-or-later
// CLI-Test: liest die Verträge selbst und vergleicht sie mit der
// erzeugten Tabelle, ohne vom Generator zu importieren. Geprüft werden
// alle 699 Werte in Reihenfolge des Felds `index`, die 70 Lookup-
// Tabellen und, dass jeder Eintrag vollständig innerhalb seiner Gruppe
// liegt (Profil-Parameter innerhalb eines Elements).

use bf_config::gen_cli::{Mode, Section, VarType, CLI_VALUES, LOOKUP};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    // crates/bf-config -> crates -> Workspace-Wurzel
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("Workspace-Wurzel")
        .to_path_buf()
}

fn contracts_dir() -> PathBuf {
    root().join("spec/contracts/cli")
}

fn parse_toml(path: &Path) -> toml::Value {
    let text = std::fs::read_to_string(path).expect("Vertrag lesen");
    toml::from_str(&text).expect("TOML parsen")
}

fn get_str(value: &toml::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(toml::Value::as_str)
        .expect("String-Feld")
        .to_owned()
}

fn get_i64(value: &toml::Value, key: &str) -> i64 {
    value
        .get(key)
        .and_then(toml::Value::as_integer)
        .expect("Integer-Feld")
}

fn get_u(value: &toml::Value, key: &str) -> usize {
    value
        .get(key)
        .and_then(toml::Value::as_integer)
        .expect("Integer-Feld")
        .try_into()
        .expect("nicht-negativ")
}

fn get_array(value: &toml::Value, key: &str) -> Vec<toml::Value> {
    value
        .get(key)
        .and_then(toml::Value::as_array)
        .expect("Array-Feld")
        .clone()
}

struct PgInfo {
    pos: usize,
    pgn: usize,
    element_size: usize,
    length: usize,
}

fn pg_info() -> Vec<(String, PgInfo)> {
    let index = parse_toml(&root().join("spec/contracts/pg/index.toml"));
    let mut infos: Vec<(String, PgInfo)> = Vec::new();
    for (pos, entry) in get_array(&index, "pg").iter().enumerate() {
        infos.push((
            get_str(entry, "name"),
            PgInfo {
                pos,
                pgn: get_u(entry, "pgn"),
                element_size: get_u(entry, "element_size"),
                length: get_u(entry, "length"),
            },
        ));
    }
    infos
}

fn var_type(text: &str) -> VarType {
    match text {
        "u8" => VarType::U8,
        "i8" => VarType::I8,
        "u16" => VarType::U16,
        "i16" => VarType::I16,
        "u32" => VarType::U32,
        "i32" => VarType::I32,
        _ => panic!("unbekannter Typ {text}"),
    }
}

fn section(text: &str) -> Section {
    match text {
        "master" => Section::Master,
        "profile" => Section::Profile,
        "rateprofile" => Section::RateProfile,
        "battery_profile" => Section::BatteryProfile,
        "hardware" => Section::Hardware,
        _ => panic!("unbekannte Section {text}"),
    }
}

fn scalar_size(text: &str) -> usize {
    match text {
        "u8" | "i8" => 1,
        "u16" | "i16" => 2,
        "u32" | "i32" => 4,
        _ => panic!("unbekannter Typ {text}"),
    }
}

struct Expected {
    index: usize,
    name: String,
    ty: VarType,
    section: Section,
    mode: Mode,
    pg: usize,
    offset: usize,
    // Für die Gruppenprüfung: Größe und ob der Wert innerhalb eines
    // Elements liegen muss.
    size: usize,
    within_element: bool,
}

fn expected_mode(raw: &toml::Value) -> (Mode, usize) {
    let mode_name = get_str(raw, "mode");
    let size = match mode_name.as_str() {
        "direct" => (
            Mode::Direct {
                min: get_i64(raw, "min"),
                max: get_i64(raw, "max"),
            },
            scalar_size(&get_str(raw, "type")),
        ),
        "lookup" => (
            Mode::Lookup {
                table: get_u(raw, "table") as u8,
            },
            scalar_size(&get_str(raw, "type")),
        ),
        "array" => (
            Mode::Array {
                len: get_u(raw, "length") as u8,
            },
            get_u(raw, "length") * scalar_size(&get_str(raw, "type")),
        ),
        "bitset" => (
            Mode::Bitset {
                bit: get_u(raw, "bit") as u8,
            },
            scalar_size(&get_str(raw, "type")),
        ),
        "string" => (
            Mode::String {
                min: get_u(raw, "min_len") as u8,
                max: get_u(raw, "max_len") as u8,
                flags: get_u(raw, "flags") as u8,
            },
            // Die String-Länge wird als `max_len` gerechnet (inkl. des
            // letzten Zeichens); die Gruppe muss `offset + max_len`
            // aufnehmen, sonst läge der Wert nicht vollständig in ihr.
            get_u(raw, "max_len"),
        ),
        "identifier" => (
            Mode::Identifier {
                kind: 0, // wird unten in index-Reihenfolge aufgelöst
            },
            scalar_size(&get_str(raw, "type")),
        ),
        _ => panic!("unbekannter mode {mode_name}"),
    };
    size
}

fn check_keys(raw: &toml::Value, mode_name: &str) {
    let table = raw.as_table().expect("Wert ist ein Tabellenobjekt");
    let extra: &[&str] = match mode_name {
        "direct" => &["min", "max"],
        "lookup" => &["table"],
        "array" => &["length"],
        "bitset" => &["bit"],
        "string" => &["min_len", "max_len", "flags"],
        "identifier" => &["identifier_kind"],
        _ => panic!("unbekannter mode {mode_name}"),
    };
    for key in table.keys() {
        let known = matches!(
            key.as_str(),
            "index" | "name" | "type" | "section" | "mode" | "offset" | "field"
        ) || extra.contains(&key.as_str());
        assert!(known, "unbekannter Schlüssel {key} in {raw}");
    }
    for key in [
        "index", "name", "type", "section", "mode", "offset", "field",
    ] {
        assert!(table.contains_key(key), "fehlendes Feld {key} in {raw}");
    }
    for key in extra {
        assert!(table.contains_key(*key), "fehlendes Feld {key} in {raw}");
    }
}

#[test]
fn cli_table_matches_contracts() {
    let infos = pg_info();
    let pg_by_name: Vec<(&String, &PgInfo)> = infos.iter().map(|(n, i)| (n, i)).collect();

    // Lookup-Tabellen: Index-Reihenfolge 0..69, Werte exakt, leerer
    // Text bleibt leerer Text.
    let lookup_doc = parse_toml(&contracts_dir().join("lookup.toml"));
    let mut tables: Vec<(usize, Vec<String>)> = Vec::new();
    for raw in get_array(&lookup_doc, "tables") {
        let table = raw.as_table().expect("Tabelle ist ein Tabellenobjekt");
        assert_eq!(table.len(), 3, "Tabelle hat nur index, name, values");
        let values: Vec<String> = get_array(&raw, "values")
            .iter()
            .map(|v| v.as_str().expect("Lookup-Wert ist String").to_owned())
            .collect();
        tables.push((get_u(&raw, "index"), values));
    }
    tables.sort_by_key(|(index, _)| *index);
    assert_eq!(tables.len(), 70, "70 Lookup-Tabellen");
    assert_eq!(LOOKUP.len(), 70, "70 Einträge in LOOKUP");
    for (expected, (index, values)) in tables.iter().enumerate() {
        assert_eq!(*index, expected, "Lookup-Index {index} nicht lückenlos");
        let got: Vec<&str> = LOOKUP.get(expected).expect("LOOKUP-Eintrag").to_vec();
        let want: Vec<&str> = values.iter().map(String::as_str).collect();
        assert_eq!(got, want, "Lookup-Tabelle {index}");
    }

    // Alle CLI-Werte aus allen Vertragsdateien (ohne lookup.toml).
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(contracts_dir()).expect("Verträge lesen") {
        let path = entry.expect("Verzeichnis-Eintrag").path();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if name.as_deref() == Some("lookup.toml")
            || !name.as_deref().is_some_and(|n| n.ends_with(".toml"))
        {
            continue;
        }
        files.push(path);
    }
    files.sort();

    let mut expected: Vec<Expected> = Vec::new();
    for path in &files {
        let doc = parse_toml(path);
        assert_eq!(doc.as_table().expect("Vertrag ist Tabelle").len(), 3);
        let pg_name = get_str(&doc, "pg");
        let pgn = get_u(&doc, "pgn");
        let info = pg_by_name
            .iter()
            .find(|(name, _)| **name == pg_name)
            .expect("PG-Gruppe fehlt in pg/index.toml");
        assert_eq!(
            info.1.pgn, pgn,
            "{pg_name}: pgn passt nicht zu pg/index.toml"
        );
        let pg_pos = info.1.pos;
        for raw in get_array(&doc, "values") {
            let mode_name = get_str(&raw, "mode");
            check_keys(&raw, &mode_name);
            let section_text = get_str(&raw, "section");
            let (mode, size) = expected_mode(&raw);
            expected.push(Expected {
                index: get_u(&raw, "index"),
                name: get_str(&raw, "name"),
                ty: var_type(&get_str(&raw, "type")),
                section: section(&section_text),
                mode,
                pg: pg_pos,
                offset: get_u(&raw, "offset"),
                size,
                within_element: matches!(
                    section_text.as_str(),
                    "profile" | "rateprofile" | "battery_profile"
                ),
            });
        }
    }

    expected.sort_by_key(|e| e.index);
    assert_eq!(expected.len(), 699, "699 CLI-Werte");
    assert_eq!(CLI_VALUES.len(), 699, "699 Einträge in CLI_VALUES");
    assert_eq!(
        expected.iter().map(|e| e.index).collect::<Vec<_>>(),
        (0..699).collect::<Vec<_>>(),
        "Index-Reihenfolge ist lückenlos 0..698"
    );

    // `identifier_kind` als Text: in Reihenfolge des ersten Auftretens
    // nummerieren; als Integer: Wert übernehmen. Die Auflösung
    // geschieht über eine zweite Durchsicht der Dateien in der
    // bereits sortierten Reihenfolge der Erwartungswerte.
    let mut identifier_kinds: Vec<String> = Vec::new();
    let mut by_index: Vec<(usize, toml::Value)> = Vec::new();
    for path in &files {
        let doc = parse_toml(path);
        for raw in get_array(&doc, "values") {
            if get_str(&raw, "mode") == "identifier" {
                by_index.push((get_u(&raw, "index"), raw));
            }
        }
    }
    by_index.sort_by_key(|(index, _)| *index);
    let mut kinds_by_index: Vec<(usize, u8)> = Vec::new();
    for (index, raw) in &by_index {
        let kind = match raw.get("identifier_kind") {
            Some(v) => match v.as_integer() {
                Some(n) => n as u8,
                None => {
                    let text = v.as_str().expect("identifier_kind ist Integer oder Text");
                    match identifier_kinds.iter().position(|s| s == text) {
                        Some(k) => k as u8,
                        None => {
                            let k = identifier_kinds.len() as u8;
                            identifier_kinds.push(text.to_owned());
                            k
                        }
                    }
                }
            },
            None => panic!("identifier ohne identifier_kind"),
        };
        kinds_by_index.push((*index, kind));
    }
    for expected_entry in &mut expected {
        if let Mode::Identifier { kind } = &mut expected_entry.mode {
            *kind = kinds_by_index
                .iter()
                .find(|(index, _)| *index == expected_entry.index)
                .map(|(_, k)| *k)
                .expect("identifier_kind fehlt");
        }
    }

    for (expected_entry, got) in expected.iter().zip(CLI_VALUES.iter()) {
        assert_eq!(
            got.name, expected_entry.name,
            "Name bei index {}",
            expected_entry.index
        );
        assert_eq!(got.ty, expected_entry.ty, "index {}", expected_entry.index);
        assert_eq!(
            got.section, expected_entry.section,
            "index {}",
            expected_entry.index
        );
        assert_eq!(
            got.mode, expected_entry.mode,
            "index {}",
            expected_entry.index
        );
        assert_eq!(
            got.pg as usize, expected_entry.pg,
            "index {}",
            expected_entry.index
        );
        assert_eq!(
            got.offset as usize, expected_entry.offset,
            "index {}",
            expected_entry.index
        );
        // Jeder Eintrag liegt vollständig innerhalb seiner Gruppe.
        let info = pg_by_name
            .iter()
            .find(|(_, info)| info.pos == expected_entry.pg)
            .expect("PG-Gruppe für pg-Index");
        let limit = if expected_entry.within_element {
            info.1.element_size
        } else {
            info.1.element_size * info.1.length
        };
        assert!(
            expected_entry.offset + expected_entry.size <= limit,
            "index {}: offset {} + Größe {} überschreitet Gruppe ({limit})",
            expected_entry.index,
            expected_entry.offset,
            expected_entry.size
        );
    }
}
