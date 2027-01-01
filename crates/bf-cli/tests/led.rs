// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c und src/main/io/ledstrip.c
//! Vergleich der Befehle `led`, `color` und `mode_color` sowie ihrer
//! Abschnitte in `dump` und `diff` zwischen Rust und dem C-Orakel.

use bf_cli::led::{
    cmd_color, cmd_led, cmd_mode_color, parse_led, print_color, print_led, print_mode_color,
};
use bf_cli::print::Out;
use bf_cli::section::Dump;
use bf_cli::shell::{Cmd, Shell};
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::LedStripStatusModeConfig;
use bf_config::gen_pg::PG_META;
use bf_config::pg::Config;
use bf_oracle_fc::{flight::test_config, Fc};

const PGN_LED_STRIP_STATUS_MODE: u16 = 545;

struct Capture {
    bytes: Vec<u8>,
}

impl Capture {
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }
}

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.bytes.push(b);
    }

    fn flush(&mut self) {}
}

struct Ctx {
    cfg: Config,
}

fn run_led(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_led(&mut ctx.cfg, out, name, args);
}

fn run_color(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_color(&mut ctx.cfg, out, name, args);
}

fn run_mode_color(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_mode_color(&mut ctx.cfg, out, name, args);
}

fn table() -> Vec<Cmd<Ctx>> {
    vec![
        Cmd {
            name: "led",
            description: "led",
            args: "",
            run: run_led,
        },
        Cmd {
            name: "color",
            description: "color",
            args: "",
            run: run_color,
        },
        Cmd {
            name: "mode_color",
            description: "mode_color",
            args: "",
            run: run_mode_color,
        },
    ]
}

fn run_rust(lines: &str, ctx: &mut Ctx) -> String {
    let mut shell = Shell::new();
    let table = table();
    let mut out = Capture::new();
    shell.enter(&mut out, true);
    for byte in lines.as_bytes() {
        shell.push(*byte, &table, ctx, &mut out);
    }
    String::from_utf8_lossy(&out.bytes).into_owned()
}

/// Beide Seiten starten von derselben Konfiguration; die LED-Gruppe wird
/// zuerst im C-Orakel validiert und aus `fc.pg(545)` zurückgelesen, damit
/// beide Seiten von der C-validierten Konfiguration starten. Der Text muss
/// Zeichen für Zeichen übereinstimmen, und die Gruppe 545 muss in beiden
/// Konfigurationen dieselben Bytes haben.
fn seeded_cfg(make_cfg: &dyn Fn() -> Config) -> Config {
    let mut cfg = make_cfg();
    let seed_fc = Fc::new();
    seed_fc.set_defaults(&Config::with_board(&JHEF405PRO));
    seed_fc.boot(&cfg);
    if let Some(bytes) = seed_fc.pg(PGN_LED_STRIP_STATUS_MODE) {
        if let Some(index) = PG_META
            .iter()
            .position(|m| m.pgn == PGN_LED_STRIP_STATUS_MODE)
        {
            if cfg.bytes(index).len() == bytes.len() {
                cfg.bytes_mut(index).copy_from_slice(&bytes);
            }
        }
    }
    cfg
}

fn compare(lines: &str, make_cfg: &dyn Fn() -> Config) {
    let mut ctx = Ctx {
        cfg: seeded_cfg(make_cfg),
    };
    let rust_text = run_rust(lines, &mut ctx);
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(&seeded_cfg(make_cfg));
    let c_text = fc.cli(lines);
    if rust_text != c_text {
        let rust_lines: Vec<&str> = rust_text.split("\r\n").collect();
        let c_lines: Vec<&str> = c_text.split("\r\n").collect();
        for (i, (r, c)) in rust_lines.iter().zip(c_lines.iter()).enumerate() {
            if r != c {
                panic!("Zeile {i} abweichend:\n  Rust: {r:?}\n  C: {c:?}\nZeilen:\n{lines}");
            }
        }
        panic!(
            "Textlängen abweichend: Rust {} C {} Zeilen:\n{lines}",
            rust_lines.len(),
            c_lines.len()
        );
    }
    let index = PG_META
        .iter()
        .position(|m| m.pgn == PGN_LED_STRIP_STATUS_MODE)
        .expect("PGN 545");
    assert_eq!(
        ctx.cfg.bytes(index),
        fc.pg(PGN_LED_STRIP_STATUS_MODE).expect("C-Gruppe"),
        "PGN 545 nach:\n{lines}"
    );
}

fn base_cfg() -> Config {
    test_config()
}

#[test]
fn led_without_argument() {
    compare("led\n", &base_cfg);
}

#[test]
fn color_without_argument() {
    compare("color\n", &base_cfg);
}

#[test]
fn mode_color_without_argument() {
    compare("mode_color\n", &base_cfg);
}

#[test]
fn led_valid() {
    compare(
        "led 0 1,2:N:C:1\nled 31 15,15:NESWUD:CTYOBVIW:15\nled 5 0,0::C:0\nled 2 3,4:NE:FA:2\nled 7 8,9:S:W:3\n",
        &base_cfg,
    );
}

#[test]
fn led_missing_and_excess() {
    compare(
        "led 0\nled 0 1,2\nled 0 1,2:N:C\nled 0 1,2:N:C:1 extra\nled\n",
        &base_cfg,
    );
}

#[test]
fn led_too_large_negative_nonsense() {
    compare(
        "led 32 1,2:N:C:1\nled -1 1,2:N:C:1\nled x 1,2:N:C:1\nled 0 nonsense\nled 0 1,2:N:C:16\nled 0 1,2:N:C:-1\nled 0 99,99:ZZ:QQ:99\n",
        &base_cfg,
    );
}

#[test]
fn color_valid() {
    compare(
        "color 0 359,255,255\ncolor 15 0,0,0\ncolor 3 10,20,30\ncolor 1 1,2,3,4\n",
        &base_cfg,
    );
}

#[test]
fn color_missing_excess_too_large_negative_nonsense() {
    compare(
        "color 1\ncolor 1 10\ncolor 1 10,20\ncolor 1 10,20,30,40\ncolor 16 1,2,3\ncolor -1 1,2,3\ncolor 1 360,0,0\ncolor 1 0,256,0\ncolor 1 0,0,256\ncolor 1 -1,0,0\ncolor 1 xyz\ncolor 1 1,,3\ncolor x 1,2,3\n",
        &base_cfg,
    );
}

#[test]
fn mode_color_valid() {
    compare(
        "mode_color 0 0 1\nmode_color 5 5 15\nmode_color 6 10 15\nmode_color 6 0 0\nmode_color 7 0 9\n",
        &base_cfg,
    );
}

#[test]
fn mode_color_missing_excess_too_large_negative_nonsense() {
    compare(
        "mode_color 1\nmode_color 1 2\nmode_color 1 2 3 4\nmode_color 6 0 0\nmode_color 6 11 0\nmode_color 0 6 0\nmode_color 7 1 0\nmode_color 0 0 16\nmode_color -1 0 0\nmode_color 0 -1 0\nmode_color 0 0 -1\nmode_color a b c\nmode_color 8 0 0\n",
        &base_cfg,
    );
}

#[test]
fn commands_mixed() {
    compare(
        "led 0 2,3:NE:CT:4\ncolor 4 100,100,100\nmode_color 0 1 4\nled\ncolor\nmode_color\nled 0\ncolor 4\nmode_color 0 1\n",
        &base_cfg,
    );
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }

    fn range(&mut self, max: u64) -> u64 {
        if max == 0 {
            0
        } else {
            self.next() % max
        }
    }
}

fn random_lines() -> String {
    let mut rng = Rng(0x123456789abcdef);
    let mut lines = String::new();
    for _ in 0..500 {
        match rng.range(3) {
            0 => {
                let index = rng.range(40) as i64 - 2;
                let kind = rng.range(4);
                let spec = match kind {
                    0 => format!(
                        "{},{},{}:{}:{}:{}",
                        rng.range(21) as i64 - 2,
                        rng.range(21) as i64 - 2,
                        rng.range(4),
                        "",
                        "",
                        rng.range(20) as i64 - 1
                    ),
                    1 => {
                        let dirs: Vec<char> =
                            "NESWUD".chars().filter(|_| rng.range(2) == 0).collect();
                        let funcs: Vec<char> = "CTYOBVIWFALSGPR"
                            .chars()
                            .filter(|_| rng.range(2) == 0)
                            .collect();
                        format!(
                            "{},{},{}:{}:{}:{}",
                            rng.range(16),
                            rng.range(16),
                            rng.range(4),
                            dirs.iter().collect::<String>(),
                            funcs.iter().collect::<String>(),
                            rng.range(20) as i64 - 1
                        )
                    }
                    2 => "1,2:N:C:1".to_string(),
                    _ => match rng.range(6) {
                        0 => "nonsense".to_string(),
                        1 => "1,2".to_string(),
                        2 => "1,2:N".to_string(),
                        3 => "1,2:N:C".to_string(),
                        4 => "12345678901,2:N:C:1".to_string(),
                        _ => "1,2:NESWUD:CTYOBVIW:15".to_string(),
                    },
                };
                lines.push_str(&format!("led {index} {spec}\n"));
            }
            1 => {
                let index = rng.range(20) as i64 - 2;
                let spec = match rng.range(5) {
                    0 => format!(
                        "{},{},{}",
                        rng.range(400) as i64 - 5,
                        rng.range(300) as i64 - 5,
                        rng.range(300) as i64 - 5
                    ),
                    1 => "1,2,3".to_string(),
                    2 => "1,2".to_string(),
                    3 => "xyz".to_string(),
                    _ => "1,,3".to_string(),
                };
                lines.push_str(&format!("color {index} {spec}\n"));
            }
            _ => {
                let count = rng.range(5);
                let mut line = String::from("mode_color");
                for _ in 0..count {
                    line.push_str(&format!(" {}", rng.range(12) as i64 - 1));
                }
                lines.push_str(&format!("{line}\n"));
            }
        }
    }
    lines
}

#[test]
fn random_lines_compare() {
    compare(&random_lines(), &base_cfg);
}

/// Abschnitt zwischen der Überschrift `"\r\n# {name}\r\n"` und der
/// nächsten Überschrift (eigene Zeile ohne Leerzeichen) aus dem C-Text.
fn section_of(text: &str, name: &str) -> Option<String> {
    let needle = format!("\r\n# {name}\r\n");
    let start = text.find(&needle)?;
    let rest = &text[start..];
    let mut end = rest.len();
    let mut pos = needle.len(); // Suche ab nach der Überschrift-Zeile
    while let Some(at) = rest[pos..].find("\r\n# ") {
        let line_start = pos + at + 4;
        let Some(line_end) = rest[line_start..].find("\r\n") else {
            break;
        };
        let line = &rest[line_start..line_start + line_end];
        if !line.contains(' ') {
            end = pos + at; // nur bis zum \r\n vor der nächsten Überschrift
            break;
        }
        pos = line_start + line_end + 2;
    }
    Some(rest[..end].to_string())
}

fn rust_section(cfg: &Config, name: &'static str, show_defaults: bool) -> String {
    let mut out = Capture::new();
    let mut d = Dump {
        out: &mut out,
        diff: true,
        show_defaults,
        hide_unused: false,
        with_defaults: true,
    };
    match name {
        "led" => print_led(&mut d, cfg, Some("led")),
        "color" => print_color(&mut d, cfg, Some("color")),
        _ => print_mode_color(&mut d, cfg, Some("mode_color")),
    }
    String::from_utf8_lossy(&out.bytes).into_owned()
}

fn diff_cfg() -> Config {
    let mut cfg = base_cfg();
    let led = cfg.get_mut::<LedStripStatusModeConfig>();
    led.ledConfigs[0] = parse_led("3,4:N:CT:2").unwrap_or(0);
    led.ledConfigs[5] = parse_led("1,1:S:W:3").unwrap_or(0);
    led.colors_0_h = 100;
    led.colors_0_s = 50;
    led.colors_0_v = 60;
    led.modeColors_0_color[0] = 2;
    led.modeColors_2_color[3] = 4;
    led.specialColors_color[0] = 3;
    led.ledstrip_aux_channel = 1;
    cfg
}

#[test]
fn diff_sections() {
    let cfg = diff_cfg();
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(&cfg);
    for (cli, show_defaults) in [("diff master", false), ("diff master defaults", true)] {
        let c_text = fc.cli(cli);
        for name in ["led", "color", "mode_color"] {
            let c_section = section_of(&c_text, name)
                .unwrap_or_else(|| panic!("Überschrift {name} fehlt in `{cli}`"));
            assert_eq!(
                rust_section(&cfg, name, show_defaults),
                c_section,
                "Abschnitt {name} in `{cli}`"
            );
        }
    }
}
