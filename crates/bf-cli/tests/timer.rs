// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use bf_cli::print::Out;
use bf_cli::section::Dump;
use bf_cli::timer::{cmd_timer, configured, print_timer, timer_hw};
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::pg::{find, Config};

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

fn text(out: &Capture) -> String {
    String::from_utf8_lossy(&out.bytes).into_owned()
}

fn run(cfg: &mut Config, name: &str, args: &str) -> String {
    let mut out = Capture::new();
    cmd_timer(cfg, &mut out, name, args);
    text(&out)
}

fn board_cfg() -> Config {
    Config::with_board(&JHEF405PRO)
}

/// `timer`-Abschnitt der golden Datei, Zeilen mit `\n` verbunden.
fn golden_timer_section() -> String {
    let golden = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/contracts/golden/jhef405pro-4.5.1-pins.txt"
    ))
    .expect("golden file");
    let mut section = String::new();
    let mut started = false;
    for line in golden.lines() {
        if line == "# timer" {
            started = true;
        }
        if started {
            if line.is_empty() {
                break;
            }
            section.push_str(line);
            section.push('\n');
        }
    }
    section
}

#[test]
fn print_timer_matches_golden() {
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: false,
        show_defaults: false,
        hide_unused: false,
        with_defaults: true,
    };
    print_timer(&mut d, &board_cfg(), Some("timer"));
    // `cliPrintHashLine` setzt vor der Ueberschrift ein Zeilenende.
    assert_eq!(
        text(&capture)
            .replace("\r\n", "\n")
            .trim_start_matches('\n'),
        golden_timer_section()
    );
}

#[test]
fn bare_timer_command_has_no_heading() {
    let mut cfg = board_cfg();
    let out = run(&mut cfg, "timer", "");
    let expected = golden_timer_section()
        .lines()
        .skip(1)
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(out.replace("\r\n", "\n").trim_end(), expected);
}

#[test]
fn timer_hw_is_one_based_in_table_order() {
    let first = timer_hw(0x20, 1).expect("B00 first timer");
    assert_eq!(
        (first.tim, first.channel, first.output, first.af),
        (1, 4, 2, 1)
    );
    let second = timer_hw(0x20, 2).expect("B00 second timer");
    assert_eq!(
        (second.tim, second.channel, second.output, second.af),
        (3, 8, 0, 2)
    );
    let third = timer_hw(0x20, 3).expect("B00 third timer");
    assert_eq!(
        (third.tim, third.channel, third.output, third.af),
        (8, 4, 2, 3)
    );
    assert!(timer_hw(0x20, 4).is_none());
    assert!(timer_hw(0x20, 0).is_none());
    assert!(timer_hw(0, 1).is_none());
    assert!(timer_hw(0x58, 1).is_some());
    assert!(timer_hw(0x58, 2).is_none());
}

#[test]
fn configured_finds_board_assignments() {
    let cfg = board_cfg();
    assert_eq!(configured(&cfg, 0x20).map(|timer| timer.af), Some(2));
    assert_eq!(configured(&cfg, 0x13).map(|timer| timer.af), Some(1));
    assert!(configured(&cfg, 0x41).is_none());
    assert!(configured(&cfg, 0x58).is_none());
}

#[test]
fn timer_show_lists_all_timers_free() {
    let mut cfg = board_cfg();
    let out = run(&mut cfg, "timer", "show");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 17);
    assert_eq!(lines[0], "");
    assert_eq!(lines[1], "Currently active Timers:");
    assert_eq!(lines[2].len(), 23);
    assert!(lines[2].chars().all(|c| c == '-'));
    for (i, line) in lines[3..].iter().enumerate() {
        assert_eq!(*line, format!("TIM{}: FREE", i + 1));
    }
}

#[test]
fn timer_list_is_not_implemented() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "timer", "list"),
        "###ERROR IN timer: NOT IMPLEMENTED YET###\r\n"
    );
}

#[test]
fn timer_pin_without_second_argument_prints_details() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "timer", "B00"),
        "timer B00 AF2\r\n# pin B00: TIM3 CH3 (AF2)\r\n"
    );
}

#[test]
fn timer_pin_list_prints_all_options() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "timer", "B00 list"),
        "# AF1: TIM1 CH2N\r\n# AF2: TIM3 CH3\r\n# AF3: TIM8 CH2N\r\n"
    );
}

#[test]
fn timer_pin_af_changes_and_reports() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "timer", "B00 AF1"),
        "# timer B00: changed from AF2 to AF1\r\n"
    );
    assert_eq!(configured(&cfg, 0x20).map(|timer| timer.af), Some(1));
    assert_eq!(
        run(&mut cfg, "timer", "B00 AF1"),
        "# timer B00: no change: AF1\r\n"
    );
    assert_eq!(
        run(&mut cfg, "timer", "B00 AF9"),
        "###ERROR IN timer: INVALID ALTERNATE FUNCTION FOR B00: 'AF9'###\r\n"
    );
    assert_eq!(configured(&cfg, 0x20).map(|timer| timer.af), Some(1));
    assert_eq!(
        run(&mut cfg, "timer", "B00 foo"),
        "###ERROR IN timer: INVALID TIMER OPTION FOR B00: 'foo'###\r\n"
    );
}

#[test]
fn timer_pin_none_frees_the_pin() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "timer", "B00 none"),
        "# timer B00: changed from AF2 to NONE\r\n"
    );
    assert!(configured(&cfg, 0x20).is_none());
    assert_eq!(
        run(&mut cfg, "timer", "B00 none"),
        "# timer B00: no change: NONE\r\n"
    );
}

#[test]
fn timer_new_pin_uses_first_free_slot() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "timer", "D12 AF2"),
        "# timer D12: changed from NONE to AF2\r\n"
    );
    assert_eq!(configured(&cfg, 0x4c).map(|timer| timer.af), Some(2));
    assert_eq!(
        run(&mut cfg, "timer", "D12"),
        "timer D12 AF2\r\n# pin D12: TIM4 CH1 (AF2)\r\n"
    );
}

#[test]
fn timer_bad_pin_and_unused_pin_are_errors() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, "timer", "Z99"),
        "###ERROR IN timer: PARSING FAILED###\r\n"
    );
    assert_eq!(
        run(&mut cfg, "timer", "I01 AF1"),
        "###ERROR IN timer: PIN NOT USED ON BOARD.###\r\n"
    );
}

fn diff_round_trip(changes: &[&str]) {
    let mut changed = board_cfg();
    for args in changes {
        run(&mut changed, "timer", args);
    }
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: true,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print_timer(&mut d, &changed, Some("timer"));
    let mut rebuilt = board_cfg();
    for line in text(&capture).lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(args) = line.strip_prefix("timer ") else {
            panic!("unexpected diff line: {line}");
        };
        let mut capture2 = Capture::new();
        cmd_timer(&mut rebuilt, &mut capture2, "timer", args);
    }
    let Some(idx) = find(534) else {
        panic!("pgn 534 missing");
    };
    assert_eq!(changed.bytes(idx), rebuilt.bytes(idx));
}

#[test]
fn diff_round_trip_af_change() {
    diff_round_trip(&["B00 AF1"]);
}

#[test]
fn diff_round_trip_free_pin() {
    diff_round_trip(&["C09 none"]);
}

#[test]
fn diff_round_trip_new_pin() {
    diff_round_trip(&["D12 AF2"]);
}

#[test]
fn diff_round_trip_af_and_free() {
    diff_round_trip(&["B00 AF1", "C09 none"]);
}

#[test]
fn diff_without_change_is_empty() {
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: true,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print_timer(&mut d, &board_cfg(), Some("timer"));
    assert_eq!(text(&capture), "");
}

#[test]
fn diff_after_freeing_prints_none_line() {
    let mut cfg = board_cfg();
    run(&mut cfg, "timer", "C09 none");
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: true,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print_timer(&mut d, &cfg, Some("timer"));
    let out = text(&capture);
    assert!(out.contains("# timer"), "heading missing:\n{out}");
    assert!(
        out.contains("#timer C09 AF3"),
        "default line missing:\n{out}"
    );
    assert!(out.contains("timer C09 NONE"), "NONE line missing:\n{out}");
}
