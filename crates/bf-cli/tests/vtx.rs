// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Vergleich der Befehle `vtx` und `vtxtable` sowie ihrer Abschnitte
//! in `dump` und `diff` zwischen Rust und dem C-Orakel.

use bf_cli::print::Out;
use bf_cli::section::Dump;
use bf_cli::shell::{Cmd, Shell};
use bf_cli::vtx::{cmd_vtx, cmd_vtxtable, print_vtx, print_vtxtable};
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{VtxConfig, VtxTableConfig, PG_META};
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

fn run_vtx(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_vtx(&mut ctx.cfg, out, name, args);
}

fn run_vtxtable(ctx: &mut Ctx, out: &mut dyn Out, name: &str, args: &str) {
    cmd_vtxtable(&mut ctx.cfg, out, name, args);
}

fn table() -> Vec<Cmd<Ctx>> {
    vec![
        Cmd {
            name: "vtx",
            description: "vtx",
            args: "",
            run: run_vtx,
        },
        Cmd {
            name: "vtxtable",
            description: "vtxtable",
            args: "",
            run: run_vtxtable,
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
/// geänderten Gruppen 515 (`vtx`) und 546 (`vtxtable`) müssen in beiden
/// Konfigurationen dieselben Bytes haben.
fn compare(lines: &str, make_cfg: &dyn Fn() -> Config) {
    let mut ctx = Ctx { cfg: make_cfg() };
    let rust_text = run_rust(lines, &mut ctx);
    let fc = Fc::new();
    fc.set_defaults(&Config::with_board(&JHEF405PRO));
    fc.boot(&make_cfg());
    let c_text = fc.cli(lines);
    assert_eq!(rust_text, c_text, "Zeilen:\n{lines}");
    for pgn in [515u16, 546] {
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

fn vtx_cfg() -> Config {
    let mut cfg = base_cfg();
    let vtx = cfg.get_mut::<VtxConfig>();
    vtx.vtxChannelActivationConditions_0_auxChannelIndex = 4;
    vtx.vtxChannelActivationConditions_0_band = 1;
    vtx.vtxChannelActivationConditions_0_channel = 2;
    vtx.vtxChannelActivationConditions_0_power = 1;
    vtx.vtxChannelActivationConditions_0_range_startStep = 4; // 1000
    vtx.vtxChannelActivationConditions_0_range_endStep = 44; // 2000
    let table = cfg.get_mut::<VtxTableConfig>();
    table.bands = 2;
    table.channels = 2;
    table.powerLevels = 2;
    table.frequency[0] = 6000;
    table.bandNames[0] = b'T';
    table.bandNames[1] = b'E';
    table.bandNames[2] = b'S';
    table.bandNames[3] = b'T';
    table.bandNames[4] = b' ';
    table.bandNames[5] = b' ';
    table.bandNames[6] = b' ';
    table.bandNames[7] = b' ';
    table.bandNames[8] = 0;
    cfg
}

#[test]
fn vtx_without_argument() {
    compare("vtx\n", &base_cfg);
}

#[test]
fn vtx_valid() {
    compare(
        "vtx 0 0 0 0 0 900 2100\nvtx 9 13 1 1 1 1000 2000\nvtx 1 4 1 2 1 1700 2100\nvtx 2 0 0 0 0 900 900\nvtx 0 0 0 0 0 900 2100\n",
        &base_cfg,
    );
}

#[test]
fn vtx_missing_arguments() {
    compare(
        "vtx 0\nvtx 0 1\nvtx 0 1 1\nvtx 0 1 1 1\nvtx 0 1 1 1 1000\n",
        &base_cfg,
    );
}

#[test]
fn vtx_excess_arguments() {
    compare(
        "vtx 0 0 0 0 0 900 2100 extra\nvtx 0 0 0 0 0 900 2100 1\nvtx 0 0 0 0 0 900 2100 999\n",
        &base_cfg,
    );
}

#[test]
fn vtx_too_large() {
    compare(
        "vtx 10 0 0 0 0 900 2100\nvtx 999 0 0 0 0 900 2100\nvtx 0 14 0 0 0 900 2100\nvtx 0 0 9 0 0 900 2100\nvtx 0 0 0 9 0 900 2100\nvtx 0 0 0 0 0 3000 2100\nvtx 0 0 0 0 0 900 9999\n",
        &base_cfg,
    );
}

#[test]
fn vtx_negative() {
    compare(
        "vtx -1 0 0 0 0 900 2100\nvtx 0 -1 0 0 0 900 2100\nvtx 0 0 -1 0 0 900 2100\nvtx 0 0 0 -1 0 900 2100\nvtx 0 0 0 0 0 -100 2100\nvtx 0 0 0 0 0 900 -100\n",
        &base_cfg,
    );
}

#[test]
fn vtx_nonsense() {
    compare(
        "vtx x 0 0 0 0 900 2100\nvtx 0 x 0 0 0 900 2100\nvtx 0 0 x 0 0 900 2100\nvtx 0 0 0 x 0 900 2100\nvtx 0 0 0 0 x 2100\nvtx 0 0 0 0 0 x 2100\nvtx 0 0 0 0 0 900 x\n",
        &base_cfg,
    );
}

#[test]
fn vtxtable_without_argument() {
    compare("vtxtable\n", &base_cfg);
}

#[test]
fn vtxtable_bands() {
    compare(
        "vtxtable bands 0\nvtxtable bands 8\nvtxtable bands 1\nvtxtable bands 9\nvtxtable bands -1\nvtxtable bands x\nvtxtable BANDS 3\nvtxtable Bands 2\n",
        &base_cfg,
    );
}

#[test]
fn vtxtable_channels() {
    compare(
        "vtxtable channels 0\nvtxtable channels 8\nvtxtable channels 3\nvtxtable channels 9\nvtxtable channels -1\nvtxtable channels x\nvtxtable CHANNELS 2\n",
        &base_cfg,
    );
}

#[test]
fn vtxtable_powerlevels() {
    compare(
        "vtxtable powerlevels\nvtxtable powerlevels 0\nvtxtable powerlevels 8\nvtxtable powerlevels 3\nvtxtable powerlevels 9\nvtxtable powerlevels -1\nvtxtable powerlevels x\nvtxtable POWERLEVELS 2\n",
        &base_cfg,
    );
}

#[test]
fn vtxtable_powervalues() {
    compare(
        "vtxtable powerlevels 2\nvtxtable powervalues 100 200\nvtxtable powervalues 100\nvtxtable powervalues 100 200 300\nvtxtable powervalues\nvtxtable powervalues -1 65536\nvtxtable powervalues x y\n",
        &base_cfg,
    );
}

#[test]
fn vtxtable_powerlabels() {
    compare(
        "vtxtable powerlevels 2\nvtxtable powerlabels AB CD\nvtxtable powerlabels A\nvtxtable powerlabels AB CD EF\nvtxtable powerlabels\nvtxtable powerlabels abcdef ghi\nvtxtable powerlabels 1 2\n",
        &base_cfg,
    );
}

#[test]
fn vtxtable_band() {
    compare(
        "vtxtable channels 2\nvtxtable band 1 BOSCAM A 5740 5760\nvtxtable band 1 BOSCAM A FACTORY 5740 5760\nvtxtable band 1 BOSCAM A CUSTOM 5740 5760\nvtxtable band 1 BOSCAM A BADFLAG 5740 5760\nvtxtable band 1 BOSCAM A -1 5760\nvtxtable band 1 BOSCAM A 5740\nvtxtable band 1 BOSCAM A 5740 5760 5780\nvtxtable band 0 BOSCAM A 5740 5760\nvtxtable band 9 BOSCAM A 5740 5760\nvtxtable band 1\nvtxtable band 1 BOSCAM\nvtxtable band 1 BOSCAM A\nvtxtable band x BOSCAM A 5740 5760\nvtxtable band 1 longbandname B 5740 5760\nvtxtable BAND 1 BOSCAM a 5740 5760\nvtxtable channels 8\nvtxtable band 1 BOSCAM A FACTORY 5740 5760 5780 5800 5820 5840 5860 5880\n",
        &base_cfg,
    );
}

#[test]
fn vtxtable_invalid_subcommand() {
    compare(
        "vtxtable foo\nvtxtable foo bar\nvtxtable bandx 1\nvtxtable bandsx 3\nvtxtable power 1\n",
        &base_cfg,
    );
}

#[test]
fn unknown_and_empty_lines() {
    compare("xyz\n\nvtx\n", &base_cfg);
}

/// Abschnitt eines `diff`-Ausgangs: von der Überschrift bis zur nächsten.
/// Die Überschrift wird als exakte Zeile gesucht (sonst würde `vtx`
/// die Zeile `vtxtable` treffen). Rückwärts wird über vorausgehende
/// `#{heading} `-Zeilen (Default-Zeilen dieser Sektion) gegangen; das
/// Ende ist die erste folgende Zeile mit `# ` (nächste Überschrift).
fn section_of(text: &str, heading: &str) -> String {
    let lines: Vec<&str> = text.split("\r\n").collect();
    let idx = lines
        .iter()
        .position(|l| *l == format!("# {heading}"))
        .expect("Überschrift");
    let mut start = idx;
    let mut i = idx;
    while i > 0 {
        let prev = lines[i - 1];
        if prev.is_empty() {
            i -= 1;
            continue;
        }
        if prev.starts_with(&format!("#{heading} ")) {
            start = i - 1;
            i -= 1;
        } else {
            break;
        }
    }
    let mut end = lines.len();
    for (offset, line) in lines[start + 1..].iter().enumerate() {
        if line.starts_with("# ") {
            end = start + 1 + offset;
            break;
        }
    }
    lines[start..end]
        .join("\r\n")
        .trim_end_matches("\r\n")
        .to_owned()
}

fn dump_section(cfg: &Config, print: &dyn Fn(&mut Dump, &Config)) -> String {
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
fn print_vtx_diff() {
    let cfg = vtx_cfg();
    let rust = dump_section(&cfg, &|d, c| print_vtx(d, c, Some("vtx")));
    assert_eq!(rust.trim_end_matches("\r\n"), c_diff_section(&cfg, "vtx"));
}

#[test]
fn print_vtxtable_diff() {
    let cfg = vtx_cfg();
    let rust = dump_section(&cfg, &|d, c| print_vtxtable(d, c, Some("vtxtable")));
    assert_eq!(
        rust.trim_end_matches("\r\n"),
        c_diff_section(&cfg, "vtxtable")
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

const VTX_ARGS: &[&str] = &[
    "0 0 0 0 0 900 2100",
    "1 1 1 1 1 1000 2000",
    "9 13 1 1 1 1700 2100",
    "0",
    "0 1",
    "0 1 1",
    "0 1 1 1",
    "0 1 1 1 1000",
    "10 0 0 0 0 900 2100",
    "-1 0 0 0 0 900 2100",
    "0 14 0 0 0 900 2100",
    "0 0 9 0 0 900 2100",
    "0 0 0 9 0 900 2100",
    "0 0 0 0 0 3000 2100",
    "0 0 0 0 0 -100 2100",
    "x 0 0 0 0 900 2100",
    "0 x 0 0 0 900 2100",
    "0 0 0 0 0 900 2100 extra",
    "2 0 0 0 0 900 900",
];

const VTXTABLE_ARGS: &[&str] = &[
    "",
    "bands 0",
    "bands 3",
    "bands 8",
    "bands 9",
    "bands -1",
    "bands x",
    "BANDS 2",
    "channels 0",
    "channels 2",
    "channels 8",
    "channels 9",
    "powerlevels",
    "powerlevels 0",
    "powerlevels 2",
    "powerlevels 8",
    "powerlevels 9",
    "powervalues 100 200",
    "powervalues 100",
    "powervalues 100 200 300",
    "powervalues",
    "powerlabels AB CD",
    "powerlabels AB",
    "powerlabels abcdef ghi",
    "band 1 BOSCAM A 5740 5760",
    "band 1 BOSCAM A FACTORY 5740 5760",
    "band 1 BOSCAM A CUSTOM 5740 5760",
    "band 1 BOSCAM A BAD 5740",
    "band 1 BOSCAM A 5740",
    "band 1 BOSCAM A -1 5760",
    "band 9 BOSCAM A 5740 5760",
    "band 0 BOSCAM A 5740 5760",
    "band 1",
    "band 1 BOSCAM A 5740 5760 5780 5800 5820 5840 5860 5880",
    "foo",
    "bandx 1",
];

fn random_lines() -> String {
    let mut rng = Rng(0x1234_5678);
    let mut lines = String::new();
    for _ in 0..500 {
        let pick = rng.next() % 2;
        let line = match pick {
            0 => format!("vtx {}", VTX_ARGS[(rng.next() as usize) % VTX_ARGS.len()]),
            _ => format!(
                "vtxtable {}",
                VTXTABLE_ARGS[(rng.next() as usize) % VTXTABLE_ARGS.len()]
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
