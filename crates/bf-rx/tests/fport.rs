// SPDX-License-Identifier: GPL-3.0-or-later
//! T-880: FPort gegen den C-Code, Byte fuer Byte.

use bf_config::gen_pg::RxConfig;
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_rx::fport::Fport;
use bf_rx::frame::{status, LinkReport, Report};
use bf_rx::sbus::channel_us;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }
    fn byte(&mut self) -> u8 {
        (self.next() & 0xFF) as u8
    }
}

/// 16 Kanale (je 11 Bit, LSB zuerst) plus Flagsbyte, wie `sbusChannels_t`.
fn pack_channels(raw: &[u16; 16], flags: u8) -> [u8; 23] {
    let mut data = [0u8; 23];
    let (mut acc, mut bits) = (0u32, 0usize);
    let mut pos = 0usize;
    for &v in raw {
        acc |= ((v & 0x07FF) as u32) << bits;
        bits += 11;
        while bits >= 8 {
            data[pos] = acc as u8;
            pos += 1;
            acc >>= 8;
            bits -= 8;
        }
    }
    data[22] = flags;
    data
}

/// Pruefsumme wie `frskyCheckSum`: Summe mit Uebertrag, Ergebnis `0xFF - Summe`.
fn frsky_checksum(payload: &[u8]) -> u8 {
    let mut checksum: u16 = 0;
    for byte in payload {
        checksum = checksum.wrapping_add(*byte as u16);
    }
    while checksum > 0xFF {
        checksum = (checksum & 0xFF) + (checksum >> 8);
    }
    (0xFFu16 - checksum) as u8
}

/// Nutzeintrag mit Laenge, Typ, Pruefsumme, Escape und Markern auf dem Draht.
/// Die Markierung am Ende schliesst den Rahmen ab.
fn build_wire(payload: &[u8]) -> Vec<u8> {
    let mut wire = vec![0x7E];
    let mut body = payload.to_vec();
    body.push(frsky_checksum(payload));
    for byte in body {
        if byte == 0x7E || byte == 0x7D {
            wire.push(0x7D);
            wire.push(byte ^ 0x20);
        } else {
            wire.push(byte);
        }
    }
    wire.push(0x7E);
    wire
}

/// Steuerrahmen: Laenge 25, Typ 0x00, 23 Byte Kanale, RSSI-Byte.
fn build_control(raw: &[u16; 16], flags: u8, rssi: u8) -> Vec<u8> {
    let mut payload = vec![25u8, 0x00];
    payload.extend_from_slice(&pack_channels(raw, flags));
    payload.push(rssi);
    build_wire(&payload)
}

/// Telemetrie-Anfrage: Laenge 8, Typ 0x01, `smartPortPayload_t`.
fn build_telemetry_request(frame_id: u8, value_id: u16, data: u32) -> Vec<u8> {
    let payload = [
        8u8,
        0x01,
        frame_id,
        (value_id & 0xFF) as u8,
        (value_id >> 8) as u8,
        (data & 0xFF) as u8,
        ((data >> 8) & 0xFF) as u8,
        ((data >> 16) & 0xFF) as u8,
        ((data >> 24) & 0xFF) as u8,
    ];
    build_wire(&payload)
}

fn make() -> (Fport, CReceiver, LinkReport) {
    let cfg = test_config();
    let rust = Fport::new(cfg.get::<RxConfig>());
    let c = CReceiver::new(12, |_| ());
    (rust, c, LinkReport::default())
}

/// Ein Byte in beide Decoder, danach Status, Kanale und Rahmenzeit vergleichen.
fn feed_byte(
    rust: &mut Fport,
    c: &CReceiver,
    now: u32,
    b: u8,
    link: &mut LinkReport,
    step: usize,
) -> u8 {
    rust.byte(now, b);
    c.byte(u64::from(now), b);
    let r_status = rust.status(now, link);
    let c_status = c.status();
    assert_eq!(r_status, c_status, "Status an Schritt {step}");
    for ch in 0..Fport::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Kanal {ch} an Schritt {step}"
        );
    }
    assert_eq!(
        rust.frame_time_us(),
        c.frame_time(),
        "Rahmenzeit an Schritt {step}"
    );
    r_status
}

/// Zaehlweise: (fertig, verworfen) - pro Byte mit gesetztem Bit.
/// Abgebrochene Rahmen zaehlen die Aufrufer selbst.
#[allow(clippy::too_many_arguments)]
fn feed_frame(
    rust: &mut Fport,
    c: &CReceiver,
    wire: &[u8],
    start: u32,
    step_us: u32,
    link: &mut LinkReport,
    counters: &mut (usize, usize),
    step: &mut usize,
) -> u8 {
    let mut last = status::PENDING;
    for (i, &b) in wire.iter().enumerate() {
        last = feed_byte(rust, c, start + step_us * i as u32, b, link, *step);
        *step += 1;
        if last & status::COMPLETE != 0 {
            counters.0 += 1;
        }
        if last & status::DROPPED != 0 {
            counters.1 += 1;
        }
    }
    last
}

#[test]
fn initial_channels_and_settings() {
    let (mut rust, c, mut link) = make();
    assert_eq!(c.channel_count(), Fport::CHANNELS as u8);
    for ch in 0..Fport::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Startkanal {ch}"
        );
    }
    assert_eq!(rust.frame_time_us(), c.frame_time());
    assert_eq!(rust.status(0, &mut link), status::PENDING);
    assert_eq!(rust.raw(Fport::CHANNELS), 0.0);
    assert_eq!(rust.raw(100), 0.0);
    assert!(c.process());
    assert_eq!(link, LinkReport::default());

    let cfg = test_config();
    let settings = Fport::settings(cfg.get::<RxConfig>());
    let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(settings.baud, baud);
    assert_eq!(settings.baud, 115_200);
    assert_eq!(settings.tx, mode & 2 != 0);
    assert!(settings.tx);
    assert_eq!(settings.two_stop_bits, options & 2 != 0);
    assert!(!settings.two_stop_bits);
    assert_eq!(settings.even_parity, options & 4 != 0);
    assert!(!settings.even_parity);
    assert_eq!(settings.inverted, options & 1 != 0);
    assert!(!settings.inverted);
    assert_eq!(settings.half_duplex, options & 8 != 0);
    assert!(!settings.half_duplex);
    assert_eq!(settings.push_pull, options & 16 != 0);
    assert!(!settings.push_pull);

    let mut cfg_inv = test_config();
    cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
    let c_inv = CReceiver::new(12, |cfg| cfg.get_mut::<RxConfig>().serialrx_inverted = 1);
    let settings_inv = Fport::settings(cfg_inv.get::<RxConfig>());
    assert_eq!(
        settings_inv.inverted,
        c_inv.fc.uart_settings(0).expect("UART1 offen").2 & 1 != 0
    );
    assert!(settings_inv.inverted);

    let mut cfg_hd = test_config();
    cfg_hd.get_mut::<RxConfig>().halfDuplex = 1;
    let c_hd = CReceiver::new(12, |cfg| cfg.get_mut::<RxConfig>().halfDuplex = 1);
    let settings_hd = Fport::settings(cfg_hd.get::<RxConfig>());
    assert_eq!(
        settings_hd.half_duplex,
        c_hd.fc.uart_settings(0).expect("UART1 offen").2 & 8 != 0
    );
    assert!(settings_hd.half_duplex);
}

#[test]
fn initial_channels_with_other_midrc() {
    for &midrc in &[1000u16, 2000] {
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().midrc = midrc;
        let rust = Fport::new(cfg.get::<RxConfig>());
        let c = CReceiver::new(12, |cfg| cfg.get_mut::<RxConfig>().midrc = midrc);
        for ch in 0..Fport::CHANNELS {
            assert_eq!(
                rust.raw(ch).to_bits(),
                c.raw(ch as u8).to_bits(),
                "midrc {midrc} Kanal {ch}"
            );
        }
        assert_eq!(rust.frame_time_us(), c.frame_time());
    }
}

#[test]
fn flags_and_frame_time() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut now = 10_000u32;

    let last = feed_frame(
        &mut rust,
        &c,
        &build_control(&[1000; 16], 0, 50),
        now,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE, "guter Rahmen");
    assert_eq!(rust.frame_time_us(), now);
    assert_eq!(c.frame_time(), now);
    // RSSI: scaleRange(50, 0, 100, 0, 1023) = 511 (geglattet).
    assert_eq!(
        link.rssi,
        Some(Report::Filtered(1023 * 50 / 100)),
        "RSSI nach gutem Rahmen"
    );
    now += 4_000;

    let last = feed_frame(
        &mut rust,
        &c,
        &build_control(&[1000; 16], 0b0100, 50),
        now,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::DROPPED, "Signalverlust");
    assert_eq!(
        rust.frame_time_us(),
        10_000,
        "verworfener Rahmen darf die Zeit nicht setzen"
    );
    now += 4_000;

    let last = feed_frame(
        &mut rust,
        &c,
        &build_control(&[1000; 16], 0b1000, 50),
        now,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::FAILSAFE, "Failsafe");
    assert_eq!(
        rust.frame_time_us(),
        10_000,
        "Failsafe-Rahmen darf die Zeit nicht setzen"
    );
    now += 4_000;

    // Digitale Kanale aus Flagbits 0 und 1.
    let last = feed_frame(
        &mut rust,
        &c,
        &build_control(&[1000; 16], 0b0011, 37),
        now,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE, "Flagbits 0 und 1");
    assert_eq!(rust.raw(16).to_bits(), channel_us(1812).to_bits());
    assert_eq!(rust.raw(17).to_bits(), channel_us(1812).to_bits());
    assert_eq!(
        link.rssi,
        Some(Report::Filtered(1023 * 37 / 100)),
        "RSSI 37"
    );
    assert!(counters.0 > 0, "kein fertiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
}

#[test]
fn rssi_expires_after_500_ms() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    feed_frame(
        &mut rust,
        &c,
        &build_control(&[1000; 16], 0, 50),
        10_000,
        60,
        &mut link,
        &mut (0, 0),
        &mut step,
    );
    assert_eq!(link.rssi, Some(Report::Filtered(1023 * 50 / 100)));
    // Genau 500 ms spaeter: noch kein Ablauf (500 ist nicht > 500).
    let _ = feed_byte(&mut rust, &c, 511_999, 0x00, &mut link, step);
    step += 1;
    assert_eq!(
        link.rssi,
        Some(Report::Filtered(1023 * 50 / 100)),
        "bei 500 ms darf der RSSI nicht ablaufen"
    );
    // 501 ms spaeter: Ablauf, RSSI wird direkt auf 0 gesetzt.
    let _ = feed_byte(&mut rust, &c, 512_000, 0x00, &mut link, step);
    step += 1;
    assert_eq!(
        link.rssi,
        Some(Report::Direct(0)),
        "nach 501 ms muss der RSSI ablaufen"
    );
    // Ein weiterer Aufruf darf den Ablauf nicht wiederholen.
    let _ = feed_byte(&mut rust, &c, 513_000, 0x00, &mut link, step);
    assert_eq!(
        link.rssi,
        Some(Report::Direct(0)),
        "Ablauf darf nicht wiederholt werden"
    );
}

#[test]
fn telemetry_and_unknown_frames_are_pending() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut now = 10_000u32;

    // Telemetrie-Anfrage (Typ 0x01, Laenge 8, Daten-ID 0x10).
    let last = feed_frame(
        &mut rust,
        &c,
        &build_telemetry_request(0x10, 0x1234, 42),
        now,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(
        last,
        status::PENDING,
        "Telemetrie-Anfrage darf nichts melden"
    );
    assert_eq!(link, LinkReport::default());
    now += 4_000;

    // Telemetrie-Anfrage mit falscher Laenge (9 statt 8).
    let payload = [9u8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    let last = feed_frame(
        &mut rust,
        &c,
        &build_wire(&payload),
        now,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::PENDING, "falsche Telemetrie-Laenge");
    now += 4_000;

    // Unbekannter Typ 0x81 (Telemetrie-Antwort).
    let payload = [8u8, 0x81, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    let last = feed_frame(
        &mut rust,
        &c,
        &build_wire(&payload),
        now,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::PENDING, "unbekannter Typ");
}

#[test]
fn valid_corrupted_truncated_duplicate_stretched() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x880_5001);
    let mut counters = (0usize, 0usize);
    let mut aborted = 0usize;
    let mut step = 0usize;
    let mut now = 10_000u32;

    for _ in 0..500 {
        let raw: [u16; 16] = std::array::from_fn(|_| rng.range(0, 2047) as u16);
        feed_frame(
            &mut rust,
            &c,
            &build_control(&raw, rng.byte(), rng.byte()),
            now,
            60,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Beschadigte Rahmen: ein Byte im Nutzeintrag geaendert (Pruefsumme falsch).
    for _ in 0..20 {
        let mut wire = build_control(&[1000; 16], 0, 50);
        wire[5] ^= 0x55;
        let last = feed_frame(
            &mut rust,
            &c,
            &wire,
            now,
            60,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(
            last,
            status::PENDING,
            "beschadigter Rahmen muss PENDING bleiben"
        );
        now += 4_000;
    }

    // Falsche Laenge im ersten Byte.
    let mut wire = build_control(&[1000; 16], 0, 50);
    wire[1] = 24;
    let last = feed_frame(
        &mut rust,
        &c,
        &wire,
        now,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::PENDING, "falsche Laenge muss PENDING bleiben");
    now += 4_000;

    // Abgeschnittene Rahmen: nur die Haelfte, dann ein neuer Rahmen.
    for _ in 0..10 {
        let wire = build_control(&[1000; 16], 0, 50);
        let half = wire.len() / 2;
        for (i, &b) in wire[..half].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 60 * i as u32, b, &mut link, step);
            step += 1;
        }
        aborted += 1;
        now += 4_000;
        feed_frame(
            &mut rust,
            &c,
            &build_control(&[1000; 16], 0, 50),
            now,
            60,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Duplikate: derselbe Rahmen zweimal hintereinander.
    let wire = build_control(&[1000; 16], 0, 50);
    feed_frame(
        &mut rust,
        &c,
        &wire,
        now,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    let last = feed_frame(
        &mut rust,
        &c,
        &wire,
        now,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE, "Duplikat muss fertig werden");
    now += 4_000;

    // Zeitgedehnte Rahmen: Pause ueber 3500 us mitten im Rahmen.
    for _ in 0..10 {
        let wire = build_control(&[1000; 16], 0, 50);
        let half = wire.len() / 2;
        for (i, &b) in wire[..half].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 60 * i as u32, b, &mut link, step);
            step += 1;
        }
        aborted += 1;
        let rest_start = now + half as u32 * 60 + 4_000;
        let mut last = status::PENDING;
        for (i, &b) in wire[half..].iter().enumerate() {
            last = feed_byte(
                &mut rust,
                &c,
                rest_start + 60 * i as u32,
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        assert_eq!(last, status::PENDING, "gedehnter Rahmen muss abbrechen");
        now = rest_start + 4_000;
        feed_frame(
            &mut rust,
            &c,
            &build_control(&[1000; 16], 0, 50),
            now,
            60,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Verworfener Rahmen: Signalverlust-Flag (Bit 2).
    for _ in 0..5 {
        let last = feed_frame(
            &mut rust,
            &c,
            &build_control(&[1000; 16], 0b0100, 50),
            now,
            60,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(
            last,
            status::COMPLETE | status::DROPPED,
            "Signalverlust muss verwerfen"
        );
        now += 4_000;
    }

    // Mullbytes.
    for _ in 0..100 {
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
        step += 1;
        now += 120;
    }

    assert!(counters.0 > 0, "kein fertiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
    assert!(aborted > 0, "kein abgebrochener Rahmen");
}

#[test]
fn frame_timeout_boundary() {
    // Die Grenze gilt ab Rahmenstart: Restbyte genau 3500 us nach Start
    // darf noch gespeichert werden, Restbyte 3501 us nach Start bricht ab.
    // Restbytes werden zum selben Zeitpunkt gefuehrt, damit der Rahmen
    // nach dem Grenzbyte nicht sofort erneut ueber die Grenze geht.
    for &boundary in &[3_500u32, 3_501] {
        let (mut rust, c, mut link) = make();
        let wire = build_control(&[1000; 16], 0, 50);
        let half = wire.len() / 2;
        let mut step = 0usize;
        for (i, &b) in wire[..half].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 60 * i as u32, b, &mut link, step);
            step += 1;
        }
        let mut last = status::PENDING;
        for &b in &wire[half..] {
            last = feed_byte(&mut rust, &c, 10_000 + boundary, b, &mut link, step);
            step += 1;
        }
        if boundary == 3_500 {
            assert_eq!(last, status::COMPLETE, "3500 us muss weiterlaufen");
        } else {
            assert_ne!(last, status::COMPLETE, "3501 us muss abbrechen");
        }
    }
}

#[test]
fn escaped_marker_and_escape_bytes() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    // Kanale, deren gepackte Bytes die Markierung und das Escape-Byte enthalten.
    let raw: [u16; 16] = [
        0x7E, 0x7D, 2047, 0, 1024, 512, 1234, 2047, 173, 1812, 999, 1, 2046, 42, 777, 0,
    ];
    let last = feed_frame(
        &mut rust,
        &c,
        &build_control(&raw, 0, 100),
        10_000,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(
        last,
        status::COMPLETE,
        "escapete Bytes muessen decodiert werden"
    );
    assert_eq!(link.rssi, Some(Report::Filtered(1023)), "RSSI 100");
}

/// Bytes ohne Status, dann Status-Aufrufe zum selben Zeitpunkt gegen C.
fn feed_bytes_only(rust: &mut Fport, c: &CReceiver, wire: &[u8], start: u32, step_us: u32) -> u32 {
    let mut last = start;
    for (i, &b) in wire.iter().enumerate() {
        last = start.wrapping_add(step_us * i as u32);
        rust.byte(last, b);
        c.byte(u64::from(last), b);
    }
    last
}

fn check_status(rust: &mut Fport, c: &CReceiver, now: u32, link: &mut LinkReport) -> u8 {
    let r_status = rust.status(now, link);
    let c_status = c.status();
    assert_eq!(r_status, c_status, "Status bei {now}");
    for ch in 0..Fport::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Kanal {ch} bei {now}"
        );
    }
    assert_eq!(rust.frame_time_us(), c.frame_time(), "Rahmenzeit bei {now}");
    r_status
}

#[test]
fn queued_frames_fill_ring() {
    let (mut rust, c, mut link) = make();
    feed_bytes_only(
        &mut rust,
        &c,
        &build_control(&[1000; 16], 0, 50),
        10_000,
        60,
    );
    feed_bytes_only(
        &mut rust,
        &c,
        &build_control(&[1200; 16], 0, 60),
        20_000,
        60,
    );
    let last = feed_bytes_only(
        &mut rust,
        &c,
        &build_control(&[1400; 16], 0, 70),
        30_000,
        60,
    );
    assert_eq!(
        check_status(&mut rust, &c, last, &mut link),
        status::COMPLETE
    );
    assert_eq!(rust.frame_time_us(), 10_000);
    assert_eq!(
        check_status(&mut rust, &c, last, &mut link),
        status::COMPLETE
    );
    assert_eq!(rust.frame_time_us(), 20_000);
    assert_eq!(
        check_status(&mut rust, &c, last, &mut link),
        status::PENDING,
        "dritte Rahmen sollte verworfen sein"
    );
    assert_eq!(
        check_status(&mut rust, &c, last, &mut link),
        status::PENDING
    );
    let last = feed_bytes_only(
        &mut rust,
        &c,
        &build_control(&[1600; 16], 0, 80),
        40_000,
        60,
    );
    assert_eq!(
        check_status(&mut rust, &c, last, &mut link),
        status::COMPLETE
    );
    assert_eq!(rust.frame_time_us(), 40_000);
}

#[test]
fn first_data_byte_after_long_pause_still_aborts_on_next_byte() {
    // Die Timeout-Grenze bezieht sich auf den Rahmenstart, nicht auf das
    // letzte Byte: erst mit framePosition > 1 wird abgebrochen.
    let (mut rust, c, mut link) = make();
    let wire = build_control(&[1000; 16], 0, 50);
    let mut step = 0usize;
    feed_byte(&mut rust, &c, 10_000, wire[0], &mut link, step);
    step += 1;
    let mut last = status::PENDING;
    for &b in &wire[1..] {
        last = feed_byte(&mut rust, &c, 14_000, b, &mut link, step);
        step += 1;
    }
    assert_eq!(
        last,
        status::PENDING,
        "nach 4000 us ab Rahmenstart abgebrochen"
    );
}

#[test]
fn telemetry_read_null_and_delay() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    feed_frame(
        &mut rust,
        &c,
        &build_telemetry_request(0x30, 1, 2),
        10_000,
        60,
        &mut link,
        &mut (0, 0),
        &mut step,
    );
    // Schliessende Marke war bei 10_600; erst ab 11_100 ist die 500-us-Frist erreicht.
    let s = feed_byte(&mut rust, &c, 11_200, 0x00, &mut link, step);
    step += 1;
    assert_eq!(
        s,
        status::PROCESSING_REQUIRED,
        "READ-Anfrage muss nach 500 us PROCESSING melden"
    );
    feed_frame(
        &mut rust,
        &c,
        &build_telemetry_request(0x00, 0, 0),
        12_000,
        60,
        &mut link,
        &mut (0, 0),
        &mut step,
    );
    feed_frame(
        &mut rust,
        &c,
        &build_telemetry_request(0x00, 0, 0),
        13_000,
        60,
        &mut link,
        &mut (0, 0),
        &mut step,
    );
    feed_frame(
        &mut rust,
        &c,
        &build_telemetry_request(0x00, 0, 0),
        14_000,
        60,
        &mut link,
        &mut (0, 0),
        &mut step,
    );
    // Letzte Schliessende Marke bei 14_600; erst ab 15_100 ist die Frist erreicht.
    let s = feed_byte(&mut rust, &c, 15_200, 0x00, &mut link, step);
    assert_eq!(s, status::PROCESSING_REQUIRED);
}

#[test]
fn repeated_status_after_frame() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    let mut counters = (0usize, 0usize);
    let last_now = feed_frame(
        &mut rust,
        &c,
        &build_control(&[1000; 16], 0, 50),
        10_000,
        60,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last_now, status::COMPLETE);
    assert_eq!(
        check_status(&mut rust, &c, 10_000 + 60 * 30, &mut link),
        status::PENDING
    );
    assert_eq!(
        check_status(&mut rust, &c, 10_000 + 60 * 30, &mut link),
        status::PENDING
    );
}

#[test]
fn frame_at_time_wrap() {
    let (mut rust, c, mut link) = make();
    let wire = build_control(&[1000; 16], 0, 50);
    let start = 0xFFFF_F000u32;
    let mut last = status::PENDING;
    for (i, &b) in wire.iter().enumerate() {
        last = feed_byte(
            &mut rust,
            &c,
            start.wrapping_add(60 * i as u32),
            b,
            &mut link,
            i,
        );
    }
    assert_eq!(last, status::COMPLETE, "Rahmen ueber die Zeitwende");
    assert_eq!(rust.frame_time_us(), start);
    assert_eq!(c.frame_time(), start);
}

#[test]
fn null_consecutive_reset_is_observable() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    // Drei NULL-Rahmen, jeweils mit 600 us Pause, damit hasTelemetryRequest
    // jeweils durch die 500-us-Frist geloescht wird. Der dritte NULL muss
    // (consecutive >= 2) den Zaehler zuruecksetzen statt has zu setzen.
    for round in 0..3 {
        let start = 10_000 + round * 2_000;
        feed_frame(
            &mut rust,
            &c,
            &build_telemetry_request(0x00, 0, 0),
            start,
            60,
            &mut link,
            &mut (0, 0),
            &mut step,
        );
        let s = feed_byte(&mut rust, &c, start + 1_200, 0x00, &mut link, step);
        step += 1;
        if round < 2 {
            assert_eq!(
                s,
                status::PROCESSING_REQUIRED,
                "NULL {round} meldet PROCESSING"
            );
        } else {
            assert_eq!(s, status::PENDING, "dritter NULL setzt has nicht");
        }
    }
}

#[test]
fn oversize_boundary_27_and_28() {
    for count in [27u32, 28u32] {
        let (mut rust, c, mut link) = make();
        let mut wire = vec![0x7E];
        wire.extend(std::iter::repeat_n(0x01, count as usize));
        wire.push(0x7E);
        let mut last = status::PENDING;
        for (i, &b) in wire.iter().enumerate() {
            last = feed_byte(&mut rust, &c, 10_000 + 60 * i as u32, b, &mut link, i);
        }
        assert_eq!(last, status::PENDING, "{count} Datenbyte");
    }
}

#[test]
fn failsafe_frame_updates_channels_but_not_frame_time() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    let last = feed_frame(
        &mut rust,
        &c,
        &build_control(&[1000; 16], 0, 50),
        10_000,
        60,
        &mut link,
        &mut (0, 0),
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    let last = feed_frame(
        &mut rust,
        &c,
        &build_control(&[1200; 16], 0b1000, 60),
        20_000,
        60,
        &mut link,
        &mut (0, 0),
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::FAILSAFE);
    assert_eq!(
        rust.frame_time_us(),
        10_000,
        "Failsafe darf Rahmenzeit nicht aktualisieren"
    );
    assert_eq!(c.frame_time(), 10_000);
}

#[test]
fn telemetry_write_and_unknown_id() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    feed_frame(
        &mut rust,
        &c,
        &build_telemetry_request(0x31, 1, 2),
        10_000,
        60,
        &mut link,
        &mut (0, 0),
        &mut step,
    );
    let s = feed_byte(&mut rust, &c, 11_200, 0x00, &mut link, step);
    step += 1;
    assert_eq!(s, status::PROCESSING_REQUIRED, "WRITE wie READ");
    feed_frame(
        &mut rust,
        &c,
        &build_telemetry_request(0x20, 0, 0),
        13_000,
        60,
        &mut link,
        &mut (0, 0),
        &mut step,
    );
    let s = feed_byte(&mut rust, &c, 14_200, 0x00, &mut link, step);
    assert_eq!(
        s,
        status::PROCESSING_REQUIRED,
        "mspPayload bleibt, unbekannte ID aendert nichts"
    );
}

#[test]
fn random_bytes_match_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x880_200_000);
    let mut now = 1_000u32;
    for step in 0..200_000 {
        now = now.wrapping_add(rng.range(0, 3_000));
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
    }
}
