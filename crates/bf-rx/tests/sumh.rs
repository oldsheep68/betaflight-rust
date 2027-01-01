// SPDX-License-Identifier: GPL-3.0-or-later
//! T-862: SUMH gegen den C-Code, Byte für Byte.

use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_rx::frame::{status, LinkReport};
use bf_rx::sumh::Sumh;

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

/// SUMH-Rahmen: Syncbyte, zwei freie Byte, 8 Kanäle (hohes Byte
/// zuerst), Nullbyte an Position 19 und freies letztes Byte.
fn build_frame(channels: &[u16; 8], last: u8) -> [u8; 21] {
    let mut frame = [0u8; 21];
    frame[0] = 0xA8;
    for (i, &ch) in channels.iter().enumerate() {
        frame[(i << 1) + 3] = (ch >> 8) as u8;
        frame[(i << 1) + 4] = (ch & 0xFF) as u8;
    }
    frame[20] = last;
    frame
}

/// Erwarteter Kanalwert für definierte Werte (>= 2400): die C-Rechnung
/// `wert / 6.4f - 375` in `uint32_t` (nichtnegativ).
fn expected_raw(value: u16) -> f32 {
    (value as f32 / 6.4 - 375.0) as u32 as f32
}

fn make() -> (Sumh, CReceiver, LinkReport) {
    let cfg = test_config();
    let rust = Sumh::new(cfg.get::<bf_config::gen_pg::RxConfig>());
    let c = CReceiver::new(4, |_| ());
    (rust, c, LinkReport::default())
}

/// Ein Byte in beide Decoder, danach Status und Rahmenzeit vergleichen.
/// Kanäle nur bei `COMPLETE` (negativere Werte sind in C nicht definiert).
fn feed_byte(
    rust: &mut Sumh,
    c: &CReceiver,
    now: u32,
    b: u8,
    link: &mut LinkReport,
    step: usize,
    shadow: &mut Shadow,
) -> u8 {
    shadow.observe(now, b);
    rust.byte(now, b);
    c.byte(u64::from(now), b);
    let r_status = rust.status(now, link);
    let c_status = c.status();
    assert_eq!(r_status, c_status, "Status an Schritt {step}");
    assert_eq!(
        rust.frame_time_us(),
        c.frame_time(),
        "Rahmenzeit an Schritt {step}"
    );
    assert_eq!(rust.frame_time_us(), 0, "SUMH setzt die Rahmenzeit nie");
    if r_status == status::COMPLETE {
        for ch in 0..Sumh::CHANNELS {
            let value = (((shadow.frame[(ch << 1) + 3] as u32) << 8)
                + shadow.frame[(ch << 1) + 4] as u32) as f32
                / 6.4
                - 375.0;
            if value < 0.0 {
                continue; // in C nicht definiert, aus dem Vergleich ausnehmen
            }
            assert_eq!(
                rust.raw(ch).to_bits(),
                c.raw(ch as u8).to_bits(),
                "Kanal {ch} an Schritt {step}"
            );
        }
    }
    r_status
}

/// Schatten des Rahmens, damit im Zufallstest Kanäle mit negativer
/// Rechnung (C: nicht definiert) aus dem Vergleich ausgenommen werden.
struct Shadow {
    frame: [u8; 21],
    position: u8,
    time_last: u32,
}

impl Shadow {
    fn new() -> Self {
        Self {
            frame: [0; 21],
            position: 0,
            time_last: 0,
        }
    }
    fn observe(&mut self, now: u32, b: u8) {
        if now.wrapping_sub(self.time_last) > 5000 {
            self.position = 0;
        }
        self.time_last = now;
        self.frame[self.position as usize] = b;
        if self.position == 20 {
            // letzte Position bleibt stehen
        } else {
            self.position += 1;
        }
    }
}

/// Zähler: (gültig, verworfen). Nur der Status des letzten Bytes zählt:
/// `COMPLETE` ist gültig, sonst verworfen.
#[allow(clippy::too_many_arguments)]
fn feed_frame(
    rust: &mut Sumh,
    c: &CReceiver,
    frame: &[u8; 21],
    start: u32,
    step_us: u32,
    link: &mut LinkReport,
    counters: &mut (usize, usize),
    step: &mut usize,
    shadow: &mut Shadow,
) -> u8 {
    let mut last = status::PENDING;
    for (i, &b) in frame.iter().enumerate() {
        last = feed_byte(rust, c, start + step_us * i as u32, b, link, *step, shadow);
        *step += 1;
    }
    if last == status::COMPLETE {
        counters.0 += 1;
    } else {
        counters.1 += 1;
    }
    last
}

#[test]
fn initial_channels_and_settings() {
    let (mut rust, c, mut link) = make();
    assert_eq!(c.channel_count(), Sumh::CHANNELS as u8);
    assert_eq!(Sumh::CHANNELS, 8);
    for ch in 0..Sumh::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Startkanal {ch}"
        );
        assert_eq!(rust.raw(ch), 0.0);
    }
    assert_eq!(rust.frame_time_us(), c.frame_time());
    assert_eq!(rust.status(0, &mut link), status::PENDING);
    assert_eq!(rust.raw(Sumh::CHANNELS), 0.0);
    assert_eq!(rust.raw(100), 0.0);
    assert!(c.process());
    assert_eq!(link, LinkReport::default());

    let cfg = test_config();
    let settings = Sumh::settings(cfg.get::<bf_config::gen_pg::RxConfig>());
    let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(settings.baud, baud);
    assert_eq!(settings.baud, 115_200);
    assert_eq!(settings.tx, mode & 2 != 0);
    assert_eq!(settings.two_stop_bits, options & 2 != 0);
    assert_eq!(settings.even_parity, options & 4 != 0);
    assert_eq!(settings.inverted, options & 1 != 0);
    assert_eq!(settings.half_duplex, options & 8 != 0);
    assert_eq!(settings.push_pull, options & 16 != 0);

    // `halfDuplex` wird in SUMH nicht gesetzt.
    let mut cfg_hd = test_config();
    cfg_hd.get_mut::<bf_config::gen_pg::RxConfig>().halfDuplex = 1;
    let c_hd = CReceiver::new(4, |cfg| {
        cfg.get_mut::<bf_config::gen_pg::RxConfig>().halfDuplex = 1
    });
    let settings_hd = Sumh::settings(cfg_hd.get::<bf_config::gen_pg::RxConfig>());
    assert_eq!(
        settings_hd.half_duplex,
        c_hd.fc.uart_settings(0).expect("UART1 offen").2 & 8 != 0
    );
    assert!(!settings_hd.half_duplex);

    let mut cfg_inv = test_config();
    cfg_inv
        .get_mut::<bf_config::gen_pg::RxConfig>()
        .serialrx_inverted = 1;
    let c_inv = CReceiver::new(4, |cfg| {
        cfg.get_mut::<bf_config::gen_pg::RxConfig>()
            .serialrx_inverted = 1
    });
    let settings_inv = Sumh::settings(cfg_inv.get::<bf_config::gen_pg::RxConfig>());
    assert_eq!(
        settings_inv.inverted,
        c_inv.fc.uart_settings(0).expect("UART1 offen").2 & 1 != 0
    );
    assert!(settings_inv.inverted);
}

#[test]
fn valid_frames_channel_values() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut shadow = Shadow::new();
    let mut now = 10_000u32;

    // Definierte Werte (>= 2400): alle Kanäle exakt wie in C.
    let channels: [u16; 8] = [2400, 3000, 4096, 10000, 20000, 32768, 65535, 2400];
    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(&channels, 0),
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
        &mut shadow,
    );
    assert_eq!(last, status::COMPLETE);
    for (ch, &v) in channels.iter().enumerate() {
        assert_eq!(rust.raw(ch), expected_raw(v), "Kanal {ch}");
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Kanal {ch} gegen C"
        );
    }
    now += 8_000;

    // Letztes Byte ist frei: ein anderer Wert darf nicht verwerfen.
    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(&channels, 0xFF),
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
        &mut shadow,
    );
    assert_eq!(
        last,
        status::COMPLETE,
        "letztes Byte ist im Original ungetestet"
    );
    now += 8_000;

    // Falsches Syncbyte: verworfen.
    let mut bad = build_frame(&channels, 0);
    bad[0] = 0x55;
    let last = feed_frame(
        &mut rust,
        &c,
        &bad,
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
        &mut shadow,
    );
    assert_eq!(last, status::PENDING, "falsches Syncbyte muss verwerfen");
    now += 8_000;

    // Byte 19 ungleich 0: verworfen.
    let mut bad = build_frame(&channels, 0);
    bad[19] = 1;
    let last = feed_frame(
        &mut rust,
        &c,
        &bad,
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
        &mut shadow,
    );
    assert_eq!(last, status::PENDING, "Byte 19 ungleich 0 muss verwerfen");

    assert!(counters.0 > 0, "kein gültiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
    assert_eq!(
        link,
        LinkReport::default(),
        "SUMH muss den Bericht unverändert lassen"
    );
}

#[test]
fn negative_channel_values_become_zero() {
    // Nur Rust: die C-Umwandlung negativer Werte ist nicht definiert.
    let cfg = test_config();
    let mut rust = Sumh::new(cfg.get::<bf_config::gen_pg::RxConfig>());
    let mut link = LinkReport::default();
    let now = 10_000u32;
    let frame = build_frame(&[1000; 8], 0);
    let mut last = status::PENDING;
    for (i, &b) in frame.iter().enumerate() {
        rust.byte(now + 120 * i as u32, b);
        last = rust.status(now + 120 * i as u32, &mut link);
    }
    assert_eq!(last, status::COMPLETE);
    for ch in 0..Sumh::CHANNELS {
        assert_eq!(rust.raw(ch), 0.0, "negativer Kanal {ch} muss 0 werden");
    }
}

#[test]
fn last_byte_retriggers_completion() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut shadow = Shadow::new();
    let frame = build_frame(&[10000; 8], 0x00);
    let last = feed_frame(
        &mut rust,
        &c,
        &frame,
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
        &mut shadow,
    );
    assert_eq!(last, status::COMPLETE);
    // Position bleibt bei 20: ein neues letztes Byte setzt `frame_done`
    // erneut, die ersten 20 Byte bleiben unverändert.
    let last = feed_byte(
        &mut rust,
        &c,
        10_000 + 21 * 120,
        0xFF,
        &mut link,
        step,
        &mut shadow,
    );
    assert_eq!(
        last,
        status::COMPLETE,
        "letztes Byte muss erneut fertig melden"
    );
    assert_eq!(rust.raw(0), expected_raw(10000));
}

#[test]
fn valid_corrupted_truncated_duplicate_stretched() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x862_5001);
    let mut counters = (0usize, 0usize);
    let mut aborted = 0usize;
    let mut step = 0usize;
    let mut shadow = Shadow::new();
    let mut now = 10_000u32;

    for _ in 0..500 {
        let channels: [u16; 8] = std::array::from_fn(|_| rng.range(2400, 65535) as u16);
        feed_frame(
            &mut rust,
            &c,
            &build_frame(&channels, rng.byte()),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
            &mut shadow,
        );
        now += 8_000;
    }

    // Verfälschte Rahmen: Syncbyte und Byte 19.
    for _ in 0..20 {
        let mut frame = build_frame(&[10000; 8], 0);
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
            &mut shadow,
        );
        assert_eq!(last, status::PENDING, "Syncbyte muss verwerfen");
        now += 8_000;
    }
    for _ in 0..20 {
        let mut frame = build_frame(&[10000; 8], 0);
        frame[19] = rng.byte() | 1;
        let last = feed_frame(
            &mut rust,
            &c,
            &frame,
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
            &mut shadow,
        );
        assert_eq!(last, status::PENDING, "Byte 19 muss verwerfen");
        now += 8_000;
    }

    // Abgeschnittene Rahmen: nur 10 Byte, dann ein neuer Rahmen.
    for _ in 0..10 {
        let frame = build_frame(&[10000; 8], 0);
        for (i, &b) in frame[..10].iter().enumerate() {
            feed_byte(
                &mut rust,
                &c,
                now + 120 * i as u32,
                b,
                &mut link,
                step,
                &mut shadow,
            );
            step += 1;
        }
        aborted += 1;
        now += 8_000;
        feed_frame(
            &mut rust,
            &c,
            &build_frame(&[10000; 8], 0),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
            &mut shadow,
        );
        now += 8_000;
    }

    // Duplikate: derselbe Rahmen zweimal hintereinander.
    let frame = build_frame(&[10000; 8], 0);
    feed_frame(
        &mut rust,
        &c,
        &frame,
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
        &mut shadow,
    );
    now += 8_000;
    feed_frame(
        &mut rust,
        &c,
        &frame,
        now,
        120,
        &mut link,
        &mut counters,
        &mut step,
        &mut shadow,
    );
    now += 8_000;

    // Zeitgedehnte Rahmen: Pause über 5000 µs mitten im Rahmen.
    for _ in 0..10 {
        let frame = build_frame(&[10000; 8], 0);
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(
                &mut rust,
                &c,
                now + 120 * i as u32,
                b,
                &mut link,
                step,
                &mut shadow,
            );
            step += 1;
        }
        aborted += 1;
        let rest_start = now + 13 * 120 + 6_000;
        let mut last = status::PENDING;
        for (i, &b) in frame[13..].iter().enumerate() {
            last = feed_byte(
                &mut rust,
                &c,
                rest_start + 120 * i as u32,
                b,
                &mut link,
                step,
                &mut shadow,
            );
            step += 1;
        }
        assert_eq!(last, status::PENDING, "gedehnter Rahmen muss abbrechen");
        now = rest_start + 6_000;
        feed_frame(
            &mut rust,
            &c,
            &build_frame(&[10000; 8], 0),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
            &mut shadow,
        );
        now += 8_000;
    }

    // Müllbytes.
    for _ in 0..100 {
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step, &mut shadow);
        step += 1;
        now += 120;
    }

    assert!(counters.0 > 0, "kein gültiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
    assert!(aborted > 0, "kein abgebrochener Rahmen");
    assert_eq!(
        link,
        LinkReport::default(),
        "SUMH muss den Bericht unverändert lassen"
    );
}

#[test]
fn gap_boundary() {
    // Pause exakt 5000 µs: noch kein Abbruch (Zeitdifferenz mit `u32`).
    {
        let (mut rust, c, mut link) = make();
        let mut shadow = Shadow::new();
        let frame = build_frame(&[10000; 8], 0);
        let mut step = 0usize;
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(
                &mut rust,
                &c,
                10_000 + 120 * i as u32,
                b,
                &mut link,
                step,
                &mut shadow,
            );
            step += 1;
        }
        let last_byte = 10_000 + 12 * 120;
        let mut last = status::PENDING;
        for &b in &frame[13..] {
            last = feed_byte(
                &mut rust,
                &c,
                last_byte + 5000,
                b,
                &mut link,
                step,
                &mut shadow,
            );
            step += 1;
        }
        assert_eq!(last, status::COMPLETE, "5000 µs muss weiterlaufen");
    }
    // Pause 5001 µs: Abbruch.
    {
        let (mut rust, c, mut link) = make();
        let mut shadow = Shadow::new();
        let frame = build_frame(&[10000; 8], 0);
        let mut step = 0usize;
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(
                &mut rust,
                &c,
                10_000 + 120 * i as u32,
                b,
                &mut link,
                step,
                &mut shadow,
            );
            step += 1;
        }
        let last_byte = 10_000 + 12 * 120;
        let mut last = status::PENDING;
        for &b in &frame[13..] {
            last = feed_byte(
                &mut rust,
                &c,
                last_byte + 5001,
                b,
                &mut link,
                step,
                &mut shadow,
            );
            step += 1;
        }
        assert_ne!(last, status::COMPLETE, "5001 µs muss abbrechen");
    }
}

#[test]
fn random_bytes_match_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x862_200_000);
    let mut shadow = Shadow::new();
    let mut now = 1_000u32;
    for step in 0..200_000 {
        now = now.wrapping_add(rng.range(0, 6_000));
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step, &mut shadow);
    }
}
