// SPDX-License-Identifier: GPL-3.0-or-later
// T-345-T1: Port: MSP und CLI auf einer Schnittstelle.

use bf_cli::value::Profiles;
use bf_core::app::{run_once, App};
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

/// MSP V1 Rahmen, Richtung Befehl (`$M<`), wie in `bf_msp::parser`.
fn frame(cmd: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![b'$', b'M', b'<', payload.len() as u8, cmd];
    let mut checksum = payload.len() as u8 ^ cmd;
    out.extend_from_slice(payload);
    for b in payload {
        checksum ^= *b;
    }
    out.push(checksum);
    out
}

fn assert_identification_reply(out: &[u8]) {
    // `$M>` + Laenge 3 + Befehl 1 + 3 Nutzbytes + Pruefsumme.
    assert!(out.len() >= 9, "identification reply missing: {out:?}");
    assert_eq!(&out[..3], b"$M>");
    assert_eq!(out[3], 3);
    assert_eq!(out[4], 1);
    let checksum = out[3] ^ out[4] ^ out[5] ^ out[6] ^ out[7];
    assert_eq!(out[8], checksum);
}

#[test]
fn t345_t1_msp_cli_on_one_interface() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();

    // Identifikation abfragen.
    io.feed(&frame(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    let out = io.take_output();
    assert_identification_reply(&out);

    // `#` senden: erst nach 100 ms CLI.
    io.feed(b"#");
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    assert!(io.take_output().is_empty());
    assert_eq!(port.process(&mut io, &mut app, 200), SysRequest::None);
    let out = io.take_output();
    assert!(
        String::from_utf8_lossy(&out).contains("Entering CLI Mode"),
        "{out:?}"
    );

    // `get` ausfuehren.
    io.feed(b"get\n");
    assert_eq!(port.process(&mut io, &mut app, 210), SysRequest::None);
    let out = io.take_output();
    assert!(String::from_utf8_lossy(&out).contains(" = "), "{out:?}");

    // `exit noreboot`: CLI verlassen, kein Reboot.
    io.feed(b"exit noreboot\n");
    assert_eq!(port.process(&mut io, &mut app, 220), SysRequest::None);
    io.take_output();

    // Identifikation erneut abfragen.
    io.feed(&frame(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 230), SysRequest::None);
    let out = io.take_output();
    assert_identification_reply(&out);

    // 100.000 zufaellige Bytes, dann Identifikation.
    let mut state: u32 = 0x1234_5678;
    let mut noise = Vec::with_capacity(100_000);
    for _ in 0..100_000 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_353);
        noise.push((state >> 16) as u8);
    }
    io.feed(&noise);
    io.feed(&frame(1, &[]));
    let mut now = 240;
    while io.available() > 0 {
        assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
        now = now.wrapping_add(10);
    }
    // Zufallsbytes koennen einen halben Rahmen oder die nicht interaktive
    // CLI (STX) oeffnen; beides muss sich von selbst wieder loesen.
    now += 3000;
    for _ in 0..300 {
        io.feed(b"\r");
        assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
    }
    io.take_output();
    io.feed(&frame(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
    let out = io.take_output();
    assert_eq!(out.len(), 9);
    assert_identification_reply(&out);
}

#[test]
fn t345_t1_reboot_modes() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();

    // Modus 9: Fehlerantwort, kein Neustart.
    io.feed(&frame(68, &[9]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    let out = io.take_output();
    assert_eq!(&out[..3], b"$M!");

    // Modus 0: Antwort, dann Reboot.
    io.feed(&frame(68, &[0]));
    assert_eq!(port.process(&mut io, &mut app, 10), SysRequest::Reboot);
    let out = io.take_output();
    assert_eq!(&out[..5], b"$M>\x01\x44");
    assert_eq!(out[5], 0);

    // Modus 1: Antwort, dann BootloaderRom.
    io.feed(&frame(68, &[1]));
    assert_eq!(
        port.process(&mut io, &mut app, 20),
        SysRequest::BootloaderRom
    );
    let out = io.take_output();
    assert_eq!(&out[..5], b"$M>\x01\x44");
    assert_eq!(out[5], 1);
}

#[test]
fn t345_t1_run_once_answers_identification() {
    let mut app = App::new();
    let mut io = MockSerial::new();
    let mut storage = MockStorage {
        image: vec![0u8; 4096],
    };
    let clock = MockClock { now_ms: 0 };
    let mut port = Port::new();
    io.feed(&frame(1, &[]));
    assert_eq!(
        run_once(&mut port, &mut app, &mut io, &mut storage, &clock),
        SysRequest::None
    );
    let out = io.take_output();
    assert_identification_reply(&out);
}

#[test]
fn profiles_start_at_zero() {
    let app = App::new();
    assert_eq!(app.profiles().pid, 0);
    assert_eq!(app.profiles().rate, 0);
    assert_eq!(app.profiles().battery, 0);
}

/// Halbe Rahmen, Wartezeit und CLI ueberdauern den Durchlauf.
#[test]
fn run_once_keeps_the_state_between_calls() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    let mut storage = MockStorage {
        image: vec![0u8; 16384],
    };
    let mut step = |io: &mut MockSerial, now_ms| {
        let clock = MockClock { now_ms };
        let request = run_once(&mut port, &mut app, io, &mut storage, &clock);
        (
            request,
            String::from_utf8_lossy(&io.take_output()).into_owned(),
        )
    };
    // Rahmen in einzelnen Bytes.
    for (i, byte) in frame(1, &[]).iter().enumerate() {
        io.feed(&[*byte]);
        let (request, out) = step(&mut io, i as u32);
        assert_eq!(request, SysRequest::None);
        assert_eq!(out.is_empty(), i < 5);
    }
    // Zwei Rahmen: je Durchlauf einer, wie C.
    io.feed(&[frame(1, &[]), frame(1, &[])].concat());
    assert_eq!(step(&mut io, 10).1.matches("$M>").count(), 1);
    assert_eq!(step(&mut io, 11).1.matches("$M>").count(), 1);
    // CLI, aendern, speichern, neu starten.
    io.feed(b"#");
    assert_eq!(step(&mut io, 20).1, "");
    assert!(step(&mut io, 120).1.contains("Entering CLI Mode"));
    io.feed(b"set dyn_notch_min_hz = 123\r");
    assert!(step(&mut io, 130).1.contains("dyn_notch_min_hz set to 123"));
    io.feed(b"save noreboot\r");
    let (request, out) = step(&mut io, 140);
    assert_eq!(request, SysRequest::None);
    assert!(out.contains("saving") && !out.contains("Rebooting"));
    io.feed(b"save\r");
    let (request, out) = step(&mut io, 150);
    assert_eq!(request, SysRequest::Reboot);
    assert!(out.ends_with("\r\nRebooting"));

    let mut cfg = bf_config::pg::Config::new();
    bf_config::eeprom::load(&storage.image, &mut cfg).unwrap();
    let mut out = MockOut(String::new());
    let profiles = Profiles {
        pid: 0,
        rate: 0,
        battery: 0,
    };
    bf_cli::value::cmd_get(&cfg, &profiles, &mut out, "get", "dyn_notch_min_hz");
    assert!(out.0.contains("dyn_notch_min_hz = 123"), "{}", out.0);
}

struct MockOut(String);

impl bf_cli::print::Out for MockOut {
    fn put(&mut self, byte: u8) {
        self.0.push(byte as char);
    }

    fn flush(&mut self) {}
}

/// Misslingt das Speichern, gibt es keinen Neustart.
#[test]
fn failed_save_does_not_reboot() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    let mut storage = MockStorage { image: vec![0; 64] };
    io.feed(b"#");
    for now_ms in [0, 100] {
        let clock = MockClock { now_ms };
        run_once(&mut port, &mut app, &mut io, &mut storage, &clock);
    }
    io.feed(b"save\r");
    let clock = MockClock { now_ms: 200 };
    assert_eq!(
        run_once(&mut port, &mut app, &mut io, &mut storage, &clock),
        SysRequest::None
    );
}

/// C: src/main/cli/cli.c:9109: nach mehr als 2 s beendet das naechste Byte
/// die nicht interaktive CLI mit ETX.
#[test]
fn non_interactive_cli_times_out() {
    for (now, closed) in [(3000, false), (3001, true)] {
        let mut app = App::new();
        let mut port = Port::new();
        let mut io = MockSerial::new();
        io.feed(&[2]);
        port.process(&mut io, &mut app, 1000);
        assert_eq!(io.take_output(), [2]);
        io.feed(b"x");
        assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
        assert_eq!(io.take_output(), if closed { vec![3] } else { vec![] });
        io.feed(&frame(1, &[]));
        port.process(&mut io, &mut app, now);
        assert_eq!(io.take_output().starts_with(b"$M>"), closed);
    }
    // Die interaktive CLI kennt keine Zeitgrenze.
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.feed(b"#");
    port.process(&mut io, &mut app, 0);
    port.process(&mut io, &mut app, 100);
    io.take_output();
    io.feed(b"x");
    port.process(&mut io, &mut app, 60_000);
    assert_eq!(io.take_output(), b"x");
}

#[test]
fn arming_flags_follow_msp_and_cli() {
    let mut app = App::new();
    app.status.arming_disable_flags = 1;
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.feed(&frame(99, &[1]));
    port.process(&mut io, &mut app, 0);
    assert_eq!(app.status.arming_disable_flags, 1 | 1 << 16);
    io.feed(&frame(99, &[0]));
    port.process(&mut io, &mut app, 0);
    assert_eq!(app.status.arming_disable_flags, 1);
    io.feed(&[2, 3]);
    port.process(&mut io, &mut app, 0);
    assert_eq!(app.status.arming_disable_flags, 1);
    io.feed(b"#");
    port.process(&mut io, &mut app, 0);
    port.process(&mut io, &mut app, 100);
    assert_eq!(app.status.arming_disable_flags, 1 | 1 << 13);
}

/// Die Vervollstaendigung setzt eine alphabetische Tabelle voraus.
#[test]
fn cli_commands_are_sorted_and_complete() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.feed(b"#");
    port.process(&mut io, &mut app, 0);
    port.process(&mut io, &mut app, 100);
    io.take_output();
    io.feed(b"s\t");
    port.process(&mut io, &mut app, 100);
    assert_eq!(
        io.take_output(),
        b"s\r\n\x1b[Ksave\tsensor_hardware\tserial\tservo\tset\tsignature\tsimplified_tuning\tsmix\tstatus\t\r\n# s"
    );
    io.feed(b"\x7fhelp\r");
    port.process(&mut io, &mut app, 100);
    let out = String::from_utf8(io.take_output()).unwrap();
    let names: Vec<&str> = out
        .split("\r\n")
        .filter(|l| !l.starts_with('\t'))
        .filter_map(|l| l.split_once(" - ").map(|(name, _)| name))
        .collect();
    let mut expected = vec![
        "adjrange",
        "aux",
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
        "flash_scan",
        "get",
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
        "version",
        "vtx",
        "vtxtable",
    ];
    if cfg!(feature = "pilot-diag") {
        expected.extend([
            "adc_stats",
            "baro_stats",
            "fc_stats",
            "flash_test",
            "gyro_stats",
            "motor_test",
            "uart_test",
            "uptime_ms",
        ]);
        expected.sort_unstable();
    }
    assert_eq!(names, expected);
    // `flash_read` und `flash_write` haben in C keine Beschreibung
    // (NULL in `cmdTable`, cli.c:8836-8838); ihre Hilfezeile enthält nur
    // den Namen und fehlt darum in der Liste oben, die " - " voraussetzt.
    let read = "\r\nflash_read\r\n\t<address> <length>\r\n";
    let write = "\r\nflash_write\r\n\t<address> <message>\r\n";
    let read_pos = out
        .find(read)
        .unwrap_or_else(|| panic!("missing {read:?} in {out:?}"));
    let write_pos = out
        .find(write)
        .unwrap_or_else(|| panic!("missing {write:?} in {out:?}"));
    let scan_pos = out.find("\r\nflash_scan - ").expect("flash_scan missing");
    let get_pos = out.find("\r\nget - ").expect("get missing");
    assert!(
        read_pos < scan_pos && scan_pos < write_pos && write_pos < get_pos,
        "{out:?}"
    );
}

#[test]
fn reboot_without_payload_is_firmware_mode_zero() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.feed(&frame(68, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::Reboot);
    let out = io.take_output();
    assert_eq!(&out[..5], b"$M>\x01\x44");
    assert_eq!(out[5], 0);
}

#[test]
fn pending_request_triggers_at_exactly_100_ms() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.feed(b"#");
    assert_eq!(port.process(&mut io, &mut app, 1000), SysRequest::None);
    assert_eq!(port.process(&mut io, &mut app, 1099), SysRequest::None);
    assert!(io.take_output().is_empty());
    assert_eq!(port.process(&mut io, &mut app, 1100), SysRequest::None);
    let out = io.take_output();
    assert!(
        String::from_utf8_lossy(&out).contains("Entering CLI Mode"),
        "{out:?}"
    );
}

#[test]
fn pending_bootloader_rom_triggers_at_100_ms_and_unknown_byte_cancels_it() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.feed(b"R");
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    assert_eq!(
        port.process(&mut io, &mut app, 100),
        SysRequest::BootloaderRom
    );

    // Unbekanntes Byte nach `R` verwirft die ausstehende Anfrage.
    let mut port = Port::new();
    io.feed(b"RX");
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    assert_eq!(port.process(&mut io, &mut app, 200), SysRequest::None);
    assert!(io.take_output().is_empty());
}

#[test]
fn unknown_byte_preserves_pending_cli() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.feed(b"#X");
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    assert_eq!(port.process(&mut io, &mut app, 100), SysRequest::None);
    let out = io.take_output();
    assert!(
        String::from_utf8_lossy(&out).contains("Entering CLI Mode"),
        "{out:?}"
    );
}

#[test]
fn reply_is_sent_only_when_tx_buffer_fits_exactly() {
    // Identifikations-Antwort: Kopf 5 + Daten 3 + Pruefsumme 1 = 9.
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.drained = false;
    io.tx_free = 9;
    io.feed(&frame(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    let out = io.take_output();
    assert_eq!(out.len(), 9, "{out:?}");
    assert_identification_reply(&out);

    // Freier Platz 8: Antwort verwerfen.
    let mut port = Port::new();
    io.tx_free = 8;
    io.feed(&frame(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    assert!(io.take_output().is_empty());

    // Leerer Sendepuffer: auch groessere Antworten senden.
    io.drained = true;
    io.feed(&frame(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    assert_identification_reply(&io.take_output());
}

#[test]
fn eeprom_write_250_saves_and_251_is_unknown() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.feed(&frame(250, &[]));
    assert_eq!(
        port.process(&mut io, &mut app, 0),
        SysRequest::Save { reboot: false }
    );
    let out = io.take_output();
    assert_eq!(&out[..3], b"$M>");
    assert_eq!(out[3], 0);
    assert_eq!(out[4], 250);

    let mut port = Port::new();
    io.feed(&frame(251, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    let out = io.take_output();
    assert_eq!(&out[..3], b"$M!");
    assert_eq!(out[4], 251);
}

/// Neustart erst nach dem Senden, spaetestens nach 500 ms.
#[test]
fn reboot_waits_until_the_reply_is_sent() {
    for (mode, request) in [(0, SysRequest::Reboot), (1, SysRequest::BootloaderRom)] {
        let mut app = App::new();
        let mut port = Port::new();
        let mut io = MockSerial::new();
        io.drained = false;
        io.feed(&frame(68, &[mode]));
        assert_eq!(port.process(&mut io, &mut app, 1000), SysRequest::None);
        assert_eq!(io.take_output().len(), 7);
        assert_eq!(port.process(&mut io, &mut app, 1499), SysRequest::None);
        assert_eq!(port.process(&mut io, &mut app, 1500), request);

        io.feed(&frame(68, &[mode]));
        assert_eq!(port.process(&mut io, &mut app, 2000), SysRequest::None);
        io.drained = true;
        assert_eq!(port.process(&mut io, &mut app, 2001), request);
        assert_eq!(port.process(&mut io, &mut app, 2002), SysRequest::None);
    }
}

/// Eine Einstellung steht nach `save` und nach MSP 250 wirklich im Speicher, auch wenn dort schon ein gültiges Abbild liegt.
#[test]
fn saved_settings_survive_a_restart() {
    let mut storage = MockStorage {
        image: vec![0; 16384],
    };
    let mut app = App::new();
    app.cfg = bf_config::pg::Config::with_board(&bf_config::boards::jhef405pro::JHEF405PRO);
    assert_eq!(
        bf_config::eeprom::save(&mut storage, &mut app.cfg).ok(),
        Some(true)
    );
    assert!(!app.cfg.is_dirty());
    let stored = |storage: &MockStorage| {
        let mut cfg = bf_config::pg::Config::new();
        assert!(bf_config::eeprom::load(&storage.image, &mut cfg).is_ok());
        cfg.get::<bf_config::gen_pg::FailsafeConfig>()
            .failsafe_delay
    };
    assert_eq!(stored(&storage), 15);

    let mut io = MockSerial::new();
    let mut port = Port::new();
    let mut step = |io: &mut MockSerial, app: &mut App, storage: &mut MockStorage, now_ms| {
        run_once(&mut port, app, io, storage, &MockClock { now_ms })
    };
    io.feed(b"#");
    step(&mut io, &mut app, &mut storage, 0);
    step(&mut io, &mut app, &mut storage, 100);
    io.feed(b"set failsafe_delay = 17\rsave\r");
    let request = (110..700)
        .map(|now_ms| step(&mut io, &mut app, &mut storage, now_ms))
        .find(|r| *r != SysRequest::None);
    assert_eq!(request, Some(SysRequest::Reboot));
    assert_eq!(stored(&storage), 17);
    assert!(!app.cfg.is_dirty());

    app.cfg
        .get_mut::<bf_config::gen_pg::FailsafeConfig>()
        .failsafe_delay = 23;
    let mut port = Port::new();
    io.feed(&frame(250, &[]));
    assert_eq!(
        run_once(
            &mut port,
            &mut app,
            &mut io,
            &mut storage,
            &MockClock { now_ms: 0 }
        ),
        SysRequest::None
    );
    assert_eq!(stored(&storage), 23);
}

/// Grenzfall der Verwerfungsentscheidung in `start_send` (C:
/// `mspSerialSendFrame`, msp_serial.c:363): passt der ganze Rahmen
/// genau in den freien Sendepuffer, geht er hinaus — auch wenn die
/// Nutzdaten länger als der Kopf sind. Gerechnet wird mit der echten
/// Rahmenlänge `hdr_len + out_len + crc_len`; ein verrührtes
/// Vorzeichen verwirft den Rahmen oder läuft über.
#[test]
fn reply_is_sent_on_exact_fit_even_when_payload_exceeds_header() {
    // Übersicht (MSP 70) ohne Chip: 13 Null-Byte Nutzdaten.
    // Rahmen: Kopf 5 + Daten 13 + Prüfsumme 1 = 19 Byte.
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.drained = false;
    io.tx_free = 19;
    io.feed(&frame(70, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    let out = io.take_output();
    assert_eq!(out.len(), 19, "frame must be sent on exact fit: {out:?}");
    assert_eq!(&out[..3], b"$M>");
    assert_eq!(out[3], 13, "payload length");
    assert_eq!(out[4], 70, "command");
    assert_eq!(&out[5..18], &[0; 13], "payload");
    assert_eq!(out[18], 13 ^ 70, "checksum");

    // Ein Byte zu wenig: verwerfen wie bisher.
    let mut port = Port::new();
    io.tx_free = 18;
    io.feed(&frame(70, &[]));
    assert_eq!(port.process(&mut io, &mut app, 10), SysRequest::None);
    assert!(
        io.take_output().is_empty(),
        "frame must be discarded when it does not fit"
    );
}

/// Ein verworfener Rahmen bleibt verworfen (C: `mspSerialSendFrame`
/// beginnt nur, wenn der ganze Rahmen passt): wird der Sendepuffer
/// später frei, darf der verworfene Rahmen nicht nachträglich
/// hinausgehen. `start_send` muss dafür die echte Rahmenlänge
/// vergleichen, nicht eine verkürzte.
#[test]
fn discarded_reply_stays_discarded_when_tx_buffer_frees_up() {
    // Identifikations-Antwort: Kopf 5 + Daten 3 + Prüfsumme 1 = 9 Byte.
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    io.drained = false;
    io.tx_free = 5; // passt nicht: verwerfen
    io.feed(&frame(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    assert!(io.take_output().is_empty(), "must be discarded");

    // Platz wird frei, ohne neue Eingabe: nichts darf nachkommen.
    io.tx_free = 100;
    assert_eq!(port.process(&mut io, &mut app, 10), SysRequest::None);
    assert!(
        io.take_output().is_empty(),
        "discarded frame must not be sent later"
    );
}

/// Sendepuffer mit fester Kapazität: `write` nimmt so viel an, wie
/// Platz ist; die Gegenstelle liest mit `drain_n` nur einen Teil und
/// leert den Puffer nicht vollständig.
struct TrickleSerial {
    input: std::collections::VecDeque<u8>,
    tx_buf: std::collections::VecDeque<u8>,
    output: Vec<u8>,
    capacity: usize,
}

impl TrickleSerial {
    fn new(capacity: usize) -> Self {
        Self {
            input: std::collections::VecDeque::new(),
            tx_buf: std::collections::VecDeque::new(),
            output: Vec::new(),
            capacity,
        }
    }

    fn feed(&mut self, data: &[u8]) {
        self.input.extend(data.iter().copied());
    }

    /// Gegenstelle liest höchstens `n` Byte.
    fn drain_n(&mut self, n: usize) {
        for _ in 0..n {
            match self.tx_buf.pop_front() {
                Some(byte) => self.output.push(byte),
                None => break,
            }
        }
    }

    fn drain_all(&mut self) {
        self.output.extend(self.tx_buf.drain(..));
    }

    fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }
}

impl Serial for TrickleSerial {
    fn read(&mut self) -> Option<u8> {
        self.input.pop_front()
    }

    fn available(&self) -> usize {
        self.input.len()
    }

    fn write(&mut self, data: &[u8]) -> usize {
        let free = self.capacity.saturating_sub(self.tx_buf.len());
        let n = data.len().min(free);
        self.tx_buf.extend(data.iter().take(n).copied());
        n
    }

    fn write_all(&mut self, data: &[u8]) {
        let free = self.capacity.saturating_sub(self.tx_buf.len());
        let n = data.len().min(free);
        self.tx_buf.extend(data.iter().take(n).copied());
    }

    fn tx_free(&self) -> usize {
        self.capacity.saturating_sub(self.tx_buf.len())
    }

    fn is_drained(&self) -> bool {
        self.tx_buf.is_empty()
    }

    fn is_connected(&self) -> bool {
        true
    }
}

/// Grenzfall in `flush_send` (C: `mspSerialSendFrame`, msp_serial.c:363):
/// ist ein Rahmen begonnen und passt der Rest in den freien Sendepuffer,
/// geht er hinaus, auch wenn die Gegenstelle den Puffer nie ganz geleert
/// hat. Bedingung ist `remaining = total - send_pos <= tx_free` bei
/// `send_pos > 0`; mit `total + send_pos` bliebe der Rest stehen, solange
/// nie vollständig geleert wird.
#[test]
fn started_frame_finishes_when_the_rest_fits_while_counterpart_trickles() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = TrickleSerial::new(8);
    // Identifikations-Antwort: Kopf 5 + Daten 3 + Prüfsumme 1 = 9 Byte.
    io.feed(&frame(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    // Kapazität 8: Kopf und Nutzdaten sind draußen, die Prüfsumme steht aus.
    assert_eq!(io.tx_buf.len(), 8);
    assert!(!io.is_drained());

    // Gegenstelle liest nur 4 Byte: 4 frei, Puffer weiter nicht leer.
    io.drain_n(4);
    assert_eq!(io.tx_free(), 4);
    assert!(!io.is_drained());

    // Rest 1 Byte <= 4 frei: die Prüfsumme muss jetzt hinausgehen.
    assert_eq!(port.process(&mut io, &mut app, 10), SysRequest::None);
    assert_eq!(
        io.tx_buf.len(),
        5,
        "the remaining byte must be sent when it fits, even if not drained"
    );

    // Rahmen vollständig und mit richtiger Prüfsumme draußen.
    io.drain_all();
    let out = io.take_output();
    assert_eq!(out.len(), 9, "frame incomplete: {out:?}");
    assert_identification_reply(&out);

    // Der Port ist wieder frei und beantwortet die nächste Anfrage.
    io.feed(&frame(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 20), SysRequest::None);
    io.drain_all();
    assert_eq!(port.process(&mut io, &mut app, 30), SysRequest::None);
    io.drain_all();
    let out = io.take_output();
    assert_eq!(out.len(), 9, "second frame incomplete: {out:?}");
    assert_identification_reply(&out);
}

/// Die App gilt 5 s nach dem letzten Byte als verbunden (msp_serial.c:691), auch über den Überlauf der Uhr.
#[test]
fn configurator_is_active_for_five_seconds() {
    for start in [1_000u32, u32::MAX - 2_000] {
        let mut port = Port::new();
        let mut app = App::new();
        let mut io = MockSerial::new();
        port.process(&mut io, &mut app, start);
        assert!(!port.configurator_active(start));
        io.feed(&frame(1, &[]));
        port.process(&mut io, &mut app, start);
        assert!(port.configurator_active(start.wrapping_add(4_999)));
        assert!(!port.configurator_active(start.wrapping_add(5_000)));
    }
}

/// Die App liest und setzt die Akkuwerte; die Flugsteuerung erfährt, wie weit die Änderung reicht.
#[test]
fn settings_pages_answer_and_note_the_change() {
    use bf_config::gen_pg::{BatteryConfig, FeatureConfig};
    use bf_core::flight::ConfigChange;
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();

    // MSP_SET_VOLTAGE_METER_CONFIG
    io.feed(&frame(57, &[10, 110, 10, 1]));
    port.process(&mut io, &mut app, 0);
    io.take_output();
    assert_eq!(app.config_change.take(), Some(ConfigChange::Values));

    // MSP_VOLTAGE_METER_CONFIG: ein Messer, 5 Bytes, Nummer 10, Widerstandsteiler, 110/10/1
    io.feed(&frame(56, &[]));
    port.process(&mut io, &mut app, 0);
    assert_eq!(
        io.take_output()[..12],
        [b'$', b'M', b'>', 7, 56, 1, 5, 10, 0, 110, 10, 1]
    );
    assert_eq!(app.config_change, None);

    // MSP_SET_FEATURE_CONFIG
    io.feed(&frame(37, &[1, 2, 3, 4]));
    port.process(&mut io, &mut app, 10);
    assert_eq!(io.take_output()[..5], [b'$', b'M', b'>', 0, 37]);
    assert_eq!(app.cfg.get::<FeatureConfig>().enabledFeatures, 0x0403_0201);
    assert_eq!(app.config_change, Some(ConfigChange::Values));

    // MSP_SET_BATTERY_CONFIG mit zu kurzer Nutzlast: Fehler, nichts geändert
    let before = app.cfg.get::<BatteryConfig>().voltageMeterSource;
    io.feed(&frame(33, &[33, 43, 35]));
    port.process(&mut io, &mut app, 20);
    assert_eq!(io.take_output()[..5], [b'$', b'M', b'!', 0, 33]);
    assert_eq!(app.cfg.get::<BatteryConfig>().voltageMeterSource, before);

    // Speichern ohne Neustart gibt alles an die Flugsteuerung weiter
    let mut storage = MockStorage {
        image: vec![0xFF; 16384],
    };
    io.feed(&frame(250, &[]));
    run_once(
        &mut port,
        &mut app,
        &mut io,
        &mut storage,
        &MockClock { now_ms: 30 },
    );
    assert_eq!(app.config_change, Some(ConfigChange::Full));
}

/// Name und aktives Profil kommen aus der Konfiguration.
#[test]
fn name_and_profiles_follow_the_configuration() {
    use bf_config::gen_pg::{PilotConfig, SystemConfig};
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    app.cfg.get_mut::<PilotConfig>().craftName[..4].copy_from_slice(b"Whoo");
    app.cfg.get_mut::<SystemConfig>().pidProfileIndex = 2;
    io.feed(&frame(10, &[]));
    port.process(&mut io, &mut app, 0);
    assert_eq!(io.take_output()[..9], *b"$M>\x04\x0AWhoo");
    assert_eq!(app.profiles().pid, 2);
}

/// Scharf: nicht speichern, nicht zurücksetzen, nicht kalibrieren.
#[test]
fn armed_refuses_save_reset_and_calibration() {
    use bf_config::gen_pg::{PilotConfig, SystemConfig};
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    app.cfg.get_mut::<PilotConfig>().craftName[0] = b'X';
    app.flight.armed = true;
    for (cmd, reply) in [
        (250, &[b'$', b'M', b'!', 0][..]),
        (208, &[b'$', b'M', b'>', 1, 208, 0]),
        (205, &[b'$', b'M', b'>', 0]),
    ] {
        io.feed(&frame(cmd, &[]));
        assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
        assert_eq!(io.take_output()[..reply.len()], *reply, "{cmd}");
    }
    assert_eq!(app.cfg.get::<PilotConfig>().craftName[0], b'X');
    assert!(!app.acc_calibration && !app.save_unmodified);

    app.flight.armed = false;
    io.feed(&frame(205, &[]));
    port.process(&mut io, &mut app, 10);
    io.take_output();
    assert!(app.acc_calibration);
    io.feed(&frame(250, &[]));
    assert_eq!(
        port.process(&mut io, &mut app, 20),
        SysRequest::Save { reboot: false }
    );
    io.take_output();
    io.feed(&frame(208, &[]));
    assert_eq!(
        port.process(&mut io, &mut app, 30),
        SysRequest::Save { reboot: true }
    );
    assert_eq!(io.take_output()[..6], [b'$', b'M', b'>', 1, 208, 1]);
    assert!(app.save_unmodified);
    assert_eq!(app.cfg.get::<PilotConfig>().craftName[0], 0);
    assert_eq!(app.cfg.get::<SystemConfig>().configResetReason, 8);
}

/// Das Ergebnis der Kalibrierung landet ohne Neustart im Speicher.
#[test]
fn calibration_result_is_saved() {
    use bf_config::gen_pg::AccelerometerConfig;
    use bf_core::flight::ConfigChange;
    let mut app = App::new();
    app.cfg = bf_config::pg::Config::with_board(&bf_config::boards::jhef405pro::JHEF405PRO);
    let mut port = Port::new();
    let mut io = MockSerial::new();
    let mut storage = MockStorage {
        image: vec![0xFF; 16384],
    };
    app.cfg
        .get_mut::<AccelerometerConfig>()
        .accelerometerTrims_values_roll = 9;
    app.acc_calibrated([1, -2, 3], [0, 0]);
    for (now_ms, change) in [(0, Some(ConfigChange::Full)), (1, None)] {
        let clock = MockClock { now_ms };
        assert_eq!(
            run_once(&mut port, &mut app, &mut io, &mut storage, &clock),
            SysRequest::None
        );
        assert_eq!(app.config_change.take(), change);
    }
    let mut saved = bf_config::pg::Config::new();
    assert!(bf_config::eeprom::load(&storage.image, &mut saved).is_ok());
    let acc = saved.get::<AccelerometerConfig>();
    assert_eq!(
        [
            acc.accZero_values_roll,
            acc.accZero_values_pitch,
            acc.accZero_values_yaw,
            acc.accZero_values_calibrationCompleted,
            acc.accelerometerTrims_values_roll,
        ],
        [1, -2, 3, 1, 0]
    );
}

/// Meldet ein HD-VTX seine Bildgrösse zum ersten Mal, speichert und startet die Steuerung neu, danach nicht mehr.
#[test]
fn hd_canvas_saves_and_restarts_once() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    for (now, request) in [
        (0, SysRequest::Save { reboot: true }),
        (10, SysRequest::None),
    ] {
        io.feed(&frame(188, &[53, 20]));
        assert_eq!(port.process(&mut io, &mut app, now), request);
        assert_eq!(io.take_output()[..5], [b'$', b'M', b'>', 0, 188]);
    }
    assert_eq!(
        app.cfg.get::<bf_config::gen_pg::OsdConfig>().canvas_cols,
        53
    );
}

/// Im Flug öffnet kein Zeichen die Befehlszeile (`MSP_SKIP_NON_MSP_DATA`, tasks.c:183); die App sieht die Sperren der
/// Flugsteuerung und setzt ihre eigene (msp.c:4157).
#[test]
fn armed_port_ignores_the_cli_and_reports_locks() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new();
    app.flight.armed = true;
    for c in [b'#', b'R', 2] {
        io.feed(&[c]);
        assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
        assert_eq!(port.process(&mut io, &mut app, 1000), SysRequest::None);
        assert!(io.take_output().is_empty());
    }
    assert!(!app.arming_locks().cli);

    app.flight.armed = false;
    // Flugsteuerung: Gas nicht unten (Bit 8) und eine veraltete Sperre der App (Bit 16)
    app.flight.arming_disable = 1 << 8 | 1 << 16;
    for (data, expected) in [(&[1u8][..], 1u32 << 8 | 1 << 16), (&[0, 1], 1 << 8)] {
        io.feed(&frame(99, data));
        port.process(&mut io, &mut app, 2000);
        io.take_output();
        assert_eq!(app.arming_locks().msp, data[0] == 1);
        assert_eq!(app.arming_locks().runaway_off, data[0] == 0);
        io.feed(&frame(101, &[]));
        port.process(&mut io, &mut app, 2000);
        let out = io.take_output();
        assert!(
            out.windows(4).any(|w| w == expected.to_le_bytes()),
            "{out:?}"
        );
    }
}

/// C: `MSP_SET_RAW_RC` (msp.c:3100): bis 18 Kanäle, fehlende sind 0, mehr sind ein Fehler.
#[test]
fn raw_rc_waits_for_the_controller() {
    let (mut port, mut app, mut io) = (Port::new(), App::new(), MockSerial::new());
    let mut send = |app: &mut App, count: u16| {
        let data: Vec<u8> = (0..count).flat_map(|i| (1000 + i).to_le_bytes()).collect();
        io.feed(&frame(200, &data));
        port.process(&mut io, app, 0);
        io.take_output()[2]
    };
    assert_eq!(send(&mut app, 5), b'>');
    let mut want = [0; 18];
    want[..5].copy_from_slice(&[1000, 1001, 1002, 1003, 1004]);
    assert_eq!(app.msp_channels.take(), Some(want));
    assert_eq!(send(&mut app, 19), b'!');
    assert_eq!(app.msp_channels, None);
    assert_eq!(send(&mut app, 18), b'>');
    assert_eq!(app.msp_channels.map(|c| c[17]), Some(1017));
}
