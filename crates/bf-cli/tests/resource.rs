// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c

use bf_cli::print::Out;
use bf_cli::resource::{
    cmd_resource, index_to_input, input_to_index, parse_pin, pin_exists, print_resource, Pin,
    PinOwner,
};
use bf_cli::section::Dump;
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_tables::{OWNER_NAMES, RESOURCES};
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

fn run(cfg: &mut Config, owners: &[PinOwner], name: &str, args: &str) -> String {
    let mut out = Capture::new();
    cmd_resource(cfg, owners, &mut out, name, args);
    text(&out)
}

fn board_cfg() -> Config {
    Config::with_board(&JHEF405PRO)
}

#[test]
fn golden_resources_section() {
    let golden = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/contracts/golden/jhef405pro-4.5.1-pins.txt"
    ))
    .expect("golden file");
    // Die 4.5.1-Tabelle unterscheidet sich in den NONE-Zeilen (Anzahl
    // der Serien-/Inverter-Eintraege, fehlende Features wie SERVO/PPM).
    // Pin-belegte Zeilen muessen byteidentisch sein.
    let section: Vec<&str> = golden
        .lines()
        .take_while(|line| !line.is_empty())
        .filter(|line| !line.ends_with(" NONE"))
        .collect();
    let mut out = Capture::new();
    let mut d = Dump {
        out: &mut out,
        diff: false,
        show_defaults: false,
        hide_unused: false,
        with_defaults: true,
    };
    print_resource(&mut d, &board_cfg(), Some("resources"));
    let normalized = text(&out).replace("\r\n", "\n");
    let got: Vec<&str> = normalized
        .trim_start_matches('\n')
        .lines()
        .filter(|line| !line.ends_with(" NONE"))
        .collect();
    assert_eq!(got, section);
}

#[test]
fn pin_parse_and_display() {
    assert_eq!(parse_pin("B07"), Some(0x27));
    assert_eq!(parse_pin("b7"), Some(0x27));
    assert_eq!(parse_pin("A00"), Some(0x10));
    assert_eq!(parse_pin("F15"), Some(0x6f));
    assert_eq!(parse_pin("NONE"), Some(0));
    assert_eq!(parse_pin("none"), Some(0));
    assert_eq!(parse_pin("B16"), None);
    assert_eq!(parse_pin("B-1"), None);
    assert_eq!(parse_pin("G00"), Some(0x70)); // strToPin nimmt A bis I
    assert_eq!(parse_pin("XYZ"), None);
    assert_eq!(parse_pin("B"), None);
    assert_eq!(parse_pin(""), None);
    assert_eq!(parse_pin("B07x"), Some(0x27));
    assert_eq!(format!("{}", Pin(0x27)), "B07");
    assert_eq!(format!("{}", Pin(0x10)), "A00");
    assert_eq!(format!("{}", Pin(0x6f)), "F15");
    assert!(pin_exists(0x10));
    assert!(pin_exists(0x6f));
    assert!(!pin_exists(0x70));
    assert!(!pin_exists(0));
    assert_eq!(index_to_input(3, 0), 1);
    assert_eq!(index_to_input(3, 7), 8);
    assert_eq!(input_to_index(3, 1), 0);
    assert_eq!(input_to_index(3, 8), 7);
}

#[test]
fn bare_resource_hides_unused() {
    let mut cfg = board_cfg();
    let out = run(&mut cfg, &[], "resource", "");
    assert!(!out.contains("NONE"));
    assert!(out.contains("resource MOTOR 1 B00\r\n"));
    assert!(out.contains("resource BEEPER 1 C13\r\n"));
}

#[test]
fn resource_show() {
    let mut cfg = board_cfg();
    let owners = [
        PinOwner {
            tag: 0x20,
            owner: 3,
            index: 1,
        },
        PinOwner {
            tag: 0x21,
            owner: 3,
            index: 2,
        },
        PinOwner {
            tag: 0x10,
            owner: 43,
            index: 0,
        },
    ];
    let out = run(&mut cfg, &owners, "resource", "show");
    assert_eq!(
        out,
        "Currently active IO resource assignments:\r\n(reboot to update)\r\n--------------------\r\n# resource B00: MOTOR 1\r\n# resource B01: MOTOR 2\r\n# resource A00: BEEPER\r\n"
    );
    let empty = run(&mut cfg, &[], "resource", "show all");
    assert_eq!(
        empty,
        "Currently active IO resource assignments:\r\n(reboot to update)\r\n--------------------\r\n"
    );
}

#[test]
fn resource_invalid_name_and_index() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, &[], "resource", "ZZZ 1 B00"),
        "###ERROR IN resource: INVALID RESOURCE NAME: 'ZZZ'###\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "MOTOR 9 B00"),
        "###ERROR IN resource: INDEX NOT BETWEEN 1 AND 8###\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "MOTOR B00"),
        "###ERROR IN resource: INDEX NOT BETWEEN 1 AND 8###\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "BEEPER 2 B00"),
        "###ERROR IN resource: INDEX NOT BETWEEN 1 AND 1###\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "BEEPER 0 B00"),
        "###ERROR IN resource: INDEX NOT BETWEEN 1 AND 1###\r\n"
    );
}

#[test]
fn resource_set_and_free() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, &[], "resource", "BEEPER 1 B02"),
        "\r\nResource is set to B02\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "BEEPER"),
        "# resource BEEPER 1 B02\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "BEEPER 1 NONE"),
        "Resource is freed\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "BEEPER 1"),
        "# resource BEEPER 1 NONE\r\n"
    );
}

#[test]
fn resource_parse_failures() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, &[], "resource", "MOTOR 1 XYZ"),
        "###ERROR IN resource: Failed to parse 'XYZ' as pin###\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "MOTOR 1 B99"),
        "###ERROR IN resource: Failed to parse 'B99' as pin###\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "MOTOR 1 G07"),
        "###ERROR IN resource: PARSING FAILED###\r\n"
    );
}

#[test]
fn resource_duplicate_frees_same_kind() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, &[], "resource", "MOTOR 2 B00"),
        "\r\nNOTE: B00 already assigned to MOTOR 1. MOTOR 1 disabled.\r\n\r\nResource is set to B00\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "MOTOR 1"),
        "# resource MOTOR 1 NONE\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "MOTOR 2"),
        "# resource MOTOR 2 B00\r\n"
    );
}

#[test]
fn resource_duplicate_other_kind_keeps() {
    let mut cfg = board_cfg();
    assert_eq!(
        run(&mut cfg, &[], "resource", "BEEPER 1 B00"),
        "\r\nNOTE: B00 already assigned to MOTOR 1.\r\n\r\nResource is set to B00\r\n"
    );
    assert_eq!(
        run(&mut cfg, &[], "resource", "MOTOR 1"),
        "# resource MOTOR 1 B00\r\n"
    );
}

fn apply_resource_line(cfg: &mut Config, line: &str) -> bool {
    let mut parts = line.split(' ');
    let Some(kind) = parts.next() else {
        return false;
    };
    if kind != "resource" {
        return false;
    }
    let (Some(owner_name), Some(index_text), Some(pin_text)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let Some(row) = RESOURCES
        .iter()
        .find(|row| OWNER_NAMES.get(row.owner as usize) == Some(&owner_name))
    else {
        return false;
    };
    let Some(idx) = find(row.pgn) else {
        return false;
    };
    let Some(tag) = parse_pin(pin_text) else {
        return false;
    };
    let index = input_to_index(row.owner, index_text.parse::<i32>().unwrap_or(0)) as usize;
    if let Some(slot) = cfg
        .bytes_mut(idx)
        .get_mut(row.offset as usize + row.stride as usize * index)
    {
        *slot = tag;
    }
    true
}

#[test]
fn diff_round_trip() {
    let mut changed = board_cfg();
    let out = run(&mut changed, &[], "resource", "BEEPER 1 B00");
    assert_eq!(
        out,
        "\r\nNOTE: B00 already assigned to MOTOR 1.\r\n\r\nResource is set to B00\r\n"
    );
    let mut capture = Capture::new();
    let mut d = Dump {
        out: &mut capture,
        diff: true,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    print_resource(&mut d, &changed, Some("resources"));
    let mut rebuilt = board_cfg();
    for line in text(&capture).lines() {
        if line.is_empty() || line.starts_with("#") {
            continue;
        }
        assert!(apply_resource_line(&mut rebuilt, line), "line: {line}");
    }
    for row in &RESOURCES {
        let Some(idx) = find(row.pgn) else {
            continue;
        };
        assert_eq!(changed.bytes(idx), rebuilt.bytes(idx), "pgn {}", row.pgn);
    }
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
    print_resource(&mut d, &board_cfg(), Some("resources"));
    assert_eq!(text(&capture), "");
}
