// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use bf_cli::dump::{cmd_diff, cmd_dump, VersionInfo};
use bf_cli::print::Out;
use bf_cli::sections::Board;
use bf_cli::value::{cmd_get, Profiles};
use bf_config::board::{BoardDefaults, Patch};
use bf_config::gen_cli::{CliValue, CLI_VALUES};
use bf_config::pg::Config;

// Kleines eigenes Board: nur `dyn_notch_min_hz` (PGN 554,
// Offset 0) wird von 100 auf 42 geaendert. Die Function-Gruppe
// `gyro_lpf1_static_hz` (PGN 10, Offset 4) bleibt beim
// Basis-Standardwert 250.
static PATCHES: &[Patch] = &[Patch {
    pgn: 554,
    offset: 0,
    bytes: &[42, 0],
}];

static TEST_BOARD: BoardDefaults = BoardDefaults {
    name: "TEST_BOARD",
    patches: PATCHES,
};

struct Capture {
    buf: Vec<u8>,
}

impl Out for Capture {
    fn put(&mut self, b: u8) {
        self.buf.push(b);
    }
    fn flush(&mut self) {}
}

const BOARD: Board = Board {
    name: "TESTBOARD",
    manufacturer: "TEST",
    signature: None,
    uid: [1, 2, 3],
};

fn capture() -> Capture {
    Capture { buf: Vec::new() }
}

fn as_str(c: &Capture) -> &str {
    std::str::from_utf8(&c.buf).unwrap()
}

fn profiles() -> Profiles {
    Profiles {
        pid: 0,
        rate: 0,
        battery: 0,
    }
}

fn version_info() -> VersionInfo<'static> {
    VersionInfo {
        target: "F405",
        board_id: "test",
        date: "2026-12-02",
        time: "12:34:56",
        revision: "abc1234",
    }
}

fn find_value(name: &str) -> &CliValue {
    CLI_VALUES.iter().find(|v| v.name == name).unwrap()
}

fn set_u16(cfg: &mut Config, name: &str, value: u16) {
    let v = find_value(name);
    cfg.set_u16(v.pg as usize, v.offset as usize, value);
}

fn set_lines(text: &str) -> Vec<&str> {
    text.split("\r\n")
        .filter(|line| line.starts_with("set "))
        .collect()
}

fn get_text(cfg: &Config, name: &str) -> String {
    let mut out = capture();
    cmd_get(cfg, &profiles(), &mut out, "get", name);
    as_str(&out).to_owned()
}

fn diff_text(cfg: &Config) -> String {
    let mut out = capture();
    cmd_diff(cfg, &profiles(), &version_info(), &BOARD, &mut out, "");
    as_str(&out).to_owned()
}

fn dump_text(cfg: &Config) -> String {
    let mut out = capture();
    cmd_dump(cfg, &profiles(), &version_info(), &BOARD, &mut out, "");
    as_str(&out).to_owned()
}

#[test]
fn function_group_unchanged_has_no_default_line() {
    let cfg = Config::with_board(&TEST_BOARD);
    assert_eq!(
        get_text(&cfg, "gyro_lpf1_static_hz"),
        "gyro_lpf1_static_hz = 250\r\nAllowed range: 0 - 1000\r\n"
    );
}

#[test]
fn function_group_changed_shows_default_value() {
    let mut cfg = Config::with_board(&TEST_BOARD);
    set_u16(&mut cfg, "gyro_lpf1_static_hz", 100);
    assert_eq!(
        get_text(&cfg, "gyro_lpf1_static_hz"),
        "gyro_lpf1_static_hz = 100\r\nAllowed range: 0 - 1000\r\nDefault value: 250\r\n"
    );
}

#[test]
fn diff_shows_exactly_the_changed_set_line() {
    let mut cfg = Config::with_board(&TEST_BOARD);
    set_u16(&mut cfg, "gyro_lpf1_static_hz", 100);
    assert_eq!(
        set_lines(&diff_text(&cfg)),
        ["set gyro_lpf1_static_hz = 100"]
    );
}

#[test]
fn diff_without_set_line_at_default_value() {
    let mut cfg = Config::with_board(&TEST_BOARD);
    set_u16(&mut cfg, "gyro_lpf1_static_hz", 250);
    assert!(set_lines(&diff_text(&cfg)).is_empty());
}

#[test]
fn board_changed_value_is_default_and_missing_in_diff() {
    let cfg = Config::with_board(&TEST_BOARD);
    assert_eq!(
        get_text(&cfg, "dyn_notch_min_hz"),
        "dyn_notch_min_hz = 42\r\nAllowed range: 20 - 250\r\n"
    );
    assert!(set_lines(&diff_text(&cfg)).is_empty());
}

#[test]
fn dump_with_board_has_more_set_lines_than_without() {
    let plain = Config::new();
    let board = Config::with_board(&TEST_BOARD);
    assert!(
        set_lines(&dump_text(&board)).len() > set_lines(&dump_text(&plain)).len(),
        "Board-dump muss mehr `set`-Zeilen haben als `Config::new()`"
    );
}
