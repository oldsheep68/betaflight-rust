// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::{RxConfig, TelemetryConfig};
use bf_io::telemetry::ghst::Ghst;
use bf_io::telemetry::ghst_msp::GhstMsp;
use bf_io::telemetry::msp::{MspTunnel, Received, REPLY_SIZE, REQUEST_SIZE};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, assert_bytes, random_data, take_rx_telemetry};
use std::collections::BTreeSet;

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

/// C: `TELEMETRY_MSP_RES_ERROR`, src/main/telemetry/msp_shared.c:76
const C_RES_ERROR: i16 = -10;

/// Befehle, die C gefahrlos ausführt (nur lesend), dazu unbekannte (7, 195).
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

/// Start wie `ghst` in c_side.rs: Ghost-Empfänger an UART1, kein Telemetrie-UART.
fn setup() -> (Fc, bf_config::pg::Config, bf_io::data::FlightData) {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().serialrx_provider = 14; // SERIALRX_GHST
    let fc = Fc::full();
    fc.boot(&cfg);
    let mut d = random_data(&mut Rng::new(7));
    (d.sensors, d.state_flags, d.throttle_low, d.rc_data[3]) = (0x3F, 7, 0, 0.0);
    (d.battery.voltage_configured, d.battery.amperage_configured) = (1, 1);
    (d.boxes, d.gps.num_sat) = (0, 12);
    apply(&fc, &d);
    fc.call("initGhstTelemetry");
    // SAFETY: Signatur aus telemetry/ghst.h.
    unsafe { fc.func::<extern "C" fn(bool)>("setGhstTelemetryState")(true) };
    (fc, cfg, d)
}

/// Ruft `handleGhstTelemetry` zur Zeit `us` auf. C: telemetry/ghst.c:342
fn at(fc: &Fc, us: u32) {
    fc.set_time(u64::from(us));
    // SAFETY: Signatur aus telemetry/ghst.h.
    unsafe { fc.func::<extern "C" fn(u32)>("handleGhstTelemetry")(us) }
}

/// `handleMspFrame` in C. C: telemetry/msp_shared.h
fn c_handle(fc: &Fc, frame: &[u8]) -> bool {
    assert!(frame.len() <= u8::MAX as usize);
    // SAFETY: Signatur aus telemetry/msp_shared.h; der Rahmen bleibt während des Aufrufs gültig.
    unsafe {
        fc.func::<extern "C" fn(*mut u8, u8, *mut u8) -> bool>("handleMspFrame")(
            frame.as_ptr() as *mut u8,
            frame.len() as u8,
            std::ptr::null_mut(),
        )
    }
}

/// Zusammengesetzte Anfrage in C: Befehl, Flags und die Bytes im `requestBuffer`.
fn c_request(fc: &Fc) -> (u16, u8, Vec<u8>) {
    let p: MspPacket = fc.read("requestPacket");
    let base = fc.addr("requestBuffer") as usize;
    let len = (p.end as usize).saturating_sub(base).min(REQUEST_SIZE);
    let buf: [u8; REQUEST_SIZE] = fc.read("requestBuffer");
    (p.cmd as u16, p.flags, buf[..len].to_vec())
}

/// Antwort in C: Befehl, Ergebnis und die Bytes im `responseBuffer`.
fn c_reply(fc: &Fc) -> (u16, i16, Vec<u8>) {
    let p: MspPacket = fc.read("responsePacket");
    let base = fc.addr("responseBuffer") as usize;
    let len = (p.end as usize).saturating_sub(base).min(REPLY_SIZE);
    let buf: [u8; REPLY_SIZE] = fc.read("responseBuffer");
    (p.cmd as u16, p.result, buf[..len].to_vec())
}

/// Reicht einen Teilrahmen an beide Seiten; bei `true` in C `ghstScheduleMspResponse`,
/// bei einer Anfrage übernimmt Rust die Antwort aus C und ruft `reply_ready`.
fn feed_chunk(
    fc: &Fc,
    msp: &mut GhstMsp,
    tunnel: &mut MspTunnel,
    chunk: &[u8],
    what: &str,
) -> Received {
    let c_ret = c_handle(fc, chunk);
    if c_ret {
        // SAFETY: Signatur aus telemetry/ghst.h.
        unsafe { fc.func::<extern "C" fn()>("ghstScheduleMspResponse")() };
    }
    let r_ret = msp.receive(tunnel, chunk);
    let c_kind = if !c_ret {
        Received::Nothing
    } else if fc.read::<MspPacket>("responsePacket").result == C_RES_ERROR {
        Received::Error
    } else {
        Received::Request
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
        msp.reply_ready();
    }
    r_ret
}

/// Sendet die offene Antwort auf beiden Seiten, je Durchlauf einen Rahmen,
/// und vergleicht jeden Rahmen. `now` läuft weiter.
fn drain_reply(
    fc: &Fc,
    msp: &mut GhstMsp,
    tunnel: &mut MspTunnel,
    now: &mut u32,
    what: &str,
) -> usize {
    let mut count = 0;
    while msp.pending() {
        *now = now.wrapping_add(5000);
        at(fc, *now);
        let c = take_rx_telemetry(fc, "ghst.c");
        assert!(!c.is_empty(), "{what}: C sendet keinen Rahmen");
        let Some(r_frame) = msp.next(tunnel) else {
            panic!("{what}: Rust liefert keinen Rahmen");
        };
        assert_bytes(
            r_frame.as_slice(),
            &c,
            &format!("{what}: Antwortrahmen {count}"),
        );
        count += 1;
        assert!(count < 200, "{what}: die Antwort hört nicht auf");
    }
    count
}

#[test]
fn antworten_match_c() {
    let (fc, _cfg, _d) = setup();
    let mut rng = Rng::new(1);
    let mut tunnel = MspTunnel::new();
    let mut msp = GhstMsp::new();
    let mut now = 1_000_000u32;
    let mut frames = 0;
    let mut multi = 0;
    for n in 0..300 {
        let command = COMMANDS[rng.next_u32() as usize % COMMANDS.len()];
        let format = [Format::V1, Format::Jumbo, Format::V2][rng.next_u32() as usize % 3];
        let payload_len = rng.next_u32() as usize % 200;
        let mut payload = vec![0u8; payload_len];
        rng.bytes(&mut payload);
        let flags = rng.next_u32() as u8;
        let size = [5usize, 7, 10][rng.next_u32() as usize % 3];
        let seq0 = rng.next_u32() as u8;
        let chunks = chunk_request(format, command, flags, &payload, seq0, size);
        if chunks.len() > 1 {
            multi += 1;
        }
        let what = format!(
            "Anfrage {n}: Befehl {command}, {format:?}, {payload_len} Bytes, Teile zu {size}"
        );
        for (i, chunk) in chunks.iter().enumerate() {
            feed_chunk(
                &fc,
                &mut msp,
                &mut tunnel,
                chunk,
                &format!("{what}, Teil {i}"),
            );
        }
        frames += drain_reply(&fc, &mut msp, &mut tunnel, &mut now, &what);
    }
    assert!(frames > 300, "zu wenige Antwortrahmen: {frames}");
    assert!(multi > 50, "zu wenige mehrteilige Anfragen: {multi}");
}

#[test]
fn fehlerantworten_match_c() {
    let (fc, _cfg, _d) = setup();
    let mut tunnel = MspTunnel::new();
    let mut msp = GhstMsp::new();
    let mut now = 1_000_000u32;

    // Falsche Version 3: Fehlerantwort, Befehl 0, Fehlerbyte 0. Der Kopf
    // wie bei MSPv2 ist 6 Bytes: erster Rahmen nur Kopf, zweiter das Byte.
    let chunk = [0x10 | (3 << 5) | 1, 0, 1];
    assert_eq!(
        feed_chunk(&fc, &mut msp, &mut tunnel, &chunk, "Version 3"),
        Received::Error
    );
    assert_eq!(
        drain_reply(&fc, &mut msp, &mut tunnel, &mut now, "Version 3"),
        2
    );

    // Zu grosse Anfrage in MSPv1: Fehlerbyte 3, danach nichts
    let payload = vec![0x55u8; 193];
    let chunks = chunk_request(Format::V1, 116, 0, &payload, 0, 10);
    let mut first = Received::Nothing;
    let mut last = Received::Nothing;
    for (i, chunk) in chunks.iter().enumerate() {
        let outcome = feed_chunk(
            &fc,
            &mut msp,
            &mut tunnel,
            chunk,
            &format!("Zu gross V1, Teil {i}"),
        );
        if i == 0 {
            first = outcome;
        }
        last = outcome;
    }
    assert_eq!(first, Received::Error, "Zu gross V1: keine Fehlerantwort");
    assert_eq!(
        last,
        Received::Nothing,
        "Zu gross V1: nach der Fehlerantwort"
    );
    assert_eq!(
        drain_reply(&fc, &mut msp, &mut tunnel, &mut now, "Zu gross V1"),
        1
    );

    // Zu grosse Anfrage in MSPv2: Fehlerbyte 3, danach nichts
    let payload = vec![0x55u8; 300];
    let chunks = chunk_request(Format::V2, 116, 0, &payload, 0, 10);
    let mut first = Received::Nothing;
    let mut last = Received::Nothing;
    for (i, chunk) in chunks.iter().enumerate() {
        let outcome = feed_chunk(
            &fc,
            &mut msp,
            &mut tunnel,
            chunk,
            &format!("Zu gross V2, Teil {i}"),
        );
        if i == 0 {
            first = outcome;
        }
        last = outcome;
    }
    assert_eq!(first, Received::Error, "Zu gross V2: keine Fehlerantwort");
    assert_eq!(
        last,
        Received::Nothing,
        "Zu gross V2: nach der Fehlerantwort"
    );
    // MSPv2-Kopf 6 Bytes: erster Rahmen nur Kopf, zweiter das Fehlerbyte.
    assert_eq!(
        drain_reply(&fc, &mut msp, &mut tunnel, &mut now, "Zu gross V2"),
        2
    );
}

#[test]
fn puffer_belegt_antwort_verloren_nichts() {
    let (fc, cfg, d) = setup();
    let telemetry = *cfg.get::<TelemetryConfig>();
    let mut rust = Ghst::new(&d, &telemetry);
    let mut tunnel = MspTunnel::new();
    let mut msp = GhstMsp::new();
    let mut now = 1_000_000u32;

    // Befehl 2 (STATUS) hat eine mehrteilige Antwort.
    let chunks = chunk_request(Format::V2, 2, 0, &[], 0, 10);
    for (i, chunk) in chunks.iter().enumerate() {
        feed_chunk(
            &fc,
            &mut msp,
            &mut tunnel,
            chunk,
            &format!("Belegt, Teil {i}"),
        );
    }
    assert!(msp.pending(), "keine offene Antwort");

    // Erster Rahmen geht in den Puffer und bleibt dort; drei Durchläufe
    // melden nichts Neues, C hält den Sendeplan, Rust ruft nur `hold`.
    at(&fc, now);
    for _ in 0..3 {
        now = now.wrapping_add(5000);
        assert!(msp.pending(), "Antwort nicht offen");
        rust.hold(now);
        at(&fc, now);
        assert_eq!(
            fc.read::<u8>("ghst.c:telemetryBufLen"),
            14,
            "Puffer wurde nicht gehalten"
        );
    }
    let c_first = take_rx_telemetry(&fc, "ghst.c");
    assert!(!c_first.is_empty(), "erster Rahmen fehlt");
    let Some(r_first) = msp.next(&mut tunnel) else {
        panic!("Rust liefert keinen Rahmen");
    };
    assert_bytes(r_first.as_slice(), &c_first, "Belegt: erster Rahmen");

    // Danach liefern beide Seiten je Durchlauf den nächsten Rahmen.
    let mut count = 1;
    while msp.pending() {
        now = now.wrapping_add(5000);
        at(&fc, now);
        let c = take_rx_telemetry(&fc, "ghst.c");
        assert!(!c.is_empty(), "C sendet keinen Rahmen");
        let Some(r_frame) = msp.next(&mut tunnel) else {
            panic!("Rust liefert keinen Rahmen");
        };
        assert_bytes(r_frame.as_slice(), &c, &format!("Belegt: Rahmen {count}"));
        count += 1;
        assert!(count < 200, "die Antwort hört nicht auf");
    }
    assert!(count > 1, "Antwort hatte nur einen Rahmen: {count}");
}

#[test]
fn zeitpunkte_match_c() {
    let (fc, cfg, d) = setup();
    let telemetry = *cfg.get::<TelemetryConfig>();
    let mut rust = Ghst::new(&d, &telemetry);
    let mut tunnel = MspTunnel::new();
    let mut msp = GhstMsp::new();
    let mut kinds = BTreeSet::new();
    let mut injected = 0;

    for n in 0..400u32 {
        let now = 1_000_000 + n * 5000;
        if n % 50 == 20 && !msp.pending() {
            // Zwischen den Durchläufen eine Anfrage, Antwort geht im Plan
            let command = [2u16, 116, 105, 1, 101, 119, 5, 109][injected % 8];
            let format = [Format::V1, Format::V2, Format::Jumbo][injected % 3];
            let payload_len = [0usize, 3, 20, 0, 7, 0, 12, 0][injected % 8];
            let mut payload = vec![0u8; payload_len];
            for (i, b) in payload.iter_mut().enumerate() {
                *b = (i * 37 + 11) as u8;
            }
            let chunks = chunk_request(format, command, 0xA5, &payload, 3, 10);
            for (i, chunk) in chunks.iter().enumerate() {
                feed_chunk(
                    &fc,
                    &mut msp,
                    &mut tunnel,
                    chunk,
                    &format!("Zeitpunkt, Anfrage {injected}, Teil {i}"),
                );
            }
            injected += 1;
        }

        if msp.pending() {
            // Antwort offen: `hold` statt `process`, je Durchlauf ein Rahmen
            rust.hold(now);
            at(&fc, now);
            let c = take_rx_telemetry(&fc, "ghst.c");
            assert!(!c.is_empty(), "Durchgang {n}: C sendet keinen Rahmen");
            let Some(r_frame) = msp.next(&mut tunnel) else {
                panic!("Durchgang {n}: Rust liefert keinen Rahmen");
            };
            assert_bytes(
                r_frame.as_slice(),
                &c,
                &format!("Durchgang {n} bei {now} µs"),
            );
            if let Some(&kind) = c.get(2) {
                kinds.insert(kind);
            }
        } else {
            let frame = rust.process(now, &d, &telemetry);
            at(&fc, now);
            let c = take_rx_telemetry(&fc, "ghst.c");
            match (&frame, c.is_empty()) {
                (Some(f), false) => {
                    assert_bytes(f.as_slice(), &c, &format!("Durchgang {n} bei {now} µs"));
                    if let Some(&kind) = c.get(2) {
                        kinds.insert(kind);
                    }
                }
                (None, true) => {}
                _ => panic!("Durchgang {n} bei {now} µs: Rust {frame:?}, C {c:02x?}"),
            }
        }
    }
    assert!(injected > 0, "keine Anfrage eingefügt");
    assert!(
        kinds.contains(&0x28),
        "kein MSP-Antwortrahmen: {kinds:02x?}"
    );
    assert!(
        kinds.contains(&0x23),
        "kein normaler Sendeplan nach der Antwort: {kinds:02x?}"
    );
}
