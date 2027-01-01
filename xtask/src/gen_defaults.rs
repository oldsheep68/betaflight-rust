// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

/// `args[0]` ist der Name des Unterbefehls, `args[1]` darf `--check` sein.
pub fn run(args: &[String]) -> ExitCode {
    match generate(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gen-defaults: {e}");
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
    let base_value = parse_toml(&root.join("spec/contracts/defaults/base.toml"))?;
    let index_value = parse_toml(&root.join("spec/contracts/pg/index.toml"))?;
    let rendered = render(&base_value, &index_value)?;
    let formatted = format_with_rustfmt(&rendered)?;
    let out_path = root.join("crates/bf-config/src/gen_defaults.rs");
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
        println!("gen-defaults: {} geschrieben", out_path.display());
    }
    Ok(())
}

fn find_root() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("aktuelles Verzeichnis: {e}"))?;
    for ancestor in cwd.ancestors() {
        if ancestor.join("spec/contracts/defaults/base.toml").is_file()
            && ancestor.join("spec/contracts/pg/index.toml").is_file()
        {
            return Ok(ancestor.to_path_buf());
        }
    }
    Err("Workspace-Wurzel (spec/contracts/defaults/base.toml) nicht gefunden".to_string())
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

struct IndexEntry {
    pgn: usize,
    name: String,
    length: usize,
    element_size: usize,
    reset: String,
}

fn parse_hex(hex: &str, pgn: usize) -> Result<Vec<u8>, String> {
    if !hex.len().is_multiple_of(2) {
        return Err(format!(
            "base.toml: Gruppe {pgn}: bytes hat ungerade Hex-Länge"
        ));
    }
    let mut bytes: Vec<u8> = Vec::new();
    let mut chars = hex.chars();
    while let (Some(hi), Some(lo)) = (chars.next(), chars.next()) {
        let byte = u8::from_str_radix(&format!("{hi}{lo}"), 16)
            .map_err(|_| format!("base.toml: Gruppe {pgn}: ungültiges Hex in bytes"))?;
        bytes.push(byte);
    }
    Ok(bytes)
}

/// Erzeugt den Text von `gen_defaults.rs` aus `base.toml` und `index.toml`.
fn render(base: &toml::Value, index: &toml::Value) -> Result<String, String> {
    let raw_index = index
        .get("pg")
        .and_then(toml::Value::as_array)
        .ok_or("index.toml: kein Feld pg")?;
    let mut index_entries: Vec<IndexEntry> = Vec::new();
    for entry in raw_index {
        index_entries.push(IndexEntry {
            pgn: get_u(entry, "pgn").map_err(|e| format!("index.toml: {e}"))?,
            name: get_str(entry, "name").map_err(|e| format!("index.toml: {e}"))?,
            length: get_u(entry, "length").map_err(|e| format!("index.toml: {e}"))?,
            element_size: get_u(entry, "element_size").map_err(|e| format!("index.toml: {e}"))?,
            reset: get_str(entry, "reset").map_err(|e| format!("index.toml: {e}"))?,
        });
    }

    let raw_groups = base
        .get("group")
        .and_then(toml::Value::as_array)
        .ok_or("base.toml: kein Feld group")?;

    let mut entries: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut seen: Vec<usize> = Vec::new();
    for group in raw_groups {
        let pgn = get_u(group, "pgn").map_err(|e| format!("base.toml: {e}"))?;
        if pgn > u16::MAX as usize {
            return Err(format!("base.toml: Gruppe {pgn}: pgn passt nicht in u16"));
        }
        let info = index_entries
            .iter()
            .find(|entry| entry.pgn == pgn)
            .ok_or(format!("base.toml: unbekannte PGN {pgn}"))?;
        if info.reset != "function" {
            return Err(format!(
                "base.toml: Gruppe {pgn} ({}) hat reset \"{}\" statt \"function\"",
                info.name, info.reset
            ));
        }
        if seen.contains(&pgn) {
            return Err(format!("base.toml: doppelte PGN {pgn}"));
        }
        seen.push(pgn);
        let hex = get_str(group, "bytes").map_err(|e| format!("base.toml: {e}"))?;
        let bytes = parse_hex(&hex, pgn)?;
        let expected = info.length * info.element_size;
        if bytes.len() != expected {
            return Err(format!(
                "base.toml: Gruppe {pgn} hat {} Bytes, erwartet {} (length * element_size)",
                bytes.len(),
                expected
            ));
        }
        entries.push((pgn, bytes));
    }
    if entries.is_empty() {
        return Err("base.toml: keine Gruppen".to_string());
    }
    for entry in &index_entries {
        if entry.reset == "function" && !seen.contains(&entry.pgn) {
            return Err(format!(
                "base.toml: Gruppe {} ({}) mit reset \"function\" fehlt",
                entry.pgn, entry.name
            ));
        }
    }

    entries.sort_by_key(|entry| entry.0);

    let mut generated = String::new();
    generated.push_str("// SPDX-License-Identifier: GPL-3.0-or-later\n");
    generated.push_str("// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c\n\n");
    generated.push_str("/// (PGN, Inhalt), aufsteigend nach PGN\n");
    generated.push_str("pub static BASE_DEFAULTS: &[(u16, &[u8])] = &[\n");
    for (pgn, bytes) in &entries {
        let rendered: Vec<String> = bytes.iter().map(|b| format!("0x{b:02x}")).collect();
        generated.push_str(&format!("    ({pgn}, &[{}]),\n", rendered.join(", ")));
    }
    generated.push_str("];\n");
    Ok(generated)
}

fn format_with_rustfmt(content: &str) -> Result<String, String> {
    let mut child = Command::new("rustfmt")
        .arg("--edition")
        .arg("2021")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("rustfmt: {e}"))?;
    let stdin = child
        .stdin
        .as_mut()
        .ok_or("rustfmt: keine Standard-Eingabe")?;
    stdin
        .write_all(content.as_bytes())
        .map_err(|e| format!("rustfmt: {e}"))?;
    let output = child
        .wait_with_output()
        .map_err(|e| format!("rustfmt: {e}"))?;
    if !output.status.success() {
        return Err(format!("rustfmt: Exit-Status {}", output.status));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("rustfmt: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> toml::Value {
        toml::from_str(text).expect("Test-TOML muss gültig sein")
    }

    fn index() -> toml::Value {
        parse(
            r#"pg = [
  { pgn = 6, name = "motorConfig", version = 3, length = 1, element_size = 2, reset = "function" },
  { pgn = 10, name = "gyroConfig", version = 10, length = 1, element_size = 2, reset = "function" },
  { pgn = 5, name = "blackboxConfig", version = 4, length = 1, element_size = 2, reset = "template" },
]"#,
        )
    }

    fn base() -> toml::Value {
        parse(
            r#"[[group]]
pgn = 10
name = "gyroConfig"
bytes = "0304"

[[group]]
pgn = 6
name = "motorConfig"
bytes = "0102"
"#,
        )
    }

    #[test]
    fn gen_defaults_valid_sorted() {
        let rendered = render(&base(), &index()).expect("gültige Eingabe muss gelingen");
        assert!(rendered.contains("pub static BASE_DEFAULTS: &[(u16, &[u8])] = &"));
        let pos6 = rendered.find("(6, &[0x01, 0x02])").expect("PGN 6 fehlt");
        let pos10 = rendered.find("(10, &[0x03, 0x04])").expect("PGN 10 fehlt");
        assert!(pos6 < pos10, "Einträge müssen aufsteigend nach PGN stehen");
    }

    #[test]
    fn gen_defaults_unknown_pgn() {
        let base = parse(
            r#"[[group]]
pgn = 999
name = "unknownConfig"
bytes = "0102"

[[group]]
pgn = 6
name = "motorConfig"
bytes = "0102"

[[group]]
pgn = 10
name = "gyroConfig"
bytes = "0304"
"#,
        );
        assert!(
            render(&base, &index()).is_err(),
            "unbekannte PGN muss Fehler sein"
        );
    }

    #[test]
    fn gen_defaults_duplicate_pgn() {
        let base = parse(
            r#"[[group]]
pgn = 6
name = "motorConfig"
bytes = "0102"

[[group]]
pgn = 6
name = "motorConfig"
bytes = "0102"

[[group]]
pgn = 10
name = "gyroConfig"
bytes = "0304"
"#,
        );
        assert!(
            render(&base, &index()).is_err(),
            "doppelte PGN muss Fehler sein"
        );
    }

    #[test]
    fn gen_defaults_wrong_length() {
        let base = parse(
            r#"[[group]]
pgn = 6
name = "motorConfig"
bytes = "01"

[[group]]
pgn = 10
name = "gyroConfig"
bytes = "0304"
"#,
        );
        assert!(
            render(&base, &index()).is_err(),
            "falsche Länge muss Fehler sein"
        );
    }

    #[test]
    fn gen_defaults_invalid_hex() {
        let base = parse(
            r#"[[group]]
pgn = 6
name = "motorConfig"
bytes = "010g"

[[group]]
pgn = 10
name = "gyroConfig"
bytes = "0304"
"#,
        );
        assert!(
            render(&base, &index()).is_err(),
            "ungültiges Hex muss Fehler sein"
        );
    }

    #[test]
    fn gen_defaults_non_function_reset() {
        let base = parse(
            r#"[[group]]
pgn = 6
name = "motorConfig"
bytes = "0102"

[[group]]
pgn = 10
name = "gyroConfig"
bytes = "0304"

[[group]]
pgn = 5
name = "blackboxConfig"
bytes = "0506"
"#,
        );
        assert!(
            render(&base, &index()).is_err(),
            "Gruppe ohne Reset-Funktion muss Fehler sein"
        );
    }

    #[test]
    fn gen_defaults_missing_group() {
        let base = parse(
            r#"[[group]]
pgn = 6
name = "motorConfig"
bytes = "0102"
"#,
        );
        assert!(
            render(&base, &index()).is_err(),
            "fehlende Gruppe muss Fehler sein"
        );
    }
}
