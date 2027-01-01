// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Vergleich der Befehle `feature`, `mixer`, `map`, `board_name`,
//! `manufacturer_id`, `signature` und `mcu_id` sowie ihrer Abschnitte
//! in `dump` und `diff` zwischen Rust und dem C-Orakel.

use bf_cli::print::Out;
use bf_cli::section::Dump;
use bf_cli::sections::{
    cmd_board_name, cmd_feature, cmd_manufacturer, cmd_map, cmd_mcu_id, cmd_mixer, cmd_signature,
    print_board_name, print_craft_name, print_feature, print_manufacturer, print_map, print_mixer,
    Board,
};
use bf_cli::shell::{Cmd, Shell};
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{FeatureConfig, MixerConfig, PilotConfig, RxConfig, PG_META};
use bf_config::pg::Config;
use bf_oracle_fc::{flight::test_config, Fc};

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

/// Board des Orakels: `BOARD_NAME`/`MANUFACTURER_ID` sind im C-Ziel
/// undefined, `initBoardInformation` übernimmt die Werte aus `boardConfig`
/// (`JHEF405PRO`, `JHEF`, `boardInformationSet`), `U_ID` ist 0, 1, 2.
fn board() -> Board<'static> {
    Board {
        name: "JHEF405PRO",
        manufacturer: "JHEF",
        signature: None,
        uid: [0, 1, 2],
    }
}

struct Ctx {
    cfg: Config,
    board: Board<'static>,
}

fn run_feature(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_feature(&mut ctx.cfg, out, name, args);
}

fn run_mixer(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_mixer(&mut ctx.cfg, out, name, args);
}

fn run_map(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_map(&mut ctx.cfg, out, name, args);
}

fn run_board_name(_ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_board_name(&board(), out, name, args);
}

fn run_manufacturer(_ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_manufacturer(&board(), out, name, args);
}

fn run_signature(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_signature(&mut ctx.board, out, name, args);
}

fn run_mcu_id(_ctx: &mut Ctx, out: &mut dyn Out, _name: &str, _args: &str) {
    cmd_mcu_id(&board(), out);
}

fn table() -> Vec<Cmd<Ctx>> {
    vec![
        Cmd {
            name: "feature",
            description: "feature",
            args: "",
            run: run_feature,
        },
        Cmd {
            name: "mixer",
            description: "mixer",
            args: "",
            run: run_mixer,
        },
        Cmd {
            name: "map",
            description: "map",
            args: "",
            run: run_map,
        },
        Cmd {
            name: "board_name",
            description: "board_name",
            args: "",
            run: run_board_name,
        },
        Cmd {
            name: "manufacturer_id",
            description: "manufacturer_id",
            args: "",
            run: run_manufacturer,
        },
        Cmd {
            name: "signature",
            description: "signature",
            args: "",
            run: run_signature,
        },
        Cmd {
            name: "mcu_id",
            description: "mcu_id",
            args: "",
            run: run_mcu_id,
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

/// Beide Seiten starten von derselben Konfiguration und erhalten dieselben
/// Zeilen. Der Text muss Zeichen für Zeichen übereinstimmen, und die
/// geänderten Gruppen 19 (`feature`), 20 (`mixer`) und 24 (`rx`) müssen
/// in beiden Konfigurationen dieselben Bytes haben.
fn compare(lines: &str, make_cfg: &dyn Fn() -> Config) {
    let mut ctx = Ctx {
        cfg: make_cfg(),
        board: board(),
    };
    let rust_text = run_rust(lines, &mut ctx);
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(&make_cfg());
    let c_text = fc.cli(lines);
    assert_eq!(rust_text, c_text, "Zeilen:\n{lines}");
    for pgn in [19u16, 20, 24] {
        let index = PG_META.iter().position(|m| m.pgn == pgn).expect("PGN");
        assert_eq!(
            ctx.cfg.bytes(index),
            fc.pg(pgn).expect("C-Gruppe"),
            "PGN {pgn} nach:\n{lines}"
        );
    }
}

fn base_cfg() -> Config {
    test_config()
}

fn feature_cfg() -> Config {
    let mut cfg = base_cfg();
    // Post-Boot-Maske: der Boot (`config.c`) schaltet `RX_SERIAL` ab,
    // sobald `RX_MSP` konfiguriert ist; die Rust-Seite hat keinen Boot.
    cfg.get_mut::<FeatureConfig>().enabledFeatures = 0x104010 | (1 << 16);
    cfg
}

fn mixer_cfg() -> Config {
    let mut cfg = base_cfg();
    cfg.get_mut::<MixerConfig>().mixerMode = 1; // TRI
    cfg
}

fn map_cfg() -> Config {
    let mut cfg = base_cfg();
    cfg.get_mut::<RxConfig>().rcmap = [3, 2, 1, 0, 7, 6, 5, 4];
    cfg
}

fn craft_cfg() -> Config {
    let mut cfg = base_cfg();
    let craft = cfg.get_mut::<PilotConfig>();
    craft.craftName = [0u8; 17];
    craft.craftName[..4].copy_from_slice(b"Test");
    cfg
}

#[test]
fn feature_without_argument_lists() {
    compare("feature\nfeature list\nfeature li\nfeature L\n", &base_cfg);
}

#[test]
fn feature_enable_disable_and_invalid() {
    compare(
        "feature RX_SERIAL\nfeature -RX_SERIAL\nfeature MOTOR_STOP\nfeature -MOTOR_STOP\nfeature -GPS\nfeature GPS\nfeature RX_PPM\nfeature -RX_PPM\nfeature 3D\nfeature -3D\nfeature R\nfeature X\nfeature ZZZ\nfeature -\nfeature --\nfeature RX\nfeature INFLIGHT\nfeature ANTI\nfeature LED\nfeature DISPLAY\nfeature OSD\nfeature RX_SPI\nfeature ESC\nfeature Q\nfeature feature\nfeature rx_serial\nfeature -rx_serial\n",
        &base_cfg,
    );
}

#[test]
fn mixer_without_argument_and_list() {
    compare("mixer\nmixer list\nmixer li\nmixer L\n", &base_cfg);
}

#[test]
fn mixer_set_and_invalid() {
    compare(
        "mixer QUADX\nmixer quadx\nmixer TRI\nmixer Q\nmixer CUSTOM\nmixer X\nmixer ZZZ\nmixer QUADX1234\nmixer OCTO\nmixer 1\nmixer -QUADX\n",
        &base_cfg,
    );
}

#[test]
fn map_without_argument_and_valid() {
    compare(
        "map\nmap AERT1234\nmap aetr1234\nmap TREA1234\nmap 1234AERT\nmap AERT1234\n",
        &base_cfg,
    );
}

#[test]
fn map_invalid() {
    compare(
        "map AERT123\nmap AERT12345\nmap AERT1234X\nmap AERT12AA\nmap AERT1235\nmap ZZZZZZZZ\nmap 12345678\nmap AERT1234\nmap AERT1234\n",
        &base_cfg,
    );
}

#[test]
fn board_name_and_manufacturer() {
    compare(
        "board_name\nboard_name JHEF405PRO\nboard_name jhef405pro\nboard_name JHEF\nboard_name OTHER\nboard_name X\nmanufacturer_id\nmanufacturer_id JHEF\nmanufacturer_id jhef\nmanufacturer_id OTHER\nmanufacturer_id XXXXX\nmanufacturer_id JHE\n",
        &base_cfg,
    );
}

#[test]
fn signature_and_mcu_id() {
    compare(
        "signature\nsignature 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\nmcu_id\nmcu_id x\nmcu_id foo\n",
        &base_cfg,
    );
}

#[test]
fn signature_invalid() {
    compare(
        "signature 00\nsignature 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde\nsignature 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0\nsignature ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ\nsignature 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcg\n",
        &base_cfg,
    );
}

#[test]
fn unknown_and_empty_lines() {
    compare("xyz\n\nfeature\n", &base_cfg);
}

/// Abschnitt eines `diff`-Ausgangs: von der Überschrift bis zur nächsten.
fn section_of(text: &str, heading: &str) -> String {
    let start = text.find(&format!("\r\n# {heading}")).expect("Überschrift");
    let rest = &text[start + 2..];
    let end = rest[1..].find("\r\n# ").map_or(rest.len(), |at| at + 1);
    rest[..end].to_owned()
}

fn dump_section(cfg: &Config, _heading: &str, print: &dyn Fn(&mut Dump, &Config)) -> String {
    let mut out = Capture::new();
    let mut d = Dump {
        out: &mut out,
        diff: true,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print(&mut d, cfg);
    let mut text = String::from_utf8_lossy(&out.bytes).into_owned();
    // Wie `section_of`: das führende `\r\n` der Überschrift wird entfernt.
    if text.starts_with("\r\n") {
        text.drain(0..2);
    }
    text
}

fn c_diff_section(cfg: &Config, heading: &str) -> String {
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(cfg);
    section_of(&fc.cli("diff master defaults"), heading)
}

#[test]
fn print_feature_diff() {
    let cfg = feature_cfg();
    let rust = dump_section(&cfg, "feature", &|d, c| {
        print_feature(d, c, Some("feature"))
    });
    assert_eq!(rust, c_diff_section(&cfg, "feature"));
}

#[test]
fn print_mixer_diff() {
    let cfg = mixer_cfg();
    let rust = dump_section(&cfg, "mixer", &|d, c| print_mixer(d, c, Some("mixer")));
    assert_eq!(rust, c_diff_section(&cfg, "mixer"));
}

#[test]
fn print_map_diff() {
    let cfg = map_cfg();
    let rust = dump_section(&cfg, "map", &|d, c| print_map(d, c, Some("map")));
    assert_eq!(rust, c_diff_section(&cfg, "map"));
}

#[test]
fn print_board_name_and_manufacturer_diff() {
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(&base_cfg());
    let c_text = fc.cli("diff master defaults");
    let mut out = Capture::new();
    let mut d = Dump {
        out: &mut out,
        diff: true,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print_board_name(&mut d, &board());
    print_manufacturer(&mut d, &board());
    let rust = String::from_utf8_lossy(&out.bytes).into_owned();
    assert!(c_text.contains(&rust), "C:\n{c_text}\nRust:\n{rust}");
}

#[test]
fn print_craft_name_diff() {
    let cfg = craft_cfg();
    let rust = dump_section(&cfg, "name", &|d, c| print_craft_name(d, c));
    assert_eq!(rust, c_diff_section(&cfg, "name"));
}

#[test]
fn print_craft_name_empty_is_suppressed_in_diff() {
    let cfg = base_cfg();
    let mut out = Capture::new();
    let mut d = Dump {
        out: &mut out,
        diff: true,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print_craft_name(&mut d, &cfg);
    assert!(out.bytes.is_empty());
}

#[test]
fn mcu_id_in_dump() {
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(&base_cfg());
    // `mcu_id` wird im Dump nur bei `DUMP_ALL` gedruckt (`cliMcuId`).
    let c_text = fc.cli("dump all");
    let line = c_text
        .lines()
        .find(|l| l.starts_with("mcu_id "))
        .expect("mcu_id im Dump");
    let mut out = Capture::new();
    cmd_mcu_id(&board(), &mut out);
    assert_eq!(line, String::from_utf8_lossy(&out.bytes).trim_end());
}

/// Deterministischer Zufallsgenerator (xorshift32).
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
}

const FEATURE_ARGS: &[&str] = &[
    "",
    "list",
    "li",
    "L",
    "RX_PPM",
    "rx_serial",
    "GPS",
    "-MOTOR_STOP",
    "-gps",
    "R",
    "X",
    "3D",
    "ZZZ",
    "-",
    "--",
    "RX",
    "INFLIGHT",
    "ANTI",
    "LED",
    "DISPLAY",
    "OSD",
    "RX_SPI",
    "ESC",
    "Q",
    "feature",
];
const MIXER_ARGS: &[&str] = &[
    "",
    "list",
    "li",
    "QUADX",
    "quadx",
    "TRI",
    "Q",
    "CUSTOM",
    "X",
    "ZZZ",
    "QUADX1234",
    "OCTO",
    "1",
];
const MAP_ARGS: &[&str] = &[
    "",
    "AERT1234",
    "aetr1234",
    "AERT123",
    "AERT12345",
    "AERT1234X",
    "AERT12AA",
    "1234AERT",
    "TREA1234",
    "AERT1235",
    "ZZZZZZZZ",
];
const BOARD_NAME_ARGS: &[&str] = &["", "JHEF405PRO", "jhef405pro", "JHEF", "OTHER", "X"];
const MANUFACTURER_ARGS: &[&str] = &["", "JHEF", "jhef", "OTHER", "XXXXX", "JHE"];
const SIGNATURE_ARGS: &[&str] = &[
    "",
    "00",
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde",
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0",
    "ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ",
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcg",
];
const MCU_ID_ARGS: &[&str] = &["", "x", "foo"];

#[test]
fn random_lines_500() {
    let mut rng = Rng(0x1234_5678);
    let mut lines = String::new();
    let mut signature_used = false;
    for _ in 0..500 {
        let pick = rng.next() % 7;
        let line = match pick {
            0 => format!(
                "feature {}",
                FEATURE_ARGS[(rng.next() as usize) % FEATURE_ARGS.len()]
            ),
            1 => format!(
                "mixer {}",
                MIXER_ARGS[(rng.next() as usize) % MIXER_ARGS.len()]
            ),
            2 => format!("map {}", MAP_ARGS[(rng.next() as usize) % MAP_ARGS.len()]),
            3 => format!(
                "board_name {}",
                BOARD_NAME_ARGS[(rng.next() as usize) % BOARD_NAME_ARGS.len()]
            ),
            4 => format!(
                "manufacturer_id {}",
                MANUFACTURER_ARGS[(rng.next() as usize) % MANUFACTURER_ARGS.len()]
            ),
            5 => {
                let arg = SIGNATURE_ARGS[(rng.next() as usize) % SIGNATURE_ARGS.len()];
                // Die gültige Signatur darf höchst einmal gesetzt werden:
                // danach ist sie im C gesetzt und darf nicht erneut gesetzt werden.
                if arg.len() == 64 && arg.starts_with("0123") && signature_used {
                    format!("signature {}", SIGNATURE_ARGS[0])
                } else {
                    if arg.len() == 64 && arg.starts_with("0123") {
                        signature_used = true;
                    }
                    format!("signature {}", arg)
                }
            }
            _ => format!(
                "mcu_id {}",
                MCU_ID_ARGS[(rng.next() as usize) % MCU_ID_ARGS.len()]
            ),
        };
        lines.push_str(&line);
        lines.push('\n');
    }
    compare(&lines, &base_cfg);
}
