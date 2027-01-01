// SPDX-License-Identifier: GPL-3.0-or-later
//! `build` und `check-layout` für die Firmware.
//!
//! `build` baut die Firmware für `--board` und erzeugt mit
//! `arm-none-eabi-objcopy -O ihex` die Datei
//! `dist/betaflight_2026.12.2_<BOARD>.hex` (oder `--out` relativ zur
//! Workspace-Wurzel). `check-layout` liest das Hex (Standard:
//! die `dist`-Datei, sonst `--hex`) und prüft die belegten Bereiche
//! gegen `spec/plan/mcus.toml`.
//!
//! `--features` und `--example` werden an `cargo build` weitergereicht;
//! `--example` setzt die ELF unter `release/examples/<name>`, und dann
//! ist `--out` Pflicht. `--report-size` meldet `Flash <n> Byte, RAM
//! <n> Byte` (Hex-Datenbytes und `.data + .bss + .uninit` aus
//! `arm-none-eabi-size -A`) und scheitert, wenn die Firmware mehr Flash
//! belegt als das C-Original (`max_flash_bytes`) oder mehr als 65536 Byte RAM.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const VERSION: &str = "2026.12.2";
/// Flash des C-Originals für ein Board mit allen Zusatzfunktionen: `make CONFIG=CRAZYBEEF4DX`, `.text` und `.data`.
/// Das allgemeine Release ohne diese Funktionen hat 372040 Byte.
const C_FLASH_F411: u64 = 408_005;
/// Datenbytes von `ref/betaflight/obj/betaflight_2026.12.2_STM32F405_JHEF405PRO.hex`
const C_FLASH_F405: u64 = 568_662;
const MAX_RAM_BYTES: u64 = 65536;

pub fn run(args: &[String]) -> ExitCode {
    match run_inner(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!(
                "{}: {e}",
                args.first().map(String::as_str).unwrap_or("build")
            );
            ExitCode::FAILURE
        }
    }
}

fn run_inner(args: &[String]) -> Result<(), String> {
    let cmd = args
        .first()
        .map(String::as_str)
        .ok_or("fehlender Unterbefehl")?;
    let opts = parse_options(args)?;
    let board = opts.board.as_ref().ok_or("--board fehlt")?;
    let root = find_root()?;
    let mcu = lookup_mcu(&root, board)?;
    let default_hex = root.join("dist").join(hex_name(board));
    let hex_path = match cmd {
        "build" => opts
            .out
            .as_ref()
            .map(|out| root.join(out))
            .unwrap_or(default_hex),
        "check-layout" => opts
            .hex
            .as_ref()
            .map(|hex| root.join(hex))
            .unwrap_or(default_hex),
        other => return Err(format!("unbekannter Unterbefehl: {other}")),
    };
    match cmd {
        "build" => build(&root, board, &mcu, &hex_path, &opts),
        "check-layout" => check_layout(&root, board, &mcu, &hex_path),
        other => Err(format!("unbekannter Unterbefehl: {other}")),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    board: Option<String>,
    features: Option<String>,
    example: Option<String>,
    out: Option<String>,
    hex: Option<String>,
    report_size: bool,
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut opts = Options::default();
    let mut i = 1;
    while i < args.len() {
        let arg = args[i].clone();
        i += 1;
        if arg == "--report-size" {
            opts.report_size = true;
            continue;
        }
        let key = arg
            .strip_prefix("--")
            .ok_or_else(|| format!("unbekannte Option: {arg}"))?;
        let (name, inline) = match key.split_once('=') {
            Some((k, v)) => (k, Some(v.to_owned())),
            None => (key, None),
        };
        match name {
            "board" | "features" | "example" | "out" | "hex" => {
                let value = match inline {
                    Some(v) if !v.is_empty() => v,
                    Some(_) => return Err(format!("--{name} ohne Wert")),
                    None => {
                        if i >= args.len() {
                            return Err(format!("--{name} ohne Wert"));
                        }
                        let v = args[i].clone();
                        i += 1;
                        v
                    }
                };
                if name == "board" {
                    opts.board = Some(value);
                } else if name == "features" {
                    opts.features = Some(value);
                } else if name == "example" {
                    opts.example = Some(value);
                } else if name == "out" {
                    opts.out = Some(value);
                } else if name == "hex" {
                    opts.hex = Some(value);
                }
            }
            "report-size" => opts.report_size = true,
            _ => return Err(format!("unbekannte Option: {arg}")),
        }
    }
    if opts.example.is_some() && opts.out.is_none() {
        return Err("--example ohne --out".to_string());
    }
    if opts.board.is_none() {
        return Err("--board fehlt".to_string());
    }
    Ok(opts)
}

fn find_root() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("aktuelles Verzeichnis: {e}"))?;
    for ancestor in cwd.ancestors() {
        if ancestor.join("spec/plan/mcus.toml").is_file()
            && ancestor.join("crates/bf-config/src/gen_pg.rs").exists()
        {
            return Ok(ancestor.to_path_buf());
        }
    }
    Err("Workspace-Wurzel (spec/plan/mcus.toml) nicht gefunden".to_string())
}

struct Mcu {
    rust_target: String,
    regions: Vec<(String, u64, u64)>,
}

fn lookup_mcu(root: &Path, board: &str) -> Result<Mcu, String> {
    let text = fs::read_to_string(root.join("spec/plan/mcus.toml"))
        .map_err(|e| format!("spec/plan/mcus.toml: {e}"))?;
    let value: toml::Value =
        toml::from_str(&text).map_err(|e| format!("spec/plan/mcus.toml: {e}"))?;
    let entries = value
        .get("mcu")
        .and_then(toml::Value::as_array)
        .ok_or("mcus.toml: kein Feld mcu")?;
    for entry in entries {
        if entry.get("id").and_then(toml::Value::as_str) != Some(board) {
            continue;
        }
        let rust_target = entry
            .get("rust_target")
            .and_then(toml::Value::as_str)
            .ok_or(format!("{board}: kein Feld rust_target"))?
            .to_owned();
        let region_strs = entry
            .get("regions")
            .and_then(toml::Value::as_array)
            .ok_or(format!("{board}: kein Feld regions"))?;
        let mut regions = Vec::new();
        for region in region_strs {
            let region = region
                .as_str()
                .ok_or(format!("{board}: Region ist kein String"))?;
            match region_override(board, region) {
                Some(checked) => regions.push(checked),
                None => regions.push(parse_region(region)?),
            }
        }
        return Ok(Mcu {
            rust_target,
            regions,
        });
    }
    Err(format!("Board {board} nicht in spec/plan/mcus.toml"))
}

fn parse_region(region: &str) -> Result<(String, u64, u64), String> {
    // Beispiel: "FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 16K"
    let (name, rest) = region
        .split_once(' ')
        .ok_or(format!("Region ohne Namen: {region}"))?;
    let origin = parse_origin(rest)?;
    let length = parse_length(rest)?;
    Ok((name.to_owned(), origin, length))
}

/// Geprüfter Regionswert für Boards, deren Angabe in `mcus.toml` vom
/// tatsächlich vorhandenen Speicher abweicht (T-678, T-694). Der AT32F435G
/// hat 128 KiB RAM bei jeder Einstellung der User System Data;
/// `mcus.toml` hält die 192 KiB (`LENGTH = _SRAM_SIZE * 1024`) aus dem
/// C-Linkerskript `at32_flash_f43xg.ld` fest. Massgeblich ist
/// `firmware/at32f435/memory.x`, der Stapelzeiger endet bei 0x20020000.
/// Beim STM32G474 nennt das C-Linkerskript `stm32_flash_g474.ld` für
/// FLASH1 496 KiB ab 0x08006000 und reicht damit 8 KiB über das Flash
/// hinaus (C-Fund F-026); massgeblich sind 488 KiB, so dass FLASH1
/// genau am Flash-Ende 0x08080000 endet.
fn region_override(board: &str, region: &str) -> Option<(String, u64, u64)> {
    let (name, _) = region.split_once(' ')?;
    match (board, name) {
        ("AT32F435G", "RAM") => Some(("RAM".to_string(), 0x2000_0000, 128 * 1024)),
        ("STM32G474", "FLASH1") => Some(("FLASH1".to_string(), 0x0800_6000, 488 * 1024)),
        _ => None,
    }
}

fn parse_origin(rest: &str) -> Result<u64, String> {
    let idx = rest.find("ORIGIN =").ok_or("Region ohne ORIGIN")?;
    let token = rest[idx + "ORIGIN =".len()..]
        .trim_start()
        .split(|c: char| c == ',' || c.is_whitespace())
        .next()
        .ok_or("ORIGIN ohne Wert")?;
    u64::from_str_radix(token.trim_start_matches("0x"), 16)
        .map_err(|e| format!("ORIGIN {token}: {e}"))
}

fn parse_length(rest: &str) -> Result<u64, String> {
    let idx = rest.find("LENGTH =").ok_or("Region ohne LENGTH")?;
    let token = rest[idx + "LENGTH =".len()..]
        .trim_start()
        .split(|c: char| c == ',' || c.is_whitespace())
        .next()
        .ok_or("LENGTH ohne Wert")?;
    let token = token.trim();
    if let Some(kib) = token.strip_suffix('K') {
        kib.parse::<u64>()
            .map(|v| v * 1024)
            .map_err(|e| format!("LENGTH {token}: {e}"))
    } else if let Some(hex) = token.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).map_err(|e| format!("LENGTH {token}: {e}"))
    } else {
        token
            .parse::<u64>()
            .map_err(|e| format!("LENGTH {token}: {e}"))
    }
}

fn package_for_board(board: &str) -> Result<&'static str, String> {
    match board {
        "STM32F405" => Ok("fw-f405"),
        "STM32F411" => Ok("fw-f411"),
        "AT32F435G" => Ok("fw-at32f435"),
        "STM32G474" => Ok("fw-g474"),
        other => Err(format!("kein Firmware-Paket für Board {other}")),
    }
}

/// Erwarteter Stapelzeiger: Obergrenze von `CCM`, wenn das Board
/// diese Region hat, sonst Obergrenze von `RAM`. Bei `AT32F435G`
/// ist `RAM` der geprüfte Wert aus `region_override` (128 KiB),
/// nicht die 192 KiB aus `mcus.toml`.
fn expected_stack_pointer(mcu: &Mcu) -> Result<u32, String> {
    for wanted in ["CCM", "RAM"] {
        if let Some((_, origin, len)) = mcu.regions.iter().find(|(name, _, _)| name == wanted) {
            return u32::try_from(origin.saturating_add(*len))
                .map_err(|_| format!("Obergrenze von {wanted} passt nicht in u32"));
        }
    }
    Err("keine Region CCM oder RAM in mcus.toml".to_string())
}

fn hex_name(board: &str) -> String {
    format!("betaflight_{VERSION}_{board}.hex")
}

/// Pfad der ELF unter `target/<target>/release`, bei `--example`
/// unter `release/examples/<name>`.
fn elf_path(
    root: &Path,
    target_dir: &Path,
    target: &str,
    package: &str,
    example: Option<&str>,
) -> PathBuf {
    let dir = root.join(target_dir).join(target).join("release");
    match example {
        Some(name) => dir.join("examples").join(name),
        None => dir.join(package),
    }
}

fn build(
    root: &Path,
    board: &str,
    mcu: &Mcu,
    hex_path: &Path,
    opts: &Options,
) -> Result<(), String> {
    let package = package_for_board(board)?;
    let mut cmd = Command::new("cargo");
    cmd.arg("build")
        .arg("--release")
        .arg("--target")
        .arg(&mcu.rust_target)
        .arg("-p")
        .arg(package);
    // Auf Chips mit genug Flash zählt Tempo. Auf dem F411 reicht der Platz dafür nicht, dort gilt das Profil (`s`, schnell nur die Crates im Regeltakt).
    // Am BETAFPVG473 sinkt die Last damit von 62 auf 48 Prozent. C: `OPTIMISE_SPEED = -O2` (mk/STM32G4.mk:113)
    if board != "STM32F411" && std::env::var_os("CARGO_PROFILE_RELEASE_OPT_LEVEL").is_none() {
        cmd.env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "2");
    }
    if let Some(features) = &opts.features {
        cmd.arg("--features").arg(features);
    }
    if let Some(example) = &opts.example {
        cmd.arg("--example").arg(example);
    }
    let status = cmd
        .current_dir(root)
        .status()
        .map_err(|e| format!("cargo build: {e}"))?;
    if !status.success() {
        return Err(format!(
            "cargo build für {board} fehlgeschlagen (Status {status})"
        ));
    }
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    let elf = elf_path(
        root,
        &target_dir,
        &mcu.rust_target,
        package,
        opts.example.as_deref(),
    );
    if !elf.is_file() {
        return Err(format!("ELF nicht gefunden: {}", elf.display()));
    }
    if let Some(parent) = hex_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let status = Command::new("arm-none-eabi-objcopy")
        .arg("-O")
        .arg("ihex")
        .arg(&elf)
        .arg(hex_path)
        .status()
        .map_err(|e| format!("arm-none-eabi-objcopy: {e}"))?;
    if !status.success() {
        return Err(format!(
            "arm-none-eabi-objcopy für {} fehlgeschlagen (Status {status})",
            hex_path.display()
        ));
    }
    if opts.report_size {
        report_size(board, &elf, hex_path)?;
    }
    println!("erzeugt: {}", hex_path.display());
    Ok(())
}

fn check_layout(_root: &Path, board: &str, mcu: &Mcu, hex_path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(hex_path).map_err(|e| format!("{}: {e}", hex_path.display()))?;
    let bytes = parse_hex(&text)?;
    let ranges = merge_ranges(&bytes);
    // Nur FLASH und FLASH1 dürfen belegt sein; FLASH_CONFIG
    // (0x08004000-0x08007FFF) und alle übrigen Bereiche sind verboten.
    let allowed: Vec<(String, u64, u64)> = mcu
        .regions
        .iter()
        .filter(|(name, _origin, _len)| name == "FLASH" || name == "FLASH1")
        .map(|(name, origin, len)| (name.clone(), *origin, *len))
        .collect();
    if allowed.len() != 2 {
        return Err(format!(
            "{board}: FLASH und FLASH1 nicht in mcus.toml gefunden"
        ));
    }
    for (start, end) in &ranges {
        let inside = allowed
            .iter()
            .any(|(_, origin, len)| *start >= *origin && *end <= origin.saturating_add(*len));
        if !inside {
            return Err(format!(
                "belegter Bereich 0x{start:08X}-0x{:08X} liegt nicht in FLASH/FLASH1",
                end - 1
            ));
        }
    }
    // Vektortabelle: erste vier Bytes ab 0x08000000 sind der Stapelzeiger
    // _stack_start (Obergrenze von CCM, sonst Obergrenze von RAM).
    let expected = expected_stack_pointer(mcu)?;
    let stack_ptr = bytes
        .iter()
        .find(|(addr, _)| *addr == 0x0800_0000)
        .and_then(|(_, data)| {
            if data.len() >= 4 {
                Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
            } else {
                None
            }
        })
        .ok_or("Vektortabelle ab 0x08000000 nicht im Hex")?;
    if stack_ptr != expected {
        return Err(format!(
            "Stapelzeiger 0x{stack_ptr:08X} statt 0x{expected:08X} an 0x08000000"
        ));
    }
    println!("{board}: belegte Bereiche:");
    for (start, end) in &ranges {
        println!("  0x{start:08X}-0x{:08X}", end - 1);
    }
    println!("Stapelzeiger an 0x08000000: 0x{stack_ptr:08X}");
    Ok(())
}

/// Meldet Flash- und RAM-Grösse und prüft die Limits.
fn report_size(board: &str, elf: &Path, hex_path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(hex_path).map_err(|e| format!("{}: {e}", hex_path.display()))?;
    let records = parse_hex(&text)?;
    let flash = hex_data_bytes(&records);
    let output = Command::new("arm-none-eabi-size")
        .arg("-A")
        .arg(elf)
        .output()
        .map_err(|e| format!("arm-none-eabi-size: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "arm-none-eabi-size für {} fehlgeschlagen (Status {})",
            elf.display(),
            output.status
        ));
    }
    let stdout = String::from_utf8(output.stdout)
        .map_err(|e| format!("arm-none-eabi-size: ungültige Ausgabe: {e}"))?;
    let ram = parse_ram_size(&stdout)?;
    check_limits(max_flash_bytes(board), flash, ram)?;
    println!("Flash {flash} Byte, RAM {ram} Byte");
    Ok(())
}

/// Flash-Grösse: Datenbytes der Hex-Datensätze (Typ 0).
fn hex_data_bytes(records: &[(u64, Vec<u8>)]) -> u64 {
    records.iter().map(|(_, data)| data.len() as u64).sum()
}

/// RAM-Grösse aus `arm-none-eabi-size -A`: `.data + .bss + .uninit`.
fn parse_ram_size(output: &str) -> Result<u64, String> {
    let mut ram: u64 = 0;
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let name = match parts.next() {
            Some(name) => name,
            None => continue,
        };
        if !matches!(name, ".data" | ".bss" | ".uninit") {
            continue;
        }
        let size = parts
            .next()
            .ok_or(format!("{name}: kein Grössfeld"))?
            .parse::<u64>()
            .map_err(|e| format!("{name}: {e}"))?;
        ram = ram.checked_add(size).ok_or("RAM-Grösse überläuft u64")?;
    }
    Ok(ram)
}

/// Grösse des C-Originals; Boards ohne eigenen Vergleichsbau bekommen die des F405.
fn max_flash_bytes(board: &str) -> u64 {
    if board.contains("F411") {
        C_FLASH_F411
    } else {
        C_FLASH_F405
    }
}

fn check_limits(max_flash: u64, flash: u64, ram: u64) -> Result<(), String> {
    if flash > max_flash {
        return Err(format!(
            "Flash {flash} Byte über Limit {max_flash} Byte (C-Original)"
        ));
    }
    if ram > MAX_RAM_BYTES {
        return Err(format!("RAM {ram} Byte über Limit {MAX_RAM_BYTES} Byte"));
    }
    Ok(())
}

/// Liest ein Intel-HEX-Datensatz und gibt die Daten als (Adresse, Bytes)
/// zurück. Nur Datensätze (Typ 0), erweiterte lineare Adressen (Typ 4)
/// und das Ende (Typ 1) werden akzeptiert.
fn parse_hex(text: &str) -> Result<Vec<(u64, Vec<u8>)>, String> {
    let mut records = Vec::new();
    let mut base: u64 = 0;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !line.starts_with(':') {
            return Err(format!("ungültige Hex-Zeile: {line}"));
        }
        let hex = &line[1..];
        if hex.len() < 10 || hex.len() % 2 != 0 {
            return Err(format!("ungültige Hex-Zeile: {line}"));
        }
        let raw: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Hex-Zeile {line}: {e}"))?;
        let len = raw[0] as usize;
        let addr = u16::from_be_bytes([raw[1], raw[2]]) as u64;
        let typ = raw[3];
        if raw.len() != 4 + len + 1 {
            return Err(format!("Hex-Zeile mit falscher Länge: {line}"));
        }
        let checksum: u8 = raw.iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
        if checksum != 0 {
            return Err(format!("Hex-Zeile mit falscher Prüfsumme: {line}"));
        }
        match typ {
            0 => records.push((base + addr, raw[4..4 + len].to_vec())),
            1 => break,
            5 => {}
            4 => {
                if len != 2 {
                    return Err(format!("erweiterte Adresse mit falscher Länge: {line}"));
                }
                base = u16::from_be_bytes([raw[4], raw[5]]) as u64 * 0x1_0000;
            }
            other => return Err(format!("unbekannter Hex-Typ {other}: {line}")),
        }
    }
    Ok(records)
}

fn merge_ranges(records: &[(u64, Vec<u8>)]) -> Vec<(u64, u64)> {
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for (addr, data) in records {
        if data.is_empty() {
            continue;
        }
        let end = addr + data.len() as u64;
        if let Some(last) = ranges.last_mut() {
            if *addr <= last.1 {
                if end > last.1 {
                    last.1 = end;
                }
                continue;
            }
        }
        ranges.push((*addr, end));
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn stack_pointer_f405_uses_ccm_end() {
        let mcu = lookup_mcu(&root(), "STM32F405").expect("F405 in mcus.toml");
        assert_eq!(expected_stack_pointer(&mcu).unwrap(), 0x1001_0000);
    }

    #[test]
    fn stack_pointer_f411_uses_ram_end() {
        let mcu = lookup_mcu(&root(), "STM32F411").expect("F411 in mcus.toml");
        assert_eq!(expected_stack_pointer(&mcu).unwrap(), 0x2002_0000);
    }

    #[test]
    fn stack_pointer_at32f435g_uses_checked_ram() {
        let mcu = lookup_mcu(&root(), "AT32F435G").expect("AT32F435G in mcus.toml");
        assert_eq!(expected_stack_pointer(&mcu).unwrap(), 0x2002_0000);
    }

    #[test]
    fn stack_pointer_stm32g474_uses_ccm_end() {
        let mcu = lookup_mcu(&root(), "STM32G474").expect("STM32G474 in mcus.toml");
        assert_eq!(expected_stack_pointer(&mcu).unwrap(), 0x2002_0000);
    }

    #[test]
    fn region_stm32g474_flash1_ends_at_flash_end() {
        let mcu = lookup_mcu(&root(), "STM32G474").expect("STM32G474 in mcus.toml");
        let (_, origin, len) = mcu
            .regions
            .iter()
            .find(|(name, _, _)| name == "FLASH1")
            .expect("FLASH1 in mcus.toml");
        // C-FIX(F-026): 488 KiB ab 0x08006000 enden am Flash-Ende.
        assert_eq!((*origin, *len), (0x0800_6000, 488 * 1024));
        assert_eq!(origin + len, 0x0808_0000);
    }

    #[test]
    fn package_for_board_maps_f405_and_f411() {
        assert_eq!(package_for_board("STM32F405").unwrap(), "fw-f405");
        assert_eq!(package_for_board("STM32F411").unwrap(), "fw-f411");
        assert!(package_for_board("STM32F722").is_err());
    }

    #[test]
    fn package_for_board_maps_at32f435g() {
        assert_eq!(package_for_board("AT32F435G").unwrap(), "fw-at32f435");
    }

    #[test]
    fn package_for_board_maps_stm32g474() {
        assert_eq!(package_for_board("STM32G474").unwrap(), "fw-g474");
    }

    #[test]
    fn options_board_only() {
        let opts = parse_options(&args(&["build", "--board", "STM32F411"])).unwrap();
        assert_eq!(opts.board.as_deref(), Some("STM32F411"));
        assert_eq!(opts.features, None);
        assert_eq!(opts.example, None);
        assert_eq!(opts.out, None);
        assert_eq!(opts.hex, None);
        assert!(!opts.report_size);
    }

    #[test]
    fn options_features_only() {
        let opts = parse_options(&args(&[
            "build",
            "--board",
            "STM32F411",
            "--features",
            "hse8",
        ]))
        .unwrap();
        assert_eq!(opts.features.as_deref(), Some("hse8"));
    }

    #[test]
    fn options_example_with_out() {
        let opts = parse_options(&args(&[
            "build",
            "--board",
            "STM32F411",
            "--example",
            "blink",
            "--out",
            "tmp/blink.hex",
        ]))
        .unwrap();
        assert_eq!(opts.example.as_deref(), Some("blink"));
        assert_eq!(opts.out.as_deref(), Some("tmp/blink.hex"));
    }

    #[test]
    fn options_out_only() {
        let opts = parse_options(&args(&[
            "build",
            "--board",
            "STM32F411",
            "--out",
            "dist/custom.hex",
        ]))
        .unwrap();
        assert_eq!(opts.out.as_deref(), Some("dist/custom.hex"));
    }

    #[test]
    fn options_hex_only() {
        let opts = parse_options(&args(&[
            "check-layout",
            "--board",
            "STM32F411",
            "--hex",
            "dist/custom.hex",
        ]))
        .unwrap();
        assert_eq!(opts.hex.as_deref(), Some("dist/custom.hex"));
    }

    #[test]
    fn options_report_size_only() {
        let opts =
            parse_options(&args(&["build", "--board", "STM32F411", "--report-size"])).unwrap();
        assert!(opts.report_size);
    }

    #[test]
    fn options_combined() {
        let opts = parse_options(&args(&[
            "build",
            "--board",
            "STM32F411",
            "--features",
            "hse8",
            "--example",
            "blink",
            "--out",
            "tmp/blink.hex",
            "--hex",
            "tmp/blink.hex",
            "--report-size",
        ]))
        .unwrap();
        assert_eq!(opts.board.as_deref(), Some("STM32F411"));
        assert_eq!(opts.features.as_deref(), Some("hse8"));
        assert_eq!(opts.example.as_deref(), Some("blink"));
        assert_eq!(opts.out.as_deref(), Some("tmp/blink.hex"));
        assert_eq!(opts.hex.as_deref(), Some("tmp/blink.hex"));
        assert!(opts.report_size);
    }

    #[test]
    fn options_eq_form() {
        let opts = parse_options(&args(&[
            "build",
            "--board=STM32F411",
            "--features=hse8",
            "--example=blink",
            "--out=tmp/blink.hex",
        ]))
        .unwrap();
        assert_eq!(opts.board.as_deref(), Some("STM32F411"));
        assert_eq!(opts.features.as_deref(), Some("hse8"));
        assert_eq!(opts.example.as_deref(), Some("blink"));
        assert_eq!(opts.out.as_deref(), Some("tmp/blink.hex"));
    }

    #[test]
    fn example_without_out_is_error() {
        assert!(parse_options(&args(&[
            "build",
            "--board",
            "STM32F411",
            "--example",
            "blink",
        ]))
        .is_err());
    }

    #[test]
    fn unknown_option_is_error() {
        assert!(
            parse_options(&args(&["build", "--board", "STM32F411", "--unknown", "x",])).is_err()
        );
    }

    #[test]
    fn missing_option_value_is_error() {
        assert!(parse_options(&args(&["build", "--board"])).is_err());
        assert!(parse_options(&args(&["build", "--board", "STM32F411", "--features",])).is_err());
        assert!(parse_options(&args(&["build", "--board", "STM32F411", "--out",])).is_err());
        assert!(parse_options(&args(&["build", "--board", "STM32F411", "--hex",])).is_err());
        assert!(parse_options(&args(&["build", "--board", "STM32F411", "--example",])).is_err());
        assert!(parse_options(&args(&["build", "--board="])).is_err());
    }

    #[test]
    fn missing_board_is_error() {
        assert!(parse_options(&args(&["build"])).is_err());
    }

    #[test]
    fn elf_path_for_example_and_package() {
        let root = PathBuf::from("root");
        let target_dir = PathBuf::from("target");
        assert_eq!(
            elf_path(
                &root,
                &target_dir,
                "thumbv7em-none-eabihf",
                "fw-f411",
                Some("blink")
            ),
            PathBuf::from("root/target/thumbv7em-none-eabihf/release/examples/blink")
        );
        assert_eq!(
            elf_path(&root, &target_dir, "thumbv7em-none-eabihf", "fw-f411", None),
            PathBuf::from("root/target/thumbv7em-none-eabihf/release/fw-f411")
        );
    }

    #[test]
    fn ram_size_from_size_a() {
        let output = "\
section   size     addr
.vector_table   392 134217728
.text   140 134250496
.data   1016 536870912
.bss   1716 536870912
.uninit   8 536870912
.debug_info   1234 0
";
        assert_eq!(parse_ram_size(output).unwrap(), 2740);
    }

    #[test]
    fn hex_data_bytes_counts_data_records() {
        let records = vec![
            (0x0800_0000u64, vec![1u8, 2, 3]),
            (0x0800_0010u64, vec![4u8, 5]),
        ];
        assert_eq!(hex_data_bytes(&records), 5);
    }

    #[test]
    fn limits_exact_allowed_and_one_over_rejected() {
        assert!(check_limits(204800, 204800, 65536).is_ok());
        assert!(check_limits(204800, 0, 0).is_ok());
        assert!(check_limits(204800, 204801, 65536).is_err());
        assert!(check_limits(204800, 204800, 65537).is_err());
        assert!(check_limits(204800, 204801, 65537).is_err());
    }

    #[test]
    fn flash_limit_is_the_c_original() {
        assert_eq!(max_flash_bytes("STM32F411"), 408_005);
        assert_eq!(max_flash_bytes("STM32F405"), 568_662);
        assert_eq!(max_flash_bytes("STM32F405_JHEF405PRO"), 568_662);
    }
}
