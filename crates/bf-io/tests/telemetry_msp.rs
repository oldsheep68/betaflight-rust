// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_io::telemetry::msp::{
    crsf_frame, skips_requests, CrsfQueue, MspTunnel, Received, CHUNK_MAX, REPLY_SIZE, REQUEST_SIZE,
};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{assert_bytes, boot_telemetry, take_rx_telemetry};
use std::cell::RefCell;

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

/// C: `mspBuffer_t`, src/main/telemetry/crsf.c:107
#[repr(C)]
#[derive(Clone, Copy)]
struct MspRxBuffer {
    bytes: [u8; 96],
    len: i32,
}

/// C: `TELEMETRY_MSP_RES_ERROR`, src/main/telemetry/msp_shared.c:76
const C_RES_ERROR: i16 = -10;

/// Befehle, die C gefahrlos ausführt (nur lesend), dazu unbekannte (100, 7, 195).
const COMMANDS: &[u16] = &[1, 2, 3, 4, 5, 100, 101, 105, 109, 112, 116, 119, 7, 195];

/// Teilrahmengrössen für die Antworten.
const MAXS: &[u8] = &[6, 8, 14, 58];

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

    /// Bytes hinter dem Statusbyte: Kopf und Nutzdaten. C: Indizes in msp_shared.c:103-121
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

    /// Kopfgrösse hinter dem Statusbyte
    fn header(self) -> usize {
        match self {
            Format::V1 => 2,
            Format::Jumbo => 4,
            Format::V2 => 5,
        }
    }
}

/// Zerlegt eine Anfrage in Teilrahmen mit höchstens `size` Bytes hinter dem Statusbyte.
/// Der erste Rahmen trägt das Start-Flag, die Nummer läuft je Rahmen weiter.
fn chunk_request(
    format: Format,
    command: u16,
    flags: u8,
    payload: &[u8],
    seq0: u8,
    size: usize,
) -> Vec<Vec<u8>> {
    let body = format.body(command, flags, payload);
    let mut chunks = Vec::new();
    let mut at = 0;
    let mut seq = seq0;
    loop {
        let end = (at + size.max(1)).min(body.len());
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

/// Prüft, dass `initSharedMsp` beim Start gelaufen ist (C: telemetry.c:201).
fn check_init(fc: &Fc) {
    // SAFETY: Signatur aus telemetry/msp_shared.h, `mspDescriptor_t` ist `int`.
    let descriptor = unsafe { fc.func::<extern "C" fn() -> i32>("getMspTelemetryDescriptor")() };
    assert_ne!(descriptor, -1, "initSharedMsp lief nicht beim Start");
}

/// `handleMspFrame` in C. `skips` ist NULL wie bei CRSF oder ein Zeiger auf ein Byte.
fn c_handle(fc: &Fc, frame: &[u8], skips: *mut u8) -> bool {
    assert!(frame.len() <= u8::MAX as usize);
    // SAFETY: Signatur aus telemetry/msp_shared.h; der Rahmen bleibt während des Aufrufs gültig.
    unsafe {
        fc.func::<extern "C" fn(*mut u8, u8, *mut u8) -> bool>("handleMspFrame")(
            frame.as_ptr() as *mut u8,
            frame.len() as u8,
            skips,
        )
    }
}

/// Zusammengesetzte Anfrage in C: Befehl, Flags und die Bytes im `requestBuffer`.
/// Das Ende zeigt hinter die zusammengesetzten Bytes; der Leser `ptr` ist beim
/// Ausführen des Befehls in C bereits weiter gerückt.
fn c_request(fc: &Fc) -> (u16, u8, Vec<u8>) {
    let p: MspPacket = fc.read("requestPacket");
    let base = fc.addr("requestBuffer") as usize;
    let len = (p.end as usize).saturating_sub(base).min(REQUEST_SIZE);
    let buf: [u8; REQUEST_SIZE] = fc.read("requestBuffer");
    (p.cmd as u16, p.flags, buf[..len].to_vec())
}

/// Antwort in C: Befehl, Ergebnis und die Bytes im `responseBuffer`.
/// Das Ende zeigt hinter die Antwort, auch während des Sendens rückt nur `ptr` vor.
fn c_reply(fc: &Fc) -> (u16, i16, Vec<u8>) {
    let p: MspPacket = fc.read("responsePacket");
    let base = fc.addr("responseBuffer") as usize;
    let len = (p.end as usize).saturating_sub(base).min(REPLY_SIZE);
    let buf: [u8; REPLY_SIZE] = fc.read("responseBuffer");
    (p.cmd as u16, p.result, buf[..len].to_vec())
}

thread_local! {
    static C_CHUNKS: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

extern "C" fn collect_chunk(payload: *mut u8, size: u8) {
    // SAFETY: `payload` zeigt auf das Feld in `sendMspReply` und ist während des Aufrufs gültig.
    let chunk = unsafe { std::slice::from_raw_parts(payload, usize::from(size)) };
    C_CHUNKS.with(|c| c.borrow_mut().extend_from_slice(chunk));
}

/// Ein Teilrahmen der Antwort in C über `sendMspReply`; der Rückruf sammelt die Bytes.
fn c_send(fc: &Fc, max: u8) -> (Vec<u8>, bool) {
    C_CHUNKS.with(|c| c.borrow_mut().clear());
    // SAFETY: Signatur aus telemetry/msp_shared.h; `collect_chunk` entspricht `mspResponseFnPtr`.
    let more = unsafe {
        fc.func::<extern "C" fn(u8, extern "C" fn(*mut u8, u8)) -> bool>("sendMspReply")(
            max,
            collect_chunk,
        )
    };
    let chunk = C_CHUNKS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    (chunk, more)
}

/// Sendet die Antwort auf beiden Seiten mit `max` und vergleicht jeden Teilrahmen.
fn compare_reply(fc: &Fc, tunnel: &mut MspTunnel, max: u8, what: &str) {
    let mut out = [0u8; CHUNK_MAX];
    for round in 0..1200 {
        let (c_chunk, c_more) = c_send(fc, max);
        let (n, r_more) = tunnel.send(max, &mut out);
        assert_eq!(
            r_more, c_more,
            "{what}: Runde {round}, Folge-Flag weicht ab"
        );
        assert_bytes(&out[..n], &c_chunk, &format!("{what}: Runde {round}"));
        if !c_more {
            return;
        }
    }
    panic!("{what}: die Antwort hört nicht auf");
}

/// Reicht einen Teilrahmen an beide Seiten und vergleicht den Ausgang; bei einer
/// abgeschlossenen Anfrage auch den Aufbau und übernimmt die Antwort aus C.
fn feed(fc: &Fc, tunnel: &mut MspTunnel, frame: &[u8], what: &str) -> Received {
    let c_ret = c_handle(fc, frame, std::ptr::null_mut());
    let r_ret = tunnel.receive(frame);
    // C liefert true bei abgeschlossener Anfrage und bei Fehlerantwort;
    // nur `sendMspErrorResponse` setzt das Ergebnis auf -10.
    let c_kind = if !c_ret {
        Received::Nothing
    } else {
        let p: MspPacket = fc.read("responsePacket");
        if p.result == C_RES_ERROR {
            Received::Error
        } else {
            Received::Request
        }
    };
    assert_eq!(r_ret, c_kind, "{what}: Ausgang weicht ab");
    if r_ret == Received::Request {
        let (c_cmd, c_flags, c_payload) = c_request(fc);
        let req = tunnel.request();
        assert_eq!(req.command, c_cmd, "{what}: Befehl weicht ab");
        assert_eq!(req.flags, c_flags, "{what}: Flags weichen ab");
        assert_bytes(req.payload, &c_payload, &format!("{what}: Anfrage"));
        let (cmd, result, payload) = c_reply(fc);
        tunnel.set_reply(cmd, result < 0, &payload);
    }
    r_ret
}

/// Stellt die MSP-Version auf beiden Seiten ein; der verworfene Rahmen ändert nur
/// `lastRequestVersion` (C: msp_shared.c:127).
fn set_version(fc: &Fc, tunnel: &mut MspTunnel, version: u8) {
    assert!(version <= 2);
    // Startrahmen, zu kurz für jedes Format
    let frame = [0x10 | (version << 5), 0x00];
    let outcome = feed(fc, tunnel, &frame, "Versionsrahmen");
    assert_eq!(outcome, Received::Nothing);
}

/// Stellt in C eine Antwort ein wie nach `processMspPacket`: Leser über den `responseBuffer`.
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

/// Stellt eine Antwort auf beiden Seiten ein und vergleicht ihre Zerlegung.
fn compare_synthetic_reply(
    fc: &Fc,
    tunnel: &mut MspTunnel,
    command: u16,
    error: bool,
    payload: &[u8],
    max: u8,
    what: &str,
) {
    set_c_reply(fc, command, error, payload);
    tunnel.set_reply(command, error, payload);
    compare_reply(fc, tunnel, max, what);
}

#[test]
fn anfragen_und_antworten_match_c() {
    assert_eq!(std::mem::size_of::<MspPacket>(), 24);
    assert_eq!(std::mem::size_of::<MspRxBuffer>(), 100);
    let (fc, _) = boot_telemetry(3, |_| {});
    check_init(&fc);
    let mut tunnel = MspTunnel::new();
    let mut n = 0;
    for &command in COMMANDS {
        for format in [Format::V1, Format::Jumbo, Format::V2] {
            for payload_len in [0usize, 1, 191, 192, 193] {
                for size in [5usize, 7, 57] {
                    let payload: Vec<u8> = (0..payload_len).map(|i| (i * 37 + 11) as u8).collect();
                    let chunks = chunk_request(format, command, 0xA5, &payload, 3, size);
                    let what = format!(
                        "Befehl {command}, {format:?}, {payload_len} Bytes, Teile zu {size}"
                    );
                    let mut first = Received::Nothing;
                    let mut last = Received::Nothing;
                    for (i, chunk) in chunks.iter().enumerate() {
                        let outcome = feed(&fc, &mut tunnel, chunk, &format!("{what}, Teil {i}"));
                        if i == 0 {
                            first = outcome;
                        }
                        last = outcome;
                    }
                    if payload_len > REQUEST_SIZE {
                        // zu gross: Fehlerantwort mit dem Befehl aus dem Rahmen und Byte 3
                        assert_eq!(first, Received::Error, "{what}: keine Fehlerantwort");
                        assert_eq!(last, Received::Nothing, "{what}: nach der Fehlerantwort");
                    } else {
                        assert_eq!(last, Received::Request, "{what}: Anfrage nicht komplett");
                    }
                    compare_reply(&fc, &mut tunnel, MAXS[n % MAXS.len()], &what);
                    n += 1;
                }
            }
        }
    }
    assert_eq!(n, 630);
}

#[test]
fn version_null_und_grosse_befehle_match_c() {
    let (fc, _) = boot_telemetry(3, |_| {});
    check_init(&fc);
    let mut tunnel = MspTunnel::new();
    // Version 0 liest C wie MSPv2
    let payload = [1u8, 2, 3, 4, 5];
    let mut chunks = chunk_request(Format::V2, 0x1234, 0x5A, &payload, 0, 7);
    for chunk in &mut chunks {
        chunk[0] &= !0x60; // Versionsbits auf 0
    }
    let mut last = Received::Nothing;
    for (i, chunk) in chunks.iter().enumerate() {
        last = feed(&fc, &mut tunnel, chunk, &format!("Version 0, Teil {i}"));
    }
    assert_eq!(last, Received::Request);
    compare_reply(&fc, &mut tunnel, 14, "Version 0");
    // grosser Befehl, den nur MSPv2 trägt (unbekannt, also Fehlerbit in der Antwort)
    let chunks = chunk_request(Format::V2, 0xF000, 0, &[], 0, 57);
    let mut last = Received::Nothing;
    for (i, chunk) in chunks.iter().enumerate() {
        last = feed(&fc, &mut tunnel, chunk, &format!("Befehl 0xF000, Teil {i}"));
    }
    assert_eq!(last, Received::Request);
    compare_reply(&fc, &mut tunnel, 58, "Befehl 0xF000");
}

#[test]
fn fehlerfaelle_match_c() {
    let (fc, _) = boot_telemetry(3, |_| {});
    check_init(&fc);
    let mut tunnel = MspTunnel::new();

    // Rahmen unter der Mindestlänge von 2 Bytes
    for frame in [&[][..], &[0x10][..]] {
        assert_eq!(feed(&fc, &mut tunnel, frame, "zu kurz"), Received::Nothing);
    }
    // zu kurze Startrahmen je Format
    assert_eq!(
        feed(&fc, &mut tunnel, &[0x10 | (1 << 5), 0x05], "V1 zu kurz"),
        Received::Nothing
    );
    assert_eq!(
        feed(
            &fc,
            &mut tunnel,
            &[0x10 | (1 << 5), 0xff, 0x01, 0x00],
            "Jumbo zu kurz"
        ),
        Received::Nothing
    );
    assert_eq!(
        feed(
            &fc,
            &mut tunnel,
            &[0x10 | (2 << 5), 0, 0, 0, 0],
            "V2 zu kurz"
        ),
        Received::Nothing
    );
    // Folgerahmen ohne Start
    assert_eq!(
        feed(&fc, &mut tunnel, &[0x00, 0x00], "Teil ohne Start"),
        Received::Nothing
    );
    // Version 3: Fehlerantwort mit Befehl 0 und Byte 0
    assert_eq!(
        feed(&fc, &mut tunnel, &[0x10 | (3 << 5), 0x00], "Version 3"),
        Received::Error
    );
    compare_reply(&fc, &mut tunnel, 58, "Version 3");

    // falscher Folgerahmen: die Anfrage bricht ab, der Rest wird verworfen
    let chunks = chunk_request(Format::V2, 1, 0, &[9u8; 20], 4, 5);
    assert_eq!(
        feed(&fc, &mut tunnel, &chunks[0], "Start"),
        Received::Nothing
    );
    let mut wrong = chunks[1].clone();
    wrong[0] = (wrong[0] & !0x0f) | (wrong[0].wrapping_add(2) & 0x0f);
    assert_eq!(
        feed(&fc, &mut tunnel, &wrong, "falsche Nummer"),
        Received::Nothing
    );
    for (i, chunk) in chunks[1..].iter().enumerate() {
        assert_eq!(
            feed(&fc, &mut tunnel, chunk, &format!("Rest {i}")),
            Received::Nothing
        );
    }
    // fehlender Teil: nur der Start, dann ersetzt eine neue Anfrage den Rest
    let chunks = chunk_request(Format::V2, 2, 0, &[7u8; 30], 0, 5);
    assert_eq!(
        feed(&fc, &mut tunnel, &chunks[0], "nur Start"),
        Received::Nothing
    );

    // danach muss der Zustand stimmen: eine ganze Anfrage mit Antwort
    let chunks = chunk_request(Format::V2, 101, 0, &[], 0, 57);
    let mut last = Received::Nothing;
    for (i, chunk) in chunks.iter().enumerate() {
        last = feed(&fc, &mut tunnel, chunk, &format!("Danach, Teil {i}"));
    }
    assert_eq!(last, Received::Request);
    compare_reply(&fc, &mut tunnel, 8, "Danach");
}

#[test]
fn antwort_zerlegung_match_c() {
    let (fc, _) = boot_telemetry(3, |_| {});
    check_init(&fc);
    let mut tunnel = MspTunnel::new();
    let mut out = [0u8; CHUNK_MAX];

    for &version in &[2u8, 1, 0] {
        set_version(&fc, &mut tunnel, version);
        for &max in MAXS {
            // Längen, die genau in einen Rahmen passen und solche, die es nicht tun
            for &len in &[
                0usize, 1, 2, 5, 8, 52, 53, 109, 200, 254, 255, 300, 511, 512,
            ] {
                let payload: Vec<u8> = (0..len).map(|i| (i * 13 + 7) as u8).collect();
                let what = format!("Version {version}, max {max}, {len} Bytes");
                compare_synthetic_reply(&fc, &mut tunnel, 0x1234, false, &payload, max, &what);
            }
            // Fehlerbit und ein Befehl, den MSPv1 auf ein Byte kürzt
            let payload = [0xAAu8; 40];
            compare_synthetic_reply(
                &fc,
                &mut tunnel,
                0xF000,
                true,
                &payload,
                max,
                &format!("Version {version}, max {max}, Fehler"),
            );
        }
    }

    // max reicht nicht für den Kopf: C schriebe über das Feld hinaus, hier kommt (0, false)
    set_version(&fc, &mut tunnel, 2);
    tunnel.set_reply(1, false, &[1, 2, 3]);
    assert_eq!(tunnel.send(5, &mut out), (0, false));
    assert_eq!(tunnel.send(0, &mut out), (0, false));
    set_version(&fc, &mut tunnel, 1);
    tunnel.set_reply(1, false, &[1, 2, 3]);
    assert_eq!(tunnel.send(2, &mut out), (0, false));
    tunnel.set_reply(1, false, &[0u8; 300]);
    assert_eq!(tunnel.send(4, &mut out), (0, false)); // Jumbo-Kopf braucht 5
                                                      // der Zustand ist unverändert, die Antwort geht danach normal heraus
    set_c_reply(&fc, 1, false, &[0u8; 300]);
    compare_reply(&fc, &mut tunnel, 58, "nach zu kleinem max");

    // eine neue Antwort während des Sendens beginnt wieder mit dem Startrahmen
    set_version(&fc, &mut tunnel, 2);
    let payload = [0x55u8; 200];
    set_c_reply(&fc, 3, false, &payload);
    tunnel.set_reply(3, false, &payload);
    let (c_chunk, c_more) = c_send(&fc, 14);
    let (n, r_more) = tunnel.send(14, &mut out);
    assert!(c_more && r_more);
    assert_bytes(&out[..n], &c_chunk, "Mitten im Senden");
    // eine neue Anfrage dazwischen ersetzt die laufende Antwort
    let chunks = chunk_request(Format::V2, 1, 0, &[], 0, 57);
    let mut last = Received::Nothing;
    for (i, chunk) in chunks.iter().enumerate() {
        last = feed(&fc, &mut tunnel, chunk, &format!("Dazwischen, Teil {i}"));
    }
    assert_eq!(last, Received::Request);
    compare_reply(&fc, &mut tunnel, 14, "Dazwischen");

    // ein verworfener Rahmen wechselt die Version der laufenden Antwort
    set_version(&fc, &mut tunnel, 2);
    let payload = [0x66u8; 100];
    set_c_reply(&fc, 4, false, &payload);
    tunnel.set_reply(4, false, &payload);
    let (c_chunk, c_more) = c_send(&fc, 58);
    let (n, r_more) = tunnel.send(58, &mut out);
    assert!(c_more && r_more);
    assert_bytes(&out[..n], &c_chunk, "Vor dem Versionswechsel");
    set_version(&fc, &mut tunnel, 1); // verwirft den Rahmen, ändert aber die Version
    compare_reply(&fc, &mut tunnel, 58, "Nach dem Versionswechsel");
    // die nächste Antwort nutzt das V1-Format
    let payload = [0x77u8; 300];
    compare_synthetic_reply(
        &fc,
        &mut tunnel,
        5,
        false,
        &payload,
        58,
        "V1-Antwort danach",
    );
}

#[test]
fn eeprom_write_skips_match_c() {
    let (fc, _) = boot_telemetry(3, |_| {});
    check_init(&fc);
    let mut tunnel = MspTunnel::new();
    assert!(skips_requests(250));
    assert!(!skips_requests(249));
    assert!(!skips_requests(0));
    assert!(!skips_requests(0xFA00));

    // C: abgeschlossene Anfrage auf MSP_EEPROM_WRITE mit Zeiger auf skipsBeforeResponse
    let mut skips = 0u8;
    let chunks = chunk_request(Format::V2, 250, 0, &[], 0, 57);
    let mut last = Received::Nothing;
    for (i, chunk) in chunks.iter().enumerate() {
        let c_ret = c_handle(&fc, chunk, &mut skips);
        let r_ret = tunnel.receive(chunk);
        let c_kind = if !c_ret {
            Received::Nothing
        } else {
            let p: MspPacket = fc.read("responsePacket");
            if p.result == C_RES_ERROR {
                Received::Error
            } else {
                Received::Request
            }
        };
        assert_eq!(r_ret, c_kind, "EEPROM_WRITE, Teil {i}");
        last = r_ret;
    }
    assert_eq!(last, Received::Request);
    assert_eq!(skips, 5, "C setzt fünf auszulassende Anfragen");
    let (cmd, result, payload) = c_reply(&fc);
    tunnel.set_reply(cmd, result < 0, &payload);
    compare_reply(&fc, &mut tunnel, 58, "EEPROM_WRITE");
}

#[test]
fn zufaellige_teilrahmen_match_c() {
    let (fc, _) = boot_telemetry(3, |_| {});
    check_init(&fc);
    let mut tunnel = MspTunnel::new();
    let mut rng = Rng::new(1);
    let mut fed = 0;
    let mut completed = 0;
    while fed < 20_000 {
        let command = COMMANDS[rng.next_u32() as usize % COMMANDS.len()];
        let format = [Format::V1, Format::Jumbo, Format::V2][rng.next_u32() as usize % 3];
        let payload_len = rng.next_u32() as usize % 200;
        let mut payload = vec![0u8; payload_len];
        rng.bytes(&mut payload);
        let flags = rng.next_u32() as u8;
        let size = [5usize, 7, 57][rng.next_u32() as usize % 3];
        let seq0 = rng.next_u32() as u8;
        let chunks = chunk_request(format, command, flags, &payload, seq0, size);
        for (i, chunk) in chunks.iter().enumerate() {
            if fed >= 20_000 {
                break;
            }
            let mut chunk = chunk.clone();
            // die Hälfte der Teilrahmen ist gestört
            let drop =
                rng.next_u32().is_multiple_of(2) && !corrupt(&mut rng, format, i == 0, &mut chunk);
            let what = format!(
                "Rahmen {fed}, Befehl {command}, {format:?}, {payload_len} Bytes, Teil {i}"
            );
            if drop {
                // ganz weggelassen: auf beiden Seiten fehlt der Teil
                fed += 1;
                continue;
            }
            let outcome = feed(&fc, &mut tunnel, &chunk, &what);
            if outcome != Received::Nothing {
                completed += 1;
                let max = MAXS[rng.next_u32() as usize % MAXS.len()];
                compare_reply(&fc, &mut tunnel, max, &what);
            }
            fed += 1;
        }
    }
    assert!(
        completed > 50,
        "zu wenige abgeschlossene Anfragen: {completed}"
    );

    // danach stimmt der Zustand: eine ganze Anfrage mit Antwort vergleichen
    let chunks = chunk_request(Format::V2, 116, 0, &[], 0, 57);
    let mut last = Received::Nothing;
    for (i, chunk) in chunks.iter().enumerate() {
        last = feed(&fc, &mut tunnel, chunk, &format!("Danach, Teil {i}"));
    }
    assert_eq!(last, Received::Request);
    compare_reply(&fc, &mut tunnel, 58, "Danach");
}

/// Stört einen Teilrahmen, ohne eine abschliessbare Anfrage mit fremdem Befehl zu
/// erzeugen: falsche Nummer, abgeschnitten, Version 3, Start-Flag weg oder ein
/// Nutzdatenbyte gekippt. `false`: der Rahmen wird ganz weggelassen.
fn corrupt(rng: &mut Rng, format: Format, first: bool, chunk: &mut Vec<u8>) -> bool {
    match rng.next_u32() % 7 {
        0 => {
            // falsche laufende Nummer
            let seq = chunk[0] & 0x0f;
            let delta = 1 + (rng.next_u32() % 3) as u8;
            chunk[0] = (chunk[0] & !0x0f) | (seq.wrapping_add(delta) & 0x0f);
            true
        }
        1 => {
            // abgeschnitten
            let len = rng.next_u32() as usize % (chunk.len() + 1);
            chunk.truncate(len);
            true
        }
        2 => {
            // Version 3: Fehlerantwort, die Anfrage bleibt wie in C offen
            chunk[0] = (chunk[0] & !0x60) | (3 << 5);
            true
        }
        3 if first => {
            // Start-Flag weg: der Rahmen gilt als Folgerahmen oder wird verworfen
            chunk[0] &= !0x10;
            true
        }
        6 => false, // ganz weglassen
        _ => {
            // ein Nutzdatenbyte hinter dem Kopf kippen, Befehl und Länge bleiben
            let header = if first { 1 + format.header() } else { 1 };
            if chunk.len() > header {
                let at = header + rng.next_u32() as usize % (chunk.len() - header);
                chunk[at] ^= 1 << (rng.next_u32() % 8);
            }
            true
        }
    }
}

/// Teilrahmen im C-Puffer der Reihe nach, wie die Schleife in `handleCrsfMspFrameBuffer`
/// (crsf.c:199), ohne `handleMspFrame` aufzurufen.
fn c_queue_frames(fc: &Fc) -> (Vec<Vec<u8>>, usize) {
    let buf: MspRxBuffer = fc.read("crsf.c:mspRxBuffer");
    let len = buf.len.max(0) as usize;
    let mut frames = Vec::new();
    let mut pos = 0;
    while pos < len {
        let frame_len = buf.bytes[pos] as usize;
        let start = pos + 1;
        let end = (start + frame_len).min(len);
        frames.push(buf.bytes[start..end].to_vec());
        pos = start + frame_len;
    }
    (frames, len)
}

/// Vergleicht den Inhalt der Warteschlange mit dem C-Puffer und leert beide.
fn compare_queue(fc: &Fc, queue: &mut CrsfQueue, what: &str) {
    let (c_frames, c_len) = c_queue_frames(fc);
    fc.call("initCrsfMspBuffer");
    let mut r_frames: Vec<Vec<u8>> = Vec::new();
    queue.drain(&mut |f| r_frames.push(f.to_vec()));
    assert_eq!(r_frames, c_frames, "{what}: Rahmenfolge weicht ab");
    assert!(queue.is_empty(), "{what}: nicht leer nach drain");
    let after: MspRxBuffer = fc.read("crsf.c:mspRxBuffer");
    assert_eq!(after.len, 0, "{what}: C-Puffer nicht geleert");
    // Belegung: je Rahmen ein Längenbyte plus die Bytes
    let used: usize = c_frames.iter().map(|f| 1 + f.len()).sum();
    assert_eq!(used, c_len, "{what}: Belegung weicht ab");
}

#[test]
fn crsf_warteschlange_match_c() {
    let (fc, _) = boot_telemetry(3, |_| {});
    let mut queue = CrsfQueue::new();
    let mut rng = Rng::new(2);
    assert!(queue.is_empty());
    for n in 0..500 {
        let len = rng.next_u32() as usize % 100;
        let mut frame = vec![0u8; len];
        rng.bytes(&mut frame);
        // SAFETY: Signatur aus telemetry/crsf.h; der Rahmen bleibt während des Aufrufs gültig.
        let c_ok = unsafe {
            fc.func::<extern "C" fn(*mut u8, i32) -> bool>("bufferCrsfMspFrame")(
                frame.as_ptr() as *mut u8,
                frame.len() as i32,
            )
        };
        let r_ok = queue.push(&frame);
        assert_eq!(r_ok, c_ok, "push {n} mit {len} Bytes");
        if rng.next_u32().is_multiple_of(4) {
            compare_queue(&fc, &mut queue, &format!("Runde {n}"));
        }
    }
    compare_queue(&fc, &mut queue, "Ende");

    // Grenzen: 95 Bytes passen in den leeren Puffer, 96 werden abgelehnt
    let frame = [0x5Au8; 95];
    // SAFETY: wie oben.
    let c_ok = unsafe {
        fc.func::<extern "C" fn(*mut u8, i32) -> bool>("bufferCrsfMspFrame")(
            frame.as_ptr() as *mut u8,
            frame.len() as i32,
        )
    };
    assert!(c_ok && queue.push(&frame), "95 Bytes müssen passen");
    let byte = [0xA5u8; 1];
    // SAFETY: wie oben.
    let c_ok = unsafe {
        fc.func::<extern "C" fn(*mut u8, i32) -> bool>("bufferCrsfMspFrame")(
            byte.as_ptr() as *mut u8,
            1,
        )
    };
    assert!(!c_ok && !queue.push(&byte), "der Puffer ist voll");
    compare_queue(&fc, &mut queue, "Grenze");
}

#[test]
fn crsf_rahmen_match_c() {
    let (fc, _) = boot_telemetry(3, |_| {});
    let mut rng = Rng::new(3);
    for n in 0..200 {
        let origin = rng.next_u32() as u8;
        let len = rng.next_u32() as usize % 59;
        let mut payload = vec![0u8; len];
        rng.bytes(&mut payload);
        fc.write("crsf.c:mspRequestOriginID", origin);
        // SAFETY: Signatur aus telemetry/crsf.c:991; die Nutzdaten bleiben während des
        // Aufrufs gültig, das Ergebnis landet im Telemetriepuffer von rx/crsf.c.
        unsafe {
            fc.func::<extern "C" fn(*mut u8, u8)>("crsf.c:crsfSendMspResponse")(
                payload.as_ptr() as *mut u8,
                payload.len() as u8,
            )
        };
        let c_frame = take_rx_telemetry(&fc, "crsf.c");
        let mut out = [0u8; CHUNK_MAX];
        let written = crsf_frame(origin, &payload, &mut out);
        assert_bytes(
            &out[..written],
            &c_frame,
            &format!("Rahmen {n} mit {len} Bytes"),
        );
    }
}
