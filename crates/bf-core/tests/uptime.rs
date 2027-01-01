// SPDX-License-Identifier: GPL-3.0-or-later
// T-435: CLI-Diagnosebefehl `uptime_ms`, nur mit Feature `pilot-diag`.

use bf_core::app::App;
use bf_core::port::{Port, Serial, SysRequest};

struct MockSerial {
    input: std::collections::VecDeque<u8>,
    output: Vec<u8>,
    tx_free: usize,
    drained: bool,
}

impl MockSerial {
    fn new() -> Self {
        Self {
            input: std::collections::VecDeque::new(),
            output: Vec::new(),
            tx_free: 4096,
            drained: true,
        }
    }

    fn feed(&mut self, data: &[u8]) {
        self.input.extend(data.iter().copied());
    }

    fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }
}

impl Serial for MockSerial {
    fn read(&mut self) -> Option<u8> {
        self.input.pop_front()
    }

    fn available(&self) -> usize {
        self.input.len()
    }

    fn write(&mut self, data: &[u8]) -> usize {
        self.output.extend_from_slice(data);
        data.len()
    }

    fn write_all(&mut self, data: &[u8]) {
        self.output.extend_from_slice(data);
    }

    fn tx_free(&self) -> usize {
        self.tx_free
    }

    fn is_drained(&self) -> bool {
        self.drained
    }

    fn is_connected(&self) -> bool {
        true
    }
}

/// Interaktive CLI oeffnen (`#`, erst nach 100 ms), Ausgabe verwerfen.
fn enter_cli(io: &mut MockSerial, port: &mut Port, app: &mut App) {
    io.feed(b"#");
    assert_eq!(port.process(io, app, 0), SysRequest::None);
    assert_eq!(port.process(io, app, 100), SysRequest::None);
    io.take_output();
}

/// Befehl mit der uebergebenen `now_ms` ausfuehren, Ausgabe als Text.
fn run_command(
    io: &mut MockSerial,
    port: &mut Port,
    app: &mut App,
    now_ms: u32,
    cmd: &[u8],
) -> String {
    io.feed(cmd);
    assert_eq!(port.process(io, app, now_ms), SysRequest::None);
    String::from_utf8_lossy(&io.take_output()).into_owned()
}

#[cfg(feature = "pilot-diag")]
#[test]
fn uptime_ms_reports_process_now_ms() {
    for expected in [0u32, 1234, u32::MAX] {
        let mut app = App::new();
        let mut port = Port::new();
        let mut io = MockSerial::new();
        enter_cli(&mut io, &mut port, &mut app);
        let out = run_command(&mut io, &mut port, &mut app, expected, b"uptime_ms\n");
        let line = "uptime_ms = ".to_owned() + &expected.to_string() + "\r\n";
        assert!(out.contains(&line), "missing {line:?} in {out:?}");
    }
}

#[cfg(feature = "pilot-diag")]
#[test]
fn help_lists_uptime_ms_between_set_and_version() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"help\n");
    let entry = "uptime_ms - firmware time in milliseconds\r\n";
    assert!(out.contains(entry), "missing {entry:?} in {out:?}");
    let set_pos = out.find("set - change setting").expect("set missing");
    let uptime_pos = out.find(entry).expect("uptime_ms missing");
    let version_pos = out.find("version - show version").expect("version missing");
    assert!(set_pos < uptime_pos && uptime_pos < version_pos, "{out:?}");
}

#[cfg(not(feature = "pilot-diag"))]
#[test]
fn help_without_feature_has_no_uptime_ms() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"help\n");
    assert!(!out.contains("uptime_ms"), "{out:?}");
}

#[cfg(not(feature = "pilot-diag"))]
#[test]
fn uptime_ms_without_feature_is_unknown_command() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 1234, b"uptime_ms\n");
    assert!(out.contains("UNKNOWN COMMAND, TRY 'HELP'"), "{out:?}");
    assert!(!out.contains("uptime_ms = "), "{out:?}");
}
