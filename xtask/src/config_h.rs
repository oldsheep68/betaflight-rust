// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

/// Makros einer Board-`config.h` als Tabelle Name -> Text.
///
/// Kommentare werden lexikalisch entfernt (`/* … */` auch mehrzeilig
/// und `//` bis Zeilenende), dann werden Zeilen mit `\` am Ende
/// verbunden und `# define NAME [WERT]` gelesen. `#if` wird nicht
/// ausgewertet. Spätere `#define` desselben Namens überschreiben das
/// frühere. Danach wird je Makro höchstens 8 Runden aufgelöst:
/// äussere Klammern eines einzigen zusammengehörigen Paares entfernen
/// und, wenn der Text der Name eines anderen Makros mit nicht leerem
/// Wert ist, dessen Wert übernehmen. Ein `/*` in einer `//`-Zeile ist
/// Teil des Zeilenkommentars (kommt bei `STM32N657DK` vor).
pub struct Defines(BTreeMap<String, String>);

impl Defines {
    pub fn parse(text: &str) -> Self {
        let cleaned = strip_comments(text);
        let stripped = join_continuation_lines(&cleaned);

        let mut raw: BTreeMap<String, String> = BTreeMap::new();
        for line in &stripped {
            if let Some((name, value)) = parse_define(line) {
                raw.insert(name, value);
            }
        }

        let mut resolved: BTreeMap<String, String> = BTreeMap::new();
        for (name, value) in &raw {
            resolved.insert(name.clone(), resolve_value(&raw, name, value));
        }
        Self(resolved)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
}

fn strip_comments(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    let mut in_block = false;
    while let Some(c) = chars.next() {
        if in_block {
            // Zeilenumbrüche bleiben erhalten; fehlt ein
            // schliessendes `*/`, wird der Rest entfernt.
            if c == '\n' {
                out.push(c);
            } else if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                in_block = false;
            }
            continue;
        }
        if c == '/' {
            match chars.peek() {
                Some('*') => {
                    chars.next();
                    in_block = true;
                }
                Some('/') => {
                    chars.next();
                    // Bis zum Zeilenende überspringen, den
                    // Zeilenumbruch behalten.
                    for n in chars.by_ref() {
                        if n == '\n' {
                            out.push(n);
                            break;
                        }
                    }
                }
                _ => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn join_continuation_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut pending = false;
    for line in text.lines() {
        let trimmed = line.trim_end();
        if let Some(stripped) = trimmed.strip_suffix('\\') {
            current.push_str(stripped);
            pending = true;
        } else {
            current.push_str(line);
            lines.push(std::mem::take(&mut current));
            pending = false;
        }
    }
    if pending {
        lines.push(current);
    }
    lines
}

fn parse_define(line: &str) -> Option<(String, String)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'#' {
        return None;
    }
    i += 1;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i + 6 > bytes.len() || &line[i..i + 6] != "define" {
        return None;
    }
    i += 6;
    if i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        return None;
    }
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    if start == i {
        return None;
    }
    // `F(x)` direkt an den Namen ist ein Makro mit Parametern.
    if i < bytes.len() && bytes[i] == b'(' {
        return None;
    }
    let name = line[start..i].to_string();
    let value = line[i..].trim().to_string();
    Some((name, value))
}

fn is_single_wrapped(text: &str) -> bool {
    if text.len() < 2 || !text.starts_with('(') || !text.ends_with(')') {
        return false;
    }
    let mut depth = 0usize;
    for (idx, ch) in text.char_indices() {
        let is_last = idx + ch.len_utf8() == text.len();
        match ch {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
                if depth == 0 && !is_last {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn resolve_value(raw: &BTreeMap<String, String>, name: &str, value: &str) -> String {
    let mut cur = value.to_string();
    for _ in 0..8 {
        let mut changed = false;
        let trimmed = cur.trim();
        if is_single_wrapped(trimmed) {
            cur = trimmed[1..trimmed.len() - 1].trim().to_string();
            changed = true;
        }
        // Verweise auf das eigene Makro (z. B. `(NAME)`) lösen
        // nicht weiter auf.
        if cur != name {
            if let Some(target) = raw.get(&cur) {
                if !target.is_empty() && target != &cur {
                    cur = target.clone();
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    cur
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn find_root() -> PathBuf {
        let cwd = std::env::current_dir().expect("aktuelles Verzeichnis");
        for ancestor in cwd.ancestors() {
            if ancestor.join("spec/contracts/pg/index.toml").is_file()
                && ancestor.join("crates/bf-config/src/gen_pg.rs").exists()
            {
                return ancestor.to_path_buf();
            }
        }
        panic!("Workspace-Wurzel (spec/contracts/pg/index.toml) nicht gefunden");
    }

    #[test]
    fn config_h_value_and_no_value() {
        let d = Defines::parse("#define FC_TARGET_MCU STM32F405\n#define USE_ACC\n");
        assert_eq!(d.get("FC_TARGET_MCU"), Some("STM32F405"));
        assert_eq!(d.get("USE_ACC"), Some(""));
        assert!(d.has("USE_ACC"));
        assert_eq!(d.get("FEHLEND"), None);
        assert!(!d.has("FEHLEND"));
    }

    #[test]
    fn config_h_tab_as_separator() {
        let d =
            Defines::parse("#define\tFC_TARGET_MCU\tSTM32F405\n#\tdefine\tBOARD_NAME\tJHEF405PRO");
        assert_eq!(d.get("FC_TARGET_MCU"), Some("STM32F405"));
        assert_eq!(d.get("BOARD_NAME"), Some("JHEF405PRO"));
    }

    #[test]
    fn config_h_comments() {
        let text = concat!(
            "/* Kopfkommentar mit\n   #define INNER 1\n   und // drin */\n",
            "#define A 1 /* inline */\n",
            "#define B 2 // Zeilenkommentar\n",
            "// #define C 3\n",
            "#define D /* Block */ 4\n",
            "/* einzeilig #define E 5 */ #define F 6\n",
        );
        let d = Defines::parse(text);
        assert_eq!(d.get("A"), Some("1"));
        assert_eq!(d.get("B"), Some("2"));
        assert_eq!(d.get("D"), Some("4"));
        assert_eq!(d.get("F"), Some("6"));
        assert!(!d.has("INNER"));
        assert!(!d.has("C"));
        assert!(!d.has("E"));
    }

    #[test]
    fn config_h_block_marker_inside_line_comment() {
        // Wie bei STM32N657DK: `/*` in einer `//`-Zeile ist kein
        // Blockkommentar und darf den Rest der Datei nicht entfernen.
        let d = Defines::parse("// siehe /*_virtual.c.\n#define X 1\n");
        assert_eq!(d.get("X"), Some("1"));
    }

    #[test]
    fn config_h_timer_pin_mapping_jhef405pro() {
        let path = find_root().join("ref/betaflight/src/config/configs/JHEF/JHEF405PRO/config.h");
        let text = String::from_utf8_lossy(&fs::read(&path).expect("JHEF405PRO/config.h lesen"))
            .into_owned();
        let d = Defines::parse(&text);
        assert_eq!(d.get("FC_TARGET_MCU"), Some("STM32F405"));
        assert_eq!(d.get("BOARD_NAME"), Some("JHEF405PRO"));
        let mapping = d.get("TIMER_PIN_MAPPING").expect("TIMER_PIN_MAPPING");
        assert!(
            mapping.matches("TIMER_PIN_MAP(").count() >= 8,
            "TIMER_PIN_MAPPING: {mapping}"
        );
    }

    #[test]
    fn config_h_alias() {
        let d = Defines::parse("#define A B\n#define B 42\n");
        assert_eq!(d.get("A"), Some("42"));
        assert_eq!(d.get("B"), Some("42"));
    }

    #[test]
    fn config_h_chain() {
        let d = Defines::parse("#define A B\n#define B C\n#define C 7\n");
        assert_eq!(d.get("A"), Some("7"));
        assert_eq!(d.get("B"), Some("7"));
        assert_eq!(d.get("C"), Some("7"));
    }

    #[test]
    fn config_h_loop() {
        let d = Defines::parse("#define A B\n#define B A\n");
        // Die 8 Runden verhindern eine Endlosschleife.
        assert!(matches!(d.get("A"), Some("A") | Some("B")));
        assert!(matches!(d.get("B"), Some("A") | Some("B")));
    }

    #[test]
    fn config_h_parens() {
        let d = Defines::parse(
            "#define I2CDEV_3 (I2CDEV_3)\n#define SINGLE (X)\n#define MULTI (A) | (B)\n#define NESTED ((X))\n#define ALIAS (B)\n#define B 42\n",
        );
        assert_eq!(d.get("I2CDEV_3"), Some("I2CDEV_3"));
        assert_eq!(d.get("SINGLE"), Some("X"));
        assert_eq!(d.get("MULTI"), Some("(A) | (B)"));
        assert_eq!(d.get("NESTED"), Some("X"));
        assert_eq!(d.get("ALIAS"), Some("42"));
    }

    #[test]
    fn config_h_duplicate() {
        let d = Defines::parse("#define X 1\n#define X 2\n");
        assert_eq!(d.get("X"), Some("2"));
    }

    #[test]
    fn config_h_function_macro_ignored() {
        let d = Defines::parse("#define F(x) x + 1\n#define G (x)\n");
        assert!(!d.has("F"));
        assert_eq!(d.get("G"), Some("x"));
    }

    #[test]
    fn config_h_all_boards() {
        let configs = find_root().join("ref/betaflight/src/config/configs");
        let mut files: Vec<PathBuf> = Vec::new();
        for entry in fs::read_dir(&configs).expect("configs lesen") {
            let manufacturer = entry.expect("configs-Eintrag").path();
            if !manufacturer.is_dir() {
                continue;
            }
            for entry in fs::read_dir(&manufacturer).expect("Hersteller lesen") {
                let board = entry.expect("Hersteller-Eintrag").path();
                let config_h = board.join("config.h");
                if config_h.is_file() {
                    files.push(config_h);
                }
            }
        }
        files.sort();
        assert!(!files.is_empty(), "keine config.h gefunden");

        let mut f405_count = 0;
        for path in &files {
            let text =
                String::from_utf8_lossy(&fs::read(path).expect("config.h lesen")).into_owned();
            let d = Defines::parse(&text);
            assert!(
                d.get("FC_TARGET_MCU").is_some_and(|v| !v.is_empty()),
                "{}: kein FC_TARGET_MCU",
                path.display()
            );
            assert!(
                d.get("BOARD_NAME").is_some_and(|v| !v.is_empty()),
                "{}: kein BOARD_NAME",
                path.display()
            );
            if d.get("FC_TARGET_MCU") == Some("STM32F405") {
                f405_count += 1;
            }
        }
        assert_eq!(f405_count, 180);
    }
}
