// SPDX-License-Identifier: GPL-3.0-or-later
// T-635: CLI-Diagnosebefehl `gyro_stats`, nur mit Feature `pilot-diag`.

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
fn gyro_stats_reports_all_twelve_lines_in_order() {
    let mut app = App::new();
    app.gyro_diag.sensor = "ICM42688P";
    app.gyro_diag.mode = "INT_DMA";
    app.gyro_diag.exti = 100;
    app.gyro_diag.done = 99;
    app.gyro_diag.aborted = 1;
    app.gyro_diag.frames = u32::MAX;
    app.gyro_diag.min_us = 95;
    app.gyro_diag.max_us = 120;
    app.gyro_diag.dma_us = 7;
    app.gyro_diag.gyro = [-32768, -1, 32767];
    app.gyro_diag.acc = [2048, -2048, 0];
    app.gyro_diag.temp = -32768;
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"gyro_stats\n");
    let expected = concat!(
        "sensor = ICM42688P\r\n",
        "mode = INT_DMA\r\n",
        "exti = 100\r\n",
        "done = 99\r\n",
        "aborted = 1\r\n",
        "frames = 4294967295\r\n",
        "min_us = 95\r\n",
        "max_us = 120\r\n",
        "dma_us = 7\r\n",
        "gyro = -32768,-1,32767\r\n",
        "acc = 2048,-2048,0\r\n",
        "temp = -32768\r\n",
    );
    assert!(out.contains(expected), "missing {expected:?} in {out:?}");
}

#[cfg(feature = "pilot-diag")]
#[test]
fn gyro_stats_empty_sensor_reports_none() {
    let mut app = App::new();
    app.gyro_diag.sensor = "";
    app.gyro_diag.mode = "INIT";
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"gyro_stats\n");
    assert!(out.contains("sensor = NONE\r\n"), "{out:?}");
    assert!(out.contains("mode = INIT\r\n"), "{out:?}");
}

#[cfg(feature = "pilot-diag")]
#[test]
fn gyro_stats_reset_sets_flag_and_reports_ok() {
    let mut app = App::new();
    assert!(!app.gyro_diag_reset);
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"gyro_stats reset\n");
    assert!(out.contains("reset = OK\r\n"), "{out:?}");
    assert!(!out.contains("sensor = "), "{out:?}");
    assert!(app.gyro_diag_reset);
}

#[cfg(feature = "pilot-diag")]
#[test]
fn gyro_stats_invalid_argument_reports_error() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"gyro_stats foo\n");
    assert!(
        out.contains("###ERROR IN gyro_stats: Invalid option###\r\n"),
        "{out:?}"
    );
    assert!(!app.gyro_diag_reset);
    assert!(!out.contains("sensor = "), "{out:?}");
}

#[cfg(feature = "pilot-diag")]
#[test]
fn help_lists_gyro_stats_between_get_and_help() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"help\n");
    let entry = "gyro_stats - gyro read statistics\r\n";
    assert!(out.contains(entry), "missing {entry:?} in {out:?}");
    let get_pos = out.find("get - get variable value").expect("get missing");
    let gyro_pos = out.find(entry).expect("gyro_stats missing");
    let help_pos = out
        .find("help - display command help")
        .expect("help missing");
    assert!(get_pos < gyro_pos && gyro_pos < help_pos, "{out:?}");
}

#[cfg(not(feature = "pilot-diag"))]
#[test]
fn help_without_feature_has_no_gyro_stats() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"help\n");
    assert!(!out.contains("gyro_stats"), "{out:?}");
}

#[cfg(not(feature = "pilot-diag"))]
#[test]
fn gyro_stats_without_feature_is_unknown_command() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 1234, b"gyro_stats\n");
    assert!(out.contains("UNKNOWN COMMAND, TRY 'HELP'"), "{out:?}");
    assert!(!out.contains("sensor = "), "{out:?}");
}
