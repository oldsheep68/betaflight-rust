// SPDX-License-Identifier: GPL-3.0-or-later
use bf_cli::print::Out;
use bf_cli::section::*;

struct Buf(String);
impl Out for Buf {
    fn put(&mut self, b: u8) {
        self.0.push(b as char);
    }
    fn flush(&mut self) {}
}

#[test]
fn numbers_and_arguments() {
    for (text, value) in [
        ("12", 12),
        (" -7x", -7),
        ("+3 4", 3),
        ("", 0),
        ("abc", 0),
        ("99999999999999999999999", i32::MAX),
        ("-99999999999", i32::MIN),
    ] {
        assert_eq!(atoi(text), value, "{text}");
    }
    assert_eq!(next_arg("1  2 3"), Some("2 3"));
    assert_eq!(next_arg("1 "), Some(""));
    assert_eq!(next_arg("1"), None);
}

#[test]
fn heading_and_lines() {
    let mut out = Buf(String::new());
    let mut d = Dump {
        out: &mut out,
        diff: true,
        show_defaults: true,
        hide_unused: false,
        with_defaults: true,
    };
    let mut h = Some("led");
    h = d.heading(h, false);
    assert_eq!(h, Some("led"));
    assert!(!d.line(true, format_args!("led {}", 0)));
    h = d.heading(h, true);
    assert_eq!(h, None);
    assert!(d.default_line(false, format_args!("led {}", 1)));
    assert!(d.line(false, format_args!("led {}", 2)));
    assert_eq!(d.heading(h, true), None);
    assert_eq!(out.0, "\r\n# led\r\n#led 1\r\nled 2\r\n");

    let mut out = Buf(String::new());
    let mut d = Dump::command(&mut out);
    assert_eq!(d.heading(Some("x"), false), None);
    assert!(d.line(true, format_args!("y")));
    assert!(!d.default_line(false, format_args!("z")));
    range_error(&mut out, "led", "INDEX", 0, 31);
    range_error(&mut out, "led", "", 0, 0);
    parse_error(&mut out, "led");
    assert_eq!(out.0, "\r\n# x\r\ny\r\n###ERROR IN led: INDEX NOT BETWEEN 0 AND 31###\r\n###ERROR IN led: ARGUMENT OUT OF RANGE###\r\n###ERROR IN led: PARSING FAILED###\r\n");
}
