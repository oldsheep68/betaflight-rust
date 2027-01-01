// SPDX-License-Identifier: GPL-3.0-or-later
// Tests: MAVLink-Empfänger gegen das C-Original (Provider 16), T-1632 (REQ-RX-020).
// Nach jedem Byte Status, nach jedem Rahmen alle 18 Kanäle (per `to_bits`),
// Rahmenzeit und Sendepuffer vergleichen; Funkwerte gegen `scaleRange` aus C.

use bf_common::mavlink::{kind, Kind, Message, MAX_PAYLOAD};
use bf_config::gen_pg::{RxConfig, TelemetryConfig};
use bf_oracle::Rng;
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_oracle_fc::mavlink::{pack, CMessage, CParser};
use bf_rx::frame::{status, LinkReport, Report, SerialSettings};
use bf_rx::mavlink::Mavlink;

/// C: baudRates, src/main/io/serial.c:258
const BAUD_RATES: [u32; 16] = [
    0, 9600, 19200, 38400, 57600, 115200, 230400, 250000, 400000, 460800, 500000, 921600, 1000000,
    1500000, 2000000, 2470000,
];

/// C: TELEMETRY_PROTOCOL_MAVLINK, src/main/telemetry/telemetry.h:51
const TELEMETRY_PROTOCOL_MAVLINK: u8 = 5;

/// Arten, die der Empfänger für die Telemetrie aufhebt
const QUEUED: [u32; 4] = [
    kind::PING.id,
    kind::TIMESYNC.id,
    kind::COMMAND_LONG.id,
    kind::COMMAND_INT.id,
];

fn make() -> (Mavlink, CReceiver, LinkReport) {
    let cfg = test_config();
    let rust = Mavlink::new(cfg.get::<RxConfig>());
    let c = CReceiver::full(16, |_| ());
    (rust, c, LinkReport::default())
}

/// Nutzdaten für RC_CHANNELS_OVERRIDE: Kanal 1 bis 8 ab Byte 0, Ziel in Byte 16
/// und 17, Kanal 9 bis 18 ab Byte 18. `short`: auf 1..38 Byte kürzen.
fn rc_payload(rng: &mut Rng, short: bool) -> Vec<u8> {
    let mut p = vec![0u8; kind::RC_CHANNELS_OVERRIDE.len as usize];
    for i in 0..Mavlink::CHANNELS {
        let mut v = rng.next_u32() as u16;
        match rng.next_u32() % 8 {
            0 => v = 0,
            1 => v = u16::MAX,
            _ => {}
        }
        let offset = if i < 8 { 2 * i } else { 18 + 2 * (i - 8) };
        p[offset..offset + 2].copy_from_slice(&v.to_le_bytes());
    }
    p[16] = rng.next_u32() as u8; // target_system, wie in C ungeprüft
    p[17] = rng.next_u32() as u8; // target_component
    shorten(rng, p, short)
}

/// Nutzdaten für RADIO_STATUS: rxerrors, fixed je u16, dann rssi, remrssi, txbuf,
/// noise, remnoise je u8.
fn radio_payload(rng: &mut Rng, short: bool) -> Vec<u8> {
    let mut p = vec![0u8; kind::RADIO_STATUS.len as usize];
    rng.bytes(&mut p);
    shorten(rng, p, short)
}

/// Zufällige Nutzdaten der vollen Art-Länge, `short`: auf 1..Länge kürzen.
fn random_payload(rng: &mut Rng, k: Kind, short: bool) -> Vec<u8> {
    let mut p = vec![0u8; k.len as usize];
    rng.bytes(&mut p);
    shorten(rng, p, short)
}

/// Auf `short` eine zufällige Länge ab 1 Byte kürzen (C füllt den Rest mit 0 auf).
fn shorten(rng: &mut Rng, mut p: Vec<u8>, short: bool) -> Vec<u8> {
    if short && p.len() > 1 {
        let len = 1 + (rng.next_u32() as usize % (p.len() - 1));
        p.truncate(len);
    }
    p
}

/// Rahmen mit `pack` bauen; `corrupt`: ein Byte in Nutzdaten oder Prüfsumme
/// kippen (falsche Prüfsumme). Das letzte Byte wird dabei nie 0xFD, damit C und
/// Rust nach dem verworfenen Rahmen beide in Ruhe sind (C begänne bei 0xFD sofort
/// einen neuen Rahmen; der Zerleger aus T-1622 tut das nur bei bekannten Nummern).
fn frame(c: &CReceiver, rng: &mut Rng, k: Kind, payload: &[u8], corrupt: bool) -> Vec<u8> {
    let target = match rng.next_u32() % 4 {
        0 => rng.next_u32(), // auch 32-Bit-Ziel (IFLAG_TARGET32)
        _ => 0,
    };
    let mut f = pack(&c.fc, 1, k.id, k.crc_extra, target, payload);
    if corrupt {
        let len = f[1] as usize;
        let header = f.len() - len - 2;
        let at = header + (rng.next_u32() as usize % (len + 2));
        f[at] ^= 0xFF;
        if f.last() == Some(&0xFD) {
            let n = f.len() - 1;
            f[n] = 0x00;
        }
    }
    f
}

/// Müll zwischen den Rahmen: zufällige Bytes ohne 0xFD/0xFE (sie würden Rahmen
/// beginnen, deren Ende C und Rust bei unbekannter Nummer unterschiedlich
/// behandeln), dazu gelegentlich ein Fehlstart, der an den incompat-Flags
/// abbricht (wie in C, mavlink_frame_char_buffer GOT_LENGTH).
fn garbage(rng: &mut Rng, out: &mut Vec<u8>) {
    for _ in 0..rng.next_u32() % 7 {
        let mut b = rng.next_u32() as u8;
        if b == 0xFD || b == 0xFE {
            b = 0x00;
        }
        out.push(b);
    }
    if rng.next_u32().is_multiple_of(4) {
        out.push(0xFD);
        out.push(rng.next_u32() as u8);
        out.push(0x08 | (rng.next_u32() as u8 & 0xF0));
    }
}

/// Bytes in beide Empfänger geben; nach jedem Byte den Status vergleichen.
/// Liefert die Zahl der gemeldeten vollständigen Rahmen.
fn feed(
    rust: &mut Mavlink,
    c: &CReceiver,
    link: &mut LinkReport,
    now: &mut u32,
    bytes: &[u8],
) -> usize {
    let mut complete = 0;
    for &b in bytes {
        rust.byte(*now, b);
        c.byte(u64::from(*now), b);
        let r = rust.status(link);
        assert_eq!(r, c.status(), "Status bei Byte {b:02x} zur Zeit {now}");
        if r == status::COMPLETE {
            complete += 1;
        }
        *now = now.wrapping_add(1 + rng_step(b));
    }
    complete
}

/// Kleine zufällige Zeitschritte, abgeleitet vom Byte (deterministisch).
fn rng_step(b: u8) -> u32 {
    u32::from(b) % 97
}

/// Nach einem Rahmen: alle Kanäle, Rahmenzeit und Sendepuffer vergleichen.
fn check_frame(rust: &Mavlink, c: &CReceiver, frame: usize) {
    for ch in 0..Mavlink::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Kanal {ch} nach Rahmen {frame}"
        );
    }
    assert_eq!(
        rust.frame_time_us(),
        c.frame_time(),
        "Rahmenzeit nach Rahmen {frame}"
    );
    let valid = c.fc.read::<bool>("mavlink.c:txbuff_valid");
    let free = c.fc.read::<u8>("mavlink.c:txbuff_free");
    assert_eq!(
        rust.tx_free(),
        valid.then_some(free),
        "Sendepuffer nach Rahmen {frame}"
    );
}

#[test]
fn initial_state_and_settings() {
    let cfg = test_config();
    let (mut rust, c, mut link) = make();
    assert_eq!(c.channel_count(), Mavlink::CHANNELS as u8);
    assert_eq!(Mavlink::CHANNELS, 18);
    let midrc = cfg.get::<RxConfig>().midrc;
    for ch in 0..Mavlink::CHANNELS {
        assert_eq!(rust.raw(ch), f32::from(midrc), "Startkanal {ch}");
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Startkanal {ch} gegen C"
        );
    }
    // Ausserhalb der Kanäle gibt Rust 0 (C liest dort ungeprüft).
    assert_eq!(rust.raw(Mavlink::CHANNELS), 0.0);
    assert_eq!(rust.raw(100), 0.0);
    assert_eq!(rust.frame_time_us(), 0);
    assert_eq!(rust.frame_time_us(), c.frame_time());
    assert_eq!(rust.tx_free(), None);
    assert!(!c.fc.read::<bool>("mavlink.c:txbuff_valid"));
    assert_eq!(rust.status(&mut link), status::PENDING);
    assert_eq!(rust.status(&mut link), c.status());
    assert_eq!(link, LinkReport::default());
    assert_eq!(rust.take_message(), None);

    // Settings gegen die von C geöffnete Schnittstelle.
    let settings = Mavlink::settings(cfg.get::<RxConfig>(), None);
    assert_eq!(
        settings,
        SerialSettings {
            baud: 460_800,
            tx: true,
            two_stop_bits: false,
            even_parity: false,
            inverted: false,
            half_duplex: false,
            push_pull: false,
        }
    );
    let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(settings.baud, baud);
    assert_eq!(settings.baud, 460_800);
    assert_eq!(settings.tx, mode & 2 != 0);
    assert_eq!(settings.two_stop_bits, options & 2 != 0);
    assert_eq!(settings.even_parity, options & 4 != 0);
    assert_eq!(settings.inverted, options & 1 != 0);
    assert_eq!(settings.half_duplex, options & 8 != 0);
    assert_eq!(settings.push_pull, options & 16 != 0);

    // Invertiert.
    let mut cfg_inv = test_config();
    cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
    let c_inv = CReceiver::full(16, |cfg| {
        cfg.get_mut::<RxConfig>().serialrx_inverted = 1;
    });
    let settings_inv = Mavlink::settings(cfg_inv.get::<RxConfig>(), None);
    assert!(settings_inv.inverted);
    assert_eq!(
        settings_inv.inverted,
        c_inv.fc.uart_settings(0).expect("UART1 offen").2 & 1 != 0
    );
    assert_eq!(settings_inv.baud, 460_800);

    // Telemetrie am selben Port: deren Rate gewinnt (C: telemetryProviderBaud).
    for index in [1u8, 6, 9, 15] {
        let mut cfg_tlm = test_config();
        {
            let t = cfg_tlm.get_mut::<TelemetryConfig>();
            t.providers_0_protocol = TELEMETRY_PROTOCOL_MAVLINK;
            t.providers_0_uart = 51; // UART1
            t.providers_0_baud = index;
        }
        let c_tlm = CReceiver::full(16, |cfg| {
            let t = cfg.get_mut::<TelemetryConfig>();
            t.providers_0_protocol = TELEMETRY_PROTOCOL_MAVLINK;
            t.providers_0_uart = 51;
            t.providers_0_baud = index;
        });
        let (baud, _, _) = c_tlm.fc.uart_settings(0).expect("UART1 offen");
        assert_eq!(baud, BAUD_RATES[index as usize], "Baudindex {index}");
        let settings_tlm =
            Mavlink::settings(cfg_tlm.get::<RxConfig>(), Some(BAUD_RATES[index as usize]));
        assert_eq!(settings_tlm.baud, baud, "Baudindex {index}");
        assert!(settings_tlm.tx);
        // Ohne Angaben des Aufrufers bleibt der ELRS-Standard.
        assert_eq!(
            Mavlink::settings(cfg_tlm.get::<RxConfig>(), None).baud,
            460_800
        );
    }
}

#[test]
fn random_frames_match_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng::new(1632);
    let mut now = 1_000_000u32;
    let kinds = [
        kind::RC_CHANNELS_OVERRIDE,
        kind::RC_CHANNELS_OVERRIDE,
        kind::RC_CHANNELS_OVERRIDE,
        kind::RADIO_STATUS,
        kind::RADIO_STATUS,
        kind::PING,
        kind::TIMESYNC,
        kind::COMMAND_LONG,
        kind::COMMAND_INT,
        kind::HEARTBEAT,
    ];
    let mut completes = 0usize;
    let mut corrupt = 0usize;
    let mut short = 0usize;
    for n in 0..5000usize {
        let mut stream = Vec::new();
        garbage(&mut rng, &mut stream);
        let k = kinds[(rng.next_u32() as usize) % kinds.len()];
        let is_short = rng.next_u32().is_multiple_of(3);
        let payload = match k.id {
            id if id == kind::RC_CHANNELS_OVERRIDE.id => rc_payload(&mut rng, is_short),
            id if id == kind::RADIO_STATUS.id => radio_payload(&mut rng, is_short),
            _ => random_payload(&mut rng, k, is_short),
        };
        let is_corrupt = rng.next_u32().is_multiple_of(5);
        if is_corrupt {
            corrupt += 1;
        }
        if is_short {
            short += 1;
        }
        stream.extend_from_slice(&frame(&c, &mut rng, k, &payload, is_corrupt));
        garbage(&mut rng, &mut stream);
        completes += feed(&mut rust, &c, &mut link, &mut now, &stream);
        check_frame(&rust, &c, n);
    }
    // Der Strom muss die Fälle wirklich enthalten, sonst prüft der Test ins Leere.
    assert!(completes > 500, "nur {completes} vollständige Rahmen");
    assert!(corrupt > 500, "nur {corrupt} Rahmen mit falscher Prüfsumme");
    assert!(short > 500, "nur {short} kurze Nutzdaten");
    // Mindestens ein Kanal muss sich von midrc weg bewegt haben.
    let midrc = f32::from(test_config().get::<RxConfig>().midrc);
    assert!(
        (0..Mavlink::CHANNELS).any(|ch| rust.raw(ch) != midrc),
        "kein Kanal hat sich geändert"
    );
}

#[test]
fn radio_status_values() {
    let (mut rust, c, _) = make();
    let mut rng = Rng::new(1633);
    // C: scaleRange, src/main/common/maths.c:242 (fünf int, Rückgabe int)
    let scale = unsafe {
        c.fc.func::<extern "C" fn(i32, i32, i32, i32, i32) -> i32>("scaleRange")
    };
    let mut now = 2_000_000u32;
    // Alle Werte 0 bis 255 für remrssi, rssi, noise und txbuf.
    for field in 0..4u8 {
        for v in 0..=255u8 {
            let mut p = [0u8; 9];
            rng.bytes(&mut p);
            match field {
                0 => p[5] = v, // remrssi
                1 => p[4] = v, // rssi
                2 => p[7] = v, // noise
                _ => p[6] = v, // txbuf
            }
            let (rssi, remrssi, txbuf, noise) = (p[4], p[5], p[6], p[7]);
            let f = pack(
                &c.fc,
                1,
                kind::RADIO_STATUS.id,
                kind::RADIO_STATUS.crc_extra,
                0,
                &p,
            );
            let mut link = LinkReport::default();
            feed(&mut rust, &c, &mut link, &mut now, &f);
            // RSSI: C rechnet scaleRange(-remrssi, -130, 0, 0, 1023) in uint16_t;
            // C-FIX(F-110): remrssi über 130 ergibt hier 0 statt Überlauf.
            let c_rssi = scale(-i32::from(remrssi), -130, 0, 0, 1023);
            let expected_rssi = if c_rssi < 0 { 0 } else { c_rssi as u16 };
            assert_eq!(
                link.rssi,
                Some(Report::Filtered(expected_rssi)),
                "RSSI bei remrssi {remrssi} (Feld {field}, Wert {v})"
            );
            assert_eq!(
                link.rssi_dbm,
                Some(Report::Filtered(-(i16::from(remrssi)))),
                "RSSI dBm bei remrssi {remrssi}"
            );
            assert_eq!(
                link.rsnr,
                Some(Report::Filtered(i16::from(noise))),
                "RSNR bei noise {noise}"
            );
            assert_eq!(
                link.link_quality,
                Some(scale(i32::from(rssi), 0, 255, 0, 100) as u16),
                "Linkqualität bei rssi {rssi}"
            );
            assert_eq!(link.rf_mode, None);
            assert_eq!(link.uplink_mw, None);
            assert_eq!(link.antenna, None);
            assert_eq!(rust.tx_free(), Some(txbuf), "txbuf {txbuf}");
            assert!(c.fc.read::<bool>("mavlink.c:txbuff_valid"));
            assert_eq!(c.fc.read::<u8>("mavlink.c:txbuff_free"), txbuf);
            // RADIO_STATUS allein macht keinen Rahmen fertig.
            assert_eq!(rust.status(&mut link), status::PENDING);
            assert_eq!(rust.status(&mut link), c.status());
        }
    }
    // Grenzen des RSSI: remrssi 0 ergibt 1023, 130 ergibt 0, 131 bleibt 0 (C-FIX).
    for (remrssi, expected) in [(0u8, 1023u16), (130, 0), (131, 0), (255, 0)] {
        let mut p = [0u8; 9];
        p[5] = remrssi;
        let f = pack(
            &c.fc,
            1,
            kind::RADIO_STATUS.id,
            kind::RADIO_STATUS.crc_extra,
            0,
            &p,
        );
        let mut link = LinkReport::default();
        feed(&mut rust, &c, &mut link, &mut now, &f);
        assert_eq!(
            link.rssi,
            Some(Report::Filtered(expected)),
            "RSSI bei remrssi {remrssi}"
        );
    }
}

/// Nachricht aus dem C-Warteschlangenpuffer (mavlink_message_t, gepackt):
/// Länge ab Byte 3, sysid ab 7, compid ab 11, Nummer ab 12, Nutzdaten ab 15.
struct RawQueueMessage {
    len: u8,
    sysid: u32,
    compid: u8,
    id: u32,
    payload: [u8; 264],
}

/// Leert die C-Warteschlange über mavlinkGetNextQueueMessage.
fn drain_c_queue(c: &CReceiver) -> Vec<RawQueueMessage> {
    let next = unsafe {
        c.fc.func::<extern "C" fn(*mut u8) -> bool>("mavlinkGetNextQueueMessage")
    };
    let mut out = Vec::new();
    let mut buf = [0u64; 64]; // 512 Byte, aligned; mavlink_message_t ist 298 Byte
    loop {
        let raw = buf.as_mut_ptr().cast::<u8>();
        if !next(raw) {
            break;
        }
        let b = unsafe { std::slice::from_raw_parts(raw, 512) };
        let mut payload = [0u8; 264];
        payload.copy_from_slice(&b[15..15 + 264]);
        out.push(RawQueueMessage {
            len: b[3],
            sysid: u32::from_le_bytes([b[7], b[8], b[9], b[10]]),
            compid: b[11],
            id: u32::from_le_bytes([b[12], b[13], b[14], 0]),
            payload,
        });
    }
    out
}

/// Verglichen werden nur die Bytes, die beide Seiten bestimmen: empfangene Bytes
/// und die Nullfolge bis zur vollen Länge der Art (C füllt mit `memset` auf,
/// danach stehen alte Bytes; Rust speichert nur bis MAX_PAYLOAD).
fn determined(len: u8, k: Kind, cap: usize) -> usize {
    (len as usize).max(k.len as usize).min(cap)
}

fn assert_msg_eq(r: &Message, c: &CMessage, k: Kind, what: &str) {
    assert_eq!(r.id, c.id, "Nummer {what}");
    assert_eq!(r.sysid, c.sysid, "System {what}");
    assert_eq!(r.compid, c.compid, "Gerät {what}");
    assert_eq!(r.len, c.len, "Länge {what}");
    for (i, (a, b)) in r
        .payload
        .iter()
        .zip(c.payload.iter())
        .take(determined(r.len, k, MAX_PAYLOAD))
        .enumerate()
    {
        assert_eq!(a, b, "Nutzdatenbyte {i} {what}");
    }
}

#[test]
fn queued_messages_match_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng::new(1634);
    // Strom mit allen Arten: vier aufgehobene, HEARTBEAT (C hebt ihn auf, Rust
    // nicht), RC_CHANNELS_OVERRIDE und RADIO_STATUS (hebt keiner auf). Genug
    // aufgehobene Nachrichten, um beide Warteschlangen zu überlaufen.
    let mut plan: Vec<(Kind, usize)> = Vec::new();
    // Abwechselnd aufgehobene Art und HEARTBEAT, damit HEARTBEAT auch in den
    // ersten 15 Nachrichten liegt, die C behält.
    for _ in 0..8 {
        plan.push((kind::PING, 0));
        plan.push((kind::HEARTBEAT, 0));
    }
    for _ in 0..4 {
        plan.push((kind::COMMAND_LONG, 0));
    }
    for _ in 0..3 {
        plan.push((kind::TIMESYNC, 0));
    }
    for _ in 0..2 {
        plan.push((kind::COMMAND_INT, 0));
    }
    plan.push((kind::RC_CHANNELS_OVERRIDE, 0));
    plan.push((kind::RADIO_STATUS, 0));
    plan.push((kind::PING, 99)); // lange Nutzdaten über MAX_PAYLOAD
    let mut stream = Vec::new();
    for (n, (k, i)) in plan.iter().enumerate() {
        garbage(&mut rng, &mut stream);
        let payload = if *i == 99 {
            let mut p = vec![0u8; 100];
            rng.bytes(&mut p);
            p
        } else {
            random_payload(&mut rng, *k, n % 3 == 0)
        };
        let f = pack(&c.fc, 1, k.id, k.crc_extra, 0, &payload);
        stream.extend_from_slice(&f);
    }
    // Referenz: was C auf Kanal 1 aus denselben Bytes zerlegt.
    let mut parser = CParser::new(&c.fc, 1);
    let mut parsed: Vec<CMessage> = Vec::new();
    let mut now = 3_000_000u32;
    for &b in &stream {
        rust.byte(now, b);
        c.byte(u64::from(now), b);
        if let Some(m) = parser.push(b) {
            parsed.push(m);
        }
        now += 37;
    }
    let _ = rust.status(&mut link);

    // Rust: nur die vier Arten, höchstens 4 Nachrichten (Überlauf verwirft Neue).
    let expected_rust: Vec<&CMessage> = parsed
        .iter()
        .filter(|m| QUEUED.contains(&m.id))
        .take(4)
        .collect();
    assert_eq!(expected_rust.len(), 4, "Überlauf der Rust-Warteschlange");
    let mut got_rust = Vec::new();
    while let Some(m) = rust.take_message() {
        got_rust.push(m);
    }
    assert_eq!(
        got_rust.len(),
        expected_rust.len(),
        "Zahl weitergereichter Nachrichten"
    );
    for (r, e) in got_rust.iter().zip(expected_rust.iter()) {
        let k = kind::lookup(r.id).expect("Art aus kind");
        assert_msg_eq(r, e, k, "Rust gegen CParser");
    }
    assert_eq!(rust.take_message(), None);
    // HEARTBEAT wird nicht aufgehoben.
    assert!(got_rust.iter().all(|m| m.id != kind::HEARTBEAT.id));

    // C: mavlinkGetNextQueueMessage hebt alles ausser RC_CHANNELS_OVERRIDE und
    // RADIO_STATUS auf, höchstens 15 (Ring mit 16 Plätzen).
    let expected_c: Vec<&CMessage> = parsed
        .iter()
        .filter(|m| m.id != kind::RC_CHANNELS_OVERRIDE.id && m.id != kind::RADIO_STATUS.id)
        .take(15)
        .collect();
    assert_eq!(expected_c.len(), 15, "Überlauf der C-Warteschlange");
    assert!(
        expected_c.iter().any(|m| m.id == kind::HEARTBEAT.id),
        "C hebt HEARTBEAT auf"
    );
    let got_c = drain_c_queue(&c);
    assert_eq!(got_c.len(), expected_c.len(), "Zahl der C-Warteschlange");
    for (g, e) in got_c.iter().zip(expected_c.iter()) {
        let k = kind::lookup(e.id).expect("Art aus kind");
        assert_eq!(g.id, e.id, "Nummer C-Warteschlange");
        assert_eq!(g.sysid, e.sysid, "System C-Warteschlange");
        assert_eq!(g.compid, e.compid, "Gerät C-Warteschlange");
        assert_eq!(g.len, e.len, "Länge C-Warteschlange");
        for (i, (a, b)) in g
            .payload
            .iter()
            .zip(e.payload.iter())
            .take(determined(g.len, k, 264))
            .enumerate()
        {
            assert_eq!(a, b, "Nutzdatenbyte {i} C-Warteschlange");
        }
    }
    // Nach dem Leeren ist die C-Warteschlange leer.
    assert!(drain_c_queue(&c).is_empty());
}

/// Ein einzelne Nachricht aus der C-Warteschlange (mavlinkGetNextQueueMessage).
fn take_c_queue(c: &CReceiver) -> Option<RawQueueMessage> {
    let next = unsafe {
        c.fc.func::<extern "C" fn(*mut u8) -> bool>("mavlinkGetNextQueueMessage")
    };
    let mut buf = [0u64; 64]; // 512 Byte, aligned; mavlink_message_t ist 298 Byte
    let raw = buf.as_mut_ptr().cast::<u8>();
    if !next(raw) {
        return None;
    }
    let b = unsafe { std::slice::from_raw_parts(raw, 512) };
    let mut payload = [0u8; 264];
    payload.copy_from_slice(&b[15..15 + 264]);
    Some(RawQueueMessage {
        len: b[3],
        sysid: u32::from_le_bytes([b[7], b[8], b[9], b[10]]),
        compid: b[11],
        id: u32::from_le_bytes([b[12], b[13], b[14], 0]),
        payload,
    })
}

/// Vergleicht eine Rust-Nachricht mit einer aus der C-Warteschlange (Nummer n).
fn assert_queue_eq(r: &Message, c: &RawQueueMessage, k: Kind, n: u8) {
    assert_eq!(r.id, c.id, "Nummer {n}");
    assert_eq!(r.sysid, c.sysid, "System {n}");
    assert_eq!(r.compid, c.compid, "Gerät {n}");
    assert_eq!(r.len, c.len, "Länge {n}");
    for (i, (a, b)) in r
        .payload
        .iter()
        .zip(c.payload.iter())
        .take(determined(r.len, k, MAX_PAYLOAD))
        .enumerate()
    {
        assert_eq!(a, b, "Nutzdatenbyte {i} bei Nachricht {n}");
    }
}

/// Schickt eine aufgehobene Nachricht der Art `k` mit laufender Nummer `n` im
/// ersten Nutzdatenbyte durch beide Empfänger.
fn send_queued(
    rust: &mut Mavlink,
    c: &CReceiver,
    link: &mut LinkReport,
    now: &mut u32,
    rng: &mut Rng,
    k: Kind,
    n: u8,
) {
    let mut p = vec![0u8; k.len as usize];
    rng.bytes(&mut p);
    p[0] = n;
    let last = p.len() - 1;
    if p[last] == 0 {
        p[last] = 0xFF; // kein Trimmen, die volle Länge geht auf den Draht
    }
    let f = pack(&c.fc, 1, k.id, k.crc_extra, 0, &p);
    feed(rust, c, link, now, &f);
}

/// Nimmt je eine Nachricht aus beiden Warteschlangen und vergleicht sie.
fn take_both(rust: &mut Mavlink, c: &CReceiver, k: Kind, n: u8) {
    let r = rust
        .take_message()
        .unwrap_or_else(|| panic!("Rust-Warteschlange leer bei Nachricht {n}"));
    let m = take_c_queue(c).unwrap_or_else(|| panic!("C-Warteschlange leer bei Nachricht {n}"));
    assert_queue_eq(&r, &m, k, n);
    assert_eq!(
        r.payload[0], n,
        "Reihenfolge: Nachricht {n} muss als Nächstes kommen"
    );
}

/// Rahmen mit Länge 0, kurze und überlange Rahmen: Von den bisherigen Tests
/// nicht abgedeckt. C prüft die Nutzdatenlänge nicht (MAVLINK_CHECK_MESSAGE_LENGTH
/// ist in mavlink_helpers.h:62 aus), darum muss der Empfänger sie wie C
/// behandeln. Funkwerte hier direkt gegen den C-Zustand in rx.c, nicht nur
/// gegen die Formel. T-5632.
#[test]
fn empty_short_and_overlong_frames_match_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng::new(1635);
    let mut now = 4_000_000u32;

    // Länge 0 bei RC_CHANNELS_OVERRIDE: Alle Kanalbytes sind 0 und ändern
    // nichts, der Rahmen gilt trotzdem als vollständig und setzt die Rahmenzeit.
    let f = pack(
        &c.fc,
        1,
        kind::RC_CHANNELS_OVERRIDE.id,
        kind::RC_CHANNELS_OVERRIDE.crc_extra,
        0,
        &[],
    );
    assert_eq!(f[1], 0, "Rahmen mit Länge 0 auf dem Draht");
    let before: Vec<f32> = (0..Mavlink::CHANNELS).map(|ch| rust.raw(ch)).collect();
    let completes = feed(&mut rust, &c, &mut link, &mut now, &f);
    assert_eq!(
        completes, 1,
        "leerer RC-Rahmen meldet genau einen vollständigen Rahmen"
    );
    for (ch, &b) in before.iter().enumerate() {
        assert_eq!(
            rust.raw(ch).to_bits(),
            b.to_bits(),
            "Kanal {ch} bleibt bei Länge 0 unverändert"
        );
    }
    check_frame(&rust, &c, 0);

    // Überlanger RC_CHANNELS_OVERRIDE: 50 Nutzdatenbytes statt 38. Dekodiert
    // werden die führenden Bytes, der Rest ist wirkungslos.
    let mut p = vec![0u8; 50];
    rng.bytes(&mut p);
    for i in 0..Mavlink::CHANNELS {
        let offset = if i < 8 { 2 * i } else { 18 + 2 * (i - 8) };
        let v = 1000u16 + 7 * (i as u16);
        p[offset..offset + 2].copy_from_slice(&v.to_le_bytes());
    }
    p[49] = 0xA5; // kein Trimmen am Ende
    let f = pack(
        &c.fc,
        1,
        kind::RC_CHANNELS_OVERRIDE.id,
        kind::RC_CHANNELS_OVERRIDE.crc_extra,
        0,
        &p,
    );
    assert_eq!(f[1] as usize, 50, "überlanger Rahmen bleibt überlang");
    feed(&mut rust, &c, &mut link, &mut now, &f);
    check_frame(&rust, &c, 1);
    for i in 0..Mavlink::CHANNELS {
        assert_eq!(
            rust.raw(i),
            f32::from(1000u16 + 7 * (i as u16)),
            "Kanal {i} aus dem überlangen Rahmen"
        );
    }

    // Länge 0 bei RADIO_STATUS: Alle Funkwerte sind 0.
    let f = pack(
        &c.fc,
        1,
        kind::RADIO_STATUS.id,
        kind::RADIO_STATUS.crc_extra,
        0,
        &[],
    );
    assert_eq!(f[1], 0, "RADIO_STATUS mit Länge 0 auf dem Draht");
    let mut link0 = LinkReport::default();
    let completes = feed(&mut rust, &c, &mut link0, &mut now, &f);
    assert_eq!(completes, 0, "RADIO_STATUS macht keinen Rahmen fertig");
    assert_eq!(
        link0.rssi,
        Some(Report::Filtered(c.fc.read::<u16>("rx.c:rssiRaw"))),
        "RSSI gegen C-Zustand"
    );
    assert_eq!(
        link0.rssi_dbm,
        Some(Report::Filtered(c.fc.read::<i16>("rx.c:rssiDbmRaw"))),
        "RSSI dBm gegen C-Zustand"
    );
    assert_eq!(
        link0.rsnr,
        Some(Report::Filtered(c.fc.read::<i16>("rx.c:rsnrRaw"))),
        "RSNR gegen C-Zustand"
    );
    assert_eq!(
        link0.link_quality,
        Some(c.fc.read::<u16>("rx.c:linkQuality")),
        "Linkqualität gegen C-Zustand"
    );
    assert_eq!(
        link0.rssi,
        Some(Report::Filtered(1023)),
        "remrssi 0 ergibt 1023"
    );
    assert_eq!(link0.rssi_dbm, Some(Report::Filtered(0)));
    assert_eq!(rust.tx_free(), Some(0));
    assert!(c.fc.read::<bool>("mavlink.c:txbuff_valid"));
    assert_eq!(c.fc.read::<u8>("mavlink.c:txbuff_free"), 0);

    // Kurzer RADIO_STATUS (5 Bytes): remrssi, txbuf und noise fehlen und sind 0.
    let f = pack(
        &c.fc,
        1,
        kind::RADIO_STATUS.id,
        kind::RADIO_STATUS.crc_extra,
        0,
        &[0x11, 0x22, 0x33, 0x44, 200],
    );
    assert_eq!(f[1], 5, "kurzer RADIO_STATUS auf dem Draht");
    let mut link1 = LinkReport::default();
    feed(&mut rust, &c, &mut link1, &mut now, &f);
    assert_eq!(
        link1.rssi,
        Some(Report::Filtered(c.fc.read::<u16>("rx.c:rssiRaw"))),
        "RSSI gegen C-Zustand"
    );
    assert_eq!(
        link1.rssi_dbm,
        Some(Report::Filtered(c.fc.read::<i16>("rx.c:rssiDbmRaw"))),
        "RSSI dBm gegen C-Zustand"
    );
    assert_eq!(
        link1.rsnr,
        Some(Report::Filtered(c.fc.read::<i16>("rx.c:rsnrRaw"))),
        "RSNR gegen C-Zustand"
    );
    assert_eq!(
        link1.link_quality,
        Some(c.fc.read::<u16>("rx.c:linkQuality")),
        "Linkqualität gegen C-Zustand"
    );
    assert_eq!(
        link1.rssi_dbm,
        Some(Report::Filtered(0)),
        "fehlendes remrssi ist 0"
    );
    assert_eq!(link1.rssi, Some(Report::Filtered(1023)));
    assert_eq!(rust.tx_free(), Some(0));

    // Überlanger RADIO_STATUS: 12 Bytes statt 9, die führenden Bytes zählen.
    let mut p = [0u8; 12];
    rng.bytes(&mut p);
    p[4] = 200; // rssi
    p[5] = 90; // remrssi
    p[6] = 77; // txbuf
    p[7] = 12; // noise
    p[11] = 0x5A; // kein Trimmen
    let f = pack(
        &c.fc,
        1,
        kind::RADIO_STATUS.id,
        kind::RADIO_STATUS.crc_extra,
        0,
        &p,
    );
    assert_eq!(f[1], 12, "überlanger RADIO_STATUS bleibt überlang");
    let mut link2 = LinkReport::default();
    feed(&mut rust, &c, &mut link2, &mut now, &f);
    assert_eq!(
        link2.rssi,
        Some(Report::Filtered(c.fc.read::<u16>("rx.c:rssiRaw"))),
        "RSSI gegen C-Zustand"
    );
    assert_eq!(
        link2.rssi_dbm,
        Some(Report::Filtered(c.fc.read::<i16>("rx.c:rssiDbmRaw"))),
        "RSSI dBm gegen C-Zustand"
    );
    assert_eq!(
        link2.rsnr,
        Some(Report::Filtered(c.fc.read::<i16>("rx.c:rsnrRaw"))),
        "RSNR gegen C-Zustand"
    );
    assert_eq!(
        link2.link_quality,
        Some(c.fc.read::<u16>("rx.c:linkQuality")),
        "Linkqualität gegen C-Zustand"
    );
    assert_eq!(link2.rssi_dbm, Some(Report::Filtered(-90)));
    assert_eq!(rust.tx_free(), Some(77));
    assert_eq!(c.fc.read::<u8>("mavlink.c:txbuff_free"), 77);
}

/// Warteschlange im Wechselbetrieb: Einreihen und Nehmen über den Ringrand
/// hinweg. Nie mehr als 4 Nachrichten unterwegs, darum läuft keine der beiden
/// Warteschlangen über (C fasst 15, Rust 4), und Reihenfolge sowie Inhalt
/// müssen der C-Warteschlange entsprechen. T-5632.
#[test]
fn queue_wraparound_matches_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng::new(1636);
    let mut now = 5_000_000u32;
    // Nachricht n hat die Art kinds[(n - 1) % 4].
    let kinds = [
        kind::PING,
        kind::TIMESYNC,
        kind::COMMAND_LONG,
        kind::COMMAND_INT,
    ];
    let kind_of = |n: u8| kinds[((n - 1) % 4) as usize];

    let mut n = 0u8;
    let mut send_next =
        |rust: &mut Mavlink, c: &CReceiver, link: &mut LinkReport, now: &mut u32, rng: &mut Rng| {
            n += 1;
            send_queued(rust, c, link, now, rng, kind_of(n), n);
        };

    send_next(&mut rust, &c, &mut link, &mut now, &mut rng); // 1
    send_next(&mut rust, &c, &mut link, &mut now, &mut rng); // 2
    send_next(&mut rust, &c, &mut link, &mut now, &mut rng); // 3
    take_both(&mut rust, &c, kind_of(1), 1);
    send_next(&mut rust, &c, &mut link, &mut now, &mut rng); // 4
    send_next(&mut rust, &c, &mut link, &mut now, &mut rng); // 5
    take_both(&mut rust, &c, kind_of(2), 2);
    take_both(&mut rust, &c, kind_of(3), 3);
    send_next(&mut rust, &c, &mut link, &mut now, &mut rng); // 6
    send_next(&mut rust, &c, &mut link, &mut now, &mut rng); // 7
    take_both(&mut rust, &c, kind_of(4), 4);
    send_next(&mut rust, &c, &mut link, &mut now, &mut rng); // 8
    take_both(&mut rust, &c, kind_of(5), 5);
    take_both(&mut rust, &c, kind_of(6), 6);
    take_both(&mut rust, &c, kind_of(7), 7);
    take_both(&mut rust, &c, kind_of(8), 8);
    assert_eq!(n, 8);
    assert!(rust.take_message().is_none(), "Rust-Warteschlange ist leer");
    assert!(take_c_queue(&c).is_none(), "C-Warteschlange ist leer");
}

/// `status` überträgt nur neue Funkwerte (Vertrag aus frame.rs, wie crsf.rs):
/// Nach der Übertragung meldet der nächste Aufruf nichts Neues, und zwei
/// RADIO_STATUS vor einem Aufruf liefern den letzten Stand — wie in C, wo
/// setRssi… den vorherigen Wert überschreibt. Vergleich gegen den C-Zustand
/// in rx.c. T-5632.
#[test]
fn status_reports_only_new_link_values() {
    let (mut rust, c, _) = make();
    let mut now = 6_000_000u32;

    let radio = |rssi: u8, remrssi: u8, txbuf: u8, noise: u8| {
        let mut p = [0u8; 9];
        p[4] = rssi;
        p[5] = remrssi;
        p[6] = txbuf;
        p[7] = noise;
        p
    };
    // Sendet ohne status-Aufruf dazwischen (feed ruht nach jedem Byte).
    let send = |rust: &mut Mavlink, c: &CReceiver, now: &mut u32, p: &[u8; 9]| {
        let f = pack(
            &c.fc,
            1,
            kind::RADIO_STATUS.id,
            kind::RADIO_STATUS.crc_extra,
            0,
            p,
        );
        for &b in &f {
            rust.byte(*now, b);
            c.byte(u64::from(*now), b);
            *now = now.wrapping_add(37);
        }
    };
    // Funkwerte gegen den C-Zustand vergleichen (setRssi… speichert in rx.c).
    let assert_link_eq_c = |link: &LinkReport, c: &CReceiver| {
        assert_eq!(
            link.rssi,
            Some(Report::Filtered(c.fc.read::<u16>("rx.c:rssiRaw"))),
            "RSSI gegen C-Zustand"
        );
        assert_eq!(
            link.rssi_dbm,
            Some(Report::Filtered(c.fc.read::<i16>("rx.c:rssiDbmRaw"))),
            "RSSI dBm gegen C-Zustand"
        );
        assert_eq!(
            link.rsnr,
            Some(Report::Filtered(c.fc.read::<i16>("rx.c:rsnrRaw"))),
            "RSNR gegen C-Zustand"
        );
        assert_eq!(
            link.link_quality,
            Some(c.fc.read::<u16>("rx.c:linkQuality")),
            "Linkqualität gegen C-Zustand"
        );
    };

    // Erste Meldung: status überträgt die Werte.
    send(&mut rust, &c, &mut now, &radio(200, 100, 50, 30));
    let mut link = LinkReport::default();
    assert_eq!(rust.status(&mut link), status::PENDING);
    assert_eq!(rust.status(&mut link), c.status());
    assert_link_eq_c(&link, &c);
    assert_eq!(link.rssi_dbm, Some(Report::Filtered(-100)));
    assert_eq!(rust.tx_free(), Some(50));

    // Zweiter Aufruf ohne neue Nachricht: keine neue Aussage.
    let mut fresh = LinkReport::default();
    assert_eq!(rust.status(&mut fresh), status::PENDING);
    assert_eq!(
        fresh,
        LinkReport::default(),
        "kein neuer Funkwert beim zweiten Aufruf"
    );
    assert_eq!(rust.status(&mut fresh), c.status());

    // Zwei Meldungen ohne status-Aufruf dazwischen: der letzte Stand gilt.
    send(&mut rust, &c, &mut now, &radio(210, 110, 60, 31));
    send(&mut rust, &c, &mut now, &radio(220, 120, 70, 32));
    let mut last = LinkReport::default();
    assert_eq!(rust.status(&mut last), status::PENDING);
    assert_eq!(rust.status(&mut last), c.status());
    assert_link_eq_c(&last, &c);
    assert_eq!(
        last.rssi_dbm,
        Some(Report::Filtered(-120)),
        "letzter Stand gewinnt"
    );
    assert_eq!(rust.tx_free(), Some(70));
    assert_eq!(c.fc.read::<u8>("mavlink.c:txbuff_free"), 70);
}
