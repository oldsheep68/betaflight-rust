// SPDX-License-Identifier: GPL-3.0-or-later
//! `check-gpio`: GPIO-Registerzugriffe ausserhalb von
//! `gpio.rs` in `bf-hal-stm32`, `bf-hal-at32` und `bf-hal-g4` verbieten.
//!
//! T-320 (REQ-SAFE-001): Nur die Whitelist in `gpio.rs` darf GPIO-
//! Register berühren. Die Prüfung sucht in allen Rust-Quellen unter
//! `crates/` und `firmware/` nach GPIO-Blöcken, GPIO-Registern und
//! GPIO-Taktbits; `xtask` selbst und die Testdateien werden nicht
//! als Registerzugriff gewertet, solange sie nur die API von
//! `gpio.rs` benutzen. Es ist kein Schwellenwert, sondern eine
//! harte Null-Befund-Prüfung.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PATTERNS: &[&str] = &[
    "stm32_metapac::GPIO",
    "GPIOA",
    "GPIOB",
    "GPIOC",
    "GPIOD",
    "GPIOE",
    "GPIOF",
    "GPIOG",
    "GPIOH",
    "GPIOI",
    ".moder()",
    ".otyper()",
    ".ospeedr()",
    ".pupdr()",
    ".idr()",
    ".odr()",
    ".bsrr()",
    ".lckr()",
    ".afr(",
    "gpio::vals",
    "gpioaen",
    "gpioben",
    "gpiocen",
    "gpioden",
    "gpioeen",
    "gpiofen",
];

/// Adresse eines Pin-Registers: F4 und AT32 0x4002_0000 bis 0x4002_23FF (Ports A bis I), G4 0x4800_0000 bis
/// 0x4800_1BFF (Ports A bis G). Andere Bausteine im selben Bereich (Takt, Flash, DMA) zählen nicht.
fn gpio_address(line: &str, g4: bool) -> bool {
    let (base, len) = if g4 {
        (0x4800_0000, 0x1C00)
    } else {
        (0x4002_0000, 0x2400)
    };
    line.split("0x").skip(1).any(|rest| {
        let hex: String = rest
            .chars()
            .filter(|c| *c != '_')
            .take_while(char::is_ascii_hexdigit)
            .collect();
        u32::from_str_radix(&hex, 16).is_ok_and(|v| (base..base + len).contains(&v))
    })
}

fn finding(line: &str, g4: bool) -> Option<&'static str> {
    let code = line.split("//").next().unwrap_or("");
    let pattern = PATTERNS.iter().find(|p| code.contains(**p)).copied();
    pattern.or_else(|| gpio_address(code, g4).then_some("Adresse eines Pin-Registers"))
}

pub fn run(args: &[String]) -> ExitCode {
    match check(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("check-gpio: {e}");
            ExitCode::FAILURE
        }
    }
}

fn check(args: &[String]) -> Result<(), String> {
    if args.len() != 1 {
        return Err("check-gpio nimmt keine Argumente".to_string());
    }
    let root = find_root()?;
    // `regs.rs` nennt Adressen anderer Blöcke im selben Bereich, GPIO-Ports stehen dort nicht.
    let allowed = [
        "crates/bf-hal-stm32/src/gpio.rs",
        "crates/bf-hal-at32/src/gpio.rs",
        "crates/bf-hal-at32/src/regs.rs",
        "crates/bf-hal-g4/src/gpio.rs",
        "crates/bf-hal-g4/src/regs.rs",
        // Motorausgänge schalten ihre Pins selbst; welche erlaubt sind, prüft `motor_setup`.
        "crates/bf-hal-stm32/src/timer.rs",
        "crates/bf-hal-stm32/src/dshot_port.rs",
        "crates/bf-hal-g4/src/dshot_port.rs",
        "crates/bf-hal-at32/src/dshot_port.rs",
    ]
    .map(|p| root.join(p));
    // Tests am PC prüfen Adressen gegen ein Modell und erreichen keine Hardware.
    let model_tests = [
        "crates/bf-hal-at32/tests",
        "crates/bf-hal-g4/tests",
        "crates/bf-hal-stm32/tests",
        "crates/bf-fw-stm32/tests",
        "crates/bf-oracle-hw",
    ]
    .map(|p| root.join(p));
    let mut files = Vec::new();
    collect_rs(&root.join("crates"), &mut files)?;
    collect_rs(&root.join("firmware"), &mut files)?;
    files.sort();
    let mut findings: Vec<String> = Vec::new();
    for path in &files {
        if allowed.contains(path) || model_tests.iter().any(|dir| path.starts_with(dir)) {
            continue;
        }
        let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let rel = path.strip_prefix(&root).unwrap_or(path);
        let g4 = rel.to_string_lossy().contains("g4");
        for (idx, line) in text.lines().enumerate() {
            if let Some(pattern) = finding(line, g4) {
                findings.push(format!("{}:{}: {pattern}", rel.display(), idx + 1));
            }
        }
    }
    if findings.is_empty() {
        println!("check-gpio: 0 Befunde ausserhalb von gpio.rs");
        Ok(())
    } else {
        for finding in &findings {
            eprintln!("{finding}");
        }
        Err(format!(
            "{} Befund(e) ausserhalb von gpio.rs",
            findings.len()
        ))
    }
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::finding;

    #[test]
    fn finds_pin_registers_only() {
        for line in [
            "write(0x4002_0014, 1)",
            "write(0x40020418, 1)",
            "const B: u32 = 0x4002_23FF;",
            "let p = pac::GPIOA;",
        ] {
            assert!(finding(line, false).is_some(), "{line}");
        }
        for line in [
            "const RCC: u32 = 0x4002_3830;",
            "const DMA2: u32 = 0x4002_6400;",
            "const X: u32 = 0x4002_2400;",
            "x(); // GPIOA 0x4002_0000",
        ] {
            assert!(finding(line, false).is_none(), "{line}");
        }
        assert!(finding("write(0x4800_0018, 1)", true).is_some());
        assert!(finding("const RCC: u32 = 0x4002_1058;", true).is_none());
        assert!(finding("const X: u32 = 0x4800_1C00;", true).is_none());
    }
}
