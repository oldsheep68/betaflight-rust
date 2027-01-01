// SPDX-License-Identifier: GPL-3.0-or-later
// T-762: CLI-Befehlstabelle der Firmware, Batch und Defaults.

use bf_cli::print::Out;
use bf_config::gen_pg::{
    BatteryProfiles, ControlRateProfiles, FeatureConfig, MixerConfig, PidProfiles, SystemConfig,
};
use bf_config::pg::Config;
use bf_core::app::{run_once, App};
use bf_core::commands::{Batch, ErrorWatch};
use bf_core::port::{Port, Serial, SysRequest};
use bf_hal_api::clock::Clock;
use bf_hal_api::storage::Storage;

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

struct MockClock {
    now_ms: u32,
}

impl Clock for MockClock {
    fn micros(&self) -> u32 {
        self.now_ms * 1000
    }

    fn millis(&self) -> u32 {
        self.now_ms
    }

    fn cycles(&self) -> u32 {
        self.now_ms * 1000
    }

    fn cycles_per_us(&self) -> u32 {
        1
    }
}

struct MockStorage {
    image: Vec<u8>,
}

impl Storage for MockStorage {
    type Error = ();

    fn image(&self) -> &[u8] {
        &self.image
    }

    fn begin(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn write_word(&mut self, offset: usize, word: u32) -> Result<(), Self::Error> {
        let start = offset.min(self.image.len().saturating_sub(4));
        self.image[start..start + 4].copy_from_slice(&word.to_le_bytes());
        Ok(())
    }

    fn finish(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Interaktive CLI oeffnen (`#`, erst nach 100 ms), Ausgabe verwerfen.
fn enter_cli(io: &mut MockSerial, port: &mut Port, app: &mut App) {
    io.feed(b"#");
    assert_eq!(port.process(io, app, 0), SysRequest::None);
    assert_eq!(port.process(io, app, 100), SysRequest::None);
    io.take_output();
}

/// Befehl in der interaktiven CLI ausfuehren; Ausgabe als Text und
/// die Systemanfrage des Durchlaufs.
fn run_command(
    io: &mut MockSerial,
    port: &mut Port,
    app: &mut App,
    now_ms: u32,
    cmd: &str,
) -> (String, SysRequest) {
    io.feed(cmd.as_bytes());
    io.feed(b"\n");
    let request = port.process(io, app, now_ms);
    (
        String::from_utf8_lossy(&io.take_output()).into_owned(),
        request,
    )
}

/// Befehl in der nicht interaktiven CLI (STX) auf frischer App.
fn run_noninteractive(cmd: &str) -> (String, SysRequest) {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.feed(&[0x2]);
    io.feed(cmd.as_bytes());
    io.feed(b"\n");
    let request = port.process(&mut io, &mut app, 100);
    (
        String::from_utf8_lossy(&io.take_output()).into_owned(),
        request,
    )
}

/// Alle Befehlsnamen der Tabelle in alphabetischer Reihenfolge.
fn expected_commands() -> Vec<&'static str> {
    let mut names = vec![];
    #[cfg(feature = "pilot-diag")]
    names.push("adc_stats");
    names.extend(["adjrange", "aux"]);
    #[cfg(feature = "pilot-diag")]
    names.push("baro_stats");
    names.extend([
        "batch",
        "battery_profile",
        "beacon",
        "beeper",
        "bl",
        "board_name",
        "color",
        "defaults",
        "diff",
        "dma",
        "dump",
        "exit",
        "feature",
        "flash_erase",
        "flash_info",
        "flash_read",
        "flash_scan",
    ]);
    #[cfg(feature = "pilot-diag")]
    names.push("flash_test");
    names.extend(["flash_write", "get"]);
    #[cfg(feature = "pilot-diag")]
    names.push("gyro_stats");
    names.extend([
        "help",
        "led",
        "manufacturer_id",
        "map",
        "mcu_id",
        "mixer",
        "mmix",
        "mode_color",
        "motor",
        "profile",
        "rateprofile",
        "rc_smoothing_info",
        "resource",
        "rxfail",
        "rxrange",
        "save",
        "sensor_hardware",
        "serial",
        "servo",
        "set",
        "signature",
        "simplified_tuning",
        "smix",
        "status",
        "tasks",
        "timer",
    ]);
    #[cfg(feature = "pilot-diag")]
    names.extend(["uart_test", "uptime_ms"]);
    names.extend(["version", "vtx", "vtxtable"]);
    names
}

#[test]
fn help_lists_all_commands_alphabetically() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);
    let (out, request) = run_command(&mut io, &mut port, &mut app, 110, "help");
    assert_eq!(request, SysRequest::None);
    let mut previous = 0;
    for name in expected_commands() {
        // `flash_read` und `flash_write` haben in C keine Beschreibung
        // (NULL in `cmdTable`, cli.c:8836-8838); ihre Hilfezeile ist nur
        // der Name mit der Argumentzeile darunter.
        let entry = if matches!(name, "flash_read" | "flash_write") {
            format!("\r\n{name}\r\n")
        } else {
            format!("\r\n{name} - ")
        };
        let position = out.find(&entry).unwrap_or_else(|| {
            panic!("missing entry {entry:?} in help output: {out:?}");
        });
        assert!(
            position > previous || name == "adjrange",
            "entry {entry:?} out of order in {out:?}"
        );
        previous = position;
    }
}

#[test]
fn every_command_is_reachable() {
    for name in expected_commands() {
        let (out, _request) = run_noninteractive(name);
        assert!(
            !out.contains("ERR_CMD_NA"),
            "command {name:?} not reachable: {out:?}"
        );
        assert!(
            !out.contains("UNKNOWN COMMAND"),
            "command {name:?} not reachable: {out:?}"
        );
    }
}

#[test]
fn error_watch_detects_error_text_only_when_batch_active() {
    struct Sink(Vec<u8>);
    impl Out for Sink {
        fn put(&mut self, byte: u8) {
            self.0.push(byte);
        }
        fn flush(&mut self) {}
    }

    let mut sink = Sink(Vec::new());
    let mut batch = Batch::default();
    // Fehlertext bei inaktivem Batch: kein Fehler.
    {
        let mut watch = ErrorWatch::new(&mut sink);
        for byte in b"###ERROR IN set: x###".iter() {
            watch.put(*byte);
        }
        watch.apply(&mut batch);
    }
    assert!(!batch.error);
    // Fehlertext mitten im Strom bei aktivem Batch: Fehler.
    batch.active = true;
    {
        let mut watch = ErrorWatch::new(&mut sink);
        for byte in b"vorher###ERROR IN set: x###".iter() {
            watch.put(*byte);
        }
        watch.apply(&mut batch);
    }
    assert!(batch.error);
    // Kein Fehlertext: kein Fehler.
    batch.error = false;
    {
        let mut watch = ErrorWatch::new(&mut sink);
        for byte in b"alles gut".iter() {
            watch.put(*byte);
        }
        watch.apply(&mut batch);
    }
    assert!(!batch.error);
}

#[test]
fn batch_without_error_runs_and_saves() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);

    let (out, _) = run_command(&mut io, &mut port, &mut app, 110, "batch start");
    assert!(out.contains("Command batch started"), "{out:?}");

    let (out, _) = run_command(&mut io, &mut port, &mut app, 120, "map");
    assert!(!out.contains("###ERROR"), "{out:?}");

    let (out, _) = run_command(&mut io, &mut port, &mut app, 130, "batch end");
    assert!(out.contains("Command batch ended"), "{out:?}");
    assert!(!out.contains("###ERROR"), "{out:?}");

    // Speichern ausserhalb eines fehlerhaften Batch laeuft wie bisher.
    let (out, request) = run_command(&mut io, &mut port, &mut app, 140, "save noreboot");
    assert_eq!(request, SysRequest::Save { reboot: false });
    assert!(out.contains("# saving"), "{out:?}");
    assert!(!out.contains("Rebooting"), "{out:?}");
}

#[test]
fn batch_with_error_blocks_save() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);

    let (out, _) = run_command(&mut io, &mut port, &mut app, 110, "batch start");
    assert!(out.contains("Command batch started"), "{out:?}");

    let (out, _) = run_command(&mut io, &mut port, &mut app, 120, "feature bogusname");
    assert!(
        out.contains("###ERROR IN feature: INVALID NAME: bogusname###"),
        "{out:?}"
    );

    // `save` nach einem Fehler im aktiven Batch speichert nicht
    // (C: `tryPrepareSave`, src/main/cli/cli.c:5183).
    let (out, request) = run_command(&mut io, &mut port, &mut app, 130, "save");
    assert_eq!(request, SysRequest::None);
    assert!(
        out.contains("###ERROR IN save: ERRORS WERE DETECTED - PLEASE REVIEW BEFORE CONTINUING###"),
        "{out:?}"
    );
    assert!(
        out.contains("###ERROR IN save: PLEASE FIX ERRORS THEN 'SAVE'###"),
        "{out:?}"
    );
    assert!(!out.contains("# saving"), "{out:?}");

    // Der fehlgeschlagene `save` hat den Batch zurueckgesetzt.
    let (out, _) = run_command(&mut io, &mut port, &mut app, 140, "batch end");
    assert!(out.contains("Command batch ended"), "{out:?}");

    // Jetzt speichert `save` wieder.
    let (out, request) = run_command(&mut io, &mut port, &mut app, 150, "save noreboot");
    assert_eq!(request, SysRequest::Save { reboot: false });
    assert!(out.contains("# saving"), "{out:?}");
}

#[test]
fn batch_end_with_error_warns_and_resets() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);

    let (out, _) = run_command(&mut io, &mut port, &mut app, 110, "batch start");
    assert!(out.contains("Command batch started"), "{out:?}");
    let (out, _) = run_command(&mut io, &mut port, &mut app, 120, "feature bogusname");
    assert!(out.contains("###ERROR"), "{out:?}");

    // C: `cliBatch` (src/main/cli/cli.c:5139): Warnung statt "ended".
    let (out, _) = run_command(&mut io, &mut port, &mut app, 130, "batch end");
    assert!(
        out.contains(
            "###ERROR IN batch: ERRORS WERE DETECTED - PLEASE REVIEW BEFORE CONTINUING###"
        ),
        "{out:?}"
    );
    assert!(!out.contains("Command batch ended"), "{out:?}");

    // Der Batch ist zurueckgesetzt, `save` laeuft wieder.
    let (out, request) = run_command(&mut io, &mut port, &mut app, 140, "save noreboot");
    assert_eq!(request, SysRequest::Save { reboot: false });
    assert!(out.contains("# saving"), "{out:?}");
}

#[test]
fn defaults_nosave_resets_without_saving() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);

    let default_mask = app.cfg.get::<FeatureConfig>().enabledFeatures;
    let (out, _) = run_command(&mut io, &mut port, &mut app, 110, "feature GPS");
    assert!(out.contains("Enabled GPS"), "{out:?}");
    assert_ne!(app.cfg.get::<FeatureConfig>().enabledFeatures, default_mask);

    let (out, request) = run_command(&mut io, &mut port, &mut app, 120, "defaults nosave");
    assert_eq!(request, SysRequest::None);
    assert!(out.contains("# resetting to defaults"), "{out:?}");
    assert!(!out.contains("Rebooting"), "{out:?}");
    // Zurueckgesetzt auf die Standardwerte, Grund ist `Cli` (7).
    assert_eq!(app.cfg.get::<FeatureConfig>().enabledFeatures, default_mask);
    assert_eq!(app.cfg.get::<SystemConfig>().configResetReason, 7);
}

#[test]
fn defaults_saves_unmodified_and_reboots() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    let mut storage = MockStorage {
        image: vec![0u8; 16384],
    };
    enter_cli(&mut io, &mut port, &mut app);

    io.feed(b"defaults\n");
    let clock = MockClock { now_ms: 110 };
    let request = run_once(&mut port, &mut app, &mut io, &mut storage, &clock);
    let out = String::from_utf8_lossy(&io.take_output()).into_owned();
    assert_eq!(request, SysRequest::Reboot);
    assert!(out.contains("# resetting to defaults"), "{out:?}");
    assert!(out.contains("Rebooting"), "{out:?}");
    // C: `writeUnmodifiedConfigToEEPROM` setzt den Zustand nicht auf
    // "eingerichtet" (configurationState bleibt der Standardwert 0).
    assert_eq!(app.cfg.get::<SystemConfig>().configurationState, 0);
    assert_eq!(app.cfg.get::<SystemConfig>().configResetReason, 7);
    // Das Abbild ist gueltig gespeichert.
    let mut loaded = bf_config::pg::Config::new();
    assert!(bf_config::eeprom::load(&storage.image, &mut loaded).is_ok());
}

#[test]
fn defaults_group_id_resets_only_that_group() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);

    let default_mask = app.cfg.get::<FeatureConfig>().enabledFeatures;
    let (out, _) = run_command(&mut io, &mut port, &mut app, 110, "feature GPS");
    assert!(out.contains("Enabled GPS"), "{out:?}");
    let (out, _) = run_command(&mut io, &mut port, &mut app, 120, "mixer QUADX");
    assert!(out.contains("Mixer: QUADX"), "{out:?}");
    assert_eq!(app.cfg.get::<MixerConfig>().mixerMode, 3);

    // featureConfig ist PGN 19; nur diese Gruppe wird zurueckgesetzt.
    let (out, request) = run_command(
        &mut io,
        &mut port,
        &mut app,
        130,
        "defaults group_id 19 nosave",
    );
    assert_eq!(request, SysRequest::None);
    assert!(out.contains("# resetting group 19 to defaults"), "{out:?}");
    assert_eq!(app.cfg.get::<FeatureConfig>().enabledFeatures, default_mask);
    // Andere Gruppen bleiben unveraendert, der Grund steht noch.
    assert_eq!(app.cfg.get::<MixerConfig>().mixerMode, 3);
    assert_eq!(app.cfg.get::<SystemConfig>().configResetReason, 0);

    // Unbekannte Gruppen-Id: wie in C ohne Wirkung.
    let (out, _) = run_command(&mut io, &mut port, &mut app, 140, "feature GPS");
    assert!(out.contains("Enabled GPS"), "{out:?}");
    let (out, request) = run_command(
        &mut io,
        &mut port,
        &mut app,
        150,
        "defaults group_id 65000 nosave",
    );
    assert_eq!(request, SysRequest::None);
    assert!(
        out.contains("# resetting group 65000 to defaults"),
        "{out:?}"
    );
    assert_ne!(app.cfg.get::<FeatureConfig>().enabledFeatures, default_mask);
}

#[test]
fn defaults_rejects_bad_arguments() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);

    for (now_ms, cmd) in [
        (110, "defaults group_id 0"),
        (120, "defaults group_id"),
        (130, "defaults bogus"),
    ] {
        let (out, request) = run_command(&mut io, &mut port, &mut app, now_ms, cmd);
        assert_eq!(request, SysRequest::None);
        assert!(
            out.contains("###ERROR IN defaults: PARSING FAILED###"),
            "{cmd}: {out:?}"
        );
    }
}

#[test]
fn defaults_clears_batch_error_but_keeps_batch_active() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    enter_cli(&mut io, &mut port, &mut app);

    let (out, _) = run_command(&mut io, &mut port, &mut app, 110, "batch start");
    assert!(out.contains("Command batch started"), "{out:?}");
    let (out, _) = run_command(&mut io, &mut port, &mut app, 120, "feature bogusname");
    assert!(out.contains("###ERROR"), "{out:?}");

    // `defaults nosave` loescht nur den Fehler, der Batch bleibt aktiv.
    let (out, request) = run_command(&mut io, &mut port, &mut app, 130, "defaults nosave");
    assert_eq!(request, SysRequest::None);
    assert!(out.contains("# resetting to defaults"), "{out:?}");

    // Der geloeschte Fehler sperrt `save` nicht mehr.
    let (out, request) = run_command(&mut io, &mut port, &mut app, 140, "save noreboot");
    assert_eq!(request, SysRequest::Save { reboot: false });
    assert!(out.contains("# saving"), "{out:?}");

    // Der Batch ist noch aktiv: ein neuer Fehler sperrt `save` wieder.
    let (out, _) = run_command(&mut io, &mut port, &mut app, 150, "feature bogusname");
    assert!(out.contains("###ERROR"), "{out:?}");
    let (out, request) = run_command(&mut io, &mut port, &mut app, 160, "save noreboot");
    assert_eq!(request, SysRequest::None);
    assert!(
        out.contains("###ERROR IN save: PLEASE FIX ERRORS THEN 'SAVE'###"),
        "{out:?}"
    );
    assert!(!out.contains("# saving"), "{out:?}");
}

/// `defaults` für jede Gruppe gegen das Original, mit eigenen Werten, die nicht zu den Tuningreglern passen.
#[test]
fn defaults_match_c_for_every_group() {
    use bf_config::gen_pg::{GyroConfig, PidProfiles, PG_META};
    use bf_core::port::Port;
    let ids = PG_META
        .iter()
        .map(|m| m.pgn.to_string())
        .chain(["4000".into(), String::new()]);
    let mut different = Vec::new();
    for id in ids {
        let mut cfg = bf_oracle_fc::flight::test_config();
        for index in 0..2 {
            let pid = cfg.get_at_mut::<PidProfiles>(index);
            (pid.pid_0_P, pid.dterm_lpf1_static_hz) = (99, 111);
        }
        cfg.get_mut::<GyroConfig>().gyro_lpf2_static_hz = 333;
        let fc = bf_oracle_fc::Fc::full();
        fc.boot(&cfg);
        let mut app = App::new();
        // Beide Seiten mit den Vorgaben des Boards; Ausgangsstand ist der von C geprüfte
        let board = Config::with_board(&bf_config::boards::jhef405pro::JHEF405PRO);
        fc.set_defaults(&board);
        app.cfg = board;
        for (index, meta) in PG_META.iter().enumerate() {
            if let Some(bytes) = fc.pg(meta.pgn) {
                let own = app.cfg.bytes_mut(index);
                if own.len() == bytes.len() {
                    own.copy_from_slice(&bytes);
                }
            }
        }
        let line = if id.is_empty() {
            "defaults nosave".to_string()
        } else {
            format!("defaults nosave group_id {id}")
        };
        fc.cli(&line);
        let (mut io, mut port) = (MockSerial::new(), Port::new());
        enter_cli(&mut io, &mut port, &mut app);
        run_command(&mut io, &mut port, &mut app, 100, &line);
        for (index, meta) in PG_META.iter().enumerate() {
            if let Some(bytes) = fc.pg(meta.pgn).filter(|b| !b.is_empty()) {
                let own = app.cfg.bytes(index);
                if own.len() == bytes.len() && own != bytes {
                    different.push(format!(
                        "{line}: Gruppe {}: {own:?} statt {bytes:?}",
                        meta.pgn
                    ));
                }
            }
        }
    }
    assert!(different.is_empty(), "{}", different.join("\n"));
}

/// Eine Sicherung aus `diff all` stellt auf einer frischen Steuerung alle Profile samt Auswahl wieder her.
#[test]
fn backup_restores_every_profile() {
    let board = || {
        let mut app = App::new();
        app.cfg = Config::with_board(&bf_config::boards::jhef405pro::JHEF405PRO);
        app
    };
    let mut app = board();
    for i in 0..4u8 {
        let index = usize::from(i);
        app.cfg.get_at_mut::<PidProfiles>(index).pid_0_P = 50 + i;
        app.cfg.get_at_mut::<ControlRateProfiles>(index).rates[1] = 60 + i;
    }
    for i in 0..3u16 {
        let p = app.cfg.get_at_mut::<BatteryProfiles>(usize::from(i));
        p.vbatmincellvoltage = 310 + i;
    }
    let system = app.cfg.get_mut::<SystemConfig>();
    system.pidProfileIndex = 2;
    system.activeRateProfile = 3;
    system.activeBatteryProfile = 1;
    let wanted = app.cfg;

    let mut app = board();
    app.cfg = wanted;
    let (mut port, mut io) = (Port::new(), MockSerial::new());
    enter_cli(&mut io, &mut port, &mut app);
    let (backup, _) = run_command(&mut io, &mut port, &mut app, 110, "diff all");
    let wanted = app.cfg;

    let mut app = board();
    let (mut port, mut io) = (Port::new(), MockSerial::new());
    enter_cli(&mut io, &mut port, &mut app);
    for line in backup.lines().skip(1) {
        // Kommentare; das Speichern selbst ist anderswo geprüft
        if line.is_empty() || line.starts_with('#') || line == "save" {
            continue;
        }
        let (out, _) = run_command(&mut io, &mut port, &mut app, 120, line);
        assert!(!out.contains("ERROR"), "{line}: {out}");
    }
    // `defaults` vermerkt den Grund des Zurücksetzens
    app.cfg.get_mut::<SystemConfig>().configResetReason =
        wanted.get::<SystemConfig>().configResetReason;
    for pgn in [12, 14, 18] {
        let i = bf_config::pg::find(pgn).unwrap();
        assert_eq!(app.cfg.bytes(i), wanted.bytes(i), "Gruppe {pgn}");
    }
    for i in 0..3 {
        assert_eq!(
            app.cfg.get_at::<BatteryProfiles>(i).vbatmincellvoltage,
            310 + i as u16
        );
    }
}

/// `status` zeigt die Werte aus `App`, samt den Sperren von Befehlszeile und Flugsteuerung.
#[test]
fn status_shows_the_live_values() {
    let mut app = App::new();
    let (mut port, mut io) = (Port::new(), MockSerial::new());
    enter_cli(&mut io, &mut port, &mut app);
    app.board.mcu_type_name = "STM32F405xx";
    app.board.spi_devices = 1;
    app.status.i2c_errors = 4;
    app.status.analog.vref_mv = 3287;
    app.status.load_percent = 42;
    app.flight.vbat = 1234;
    app.flight.cells = 3;
    app.flight.arming_disable = 1 << 2;
    app.note_config_size(&[0xFF; 512]);
    let (out, _) = run_command(&mut io, &mut port, &mut app, 61_500, "status");
    for text in [
        "MCU: STM32F405xx CLK=0MHz, Vref=3.28V",
        "(0b / 512b)",
        "SPI=1 (0 errors), I2C=0 (4 errors)",
        "System Uptime: 61 seconds",
        "CPU:42%",
        "Voltage: 12.34V (3S battery - OK)",
        "Arming disable flags: RXLOSS CLI\r\n",
    ] {
        assert!(out.contains(text), "{text}: {out}");
    }
}

/// Ein gewähltes Profil erreicht die Flugsteuerung sofort, das blosse Anzeigen ändert nichts.
#[test]
fn selected_profiles_reach_the_flight_controller() {
    use bf_core::flight::ConfigChange;
    let mut app = App::new();
    let (mut port, mut io) = (Port::new(), MockSerial::new());
    enter_cli(&mut io, &mut port, &mut app);
    for (line, change) in [
        ("profile", None),
        ("profile 9", None),
        ("profile 2", Some(ConfigChange::Full)),
        ("rateprofile", None),
        ("rateprofile 1", Some(ConfigChange::Tuning)),
        ("battery_profile", None),
        ("battery_profile 1", Some(ConfigChange::Values)),
    ] {
        app.config_change = None;
        run_command(&mut io, &mut port, &mut app, 200, line);
        assert_eq!(app.config_change, change, "{line}");
    }
}
