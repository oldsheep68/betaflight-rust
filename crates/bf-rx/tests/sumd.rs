// SPDX-License-Identifier: GPL-3.0-or-later
//! T-862: SUMD gegen den C-Code, Byte für Byte.

use bf_common::crc::crc16_ccitt_update;
use bf_config::gen_pg::RxConfig;
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_rx::frame::{status, LinkReport};
use bf_rx::sumd::Sumd;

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

/// SUMD-Rahmen: Syncbyte, Zustand, Kanalzahl, Kanäle (hohes Byte
/// zuerst) und CCITT-Prüfsumme über Kopf und Kanäle.
fn build_frame(state: u8, channels: &[u16]) -> Vec<u8> {
    let mut frame = vec![0xA8, state, channels.len() as u8];
    for &ch in channels {
        frame.push((ch >> 8) as u8);
        frame.push((ch & 0xFF) as u8);
    }
    let crc = crc16_ccitt_update(0, &frame);
    frame.push((crc >> 8) as u8);
    frame.push((crc & 0xFF) as u8);
    frame
}

fn make() -> (Sumd, CReceiver, LinkReport) {
    let cfg = test_config();
    let rust = Sumd::new(cfg.get::<RxConfig>());
    let c = CReceiver::new(3, |_| ());
    (rust, c, LinkReport::default())
}

/// Ein Byte in beide Decoder, danach Status, Kanäle und Rahmenzeit vergleichen.
fn feed_byte(
    rust: &mut Sumd,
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
    for ch in 0..Sumd::CHANNELS {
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

/// Zähler: (gültig, verworfen). Nur der Status des letzten Bytes zählt:
/// `COMPLETE` (auch mit Failsafe) ist gültig, sonst verworfen.
#[allow(clippy::too_many_arguments)]
fn feed_frame(
    rust: &mut Sumd,
    c: &CReceiver,
    frame: &[u8],
    start: u32,
    step_us: u32,
    link: &mut LinkReport,
    counters: &mut (usize, usize),
    step: &mut usize,
) -> u8 {
    let mut last = status::PENDING;
    for (i, &b) in frame.iter().enumerate() {
        last = feed_byte(rust, c, start + step_us * i as u32, b, link, *step);
        *step += 1;
    }
    if last & status::COMPLETE != 0 {
        counters.0 += 1;
    } else {
        counters.1 += 1;
    }
    last
}

#[test]
fn initial_channels_and_settings() {
    let (mut rust, c, mut link) = make();
    assert_eq!(c.channel_count(), Sumd::CHANNELS as u8);
    assert_eq!(Sumd::CHANNELS, 18);
    for ch in 0..Sumd::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Startkanal {ch}"
        );
        assert_eq!(rust.raw(ch), 0.0);
    }
    assert_eq!(rust.frame_time_us(), c.frame_time());
    assert_eq!(rust.status(0, &mut link), status::PENDING);
    assert_eq!(rust.raw(Sumd::CHANNELS), 0.0);
    assert_eq!(rust.raw(100), 0.0);
    assert!(c.process());
    assert_eq!(link, LinkReport::default());

    let cfg = test_config();
    let settings = Sumd::settings(cfg.get::<RxConfig>());
    let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(settings.baud, baud);
    assert_eq!(settings.baud, 115_200);
    assert_eq!(settings.tx, mode & 2 != 0);
    assert_eq!(settings.two_stop_bits, options & 2 != 0);
    assert_eq!(settings.even_parity, options & 4 != 0);
    assert_eq!(settings.inverted, options & 1 != 0);
    assert_eq!(settings.half_duplex, options & 8 != 0);
    assert_eq!(settings.push_pull, options & 16 != 0);

    let mut cfg_inv = test_config();
    cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
    let c_inv = CReceiver::new(3, |cfg| cfg.get_mut::<RxConfig>().serialrx_inverted = 1);
    let settings_inv = Sumd::settings(cfg_inv.get::<RxConfig>());
    assert_eq!(
        settings_inv.inverted,
        c_inv.fc.uart_settings(0).expect("UART1 offen").2 & 1 != 0
    );
    assert!(settings_inv.inverted);

    let mut cfg_hd = test_config();
    cfg_hd.get_mut::<RxConfig>().halfDuplex = 1;
    let c_hd = CReceiver::new(3, |cfg| cfg.get_mut::<RxConfig>().halfDuplex = 1);
    let settings_hd = Sumd::settings(cfg_hd.get::<RxConfig>());
    assert_eq!(
        settings_hd.half_duplex,
        c_hd.fc.uart_settings(0).expect("UART1 offen").2 & 8 != 0
    );
    assert!(settings_hd.half_duplex);
}

#[test]
fn states_and_channel_counts() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut now = 10_000u32;

    // SUMDV1 (0x01) und SUMDV3 (0x03): fertig, Kanäle / 8.
    for &state in &[0x01u8, 0x03] {
        let channels: Vec<u16> = (0..6).map(|i| (i * 250) as u16).collect();
        let last = feed_frame(
            &mut rust,
            &c,
            &build_frame(state, &channels),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(last, status::COMPLETE, "Zustand {state:#X}");
        for (ch, &v) in channels.iter().enumerate() {
            assert_eq!(
                rust.raw(ch),
                v as f32 / 8.0,
                "Zustand {state:#X} Kanal {ch}"
            );
        }
        now += 5_000;
    }

    // Failsafe (0x81): fertig mit Failsafe, Kanäle werden übernommen.
    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(0x81, &[1000; 4]),
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::FAILSAFE);
    assert_eq!(rust.raw(0), 125.0);
    now += 5_000;

    // Unbekannter Zustand: PENDING, Kanäle bleiben unverändert.
    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(0x02, &[2000; 4]),
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::PENDING, "unbekannter Zustand muss verwerfen");
    assert_eq!(rust.raw(0), 125.0);
    now += 5_000;

    // 18 Kanäle: alle Kanäle, Kanal 18 bleibt 0.
    let channels18: Vec<u16> = (0..18).map(|i| (i * 100) as u16).collect();
    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(0x01, &channels18),
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    assert_eq!(rust.raw(17), 1700.0 / 8.0);
    assert_eq!(rust.raw(18), 0.0);
    now += 5_000;

    // 32 Kanäle: nur die ersten 18 werden übernommen.
    let channels32: Vec<u16> = (0..32).map(|i| (i * 100) as u16).collect();
    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(0x03, &channels32),
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    assert_eq!(rust.raw(17), 1700.0 / 8.0);
    assert_eq!(rust.raw(18), 0.0);
    now += 5_000;

    // 0 Kanäle: fertig, Kanäle bleiben unverändert.
    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(0x01, &[]),
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    assert_eq!(rust.raw(17), 1700.0 / 8.0);

    assert!(counters.0 > 0, "kein gültiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
    assert_eq!(
        link,
        LinkReport::default(),
        "SUMD muss den Bericht unverändert lassen"
    );
}

#[test]
fn frame_time_also_on_bad_crc_and_not_on_failsafe() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;

    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(0x01, &[1000; 6]),
        20_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    // Ankunft des letzten Bytes (17 Byte à 120 µs).
    assert_eq!(rust.frame_time_us(), 20_000 + 16 * 120);

    // Failsafe: Rahmenzeit bleibt.
    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(0x81, &[1000; 6]),
        30_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::FAILSAFE);
    assert_eq!(
        rust.frame_time_us(),
        20_000 + 16 * 120,
        "Failsafe darf die Zeit nicht setzen"
    );

    // Falsche Prüfsumme: PENDING, aber die Rahmenzeit wird gesetzt.
    let mut bad = build_frame(0x01, &[1000; 6]);
    let last_index = bad.len() - 1;
    bad[last_index] ^= 1;
    let last = feed_frame(
        &mut rust,
        &c,
        &bad,
        40_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::PENDING, "falsche Prüfsumme muss verwerfen");
    assert_eq!(
        rust.frame_time_us(),
        40_000 + 16 * 120,
        "falsche Prüfsumme setzt die Rahmenzeit trotzdem"
    );
    assert_eq!(
        rust.raw(0),
        125.0,
        "falsche Prüfsumme darf Kanäle nicht ändern"
    );
}

#[test]
fn invalid_channel_count_skips_frame() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut now = 10_000u32;

    // Kanalzahl 33: der Rest (33*2 + 2 = 68 Byte) wird übersprungen,
    // auch Syncbytes im Payload. Danach ein guter Rahmen ohne Lücke.
    let mut last = status::PENDING;
    for (i, &b) in [0xA8u8, 0x01, 33].iter().enumerate() {
        last = feed_byte(&mut rust, &c, now + 120 * i as u32, b, &mut link, step);
        step += 1;
    }
    for j in 0..68 {
        last = feed_byte(
            &mut rust,
            &c,
            now + 120 * (3 + j) as u32,
            0xA8,
            &mut link,
            step,
        );
        step += 1;
    }
    assert_eq!(
        last,
        status::PENDING,
        "übersprungener Rahmen muss PENDING bleiben"
    );
    counters.1 += 1;
    now += 5_000;
    last = feed_frame(
        &mut rust,
        &c,
        &build_frame(0x01, &[1000; 6]),
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE, "Rahmen nach Skip muss fertig sein");
    now += 5_000;

    // Lücke über 4000 µs beendet den Skip früh: nach wenigen
    // übersprungenen Bytes darf ein guter Rahmen sofort kommen.
    for (i, &b) in [0xA8u8, 0x01, 33].iter().enumerate() {
        feed_byte(&mut rust, &c, now + 120 * i as u32, b, &mut link, step);
        step += 1;
    }
    feed_byte(&mut rust, &c, now + 360, 0x00, &mut link, step);
    step += 1;
    now += 5_000;
    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(0x01, &[2000; 6]),
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE, "Lücke muss den Skip beenden");
    assert_eq!(rust.raw(0), 250.0);

    assert!(counters.0 > 0, "kein gültiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
}

#[test]
fn valid_corrupted_truncated_duplicate_stretched() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x862_5001);
    let mut counters = (0usize, 0usize);
    let mut aborted = 0usize;
    let mut step = 0usize;
    let mut now = 10_000u32;

    for _ in 0..500 {
        let channels: Vec<u16> = (0..18).map(|_| rng.range(0, 65535) as u16).collect();
        feed_frame(
            &mut rust,
            &c,
            &build_frame(0x01, &channels),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 5_000;
    }

    // Verfälschte Rahmen: Kanalbyte und Prüfsummenbyte geändert.
    for _ in 0..20 {
        let mut frame = build_frame(0x01, &[1000; 18]);
        frame[10] ^= 1;
        let last = feed_frame(
            &mut rust,
            &c,
            &frame,
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(last, status::PENDING, "Kanalbyte muss verwerfen");
        now += 5_000;
    }
    for _ in 0..20 {
        let mut frame = build_frame(0x01, &[1000; 18]);
        let last_index = frame.len() - 1;
        frame[last_index] ^= 1;
        let last = feed_frame(
            &mut rust,
            &c,
            &frame,
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(last, status::PENDING, "Prüfsumme muss verwerfen");
        now += 5_000;
    }

    // Falsches Syncbyte: verworfen.
    for _ in 0..10 {
        let mut frame = build_frame(0x01, &[1000; 6]);
        frame[0] = 0x00;
        let last = feed_frame(
            &mut rust,
            &c,
            &frame,
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(last, status::PENDING, "falsches Syncbyte muss verwerfen");
        now += 5_000;
    }

    // Abgeschnittene Rahmen: nur die Hälfte, dann ein neuer Rahmen.
    for _ in 0..10 {
        let frame = build_frame(0x01, &[1000; 18]);
        for (i, &b) in frame[..10].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        aborted += 1;
        now += 5_000;
        feed_frame(
            &mut rust,
            &c,
            &build_frame(0x01, &[1000; 18]),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 5_000;
    }

    // Duplikate: derselbe Rahmen zweimal hintereinander.
    let frame = build_frame(0x01, &[1000; 18]);
    feed_frame(
        &mut rust,
        &c,
        &frame,
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 5_000;
    feed_frame(
        &mut rust,
        &c,
        &frame,
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 5_000;

    // Zeitgedehnte Rahmen: Pause über 4000 µs mitten im Rahmen.
    for _ in 0..10 {
        let frame = build_frame(0x01, &[1000; 18]);
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        aborted += 1;
        let rest_start = now + 13 * 120 + 5_000;
        let mut last = status::PENDING;
        for (i, &b) in frame[13..].iter().enumerate() {
            last = feed_byte(
                &mut rust,
                &c,
                rest_start + 120 * i as u32,
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        assert_eq!(last, status::PENDING, "gedehnter Rahmen muss abbrechen");
        now = rest_start + 5_000;
        feed_frame(
            &mut rust,
            &c,
            &build_frame(0x01, &[1000; 18]),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 5_000;
    }

    // Müllbytes.
    for _ in 0..100 {
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
        step += 1;
        now += 120;
    }

    assert!(counters.0 > 0, "kein gültiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
    assert!(aborted > 0, "kein abgebrochener Rahmen");
    assert_eq!(
        link,
        LinkReport::default(),
        "SUMD muss den Bericht unverändert lassen"
    );
}

#[test]
fn gap_boundary() {
    // Pause exakt 4000 µs: noch kein Abbruch.
    {
        let (mut rust, c, mut link) = make();
        let frame = build_frame(0x01, &[1000; 18]);
        let mut step = 0usize;
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        let last_byte = 10_000 + 12 * 120;
        let mut last = status::PENDING;
        for &b in &frame[13..] {
            last = feed_byte(&mut rust, &c, last_byte + 4000, b, &mut link, step);
            step += 1;
        }
        assert_eq!(last, status::COMPLETE, "4000 µs muss weiterlaufen");
    }
    // Pause 4001 µs: Abbruch.
    {
        let (mut rust, c, mut link) = make();
        let frame = build_frame(0x01, &[1000; 18]);
        let mut step = 0usize;
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        let last_byte = 10_000 + 12 * 120;
        let mut last = status::PENDING;
        for &b in &frame[13..] {
            last = feed_byte(&mut rust, &c, last_byte + 4001, b, &mut link, step);
            step += 1;
        }
        assert_ne!(last, status::COMPLETE, "4001 µs muss abbrechen");
    }
}

#[test]
fn random_bytes_match_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x862_200_000);
    let mut now = 1_000u32;
    for step in 0..200_000 {
        now = now.wrapping_add(rng.range(0, 3_000));
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
    }
}
