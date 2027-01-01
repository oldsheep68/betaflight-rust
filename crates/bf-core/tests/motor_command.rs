// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI-Befehl `motor_test` (T-1712): legt den Auftrag in `App` ab, falsche
//! Angaben legen keinen ab; ohne `pilot-diag` ist der Befehl unbekannt.
//! Die Module `review` und `review_diag` sichern die Stellen ab, die die
//! Mutationsprüfung der Gegenprüfung T-5712 als unentdeckt gemeldet hat;
//! sie laufen mit dem Prüfkommando von T-5712 («--test motor_command»),
//! darum stehen sie in dieser Datei.

use bf_core::app::App;

mod common;

#[cfg(feature = "pilot-diag")]
mod with_diag {
    use super::*;
    use bf_core::app::MotorOrder;

    #[test]
    fn places_order() {
        let mut app = App::new();
        assert_eq!(app.motor_order, None);
        let out = common::cli(&mut app, "motor_test 2 100");
        assert!(out.contains("start = OK"), "{out}");
        assert_eq!(
            app.motor_order,
            Some(MotorOrder::Start {
                motor: 2,
                value: 100
            })
        );
        let out = common::cli(&mut app, "motor_test stop");
        assert!(out.contains("stop = OK"), "{out}");
        assert_eq!(app.motor_order, Some(MotorOrder::Stop));
    }

    #[test]
    fn boundaries_are_accepted() {
        let mut app = App::new();
        assert!(common::cli(&mut app, "motor_test 1 48").contains("start = OK"));
        assert_eq!(
            app.motor_order,
            Some(MotorOrder::Start {
                motor: 1,
                value: 48
            })
        );
        assert!(common::cli(&mut app, "motor_test 4 200").contains("start = OK"));
        assert_eq!(
            app.motor_order,
            Some(MotorOrder::Start {
                motor: 4,
                value: 200
            })
        );
    }

    #[test]
    fn case_and_trailing_space() {
        // Die Shell arbeit wie C ohne Gross-/Kleinschreibung und schneidet
        // Leerzeichen am Zeilenende ab (bf-cli shell.rs).
        let mut app = App::new();
        let out = common::cli(&mut app, "MOTOR_TEST 2 100");
        assert!(out.contains("start = OK"), "{out}");
        assert_eq!(
            app.motor_order,
            Some(MotorOrder::Start {
                motor: 2,
                value: 100
            })
        );
        let out = common::cli(&mut app, "motor_test STOP");
        assert!(out.contains("stop = OK"), "{out}");
        assert_eq!(app.motor_order, Some(MotorOrder::Stop));
        let out = common::cli(&mut app, "motor_test 3 150 ");
        assert!(out.contains("start = OK"), "{out}");
        assert_eq!(
            app.motor_order,
            Some(MotorOrder::Start {
                motor: 3,
                value: 150
            })
        );
    }

    #[test]
    fn wrong_input_places_no_order() {
        let mut app = App::new();
        for line in [
            "motor_test",
            "motor_test 1",
            "motor_test 1 100 200",
            "motor_test x 100",
            "motor_test 1 x",
            "motor_test 0 100",
            "motor_test 5 100",
            "motor_test 1 47",
            "motor_test 1 201",
            "motor_test -1 100",
            "motor_test 1 -5",
            "motor_test stop 1",
            "motor_test 1 100 extra",
        ] {
            app.motor_order = None;
            let out = common::cli(&mut app, line);
            assert!(
                app.motor_order.is_none(),
                "'{line}' legte einen Auftrag ab: {out}"
            );
        }
    }
}

#[cfg(not(feature = "pilot-diag"))]
#[test]
fn unknown_without_pilot_diag() {
    let mut app = App::new();
    let out = common::cli(&mut app, "motor_test 1 100");
    assert!(out.contains("UNKNOWN COMMAND"), "{out}");
    let out = common::cli(&mut app, "motor_test stop");
    assert!(out.contains("UNKNOWN COMMAND"), "{out}");
}

/// Gegenprüfung T-5712: Tests für die von der Mutationsprüfung gemeldeten,
/// bisher unentdeckten eingebauten Fehler. Jeder Kommentar nennt die Stelle.
mod review {
    use super::*;
    use bf_cli::print::Out;
    use bf_config::gen_pg::{FeatureConfig, SystemConfig};
    use bf_config::view::PgView;
    use bf_core::app::run_once;
    use bf_core::commands::{Batch, ErrorWatch};
    use bf_core::port::{Port, Serial, SysRequest};
    use bf_hal_api::clock::Clock;
    use bf_hal_api::storage::Storage;
    use std::collections::VecDeque;

    struct MockSerial {
        input: VecDeque<u8>,
        output: Vec<u8>,
    }

    impl MockSerial {
        fn new() -> Self {
            Self {
                input: VecDeque::new(),
                output: Vec::new(),
            }
        }

        fn feed(&mut self, data: &[u8]) {
            self.input.extend(data.iter().copied());
        }

        fn text(&self) -> String {
            String::from_utf8_lossy(&self.output).into_owned()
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
            4096
        }

        fn is_drained(&self) -> bool {
            true
        }

        fn is_connected(&self) -> bool {
            true
        }
    }

    struct MockClock;

    impl Clock for MockClock {
        fn micros(&self) -> u32 {
            110_000
        }

        fn millis(&self) -> u32 {
            110
        }

        fn cycles(&self) -> u32 {
            110_000
        }

        fn cycles_per_us(&self) -> u32 {
            1
        }
    }

    struct OkStorage {
        image: Vec<u8>,
    }

    impl Storage for OkStorage {
        type Error = ();

        fn image(&self) -> &[u8] {
            &self.image
        }

        fn begin(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }

        fn write_word(&mut self, offset: usize, word: u32) -> Result<(), Self::Error> {
            let end = offset.checked_add(4).ok_or(())?;
            let slot = self.image.get_mut(offset..end).ok_or(())?;
            slot.copy_from_slice(&word.to_le_bytes());
            Ok(())
        }

        fn finish(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    /// Speicher, dessen Schreibanfang immer misslingt.
    struct FailStorage {
        image: Vec<u8>,
    }

    impl Storage for FailStorage {
        type Error = ();

        fn image(&self) -> &[u8] {
            &self.image
        }

        fn begin(&mut self) -> Result<(), Self::Error> {
            Err(())
        }

        fn write_word(&mut self, _offset: usize, _word: u32) -> Result<(), Self::Error> {
            Err(())
        }

        fn finish(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    /// Interaktive CLI oeffnen, dann `line` ausfuehren; Ausgabe und
    /// Systemanfrage des Durchlaufs.
    fn cli_request(app: &mut App, line: &str) -> (String, SysRequest) {
        let mut port = Port::new();
        let mut io = MockSerial::new();
        io.feed(b"#");
        port.process(&mut io, app, 0);
        port.process(&mut io, app, 100);
        io.output.clear();
        io.feed(line.as_bytes());
        io.feed(b"\n");
        let request = port.process(&mut io, app, 110);
        (io.text(), request)
    }

    /// Wie `cli_request`, aber über `run_once`: der Durchlauf speichert
    /// auch und meldet Reboot oder None wie die Hauptschleife.
    fn run_once_request<S: Storage>(line: &str, st: &mut S) -> (String, SysRequest) {
        let mut app = App::new();
        let mut port = Port::new();
        let mut io = MockSerial::new();
        io.feed(b"#");
        port.process(&mut io, &mut app, 0);
        port.process(&mut io, &mut app, 100);
        io.output.clear();
        io.feed(line.as_bytes());
        io.feed(b"\n");
        let request = run_once(&mut port, &mut app, &mut io, st, &MockClock);
        (io.text(), request)
    }

    #[test]
    fn app_new_starts_at_profile_zero() {
        // app.rs:243 («rate: 0» zu «rate: 1»).
        let app = App::new();
        assert_eq!(app.profiles().pid, 0);
        assert_eq!(app.profiles().rate, 0);
        assert_eq!(app.profiles().battery, 0);
    }

    #[test]
    fn run_once_reboots_only_when_saved_and_requested() {
        // app.rs:314 («saved && reboot» zu «saved || reboot»).
        let mut ok = OkStorage {
            image: vec![0; 16384],
        };
        let (_, request) = run_once_request("save noreboot", &mut ok);
        assert_eq!(request, SysRequest::None);
        let mut ok = OkStorage {
            image: vec![0; 16384],
        };
        let (_, request) = run_once_request("save", &mut ok);
        assert_eq!(request, SysRequest::Reboot);
        let mut fail = FailStorage {
            image: vec![0; 16384],
        };
        let (_, request) = run_once_request("save", &mut fail);
        assert_eq!(request, SysRequest::None);
        let mut fail = FailStorage {
            image: vec![0; 16384],
        };
        let (_, request) = run_once_request("save noreboot", &mut fail);
        assert_eq!(request, SysRequest::None);
    }

    struct Sink(Vec<u8>);

    impl Out for Sink {
        fn put(&mut self, byte: u8) {
            self.0.push(byte);
        }

        fn flush(&mut self) {}
    }

    /// Leitet `bytes` durch einen `ErrorWatch` bei aktivem Batch und
    /// meldet, ob der Fehler vermerkt wurde.
    fn watch_saw_error(bytes: &[u8]) -> bool {
        let mut sink = Sink(Vec::new());
        let mut batch = Batch {
            active: true,
            ..Default::default()
        };
        let mut watch = ErrorWatch::new(&mut sink);
        for &byte in bytes {
            watch.put(byte);
        }
        watch.apply(&mut batch);
        batch.error
    }

    #[test]
    fn error_watch_detects_mark_in_every_position() {
        // commands.rs:93 («filled += 1» zu «+= 2») und commands.rs:96
        // («MARK.len() - 1» zu «MARK.len() - 2»).
        assert!(watch_saw_error(b"###ERROR"));
        assert!(watch_saw_error(b"x###ERROR"));
        assert!(watch_saw_error(b"vorher###ERROR nachher"));
        assert!(watch_saw_error(b"###ERROR###ERROR"));
        assert!(!watch_saw_error(b"##ERROR"));
        assert!(!watch_saw_error(b"###ERROP"));
        assert!(!watch_saw_error(b"alles gut"));
        assert!(!watch_saw_error(b""));
    }

    #[test]
    fn defaults_rejects_token_shorter_than_keyword() {
        // commands.rs:156 («||» zu «&&»): ohne den frühen Rücksprung
        // läuft die Längendifferenz über.
        let mut app = App::new();
        for line in ["defaults gro", "defaults nos", "defaults g"] {
            let (out, request) = cli_request(&mut app, line);
            assert_eq!(request, SysRequest::None, "{line}: {out}");
            assert!(out.contains("PARSING FAILED"), "{line}: {out}");
        }
    }

    #[test]
    fn save_noreboot_requests_save() {
        // commands.rs:196 («true» zu «false» in `try_prepare_save`):
        // dann speichert «save» nie.
        let mut app = App::new();
        let (out, request) = cli_request(&mut app, "save noreboot");
        assert_eq!(request, SysRequest::Save { reboot: false }, "{out}");
        assert!(out.contains("# saving"), "{out}");
        assert!(!out.contains("Rebooting"), "{out}");
    }

    #[test]
    fn defaults_nosave_resets_without_saving() {
        // commands.rs:285 («save_configs = false» zu «true»): dann
        // speichert «defaults nosave» doch und startet neu.
        let mut app = App::new();
        let (out, request) = cli_request(&mut app, "defaults nosave");
        assert_eq!(request, SysRequest::None, "{out}");
        assert!(out.contains("# resetting to defaults"), "{out}");
        assert!(!out.contains("Rebooting"), "{out}");
        assert!(!app.save_unmodified);
    }

    #[test]
    fn defaults_group_id_zero_is_rejected() {
        // commands.rs:278 («group_id == 0» zu «== 1» oder «!= 0»): dann
        // setzt «defaults group_id 0» alles zurück statt abzulehnen.
        let mut app = App::new();
        let default_mask = app.cfg.get::<FeatureConfig>().enabledFeatures;
        let (out, _) = cli_request(&mut app, "feature GPS");
        assert!(out.contains("Enabled GPS"), "{out}");
        let gps_mask = app.cfg.get::<FeatureConfig>().enabledFeatures;
        assert_ne!(gps_mask, default_mask);
        let (out, request) = cli_request(&mut app, "defaults group_id 0");
        assert_eq!(request, SysRequest::None, "{out}");
        assert!(out.contains("PARSING FAILED"), "{out}");
        assert!(!out.contains("resetting"), "{out}");
        // Abgelehnt: die Konfiguration bleibt unveraendert.
        assert_eq!(app.cfg.get::<FeatureConfig>().enabledFeatures, gps_mask);
    }

    #[test]
    fn defaults_group_id_resets_only_that_group() {
        // commands.rs:278 («==» zu «!=») und commands.rs:296
        // («group_id != 0» zu «group_id == 0»).
        let mut app = App::new();
        let default_mask = app.cfg.get::<FeatureConfig>().enabledFeatures;
        let (out, _) = cli_request(&mut app, "feature GPS");
        assert!(out.contains("Enabled GPS"), "{out}");
        let line = format!("defaults group_id {} nosave", FeatureConfig::PGN);
        let (out, request) = cli_request(&mut app, &line);
        assert_eq!(request, SysRequest::None, "{out}");
        assert!(
            out.contains(&format!(
                "# resetting group {} to defaults",
                FeatureConfig::PGN
            )),
            "{out}"
        );
        // Nur die Gruppe ist zurückgesetzt, der Grund bleibt stehen.
        assert_eq!(app.cfg.get::<FeatureConfig>().enabledFeatures, default_mask);
        assert_eq!(app.cfg.get::<SystemConfig>().configResetReason, 0);
    }
}

/// Gegenprüfung T-5712: wie `review`, aber nur mit `pilot-diag`.
#[cfg(feature = "pilot-diag")]
mod review_diag {
    use super::*;
    use bf_core::app::BaroDiag;

    #[test]
    fn baro_stats_prints_sign_and_zero() {
        // commands.rs:497 («value < 0» zu «< 1» oder «<= 0») und
        // commands.rs:610 («value == 0» zu «value == 1»).
        let mut app = App::new();
        app.baro_diag = BaroDiag {
            sensor: "BMP388",
            pressure: -5,
            temperature: 0,
            samples: 3,
            bus_errors: 1,
        };
        let out = common::cli(&mut app, "baro_stats");
        assert!(out.contains("sensor = BMP388"), "{out}");
        assert!(out.contains("pressure_pa = -5"), "{out}");
        assert!(out.contains("temp_centi = 0"), "{out}");
        assert!(!out.contains("temp_centi = -0"), "{out}");
        assert!(out.contains("samples = 3"), "{out}");
        assert!(out.contains("bus_errors = 1"), "{out}");
        app.baro_diag = BaroDiag {
            sensor: "BMP388",
            pressure: 100100,
            temperature: 25,
            samples: 0,
            bus_errors: 0,
        };
        let out = common::cli(&mut app, "baro_stats");
        assert!(out.contains("pressure_pa = 100100"), "{out}");
        assert!(out.contains("temp_centi = 25"), "{out}");
        assert!(out.contains("samples = 0"), "{out}");
        assert!(out.contains("bus_errors = 0"), "{out}");
    }

    #[test]
    fn uart_test_start_and_wire_set_the_flags() {
        // commands.rs:658 («wire || start» zu «wire && start»): dann
        // startet weder «start» noch «wire».
        let mut app = App::new();
        let out = common::cli(&mut app, "uart_test start");
        assert!(out.contains("start = OK"), "{out}");
        assert!(app.uart_test_start);
        assert!(!app.uart_test_wire);
        app.uart_test_start = false;
        let out = common::cli(&mut app, "uart_test wire");
        assert!(out.contains("start = OK"), "{out}");
        assert!(app.uart_test_start);
        assert!(app.uart_test_wire);
        app.uart_test_start = false;
        app.uart_test_wire = false;
        let out = common::cli(&mut app, "uart_test");
        assert!(!out.contains("start = OK"), "{out}");
        assert!(!app.uart_test_start);
        assert!(out.contains("runs = 0"), "{out}");
        assert!(out.contains("uart1 = NONE"), "{out}");
    }
}
