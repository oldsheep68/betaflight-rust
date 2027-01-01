// SPDX-License-Identifier: GPL-3.0-or-later
// T-1750: CLI-Diagnosebefehl `fc_stats`, nur mit Feature `pilot-diag`.
// Ein C-Vorbild gibt es nicht; gebaut wie `gyro_stats`.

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
fn fc_stats_reports_all_lines_character_for_character() {
    use bf_core::app::FcTaskDiag;

    let mut app = App::new();
    let diag = &mut app.fc_diag;
    diag.on = true;
    diag.load_percent = 42;
    // Task-Namen wie in `Fc::scheduler` (bf-core/src/fc.rs), in der
    // Reihenfolge der Task-Indizes.
    let tasks = [
        ("SYSTEM", 100, 5, 12),
        ("SERIAL", 90, 250, 900),
        ("BATTERY_ALERTS", 0, 0, 0),
        ("GYRO", 8000, 3, 40),
        ("FILTER", 8000, 11, 55),
        ("PID", 4000, 21, 77),
        ("ACC", 1000, 8, 30),
        ("ATTITUDE", 1000, 9, 31),
        ("RX", 500, 14, 60),
        ("BEEPER", 200, 2, 6),
        ("PINIOBOX", 40, 1, 3),
        ("BATTERY_VOLTAGE", 100, 4, 9),
        ("BATTERY_CURRENT", 100, 5, 8),
        ("TELEMETRY", 500, 6, 20),
        ("OSD", 900, 7, 25),
        ("VTXCTRL", 5, 2, 9),
    ];
    for (slot, (name, runs, avg_us, max_us)) in diag.tasks.iter_mut().zip(tasks) {
        *slot = FcTaskDiag {
            name,
            runs,
            avg_us,
            max_us,
        };
    }
    diag.armed = true;
    diag.beeper = [6, 1];
    diag.motor_sent = 7;
    diag.arming_disable = 0x1A2B3C4D;
    diag.motors = [1000.0, 1500.5, 0.0, -2000.25];

    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"fc_stats\n");
    // Echo der Eingabe, Zeilenwechsel, Befehlsausgabe, Prompt.
    let expected = concat!(
        "fc_stats\r\n",
        "load = 42\r\n",
        "SYSTEM = 100,5,12\r\n",
        "SERIAL = 90,250,900\r\n",
        "BATTERY_ALERTS = 0,0,0\r\n",
        "GYRO = 8000,3,40\r\n",
        "FILTER = 8000,11,55\r\n",
        "PID = 4000,21,77\r\n",
        "ACC = 1000,8,30\r\n",
        "ATTITUDE = 1000,9,31\r\n",
        "RX = 500,14,60\r\n",
        "BEEPER = 200,2,6\r\n",
        "PINIOBOX = 40,1,3\r\n",
        "BATTERY_VOLTAGE = 100,4,9\r\n",
        "BATTERY_CURRENT = 100,5,8\r\n",
        "TELEMETRY = 500,6,20\r\n",
        "OSD = 900,7,25\r\n",
        "VTXCTRL = 5,2,9\r\n",
        "armed = 1\r\n",
        "arming_disable = 0x1A2B3C4D\r\n",
        "stack_free = 0\r\n",
        "beeper = 6\r\n",
        "beeper_errors = 1\r\n",
        "motor_sent = 7\r\n",
        "motor = 1000.000,1500.500,0.000,-2000.250\r\n",
        "\r\n# ",
    );
    assert_eq!(out, expected);
}

#[cfg(feature = "pilot-diag")]
#[test]
fn fc_stats_without_gyro_prints_one_off_line() {
    // Frisch gestartete App: kein Gyro, der Regler laeuft nicht
    // (`fc_diag.on` ist false), der Befehl druckt nur `fc = off`.
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"fc_stats\n");
    assert_eq!(out, "fc_stats\r\nfc = off\r\n\r\n# ");
}

#[cfg(not(feature = "pilot-diag"))]
#[test]
fn fc_stats_without_feature_is_unknown_command() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let out = run_command(&mut io, &mut port, &mut app, 100, b"fc_stats\n");
    assert!(out.contains("UNKNOWN COMMAND, TRY 'HELP'"), "{out:?}");
    assert!(!out.contains("fc = off"), "{out:?}");
}
