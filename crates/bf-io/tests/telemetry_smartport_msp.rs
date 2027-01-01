// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_io::telemetry::msp::{MspTunnel, Received, REPLY_SIZE};
use bf_io::telemetry::smartport::{write_frame, Payload};
use bf_io::telemetry::smartport_msp::{Slot, SmartPortMsp};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{apply, boot_telemetry, random_data, Pipe, PORT};

/// C: `mspPacket_t`, src/main/msp/msp.h:49
#[repr(C)]
#[derive(Clone, Copy)]
struct MspPacket {
    ptr: *mut u8,
    end: *mut u8,
    cmd: i16,
    result: i16,
    flags: u8,
    direction: u8,
}

/// Nur lesende Befehle, dazu unbekannte (7, 195).
const COMMANDS: &[u16] = &[1, 2, 3, 4, 5, 101, 105, 109, 116, 119, 7, 195];

/// Format einer Anfrage; die Versionsnummer steht im Statusbyte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    V1,
    Jumbo,
    V2,
}

impl Format {
    fn version(self) -> u8 {
        match self {
            Format::V1 | Format::Jumbo => 1,
            Format::V2 => 2,
        }
    }

    fn body(self, command: u16, flags: u8, payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        match self {
            Format::V1 => {
                assert!(payload.len() < 0xff);
                body.push(payload.len() as u8);
                body.push(command as u8);
            }
            Format::Jumbo => {
                body.push(0xff);
                body.push(command as u8);
                body.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            }
            Format::V2 => {
                body.push(flags);
                body.extend_from_slice(&command.to_le_bytes());
                body.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            }
        }
        body.extend_from_slice(payload);
        body
    }
}

/// Zerlegt eine Anfrage in Teilrahmen zu je 6 Bytes (5 hinter dem Statusbyte,
/// der letzte kürzer); der erste Rahmen trägt das Start-Flag. Der erste Rahmen
/// enthält immer den ganzen Kopf (V1: 2, Jumbo: 4, V2: 5 Bytes).
fn chunk_request(
    format: Format,
    command: u16,
    flags: u8,
    payload: &[u8],
    seq0: u8,
) -> Vec<Vec<u8>> {
    let body = format.body(command, flags, payload);
    let mut chunks = Vec::new();
    let mut at = 0;
    let mut seq = seq0;
    loop {
        let end = (at + 5).min(body.len());
        let start_bit = if chunks.is_empty() { 0x10 } else { 0 };
        let mut chunk = vec![start_bit | (seq & 0x0f) | (format.version() << 5)];
        chunk.extend_from_slice(&body[at..end]);
        chunks.push(chunk);
        seq = seq.wrapping_add(1);
        at = end;
        if at >= body.len() {
            break;
        }
    }
    chunks
}

/// Antwort in C: Befehl, Ergebnis und die Bytes im `responseBuffer`.
fn c_reply(fc: &Fc) -> (u16, i16, Vec<u8>) {
    let p: MspPacket = fc.read("responsePacket");
    let base = fc.addr("responseBuffer") as usize;
    let len = (p.end as usize).saturating_sub(base).min(REPLY_SIZE);
    let buf: [u8; REPLY_SIZE] = fc.read("responseBuffer");
    (p.cmd as u16, p.result, buf[..len].to_vec())
}

/// Stellt in C eine Antwort ein wie nach `processMspPacket`.
fn set_c_reply(fc: &Fc, command: u16, error: bool, payload: &[u8]) {
    assert!(payload.len() <= REPLY_SIZE);
    let mut buf = [0u8; REPLY_SIZE];
    buf[..payload.len()].copy_from_slice(payload);
    fc.write("responseBuffer", buf);
    let base = fc.addr("responseBuffer") as usize;
    let packet = MspPacket {
        ptr: base as *mut u8,
        end: (base + payload.len()) as *mut u8,
        cmd: command as i16,
        result: if error { -1 } else { 1 },
        flags: 0,
        direction: 0,
    };
    fc.write("responsePacket", packet);
    fc.write("msp_shared.c:headerSent", false);
}

/// Rahmen auf die Leitung: maskiert und mit Prüfsumme.
fn encode(payload: &Payload) -> Vec<u8> {
    let mut port = Pipe::default();
    write_frame(payload, 0, &mut port);
    port.tx
}

/// Eingang in C: `0x7E 0x0D`, dann der Rahmen und die Prüfsumme.
fn wire_input(payload: &Payload) -> Vec<u8> {
    let mut out = vec![0x7E, 0x0D];
    out.extend(encode(payload));
    out
}

/// Leitung entmasken: ohne Startbyte, mit Prüfsummenbyte am Ende.
fn decode_wire(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        i += 1;
        if b == 0x7D {
            let partner = bytes.get(i).copied().expect("Escape-Partner");
            out.push(partner ^ 0x20);
            i += 1;
        } else {
            out.push(b);
        }
    }
    out
}

/// Ein Teilrahmen (höchstens 6 Bytes) als `Payload` der Kennung `type_byte`,
/// der Rest mit 0 aufgefüllt.
fn payload_of(type_byte: u8, subframe: &[u8]) -> Payload {
    assert!(subframe.len() <= 6);
    let mut payload = [0u8; 7];
    payload[0] = type_byte;
    payload[1..1 + subframe.len()].copy_from_slice(subframe);
    payload
}

/// Die Schleife: Teilrahmen an C, dann an Rust; Antwort aus C übernehmen.
struct Harness {
    fc: Fc,
    rust: SmartPortMsp,
    tunnel: MspTunnel,
    time: u64,
}

impl Harness {
    fn new(fc: Fc) -> Self {
        Self {
            fc,
            rust: SmartPortMsp::new(),
            tunnel: MspTunnel::new(),
            time: 1_000_000,
        }
    }

    fn tick(&mut self) {
        self.time += 12_000;
        self.fc.set_time(self.time);
    }

    fn feed(&mut self, type_byte: u8, subframe: &[u8]) -> Received {
        let payload = payload_of(type_byte, subframe);
        self.tick();
        self.fc.serial_rx(PORT, &wire_input(&payload));
        self.fc.call("handleSmartPortTelemetry");
        assert!(
            self.fc.serial_tx(PORT).is_empty(),
            "Teilrahmen ohne Sendeerlaubnis: C sendet"
        );
        let received = self.rust.receive(&mut self.tunnel, Some(&payload));
        if received == Received::Request {
            let (cmd, result, reply) = c_reply(&self.fc);
            self.tunnel.set_reply(cmd, result < 0, &reply);
        }
        received
    }

    /// Sende-Slot: `0x7E 0x1B` an C, `slot()` in Rust, Entscheidungen
    /// vergleichen. Bei `Reply` müssen die von Rust gesetzten Bytes in C
    /// stehen; die Nullfüllung des letzten Rahmens in Rust darf in C
    /// beliebige Stapeldaten zeigen (C-FIX(F-124)).
    fn slot_step(&mut self) -> Slot {
        self.tick();
        self.fc.serial_rx(PORT, &[0x7E, 0x1B]);
        self.fc.call("handleSmartPortTelemetry");
        let c_bytes = self.fc.serial_tx(PORT);
        let slot = self.rust.slot(&mut self.tunnel);
        match slot {
            Slot::Reply(reply) => {
                assert!(!c_bytes.is_empty(), "C sendet keine Antwort");
                let decoded = decode_wire(&c_bytes);
                assert_eq!(decoded.first(), Some(&0x32), "{decoded:02x?}");
                for (i, &b) in reply.iter().enumerate().skip(1) {
                    if b != 0 {
                        assert_eq!(
                            decoded.get(i).copied(),
                            Some(b),
                            "Antwort-Byte {i}: Rust {reply:02x?}, C {decoded:02x?}"
                        );
                    }
                }
            }
            Slot::Sensor => {
                assert!(
                    c_bytes.is_empty() || c_bytes.first() == Some(&0x10),
                    "C sendet kein Sensorrahmen: {c_bytes:02x?}"
                );
            }
            Slot::Skip => {
                assert!(c_bytes.is_empty(), "C sendet trotz Sperre: {c_bytes:02x?}");
            }
        }
        slot
    }

    /// Antworten abholen, bis kein `Reply` mehr kommt.
    fn drain_reply(&mut self) -> Vec<Payload> {
        let mut replies = Vec::new();
        while let Slot::Reply(reply) = self.slot_step() {
            replies.push(reply);
        }
        replies
    }
}

fn boot_harness(seed: u32) -> (Harness, Rng) {
    let (fc, _) = boot_telemetry(4, |cfg| {
        cfg.get_mut::<bf_config::gen_pg::TelemetryConfig>()
            .disabledSensors = 0;
    });
    let mut rng = Rng::new(seed);
    apply(&fc, &random_data(&mut rng));
    (Harness::new(fc), rng)
}

#[test]
fn zufaellige_anfragen_match_c() {
    let (mut h, mut rng) = boot_harness(11);
    let mut requests = 0u32;
    for _ in 0..300 {
        let command = COMMANDS[(rng.next_u32() as usize) % COMMANDS.len()];
        let format = match rng.next_u32() % 3 {
            0 => Format::V1,
            1 => Format::Jumbo,
            _ => Format::V2,
        };
        let payload_len = (rng.next_u32() % 21) as usize;
        let payload: Vec<u8> = (0..payload_len).map(|i| (i * 37 + 11) as u8).collect();

        let seq0 = (rng.next_u32() % 16) as u8;
        let type_byte = if rng.next_u32() % 2 == 0 { 0x30 } else { 0x31 };
        let chunks = chunk_request(format, command, 0xA5, &payload, seq0);
        let mut last = Received::Nothing;
        let mut replies = Vec::new();
        for chunk in &chunks {
            last = h.feed(type_byte, chunk);
            // Sende-Slot zwischen den Teilrahmen
            match h.slot_step() {
                Slot::Reply(r) => {
                    assert_eq!(last, Received::Request, "Befehl {command}: Antwort zu früh");
                    replies.push(r);
                }
                Slot::Sensor => {
                    assert_ne!(last, Received::Request, "Befehl {command}: Antwort fehlt");
                }
                Slot::Skip => panic!("Befehl {command}: unerwartete Sperre"),
            }
        }
        assert_eq!(
            last,
            Received::Request,
            "Befehl {command}: Anfrage nicht komplett"
        );
        while let Slot::Reply(r) = h.slot_step() {
            replies.push(r);
        }
        assert!(!replies.is_empty(), "Befehl {command}: keine Antwort");
        requests += 1;
    }
    assert_eq!(requests, 300);
}

#[test]
fn fport_typ_wie_smartport_typ() {
    let (mut h, _) = boot_harness(12);
    // MSPv1, Befehl 1, ohne Nutzdaten, Typ 0x31
    let chunks = chunk_request(Format::V1, 1, 0, &[], 3);
    let mut last = Received::Nothing;
    for chunk in &chunks {
        last = h.feed(0x31, chunk);
    }
    assert_eq!(last, Received::Request);
    let replies = h.drain_reply();
    assert!(!replies.is_empty());
    assert!(replies.iter().all(|r| r[0] == 0x32));
}

#[test]
fn fremde_typen_ohne_wirkung() {
    let (mut h, _) = boot_harness(13);
    assert_eq!(h.feed(0x10, &[1, 2, 3, 4, 5, 6]), Received::Nothing);
    assert_eq!(h.feed(0x32, &[1, 2, 3, 4, 5, 6]), Received::Nothing);
    assert_eq!(h.slot_step(), Slot::Sensor);
}

#[test]
fn verlorener_teil_und_neue_anfrage() {
    let (mut h, _) = boot_harness(14);
    let chunks = chunk_request(Format::V2, 101, 0, &[9u8; 20], 4);
    assert_eq!(h.feed(0x30, &chunks[0]), Received::Nothing);
    let mut wrong = chunks[1].clone();
    wrong[0] = (wrong[0] & !0x0f) | (wrong[0].wrapping_add(2) & 0x0f);
    assert_eq!(h.feed(0x30, &wrong), Received::Nothing);
    for chunk in &chunks[1..] {
        assert_eq!(h.feed(0x30, chunk), Received::Nothing);
    }
    assert_eq!(h.slot_step(), Slot::Sensor);

    // Nur der Start, dann ersetzt eine neue Anfrage den Rest
    let chunks = chunk_request(Format::V2, 2, 0, &[7u8; 30], 0);
    assert_eq!(h.feed(0x30, &chunks[0]), Received::Nothing);
    let chunks = chunk_request(Format::V2, 101, 0, &[], 0);
    let mut last = Received::Nothing;
    for chunk in &chunks {
        last = h.feed(0x30, chunk);
    }
    assert_eq!(last, Received::Request);
    assert!(!h.drain_reply().is_empty());
}

#[test]
fn unvollstaendiger_rahmen_bricht_laufende_antwort_ab() {
    let (mut h, _) = boot_harness(15);
    // Befehl 109 (MSP_RC): Antwort länger als ein Teilrahmen
    let chunks = chunk_request(Format::V2, 109, 0, &[], 0);
    let mut last = Received::Nothing;
    for chunk in &chunks {
        last = h.feed(0x30, chunk);
    }
    assert_eq!(last, Received::Request);
    let first = h.slot_step();
    assert!(
        matches!(first, Slot::Reply(_)),
        "keine erste Antwort: {first:?}"
    );

    // Unvollständiger Startrahmen mitten in der Antwort: bricht sie ab (C-COMPAT)
    assert_eq!(
        h.feed(0x30, &[0x10 | (2 << 5), 0, 1, 0, 10, 0]),
        Received::Nothing
    );
    assert_eq!(h.slot_step(), Slot::Sensor);
}

#[test]
fn version_drei_fehlerantwort() {
    let (mut h, _) = boot_harness(16);
    assert_eq!(h.feed(0x30, &[0x10 | (3 << 5), 0x00]), Received::Error);
    // Erster Teilrahmen: Kopf zu 6 Bytes, Folge-Flag offen
    let first = h.slot_step();
    assert!(matches!(first, Slot::Reply(_)));
    // Zweiter Teilrahmen: Kopf und ein Fehlerbyte, Rest Nullfüllung
    let second = h.slot_step();
    assert_eq!(
        second,
        Slot::Reply([0x32, 1 | (3 << 5), 0, 0, 0, 0, 0]),
        "Fehlerantwort nicht nullgefüllt"
    );
    assert_eq!(h.slot_step(), Slot::Sensor);
}

#[test]
fn eeprom_write_sperrt_fuenf_schleifen() {
    let (mut h, _) = boot_harness(17);
    // Version 2 auf beiden Seiten einstellen (aufgefüllt eine Anfrage für 0)
    assert_eq!(h.feed(0x30, &[0x10 | (2 << 5), 0x00]), Received::Request);

    // In C die Sperre und eine Antwort von Hand setzen, statt den Befehl zu senden
    let reply_payload = [1u8, 2, 3, 4];
    h.fc.write("smartport.c:skipRequests", 5u8);
    h.fc.write("smartport.c:smartPortMspReplyPending", true);
    set_c_reply(&h.fc, 250, false, &reply_payload);

    // In Rust die Anfrage 250 geben: `skips_requests` setzt die Sperre
    let payload = payload_of(0x30, &[0x10 | (2 << 5), 0, 250, 0, 0, 0]);
    assert_eq!(
        h.rust.receive(&mut h.tunnel, Some(&payload)),
        Received::Request
    );
    h.tunnel.set_reply(250, false, &reply_payload);

    let mut skips = 0u32;
    loop {
        h.tick();
        h.fc.serial_rx(PORT, &[0x7E, 0x1B]);
        h.fc.call("handleSmartPortTelemetry");
        let c_bytes = h.fc.serial_tx(PORT);
        // Rust zählt in der Schleife über `receive` herunter, C im Handler
        let _ = h.rust.receive(&mut h.tunnel, None);
        let slot = h.rust.slot(&mut h.tunnel);
        match slot {
            Slot::Skip => {
                skips += 1;
                assert!(c_bytes.is_empty(), "C sendet trotz Sperre: {c_bytes:02x?}");
            }
            Slot::Reply(reply) => {
                assert!(!c_bytes.is_empty());
                let decoded = decode_wire(&c_bytes);
                assert_eq!(decoded.first(), Some(&0x32));
                for (i, &b) in reply.iter().enumerate().skip(1) {
                    if b != 0 {
                        assert_eq!(decoded.get(i).copied(), Some(b));
                    }
                }
                break;
            }
            Slot::Sensor => panic!("Sensor statt Antwort nach Sperre"),
        }
    }
    // 5 gesetzt, 5 Schleifen heruntergezählt: 4 Slots gesperrt, dann Antwort
    assert_eq!(skips, 4, "Sperr-Schleifen weichen ab");
    assert_eq!(
        h.fc.read::<u8>("smartport.c:skipRequests"),
        0,
        "C-Sperre nicht heruntergezählt"
    );
    // Rest der Antwort abholen
    let mut rest = Vec::new();
    while let Slot::Reply(r) = h.slot_step() {
        rest.push(r);
    }
    assert_eq!(rest.len(), 1, "Rest der Antwort fehlt: {rest:02x?}");
    assert_eq!(
        rest[0].get(6),
        Some(&0),
        "letzter Teilrahmen nicht nullgefüllt"
    );
}
