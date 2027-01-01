// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht das Protokoll der ESC-Durchleitung zum Rechner mit dem C-Original
//! `serial_4way.c` (`esc4wayProcess`): Antworten an den Rechner, jede Flanke mit
//! ihrer Zeit und die Speicher der Regler. Geprüft werden alle Befehle in jeder
//! Betriebsart vor und nach dem Verbinden, alle Kennungen und Kanäle, Löschen,
//! Schreiben, Vergleichen und Zurücklesen, Müll und falsche Prüfsummen, jede
//! Störung an jeder Anfrage, der Neustart eines Reglers, zwei Sitzungen mit
//! derselben `Interface` und 100 zufällige Abläufe. Nur Rust prüft das Schreiben
//! in unbekannter Betriebsart (F-091).

use bf_io::esc4way::interface::Interface;
use bf_io::esc4way::mode;
use bf_oracle::Rng;
use bf_oracle_fc::esc4way::{frame, Bench, Bootloader, CEsc, Fault, SimEsc};

const SILABS: Bootloader = Bootloader::Blheli(0xE8B2);
const ATMEL: Bootloader = Bootloader::Blheli(0x930A);
const ARM: Bootloader = Bootloader::Blheli(0x1F06);
const UNKNOWN: Bootloader = Bootloader::Blheli(0x1234);
const SIMONK: Bootloader = Bootloader::Simonk(0x930A);
const MISSING: Bootloader = Bootloader::Missing;

/// Startzeit der Vergleichsläufe; weit vom Überlauf der Uhr entfernt.
const START: u64 = 1_000_000;

/// Rust und C an je einem gleich eingerichteten Prüfstand laufen lassen und
/// Flanken, Speicher, Antworten und Zeit vergleichen. Rückgabe: der Rust-Prüfstand.
fn compare(escs: Vec<SimEsc>, input: &[u8], with_simonk: bool) -> Bench {
    let esc_count = escs.len() as u8;
    let mut b = Bench::new(START, escs.clone(), input);
    let mut c = CEsc::new(Bench::new(START, escs, input), with_simonk);
    Interface::default().process(&mut b.host, &mut b.line, esc_count, with_simonk);
    c.run();
    b.assert_same(&c.bench);
    b
}

/// Ob ein Regler dieser Art in diesem Build verbindet und damit eine
/// Betriebsart ungleich 0 setzt. 0x1234 kennt keine Betriebsart.
fn connects(kind: Bootloader, with_simonk: bool) -> bool {
    match kind {
        MISSING | UNKNOWN => false,
        SIMONK => with_simonk,
        _ => true,
    }
}

/// Die Betriebsarten, die `cmd_InterfaceSetMode` in diesem Build annimmt.
fn settable_modes(with_simonk: bool) -> &'static [u8] {
    if with_simonk {
        &[mode::SILABS, mode::ATMEL, mode::SIMONK, mode::ARM]
    } else {
        &[mode::SILABS, mode::ATMEL, mode::ARM]
    }
}

#[test]
fn every_command_before_and_after_connect() {
    for with_simonk in [false, true] {
        for kind in [SILABS, ATMEL, ARM, SIMONK, MISSING] {
            let mut input = Vec::new();
            // Vor dem Verbinden (Betriebsart 0). cmd_DeviceWrite fehlt hier:
            // F-091 (C meldet ACK_OK) ist nur in Rust geprüft, siehe
            // `write_in_unknown_mode_reports_invalid_cmd`.
            for cmd in [
                0x30, 0x31, 0x32, 0x33, 0x35, 0x36, 0x38, 0x39, 0x3A, 0x3C, 0x3D, 0x3E, 0x40, 0x41,
                0x99,
            ] {
                input.extend(frame(cmd, 0x1000, &[0]));
            }
            // cmd_InterfaceSetMode mit ungültigen Betriebsarten
            input.extend(frame(0x3F, 0, &[0]));
            input.extend(frame(0x3F, 0, &[9]));
            // cmd_DeviceReset mit zu grossem Kanal
            input.extend(frame(0x35, 0, &[99]));
            // Verbinden auf Kanal 0
            input.extend(frame(0x37, 0, &[0]));
            // Nach dem Verbinden; cmd_InterfaceExit (0x34) endet die Sitzung und
            // kommt von selbst, solange die Eingabe leer ist.
            for cmd in [
                0x30, 0x31, 0x32, 0x33, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x3C, 0x3D, 0x3E, 0x3F,
                0x40, 0x41, 0x99,
            ] {
                input.extend(frame(cmd, 0x1000, &[0, 1, 2, 3]));
            }
            // cmd_DeviceWrite nur, wenn die Betriebsart ungleich 0 ist (F-091)
            if connects(kind, with_simonk) {
                input.extend(frame(0x3B, 0x2000, &[1, 2, 3, 4]));
            }
            input.extend(frame(0x3F, 0, &[0]));
            input.extend(frame(0x3F, 0, &[5]));
            compare(vec![SimEsc::new(kind)], &input, with_simonk);
        }
    }
}

#[test]
fn every_command_in_every_mode() {
    for with_simonk in [false, true] {
        for kind in [SILABS, ATMEL, ARM, SIMONK, MISSING] {
            for &m in settable_modes(with_simonk) {
                let mut input = frame(0x37, 0, &[0]);
                // Betriebsart setzen; danach ist sie ungleich 0, darum ist
                // cmd_DeviceWrite hier vergleichbar (F-091 ausgenommen).
                input.extend(frame(0x3F, 0, &[m]));
                for cmd in [
                    0x30, 0x31, 0x32, 0x33, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x3B, 0x3C, 0x3D,
                    0x3E, 0x40, 0x41, 0x99,
                ] {
                    input.extend(frame(cmd, 0x1000, &[0, 1, 2, 3]));
                }
                compare(vec![SimEsc::new(kind)], &input, with_simonk);
            }
        }
    }
}

#[test]
fn connect_identities_and_channels() {
    for with_simonk in [false, true] {
        for (kind, expected_mode) in [
            (SILABS, mode::SILABS),
            (ATMEL, mode::ATMEL),
            (ARM, mode::ARM),
            (UNKNOWN, 0),
            (SIMONK, mode::SIMONK),
            (MISSING, 0),
        ] {
            // Vier Regler gleicher Art; Kanal 4 ist zu gross.
            let escs = vec![SimEsc::new(kind); 4];
            let mut input = Vec::new();
            for channel in 0..5u8 {
                input.extend(frame(0x37, 0, &[channel]));
                input.extend(frame(0x30, 0, &[0]));
            }
            let b = compare(escs, &input, with_simonk);
            let answers = b.host.answers();
            assert_eq!(answers.len(), 11, "{kind:?} simonk={with_simonk}");
            let ok = connects(kind, with_simonk);
            for channel in 0..4usize {
                let connect = &answers[2 * channel];
                let alive = &answers[2 * channel + 1];
                if ok {
                    assert_eq!(connect.ack, 0, "{kind:?}: Kanal {channel} verbinden");
                    assert_eq!(
                        connect.data[3], expected_mode,
                        "{kind:?}: Betriebsart auf Kanal {channel}"
                    );
                    assert_eq!(alive.ack, 0, "{kind:?}: lebt auf Kanal {channel}");
                } else {
                    assert_eq!(
                        connect.ack, 0x0F,
                        "{kind:?}: Kanal {channel} verbindet nicht"
                    );
                }
            }
            assert_eq!(answers[8].ack, 0x08, "{kind:?}: Kanal 4 zu gross");
        }
    }
}

#[test]
fn erase_write_verify_and_read_back() {
    let data: Vec<u8> = (0..=255).rev().collect();
    for with_simonk in [false, true] {
        // ARM: 1024 Bytes in Blöcken zu 256 und zu 128, vergleichen, zurücklesen,
        // Seite löschen.
        let mut input = frame(0x37, 0, &[0]);
        for block in 0..4u16 {
            let addr = 0x2000 + block * 256;
            input.extend(frame(0x3B, addr, &data));
            input.extend(frame(0x40, addr, &data));
        }
        for block in 0..8u16 {
            let addr = 0x3000 + block * 128;
            input.extend(frame(0x3B, addr, &data[..128]));
            input.extend(frame(0x40, addr, &data[..128]));
        }
        input.extend(frame(0x3A, 0x2000, &[0]));
        input.extend(frame(0x3A, 0x2000, &[128]));
        input.extend(frame(0x3A, 0x3000, &[0]));
        input.extend(frame(0x39, 0, &[8])); // Seite 8 → Adresse 0x2000 (ARM: * 1024)
        input.extend(frame(0x3A, 0x2000, &[0]));
        let b = compare(vec![SimEsc::new(ARM)], &input, with_simonk);
        let answers = b.host.answers();
        for answer in &answers[1..25] {
            assert_eq!(answer.ack, 0, "Schreiben und Vergleichen: {answer:?}");
        }
        assert_eq!(answers[25].data, data, "256 Bytes zurückgelesen");
        assert_eq!(answers[26].data, data[..128], "128 Bytes zurückgelesen");
        let mut expected = data[..128].to_vec();
        expected.extend_from_slice(&data[..128]);
        assert_eq!(
            answers[27].data, expected,
            "zwei Blöcke zu 128 zurückgelesen"
        );
        assert_eq!(answers[28].ack, 0, "Seite löschen");
        assert_eq!(answers[28].address, 0x2000, "berechnete Seitenadresse");
        assert_eq!(answers[28].data, [8], "Seitenzahl als Antwortbyte");
        assert_eq!(answers[29].data, vec![0xFF; 256], "gelöschte Seite");

        // Atmel: EEPROM schreiben und zurücklesen; Seitenlöschen kennt C in
        // dieser Betriebsart nicht (ACK_I_INVALID_CMD).
        let input = [
            frame(0x37, 0, &[0]),
            frame(0x3E, 0x100, &[9, 8, 7]),
            frame(0x3D, 0x100, &[3]),
            frame(0x39, 0, &[4]),
        ]
        .concat();
        let b = compare(vec![SimEsc::new(ATMEL)], &input, with_simonk);
        let answers = b.host.answers();
        assert_eq!(answers[1].ack, 0, "EEPROM schreiben");
        assert_eq!(answers[2].data, [9, 8, 7], "EEPROM zurückgelesen");
        assert_eq!(answers[3].ack, 0x02, "Seitenlöschen bei Atmel");
    }

    // SimonK: alles löschen, schreiben, zurücklesen, EEPROM.
    let mut input = frame(0x37, 0, &[0]);
    input.extend(frame(0x38, 0, &[0]));
    input.extend(frame(0x3A, 0x1000, &[16]));
    for block in 0..4u16 {
        input.extend(frame(0x3B, 0x2000 + block * 256, &data));
    }
    input.extend(frame(0x3A, 0x2000, &[0]));
    input.extend(frame(0x3E, 0x100, &[1, 2, 3, 4]));
    input.extend(frame(0x3D, 0x100, &[4]));
    let b = compare(vec![SimEsc::new(SIMONK)], &input, true);
    let answers = b.host.answers();
    assert_eq!(answers[1].ack, 0, "alles löschen");
    assert_eq!(answers[2].data, vec![0xFF; 16], "gelöschtes Flash");
    assert_eq!(answers[7].data, data, "Flash zurückgelesen");
    assert_eq!(answers[8].ack, 0, "EEPROM schreiben");
    assert_eq!(answers[9].data, [1, 2, 3, 4], "EEPROM zurückgelesen");
}

#[test]
fn mud_and_bad_checksums() {
    let mut input = Vec::new();
    // Müll ohne Rahmenanfang wird übersprungen.
    input.extend([0x00, 0x11, 0x22, 0x2E, 0x99]);
    // Rahmen mit falscher Prüfsumme.
    let mut bad = frame(0x31, 0, &[0]);
    let last = bad.len() - 1;
    bad[last] ^= 0xFF;
    input.extend(bad);
    // Ein einzelner 0x2F davor, dann Müll in Rahmenform mit falscher Prüfsumme.
    input.extend([0x2F, 0x99, 0x12, 0x34, 0x02, 0xAA, 0xBB, 0xCC, 0xDD]);
    // 0x2F mitten in den Parametern ist kein Rahmenanfang.
    input.extend(frame(0x31, 0, &[0x2F]));
    // Danach geht es normal weiter.
    input.extend(frame(0x31, 0, &[0]));
    input.extend(frame(0x32, 0, &[0]));
    let b = compare(vec![SimEsc::new(ARM)], &input, true);
    let answers = b.host.answers();
    assert_eq!(answers.len(), 6, "fünf Rahmen plus automatisches Verlassen");
    assert_eq!(answers[0].ack, 0x03, "falsche Prüfsumme");
    assert_eq!(answers[1].cmd, 0x99, "Müllrahmen");
    assert_eq!(answers[1].ack, 0x03, "Müllrahmen mit falscher Prüfsumme");
    assert_eq!(answers[2].ack, 0, "0x2F in den Parametern");
    assert_eq!(answers[2].data, [108]);
    assert_eq!(answers[3].data, [108], "danach normal");
    assert_eq!(answers[4].data, b"m4wFCIntf", "Name");
    assert_eq!(answers[5].cmd, 0x34, "automatisches Verlassen");
}

#[test]
fn faults_at_every_request() {
    let faults = [
        Fault::Silent,
        Fault::Late(1900),
        Fault::Late(100_000),
        Fault::BadChecksum,
        Fault::Status(0xC0),
        Fault::Status(0xC1),
        Fault::Status(0xC2),
        Fault::Cut(0),
        Fault::Cut(3),
        Fault::Extra(1),
        Fault::Extra(5),
    ];
    for with_simonk in [false, true] {
        for kind in [ARM, SIMONK, SILABS, MISSING] {
            for fault in faults {
                // Kanal 0 verbindet sauber und setzt die Betriebsart ungleich 0,
                // darum bleibt cmd_DeviceWrite vergleichbar (F-091 ausgenommen).
                // Kanal 1 trägt die Störung bei jeder Anfrage.
                let mut faulty = SimEsc::new(kind);
                faulty.faults = (0..64).map(|_| fault).collect();
                let escs = vec![SimEsc::new(ARM), faulty];
                let input = [
                    frame(0x37, 0, &[0]),
                    frame(0x37, 0, &[1]),
                    frame(0x30, 0, &[0]),
                    frame(0x3A, 0x1000, &[16]),
                    frame(0x3B, 0x2000, &[1, 2, 3, 4]),
                    frame(0x3A, 0x2000, &[4]),
                    frame(0x38, 0, &[0]),
                    frame(0x39, 0, &[8]),
                    frame(0x3E, 0x100, &[5, 6]),
                    frame(0x3D, 0x100, &[2]),
                    frame(0x40, 0x2000, &[1, 2, 3, 4]),
                ]
                .concat();
                compare(escs, &input, with_simonk);
            }
        }
    }
}

#[test]
fn device_reset_with_and_without_reboot() {
    for with_simonk in [false, true] {
        let input = [
            frame(0x37, 0, &[0]),
            // Adresse Lo = 0: nur den Bootloader neu starten.
            frame(0x35, 0x0000, &[0]),
            frame(0x30, 0, &[0]),
            frame(0x37, 0, &[0]),
            // Adresse Lo = 1: die Leitung liegt 300 ms tief, der Regler startet neu.
            frame(0x35, 0x0001, &[0]),
            frame(0x30, 0, &[0]),
            // Kanal zu gross.
            frame(0x35, 0x0001, &[7]),
        ]
        .concat();
        compare(vec![SimEsc::new(ARM)], &input, with_simonk);
    }
}

#[test]
fn two_sessions_with_the_same_interface() {
    for with_simonk in [false, true] {
        // Sitzung 1: verbinden, lesen, schreiben, zurücksetzen (trennt die
        // Verbindung, die Betriebsart bleibt), verlassen.
        let session1 = [
            frame(0x37, 0, &[0]),
            frame(0x3A, 0x1000, &[16]),
            frame(0x3B, 0x2000, &[1, 2, 3, 4]),
            frame(0x35, 0, &[0]),
            frame(0x34, 0, &[0]),
        ]
        .concat();
        // Sitzung 2: Befehle, die keine Leitung berühren. Der C-Prüfstand
        // (shim-4way/line.c) hält nach dem ersten Freigeben alle
        // Leitungsvorgänge zurück und lässt escCount auf 0, darum sind Kanal-
        // und Bootloader-Befehle in einer zweiten Sitzung nicht vergleichbar.
        // Diese Befehle prüfen den erhaltenen Zustand: die Trennung (0x30),
        // die gemerkte Betriebsart SILABS (0x3E, 0x3D, 0x38, 0x40) und den
        // Wechsel auf ATMEL (0x3F, 0x39).
        let session2 = [
            frame(0x30, 0, &[0]),
            frame(0x3E, 0, &[1, 2]),
            frame(0x3D, 0, &[4]),
            frame(0x38, 0, &[0]),
            frame(0x40, 0, &[1, 2]),
            frame(0x3F, 0, &[2]),
            frame(0x39, 0, &[8]),
            frame(0x31, 0, &[0]),
            frame(0x32, 0, &[0]),
            frame(0x33, 0, &[0]),
            frame(0x36, 0, &[0]),
        ]
        .concat();
        let input = [session1, session2].concat();
        let escs = vec![SimEsc::new(SILABS)];
        let mut b = Bench::new(START, escs.clone(), &input);
        let mut c = CEsc::new(Bench::new(START, escs, &input), with_simonk);
        let mut interface = Interface::default();
        interface.process(&mut b.host, &mut b.line, 1, with_simonk);
        c.run();
        interface.process(&mut b.host, &mut b.line, 1, with_simonk);
        c.run();
        b.assert_same(&c.bench);

        let answers = b.host.answers();
        assert_eq!(answers.len(), 17, "fünf plus elf Rahmen plus Verlassen");
        assert_eq!(answers[5].ack, 0, "Sitzung 2: getrennt geblieben");
        assert_eq!(
            answers[6].ack, 0x02,
            "Sitzung 2: Betriebsart SILABS gemerkt"
        );
        assert_eq!(answers[7].ack, 0x02, "Sitzung 2: EEPROM lesen bei SILABS");
        assert_eq!(answers[10].ack, 0, "Sitzung 2: Betriebsart wechseln");
        assert_eq!(answers[11].ack, 0x02, "Sitzung 2: Seitenlöschen bei ATMEL");
        assert_eq!(answers[16].cmd, 0x34, "Sitzung 2: verlassen");
    }
}

/// F-091: C behandelt cmd_DeviceWrite in unbekannter Betriebsart ohne
/// default-Zweig und meldet ACK_OK, obwohl kein Byte zum Regler ging.
/// Rust meldet ACK_I_INVALID_CMD (C-FIX); nur Rust prüft das.
#[test]
fn write_in_unknown_mode_reports_invalid_cmd() {
    for with_simonk in [false, true] {
        let input = frame(0x3B, 0x1000, &[1, 2, 3]);
        let mut b = Bench::new(START, vec![SimEsc::new(ARM)], &input);
        Interface::default().process(&mut b.host, &mut b.line, 1, with_simonk);
        let answers = b.host.answers();
        assert_eq!(
            answers.len(),
            2,
            "Schreibbefehl plus automatisches Verlassen"
        );
        assert_eq!(answers[0].ack, 0x02, "ACK_I_INVALID_CMD statt ACK_OK");
        assert!(
            b.line.escs[0].requests.is_empty(),
            "kein Byte zum Regler gegangen"
        );
    }
}

/// Eine zufällige Störung.
fn random_fault(rng: &mut Rng) -> Fault {
    match rng.next_u32() % 8 {
        0 => Fault::Silent,
        1 => Fault::Late(100 + rng.next_u32() % 5000),
        2 => Fault::BadChecksum,
        3 => Fault::Status([0xC0, 0xC1, 0xC2, 0x30][(rng.next_u32() as usize) % 4]),
        4 => Fault::Cut((rng.next_u32() % 10) as usize),
        5 => Fault::Extra((rng.next_u32() % 4) as usize),
        _ => Fault::None,
    }
}

/// Ein zufälliger, wohlgeformter Rahmen; gelegentlich mit falscher Prüfsumme.
/// cmd_InterfaceExit ist nicht dabei, damit alle 15 Befehle verarbeitet werden.
fn random_frame(rng: &mut Rng) -> Vec<u8> {
    const CMDS: [u8; 18] = [
        0x30, 0x31, 0x32, 0x33, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F,
        0x40, 0x41, 0x99,
    ];
    const LENS: [usize; 6] = [1, 2, 4, 16, 128, 256];
    let cmd = CMDS[(rng.next_u32() as usize) % CMDS.len()];
    let addr = (rng.next_u32() & 0xFFFF) as u16;
    let len = LENS[(rng.next_u32() as usize) % LENS.len()];
    let mut data = vec![0u8; len];
    rng.bytes(&mut data);
    let mut f = frame(cmd, addr, &data);
    if rng.next_u32().is_multiple_of(8) {
        let last = f.len() - 1;
        f[last] ^= 0xFF;
    }
    f
}

#[test]
fn random_sequences() {
    const KINDS: [Bootloader; 5] = [SILABS, ATMEL, ARM, SIMONK, MISSING];
    for seed in 0..100u32 {
        let mut rng = Rng::new(seed);
        let with_simonk = rng.next_u32() & 1 == 1;
        let mut escs = Vec::new();
        for index in 0..4usize {
            // Regler 0 verbindet beim ersten Befehl immer und bleibt störungsfrei,
            // darum ist die Betriebsart danach nie 0 und cmd_DeviceWrite bleibt
            // vergleichbar (F-091 ausgenommen).
            let kind = if index == 0 {
                let pool = if with_simonk {
                    &KINDS[..4]
                } else {
                    &KINDS[..3]
                };
                pool[(rng.next_u32() as usize) % pool.len()]
            } else {
                KINDS[(rng.next_u32() as usize) % KINDS.len()]
            };
            let mut esc = SimEsc::new(kind);
            if index != 0 {
                let count = (rng.next_u32() % 4) as usize;
                esc.faults = (0..count).map(|_| random_fault(&mut rng)).collect();
            }
            escs.push(esc);
        }
        let mut input = frame(0x37, 0, &[0]);
        for _ in 0..15 {
            input.extend(random_frame(&mut rng));
        }
        compare(escs, &input, with_simonk);
    }
}
