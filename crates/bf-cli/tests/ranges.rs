// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Vergleich der Befehle `adjrange`, `rxrange` und `rxfail` sowie ihrer
//! Abschnitte in `dump` und `diff` zwischen Rust und dem C-Orakel.

use bf_cli::print::Out;
use bf_cli::ranges::{
    cmd_adjrange, cmd_rxfail, cmd_rxrange, print_adjrange, print_rxfail, print_rxrange,
};
use bf_cli::section::Dump;
use bf_cli::shell::{Cmd, Shell};
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{
    AdjustmentRanges, RxChannelRangeConfigs, RxFailsafeChannelConfigs, PG_META,
};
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

struct Ctx {
    cfg: Config,
}

fn run_adjrange(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_adjrange(&mut ctx.cfg, out, name, args);
}

fn run_rxrange(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_rxrange(&mut ctx.cfg, out, name, args);
}

fn run_rxfail(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_rxfail(&mut ctx.cfg, out, name, args);
}

fn table() -> Vec<Cmd<Ctx>> {
    vec![
        Cmd {
            name: "adjrange",
            description: "adjrange",
            args: "",
            run: run_adjrange,
        },
        Cmd {
            name: "rxrange",
            description: "rxrange",
            args: "",
            run: run_rxrange,
        },
        Cmd {
            name: "rxfail",
            description: "rxfail",
            args: "",
            run: run_rxfail,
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
/// geänderten Gruppen 37 (`adjrange`), 44 (`rxrange`) und 43 (`rxfail`)
/// müssen in beiden Konfigurationen dieselben Bytes haben.
fn compare(lines: &str, make_cfg: &dyn Fn() -> Config) {
    let mut ctx = Ctx { cfg: make_cfg() };
    let rust_text = run_rust(lines, &mut ctx);
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(&make_cfg());
    let c_text = fc.cli(lines);
    assert_eq!(rust_text, c_text, "Zeilen:\n{lines}");
    for pgn in [37u16, 44, 43] {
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

fn ranges_cfg() -> Config {
    let mut cfg = base_cfg();
    let ar = cfg.get_at_mut::<AdjustmentRanges>(0);
    *ar = AdjustmentRanges {
        auxChannelIndex: 1,
        range_startStep: 32,
        range_endStep: 48,
        adjustmentConfig: 1,
        auxSwitchChannelIndex: 2,
        _pad5: [0; 1],
        adjustmentCenter: 100,
        adjustmentScale: 200,
    };
    let rr = cfg.get_at_mut::<RxChannelRangeConfigs>(1);
    rr.min = 1200;
    rr.max = 1800;
    let rf0 = cfg.get_at_mut::<RxFailsafeChannelConfigs>(0);
    rf0.mode = 2; // SET
    rf0.step = 20;
    let rf1 = cfg.get_at_mut::<RxFailsafeChannelConfigs>(1);
    rf1.mode = 1; // HOLD
    rf1.step = 10;
    let rf5 = cfg.get_at_mut::<RxFailsafeChannelConfigs>(5);
    rf5.mode = 2; // SET
    rf5.step = 30;
    cfg
}

#[test]
fn adjrange_without_argument() {
    compare("adjrange\n", &base_cfg);
}

#[test]
fn adjrange_valid() {
    compare(
        "adjrange 0 0 1 1700 2100 1 2\nadjrange 0 0 1 1700 2100 1 2 100 200\nadjrange 1 0 2 1300 1700 5 3\nadjrange 29 0 13 900 2100 33 13 0 0\nadjrange 2 0 0 900 2100 0 0\nadjrange 3 0 5 900 900 33 13\nadjrange 4 0 1 1700 2100 1 2 -5 99999\n",
        &base_cfg,
    );
}

#[test]
fn adjrange_missing_arguments() {
    compare(
        "adjrange 0\nadjrange 0 0\nadjrange 0 0 1\nadjrange 0 0 1 1700\nadjrange 0 0 1 1700 2100\nadjrange 0 0 1 1700 2100 1\n",
        &base_cfg,
    );
}

#[test]
fn adjrange_excess_arguments() {
    compare(
        "adjrange 0 0 1 1700 2100 1 2 100 200 extra\nadjrange 0 0 1 1700 2100 1 2 100\nadjrange 0 0 1 1700 2100 1 2 100 200 300\n",
        &base_cfg,
    );
}

#[test]
fn adjrange_too_large() {
    compare(
        "adjrange 30 0 1 1700 2100 1 2\nadjrange 999 0 1 1700 2100 1 2\nadjrange 0 0 14 1700 2100 1 2\nadjrange 0 0 1 1700 2100 34 2\nadjrange 0 0 1 1700 2100 1 14\nadjrange 0 0 1 3000 2100 1 2\nadjrange 0 0 1 1700 3000 1 2\n",
        &base_cfg,
    );
}

#[test]
fn adjrange_negative() {
    compare(
        "adjrange -1 0 1 1700 2100 1 2\nadjrange 0 0 -1 1700 2100 1 2\nadjrange 0 0 1 -100 2100 1 2\nadjrange 0 0 1 1700 2100 -1 2\nadjrange 0 0 1 1700 2100 1 -1\n",
        &base_cfg,
    );
}

#[test]
fn adjrange_nonsense() {
    compare(
        "adjrange x 0 1 1700 2100 1 2\nadjrange 0 x 1 1700 2100 1 2\nadjrange 0 0 x 1700 2100 1 2\nadjrange 0 0 1 x 2100 1 2\nadjrange 0 0 1 1700 2100 x 2\nadjrange 0 0 1 1700 2100 1 x\n",
        &base_cfg,
    );
}

#[test]
fn rxrange_without_argument() {
    compare("rxrange\n", &base_cfg);
}

#[test]
fn rxrange_reset() {
    compare(
        "rxrange reset\nrxrange RESET\nrxrange Reset\nrxrange res\n",
        &base_cfg,
    );
}

#[test]
fn rxrange_valid() {
    compare(
        "rxrange 0 1000 2000\nrxrange 1 750 2250\nrxrange 3 1000 2000\nrxrange 0 1200 1800\nrxrange 2 750 2250\n",
        &base_cfg,
    );
}

#[test]
fn rxrange_missing_arguments() {
    compare("rxrange 0\nrxrange 0 1000\nrxrange 1 1000\n", &base_cfg);
}

#[test]
fn rxrange_excess_arguments() {
    compare(
        "rxrange 0 1000 2000 extra\nrxrange 0 1000 2000 3000\n",
        &base_cfg,
    );
}

#[test]
fn rxrange_too_large() {
    compare(
        "rxrange 4 1000 2000\nrxrange 999 1000 2000\nrxrange 0 749 2000\nrxrange 0 1000 2251\nrxrange 0 3000 2000\n",
        &base_cfg,
    );
}

#[test]
fn rxrange_negative() {
    compare(
        "rxrange -1 1000 2000\nrxrange 0 -1 2000\nrxrange 0 1000 -1\n",
        &base_cfg,
    );
}

#[test]
fn rxrange_nonsense() {
    compare(
        "rxrange x 1000 2000\nrxrange 0 x 2000\nrxrange 0 1000 x\nrxrange 0 1000\n",
        &base_cfg,
    );
}

#[test]
fn rxfail_without_argument() {
    compare("rxfail\n", &base_cfg);
}

#[test]
fn rxfail_valid() {
    compare(
        "rxfail 0\nrxfail 1\nrxfail 0 a\nrxfail 0 h\nrxfail 0 s 1500\nrxfail 1 s 1000\nrxfail 1 a\nrxfail 4 h\nrxfail 4 s 1500\nrxfail 17 h\nrxfail 17 s 2250\nrxfail 3 s 750\n",
        &base_cfg,
    );
}

#[test]
fn rxfail_missing_value() {
    compare("rxfail 0 s\nrxfail 1 s\nrxfail 4 s\n", &base_cfg);
}

#[test]
fn rxfail_value_for_non_set_mode() {
    compare(
        "rxfail 0 h 1500\nrxfail 0 a 1500\nrxfail 4 h 1500\n",
        &base_cfg,
    );
}

#[test]
fn rxfail_aux_auto_invalid() {
    compare("rxfail 4 a\nrxfail 17 a\n", &base_cfg);
}

#[test]
fn rxfail_too_large() {
    compare("rxfail 18\nrxfail 999\nrxfail 256\n", &base_cfg);
}

#[test]
fn rxfail_negative() {
    compare("rxfail -1\nrxfail 0 s -1\n", &base_cfg);
}

#[test]
fn rxfail_nonsense() {
    compare(
        "rxfail x\nrxfail 0 x\nrxfail 0 A\nrxfail 0 s x\nrxfail 0 1\n",
        &base_cfg,
    );
}

#[test]
fn rxfail_value_clamping() {
    compare(
        "rxfail 0 s 100\nrxfail 0 s 9999\nrxfail 0 s 751\nrxfail 0 s 750\nrxfail 0 s 2250\nrxfail 0 s 1500 extra\n",
        &base_cfg,
    );
}

#[test]
fn unknown_and_empty_lines() {
    compare("xyz\n\nadjrange\n", &base_cfg);
}

/// Abschnitt eines `diff`-Ausgangs: von der Überschrift bis zur nächsten.
/// `print…` druckt die Default-Zeile nach der Überschrift, daher wird
/// rückwärts über vorausgehende `#{heading}`-Zeilen gegangen (leere Zeilen
/// werden übersprungen). Das Ende ist die erste Zeile mit `#`, die weder
/// Default-Zeile dieser Sektion noch deren Überschrift ist.
fn section_of(text: &str, heading: &str) -> String {
    let mut boundary = text.find(&format!("\r\n# {heading}")).expect("Überschrift");
    let mut start = boundary + 2;
    while let Some(prev) = text[..boundary].rfind("\r\n") {
        let line = &text[prev + 2..boundary];
        if line.is_empty() {
            boundary = prev;
            continue;
        }
        if line.starts_with(&format!("#{heading}")) {
            start = prev + 2;
            boundary = prev;
        } else {
            break;
        }
    }
    let rest = &text[start..];
    let mut end = rest.len();
    let mut from = 0;
    while let Some(at) = rest[from..].find("\r\n#") {
        let ls = from + at + 2;
        let le = rest[ls..].find("\r\n").map_or(rest.len(), |o| ls + o);
        let line = &rest[ls..le];
        if line.starts_with(&format!("#{heading}")) || line.starts_with(&format!("# {heading}")) {
            from = ls;
        } else {
            end = from + at + 2;
            break;
        }
    }
    rest[..end].trim_end_matches("\r\n").to_owned()
}

fn dump_section(cfg: &Config, print: &dyn Fn(&mut Dump, &Config, Option<&'static str>)) -> String {
    let mut out = Capture::new();
    let mut d = Dump {
        out: &mut out,
        diff: true,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print(&mut d, cfg, Some("placeholder"));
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
fn print_adjrange_diff() {
    let cfg = ranges_cfg();
    let rust = dump_section(&cfg, &|d, c, _| print_adjrange(d, c, Some("adjrange")));
    assert_eq!(
        rust.trim_end_matches("\r\n"),
        c_diff_section(&cfg, "adjrange")
    );
}

#[test]
fn print_rxrange_diff() {
    let cfg = ranges_cfg();
    let rust = dump_section(&cfg, &|d, c, _| print_rxrange(d, c, Some("rxrange")));
    assert_eq!(
        rust.trim_end_matches("\r\n"),
        c_diff_section(&cfg, "rxrange")
    );
}

#[test]
fn print_rxfail_diff() {
    let cfg = ranges_cfg();
    let rust = dump_section(&cfg, &|d, c, _| print_rxfail(d, c, Some("rxfail")));
    assert_eq!(
        rust.trim_end_matches("\r\n"),
        c_diff_section(&cfg, "rxfail")
    );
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

const ADJRANGE_ARGS: &[&str] = &[
    "0 0 1 1700 2100 1 2",
    "0 0 1 1700 2100 1 2 100 200",
    "1 0 2 1300 1700 5 3",
    "2 0 0 900 2100 0 0",
    "29 0 13 900 2100 33 13 0 0",
    "30 0 1 1700 2100 1 2",
    "-1 0 1 1700 2100 1 2",
    "0 0 14 1700 2100 1 2",
    "0 0 1 1700 2100 34 2",
    "0 0 1 1700 2100 1 14",
    "0 0 1 3000 2100 1 2",
    "0 0 1 1700 2100 1 2 -5 99999",
    "0",
    "0 0",
    "0 0 1",
    "0 0 1 1700",
    "0 0 1 1700 2100",
    "0 0 1 1700 2100 1",
    "x 0 1 1700 2100 1 2",
    "0 x 1 1700 2100 1 2",
    "0 0 x 1700 2100 1 2",
    "0 0 1 1700 2100 1 2 100",
    "0 0 1 1700 2100 1 2 100 200 extra",
    "3 0 5 900 900 33 13",
];

const RXRANGE_ARGS: &[&str] = &[
    "",
    "reset",
    "RESET",
    "Reset",
    "res",
    "0 1000 2000",
    "1 750 2250",
    "3 1000 2000",
    "0 1200 1800",
    "0",
    "0 1000",
    "4 1000 2000",
    "999 1000 2000",
    "-1 1000 2000",
    "0 749 2000",
    "0 1000 2251",
    "0 -1 2000",
    "0 1000 2000 extra",
    "x 1000 2000",
    "0 x 2000",
    "0 1000 x",
];

const RXFAIL_ARGS: &[&str] = &[
    "",
    "0",
    "1",
    "0 a",
    "0 h",
    "0 s 1500",
    "1 s 1000",
    "1 a",
    "4 h",
    "4 s 1500",
    "4 a",
    "17 h",
    "17 s 2250",
    "18",
    "999",
    "256",
    "-1",
    "0 x",
    "0 A",
    "0 s",
    "0 h 1500",
    "0 a 1500",
    "0 s 100",
    "0 s 9999",
    "0 s -1",
    "0 s 751",
    "0 s 750",
    "0 s 2250",
    "5 s 1500 extra",
    "x",
    "0 s x",
];

fn random_lines() -> String {
    let mut rng = Rng(0x1234_5678);
    let mut lines = String::new();
    for _ in 0..500 {
        let pick = rng.next() % 3;
        let line = match pick {
            0 => format!(
                "adjrange {}",
                ADJRANGE_ARGS[(rng.next() as usize) % ADJRANGE_ARGS.len()]
            ),
            1 => format!(
                "rxrange {}",
                RXRANGE_ARGS[(rng.next() as usize) % RXRANGE_ARGS.len()]
            ),
            _ => format!(
                "rxfail {}",
                RXFAIL_ARGS[(rng.next() as usize) % RXFAIL_ARGS.len()]
            ),
        };
        lines.push_str(&line);
        lines.push('\n');
    }
    lines
}

#[test]
fn random_lines_500() {
    compare(&random_lines(), &base_cfg);
}
