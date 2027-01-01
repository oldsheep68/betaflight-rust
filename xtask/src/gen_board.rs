// SPDX-License-Identifier: GPL-3.0-or-later

use crate::board_rules::{base_groups, board_groups_for_config, Groups};
use crate::config_h::Defines;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

/// `args[0]` ist der Name des Unterbefehls, `args[1]` das Board,
/// `args[2]` darf sein:
/// - `--check`: nur prüfen, ob die erzeugten Dateien aktuell sind
/// - `--dump`: alle Gruppen ausgeben, nichts schreiben
/// - `--rules`: wie `--dump`, aber aus den Makroregeln statt aus den Werten des C-Originals
/// - `--from <Datei>`: Ausgabe von `spec/tools/c_defaults.py` übernehmen, dann erzeugen
/// - `--store <Datei>`: wie `--from`, aber nur die Werte ablegen, keine Rust-Datei schreiben
pub fn run(args: &[String]) -> ExitCode {
    match generate(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gen-board: {e}");
            ExitCode::FAILURE
        }
    }
}

fn generate(args: &[String]) -> Result<(), String> {
    let board = match args.get(1) {
        Some(arg) if arg == "--check" => return Err("Board fehlt".to_string()),
        Some(arg) => arg.clone(),
        None => return Err("Board fehlt".to_string()),
    };
    let option = args.get(2).map(String::as_str);
    let rules = option == Some("--rules");
    let dump = rules || option == Some("--dump");
    let from = match (option, args.get(3)) {
        (Some("--from" | "--store"), Some(path)) => Some(path),
        (Some(o @ ("--from" | "--store")), None) => return Err(format!("{o} braucht eine Datei")),
        _ => None,
    };
    let check = match args.get(2) {
        Some(arg) if arg == "--check" => true,
        Some(_) if dump || from.is_some() => false,
        Some(arg) => return Err(format!("unbekannte Option: {arg}")),
        None => false,
    };
    if args.len() > if from.is_some() { 4 } else { 3 } {
        return Err("zu viele Argumente".to_string());
    }
    let root = find_root()?;
    let config_path = find_config_h(&root, &board)?;
    let text =
        fs::read_to_string(&config_path).map_err(|e| format!("{}: {e}", config_path.display()))?;
    validate_mcu(&board, Defines::parse(&text).get("FC_TARGET_MCU"))?;

    let base = base_groups(&root)?;
    let table = parse_toml(&root.join("spec/contracts/defaults/board-macros.toml"))?;
    let by_rules = board_groups_for_config(&base, &table, &config_path).and_then(|mut groups| {
        let defines = Defines::parse(&text);
        apply_mcu(&mut groups, defines.get("FC_TARGET_MCU").unwrap_or(""))?;
        Ok(groups)
    });
    let stored = root.join(format!("spec/contracts/defaults/boards/{board}.txt"));
    let board_groups = if rules {
        by_rules?
    } else {
        // Die Regeln liefern nur noch die Gruppen, die C auf diesem Board nicht einbaut (z. B. Kompass, SD-Karte).
        let below = by_rules.unwrap_or_else(|e| {
            eprintln!("gen-board: {board}: {e}");
            base.clone()
        });
        if let Some(path) = from {
            let dump = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
            let dump = if Defines::parse(&text).get("FC_TARGET_MCU") == Some("STM32G474") {
                from_g474(&dump)?
            } else {
                dump
            };
            fs::write(&stored, import(&base, &below, &dump)?)
                .map_err(|e| format!("{}: {e}", stored.display()))?;
        }
        if stored.is_file() {
            let values =
                fs::read_to_string(&stored).map_err(|e| format!("{}: {e}", stored.display()))?;
            overlay(&below, &values)?
        } else {
            eprintln!("gen-board: {board}: keine Werte aus C, die Makroregeln sind unvollständig");
            below
        }
    };
    if option == Some("--store") {
        return Ok(());
    }
    if dump {
        // Gleiche Form wie `spec/tools/c_defaults.py`
        for (pgn, bytes) in &board_groups {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            println!("{pgn} {hex}");
        }
        return Ok(());
    }
    let patches = diff_groups(&base, &board_groups)?;
    let file_name = board.to_lowercase();
    let rendered = render_board(&board, &patches);
    let formatted = format_with_rustfmt(&rendered)?;

    let boards_dir = root.join("crates/bf-config/src/boards");
    let out_path = boards_dir.join(format!("{file_name}.rs"));
    let mod_rendered = render_mod(&existing_board_names(&boards_dir)?, &file_name);
    let mod_formatted = format_with_rustfmt(&mod_rendered)?;
    let mod_path = boards_dir.join("mod.rs");

    if check {
        let existing =
            fs::read_to_string(&out_path).map_err(|e| format!("{}: {e}", out_path.display()))?;
        if existing != formatted {
            return Err(format!(
                "{} weicht von der erzeugten Datei ab",
                out_path.display()
            ));
        }
        let existing_mod =
            fs::read_to_string(&mod_path).map_err(|e| format!("{}: {e}", mod_path.display()))?;
        if existing_mod != mod_formatted {
            return Err(format!(
                "{} weicht von der erzeugten Datei ab",
                mod_path.display()
            ));
        }
    } else {
        fs::create_dir_all(&boards_dir).map_err(|e| format!("{}: {e}", boards_dir.display()))?;
        fs::write(&out_path, &formatted).map_err(|e| format!("{}: {e}", out_path.display()))?;
        println!("gen-board: {} geschrieben", out_path.display());
        fs::write(&mod_path, &mod_formatted).map_err(|e| format!("{}: {e}", mod_path.display()))?;
        println!("gen-board: {} geschrieben", mod_path.display());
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

/// Sucht `ref/betaflight/src/config/configs/*/<BOARD>/config.h`.
/// Genau ein Treffer, sonst Fehler.
fn find_config_h(root: &Path, board: &str) -> Result<PathBuf, String> {
    let configs_dir = root.join("ref/betaflight/src/config/configs");
    let entries =
        fs::read_dir(&configs_dir).map_err(|e| format!("{}: {e}", configs_dir.display()))?;
    let mut hits: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", configs_dir.display()))?;
        let candidate = entry.path().join(board).join("config.h");
        if candidate.is_file() {
            hits.push(candidate);
        }
    }
    match hits.len() {
        0 => Err(format!(
            "Board {board}: keine config.h unter {}",
            configs_dir.display()
        )),
        1 => Ok(hits.remove(0)),
        n => Err(format!(
            "Board {board}: {n} config.h unter {}",
            configs_dir.display()
        )),
    }
}

fn validate_mcu(board: &str, mcu: Option<&str>) -> Result<(), String> {
    match mcu {
        Some("STM32F405" | "STM32F411" | "STM32G474") => Ok(()),
        Some(other) => Err(format!(
            "Board {board}: FC_TARGET_MCU {other}: nur STM32F405, STM32F411 und STM32G474 unterstützt"
        )),
        None => Err(format!(
            "Board {board}: FC_TARGET_MCU fehlt: nur STM32F405, STM32F411 und STM32G474 unterstützt"
        )),
    }
}

/// Vorgaben, die vom Chip statt vom Board abhängen; `base.toml` stammt vom STM32F405.
///
/// C für den F411: `TARGET_BOARD_IDENTIFIER` und `DEFAULT_MOTOR_DSHOT_SPEED` (DSHOT300) in
/// `src/platform/STM32/target/STM32F411/target.h`, `DEFAULT_CPU_OVERCL5K` 1 in
/// `src/platform/STM32/include/platform/platform.h:444`, `SCHEDULER_RELAX_RX` und `…_OSD` 1 (Zeile 438).
fn apply_mcu(groups: &mut Groups, mcu: &str) -> Result<(), String> {
    if mcu != "STM32F411" {
        return Ok(());
    }
    let patches: [(u16, usize, &[u8]); 4] = [
        (6, 2, &[6]),
        (18, 7, b"F411"),
        (18, 5, &[1]),
        (556, 0, &[1, 0, 1, 0]),
    ];
    for (pgn, offset, bytes) in patches {
        groups
            .get_mut(&pgn)
            .and_then(|g| g.get_mut(offset..offset + bytes.len()))
            .ok_or_else(|| format!("PGN {pgn}: Offset {offset} fehlt"))?
            .copy_from_slice(bytes);
    }
    Ok(())
}

/// Zeilen "pgn hex" lesen; `#` beginnt einen Kommentar.
fn parse_dump(dump: &str) -> Result<Vec<(u16, Vec<u8>)>, String> {
    dump.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|line| {
            let (pgn, hex) = line
                .split_once(' ')
                .ok_or_else(|| format!("Zeile {line:?}"))?;
            let pgn = pgn.parse().map_err(|_| format!("PGN {pgn:?}"))?;
            if !hex.is_ascii() || hex.len() % 2 != 0 {
                return Err(format!("PGN {pgn}: kein Hex"));
            }
            let bytes = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16))
                .collect::<Result<_, _>>()
                .map_err(|_| format!("PGN {pgn}: kein Hex"))?;
            Ok((pgn, bytes))
        })
        .collect()
}

/// Legt die gespeicherten Werte aus dem C-Original über `below`.
fn overlay(below: &Groups, dump: &str) -> Result<Groups, String> {
    let mut groups = below.clone();
    for (pgn, bytes) in parse_dump(dump)? {
        let group = groups
            .get_mut(&pgn)
            .filter(|g| g.len() == bytes.len())
            .ok_or_else(|| format!("PGN {pgn}: unbekannt oder falsche Länge"))?;
        *group = bytes;
    }
    Ok(groups)
}

const PGN_OSD_CONFIG: u16 = 501;
/// Der G474 führt in vier Gruppen mehr oder weniger Einheiten als der F405, dessen Aufbau der Port für alle Chips
/// benutzt (D-12). Fällt dabei eine belegte Einheit weg, ist das ein Fehler.
///
/// C: `RESOURCE_SERIAL_COUNT` und `USE_INVERTER` (pg/serial_uart.h), `ADCDEV_COUNT`, `I2CDEV_COUNT`, `SPIDEV_COUNT`
fn from_g474(dump: &str) -> Result<String, String> {
    let mut text = String::new();
    for (pgn, bytes) in parse_dump(dump)? {
        // Länge in C, behaltene Bytes, Länge im Port, Pins der wegfallenden Einheiten
        let (len, keep, size, lost): (_, _, _, &[usize]) = match pgn {
            // UART1 bis 5 und LPUART1 je Richtung, kein Inverter
            509 => (12, 12, 18, &[5, 11]),
            // DMA-Angaben für Wandler 1 bis 3 statt 1 bis 5
            510 => (26, 23, 24, &[]),
            // I2C1 bis 3 statt 1 bis 4; I2C4 ist frei, wenn es keine Pins hat
            518 => (24, 18, 18, &[18, 19]),
            520 => (20, 15, 15, &[15, 16, 17]),
            _ => (bytes.len(), bytes.len(), bytes.len(), &[]),
        };
        if bytes.len() != len {
            return Err(format!("PGN {pgn}: {} statt {len} Bytes", bytes.len()));
        }
        if lost.iter().any(|&at| bytes[at] != 0) {
            return Err(format!("PGN {pgn}: eine Einheit fehlt im Port"));
        }
        let mut out = bytes;
        out.truncate(keep);
        out.resize(size, 0);
        // `osd_use_quick_menu` (an) und `osd_show_spec_prearm` (aus) fehlen auf dem G4. C: osd.h:415-420
        if pgn == PGN_OSD_CONFIG && out.len() == 120 {
            out.truncate(119);
            out.splice(115..115, [1, 0]);
            out.resize(124, 0);
        }
        let hex: String = out.iter().map(|b| format!("{b:02x}")).collect();
        text.push_str(&format!("{pgn} {hex}\n"));
    }
    Ok(text)
}

const PGN_MIXER_CONFIG: u16 = 20;
const PGN_GYRO_DEVICE_CONFIG: u16 = 540;

/// Macht aus der Ausgabe von `c_defaults.py` die gespeicherte Datei: alle Gruppen, die von `base.toml` oder von den
/// Regeln abweichen. Lässt C auf einem kleinen Chip Felder weg, bleiben die Werte der Regeln; bei `mixerConfig` fehlt
/// nur das Ende, der Anfang wird übernommen. Von mehreren Gyros kennt der Port erst den ersten.
fn import(base: &Groups, below: &Groups, dump: &str) -> Result<String, String> {
    let mut text = String::from(
        "# Vorgaben aus dem C-Original (spec/tools/c_defaults.py). Gruppen, die hier fehlen, gleichen base.toml.\n",
    );
    for (pgn, mut bytes) in parse_dump(dump)? {
        let (Some(neutral), Some(rule)) = (base.get(&pgn), below.get(&pgn)) else {
            text.push_str(&format!("# {pgn}: im Port noch nicht vorhanden\n"));
            continue;
        };
        if pgn == PGN_MIXER_CONFIG && bytes.len() < rule.len() {
            bytes.extend_from_slice(&rule[bytes.len()..]);
        }
        if pgn == PGN_GYRO_DEVICE_CONFIG && bytes.len() > rule.len() {
            text.push_str(&format!(
                "# {pgn}: weitere Gyros fehlen: {:02x?}\n",
                &bytes[rule.len()..]
            ));
            bytes.truncate(rule.len());
        }
        if bytes.len() != rule.len() {
            let (c, here) = (bytes.len(), rule.len());
            text.push_str(&format!(
                "# {pgn}: in C {c} statt {here} Bytes, Werte aus den Regeln\n"
            ));
            continue;
        }
        if bytes != *neutral || bytes != *rule {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            text.push_str(&format!("{pgn} {hex}\n"));
        }
    }
    Ok(text)
}

#[derive(Clone, Debug, PartialEq)]
struct PatchData {
    pgn: u16,
    offset: u16,
    bytes: Vec<u8>,
}

/// Vergleicht `board_groups` mit `base_groups`: Je zusammenhängendem
/// Bereich abweichender Bytes ein Patch, nach PGN und Offset sortiert
/// (die `BTreeMap` gibt die PGNs aufsteigend, die Offsets werden
/// aufsteigend durchlaufen).
fn diff_groups(base: &Groups, board: &Groups) -> Result<Vec<PatchData>, String> {
    let mut patches: Vec<PatchData> = Vec::new();
    for (pgn, base_bytes) in base {
        let Some(board_bytes) = board.get(pgn) else {
            return Err(format!("PGN {pgn}: fehlt in board_groups"));
        };
        if base_bytes.len() != board_bytes.len() {
            return Err(format!(
                "PGN {pgn}: Länge {n} in board_groups, {m} in base_groups",
                n = board_bytes.len(),
                m = base_bytes.len()
            ));
        }
        let mut start: Option<usize> = None;
        for i in 0..base_bytes.len() {
            let differs = base_bytes.get(i) != board_bytes.get(i);
            match (start, differs) {
                (None, true) => start = Some(i),
                (Some(s), false) => {
                    patches.push(PatchData {
                        pgn: *pgn,
                        offset: s as u16,
                        bytes: board_bytes.get(s..i).unwrap_or(&[]).to_vec(),
                    });
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(s) = start {
            patches.push(PatchData {
                pgn: *pgn,
                offset: s as u16,
                bytes: board_bytes.get(s..).unwrap_or(&[]).to_vec(),
            });
        }
    }
    for pgn in board.keys() {
        if !base.contains_key(pgn) {
            return Err(format!("PGN {pgn}: fehlt in base_groups"));
        }
    }
    Ok(patches)
}

/// Erzeugt den Text der Board-Datei aus den Patches.
fn render_board(name: &str, patches: &[PatchData]) -> String {
    let mut generated = String::new();
    generated.push_str("// SPDX-License-Identifier: GPL-3.0-or-later\n");
    generated.push_str("// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c\n\n");
    generated.push_str("use crate::board::{BoardDefaults, Patch};\n\n");
    generated.push_str(&format!(
        "pub static {name}: BoardDefaults = BoardDefaults {{\n"
    ));
    generated.push_str(&format!("    name: \"{name}\",\n"));
    if patches.is_empty() {
        generated.push_str("    patches: &[],\n");
    } else {
        generated.push_str("    patches: &[\n");
        for patch in patches {
            let rendered: Vec<String> = patch.bytes.iter().map(|b| format!("0x{b:02x}")).collect();
            generated.push_str(&format!(
                "        Patch {{ pgn: {}, offset: {}, bytes: &[{}] }},\n",
                patch.pgn,
                patch.offset,
                rendered.join(", ")
            ));
        }
        generated.push_str("    ],\n");
    }
    generated.push_str("};\n");
    generated
}

/// Erzeugt `boards/mod.rs` für alle vorhandenen Board-Dateien
/// (Dateistämme, alphabetisch) plus das gerade erzeugte Board.
fn render_mod(existing: &[String], target: &str) -> String {
    let mut names: Vec<String> = existing.to_vec();
    if !names.contains(&target.to_string()) {
        names.push(target.to_string());
    }
    names.sort();
    let mut generated = String::new();
    generated.push_str("// SPDX-License-Identifier: GPL-3.0-or-later\n");
    generated.push_str("// Portiert aus Betaflight 2026.12.2, src/main/pg/pg.c\n\n");
    for name in &names {
        generated.push_str(&format!("pub mod {name};\n"));
    }
    generated
}

/// Dateistämme der vorhandenen Board-Dateien im Verzeichnis
/// (ohne `mod.rs`), alphabetisch.
fn existing_board_names(boards_dir: &Path) -> Result<Vec<String>, String> {
    if !boards_dir.is_dir() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(boards_dir).map_err(|e| format!("{}: {e}", boards_dir.display()))?;
    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", boards_dir.display()))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "mod.rs" || !name.ends_with(".rs") {
            continue;
        }
        let Some(stem) = name.strip_suffix(".rs") else {
            continue;
        };
        names.push(stem.to_string());
    }
    names.sort();
    Ok(names)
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

    fn groups(pairs: &[(u16, &[u8])]) -> Groups {
        let mut map = Groups::new();
        for (pgn, bytes) in pairs {
            map.insert(*pgn, bytes.to_vec());
        }
        map
    }

    #[test]
    fn gen_board_diff_contiguous_ranges() {
        let base = groups(&[(5, &[0, 1, 2, 3, 4]), (6, &[0, 0, 0])]);
        let board = groups(&[(5, &[9, 1, 8, 8, 4]), (6, &[0, 7, 0])]);
        let patches = diff_groups(&base, &board).expect("Diff muss gelingen");
        assert_eq!(
            patches,
            vec![
                PatchData {
                    pgn: 5,
                    offset: 0,
                    bytes: vec![9],
                },
                PatchData {
                    pgn: 5,
                    offset: 2,
                    bytes: vec![8, 8],
                },
                PatchData {
                    pgn: 6,
                    offset: 1,
                    bytes: vec![7],
                },
            ]
        );
    }

    #[test]
    fn g474_groups_become_f405_groups() {
        let hex = |n: usize| (1..=n).map(|b| format!("{b:02x}")).collect::<String>();
        let serial = "19122a3a00001a132b3b0000";
        let i2c = format!("{}000020032000", hex(18));
        let spi = format!("{}000000ffff", hex(15));
        let dump = format!(
            "6 0102\n509 {serial}\n510 {}\n518 {i2c}\n520 {spi}\n",
            hex(26)
        );
        let out = from_g474(&dump).expect("Umrechnung muss gelingen");
        let want = format!(
            "6 0102\n509 {serial}000000000000\n510 {}00\n518 {}\n520 {}\n",
            hex(23),
            hex(18),
            hex(15)
        );
        assert_eq!(out, want);

        let out = from_g474(&format!("501 {}", hex(120))).expect("OSD");
        let all = hex(120);
        let (head, tail) = (&all[..230], &all[230..238]);
        assert_eq!(out, format!("501 {head}0100{tail}000000\n"));

        // belegte LPUART, I2C4 oder SPI4 und falsche Längen
        for bad in [
            "509 19122a3a00011a132b3b0000".to_string(),
            "509 19122a3a00001a132b3b0001".to_string(),
            format!("518 {}010020032000", hex(18)),
            format!("518 {}000120032000", hex(18)),
            format!("520 {}010000ffff", hex(15)),
            format!("520 {}000001ffff", hex(15)),
            format!("510 {}", hex(24)),
        ] {
            assert!(from_g474(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn values_from_c_win_over_the_rules() {
        let base = groups(&[
            (5, &[1, 2, 3]),
            (6, &[7]),
            (9, &[4]),
            (20, &[0, 0, 5]),
            (31, &[1, 2]),
        ]);
        let rules = groups(&[
            (5, &[9, 2, 3]),
            (6, &[8]),
            (9, &[6]),
            (20, &[0, 0, 5]),
            (31, &[1, 2]),
        ]);
        // 6 gleicht base, aber nicht den Regeln; 9 fehlt in C; 20 und 31 sind in C kürzer
        let text = import(&base, &rules, "5 01ff03\n6 07\n20 0301\n31 09\n").unwrap();
        let got = overlay(&rules, &text).unwrap();
        let want = groups(&[
            (5, &[1, 255, 3]),
            (6, &[7]),
            (9, &[6]),
            (20, &[3, 1, 5]),
            (31, &[1, 2]),
        ]);
        assert_eq!(got, want);
        assert!(text.contains("# 31: in C 1 statt 2 Bytes"), "{text}");
        for bad in [
            "5 01ff",
            "5 01ff0304",
            "7 00",
            "x 00",
            "5",
            "6 zz",
            "6 0",
            "6 ä",
        ] {
            assert!(overlay(&rules, bad).is_err(), "{bad}");
        }
        assert!(import(&base, &rules, "7 00")
            .unwrap()
            .contains("# 7: im Port noch nicht"));
        let base = groups(&[(540, &[0, 0])]);
        let text = import(&base, &base, "540 01020304").unwrap();
        assert!(
            text.contains("540 0102\n") && text.contains("fehlen: [03, 04]"),
            "{text}"
        );
    }

    #[test]
    fn gen_board_diff_no_differences() {
        let base = groups(&[(5, &[1, 2, 3])]);
        let board = groups(&[(5, &[1, 2, 3])]);
        assert_eq!(
            diff_groups(&base, &board).expect("Diff muss gelingen"),
            Vec::<PatchData>::new()
        );
    }

    #[test]
    fn gen_board_diff_trailing_difference() {
        let base = groups(&[(5, &[1, 2, 3])]);
        let board = groups(&[(5, &[1, 2, 9])]);
        assert_eq!(
            diff_groups(&base, &board).expect("Diff muss gelingen"),
            vec![PatchData {
                pgn: 5,
                offset: 2,
                bytes: vec![9],
            }]
        );
    }

    #[test]
    fn gen_board_diff_length_mismatch_is_error() {
        let base = groups(&[(5, &[1, 2])]);
        let board = groups(&[(5, &[1])]);
        assert!(
            diff_groups(&base, &board).is_err(),
            "Längenunterschied muss Fehler sein"
        );
    }

    #[test]
    fn gen_board_diff_missing_pgn_is_error() {
        let base = groups(&[(5, &[1]), (6, &[1])]);
        let board = groups(&[(5, &[1])]);
        assert!(
            diff_groups(&base, &board).is_err(),
            "fehlende PGN muss Fehler sein"
        );
        let base = groups(&[(5, &[1])]);
        let board = groups(&[(5, &[1]), (6, &[1])]);
        assert!(
            diff_groups(&base, &board).is_err(),
            "zusätzliche PGN muss Fehler sein"
        );
    }

    #[test]
    fn gen_board_render_board_text() {
        let rendered = render_board(
            "JHEF405PRO",
            &[
                PatchData {
                    pgn: 5,
                    offset: 5,
                    bytes: vec![0x01, 0x02],
                },
                PatchData {
                    pgn: 6,
                    offset: 8,
                    bytes: vec![0x23],
                },
            ],
        );
        assert!(rendered.contains("pub static JHEF405PRO: BoardDefaults = BoardDefaults {"));
        assert!(rendered.contains("name: \"JHEF405PRO\""));
        assert!(rendered.contains("Patch { pgn: 5, offset: 5, bytes: &[0x01, 0x02] }"));
        assert!(rendered.contains("Patch { pgn: 6, offset: 8, bytes: &[0x23] }"));
        let empty = render_board("EMPTY", &[]);
        assert!(empty.contains("patches: &[],"));
    }

    #[test]
    fn gen_board_render_mod_sorted_and_target_added() {
        let rendered = render_mod(&["beta".to_string(), "alpha".to_string()], "jhef405pro");
        let pos_alpha = rendered.find("pub mod alpha;").expect("alpha fehlt");
        let pos_beta = rendered.find("pub mod beta;").expect("beta fehlt");
        let pos_target = rendered
            .find("pub mod jhef405pro;")
            .expect("jhef405pro fehlt");
        assert!(pos_alpha < pos_beta && pos_beta < pos_target);
        let again = render_mod(&["jhef405pro".to_string()], "jhef405pro");
        assert_eq!(again.matches("pub mod jhef405pro;").count(), 1);
    }

    #[test]
    fn gen_board_unknown_board_is_error() {
        let root = find_root().expect("Workspace-Wurzel");
        assert!(
            find_config_h(&root, "KEIN_BOARD").is_err(),
            "unbekanntes Board muss Fehler sein"
        );
    }

    #[test]
    fn gen_board_wrong_mcu_is_error() {
        assert!(
            validate_mcu("TEST", Some("STM32F7")).is_err_and(|e| e.contains("nur STM32F405")),
            "anderer MCU muss Fehler mit 'nur STM32F405' sein"
        );
        assert!(
            validate_mcu("TEST", None).is_err_and(|e| e.contains("nur STM32F405")),
            "fehlender MCU muss Fehler mit 'nur STM32F405' sein"
        );
        assert!(validate_mcu("TEST", Some("STM32F405")).is_ok());
        assert!(validate_mcu("TEST", Some("STM32F411")).is_ok());
    }

    #[test]
    fn mcu_defaults_of_f411() {
        let base = base_groups(&find_root().unwrap()).unwrap();
        let mut f405 = base.clone();
        apply_mcu(&mut f405, "STM32F405").unwrap();
        assert_eq!(f405, base);
        let mut f411 = base.clone();
        apply_mcu(&mut f411, "STM32F411").unwrap();
        let changed: Vec<_> = diff_groups(&base, &f411)
            .unwrap()
            .into_iter()
            .map(|p| (p.pgn, p.offset))
            .collect();
        assert_eq!(changed.first(), Some(&(6, 2)));
        assert!(changed
            .iter()
            .skip(1)
            .all(|(pgn, _)| [18, 556].contains(pgn)));
        assert_eq!(f411.get(&556).unwrap()[..4], [1, 0, 1, 0]);
        let text = f411.get(&18).unwrap();
        assert!(text.windows(4).any(|w| w == b"F411"));
    }
}
