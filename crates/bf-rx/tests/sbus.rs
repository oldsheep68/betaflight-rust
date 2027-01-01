// SPDX-License-Identifier: GPL-3.0-or-later
//! T-855: SBUS gegen den C-Code, Byte für Byte.

use bf_config::gen_pg::RxConfig;
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_rx::frame::{status, LinkReport};
use bf_rx::sbus::{channel_us, decode_channels, Sbus};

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

/// 16 Kanäle (je 11 Bit, LSB zuerst) plus Flagsbyte, wie `sbusChannels_t`.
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

fn build_frame(raw: &[u16; 16], flags: u8) -> [u8; 25] {
    let data = pack_channels(raw, flags);
    let mut frame = [0u8; 25];
    frame[0] = 0x0F;
    frame[1..24].copy_from_slice(&data);
    frame[24] = 0x00;
    frame
}

fn make() -> (Sbus, CReceiver, LinkReport) {
    let cfg = test_config();
    let rust = Sbus::new(cfg.get::<RxConfig>());
    let c = CReceiver::new(2, |_| ());
    (rust, c, LinkReport::default())
}

/// Ein Byte in beide Decoder, danach Status, Kanäle und Rahmenzeit vergleichen.
fn feed_byte(
    rust: &mut Sbus,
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
    for ch in 0..Sbus::CHANNELS {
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

/// Zähler: (gültig, verworfen). Abgebrochene Rahmen zählen die Aufrufer selbst.
#[allow(clippy::too_many_arguments)]
fn feed_frame(
    rust: &mut Sbus,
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
        if last == status::COMPLETE {
            counters.0 += 1;
        } else if last & status::DROPPED != 0 {
            counters.1 += 1;
        }
    }
    last
}

#[test]
fn initial_channels_and_settings() {
    let (mut rust, c, mut link) = make();
    assert_eq!(c.channel_count(), Sbus::CHANNELS as u8);
    for ch in 0..Sbus::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Startkanal {ch}"
        );
    }
    assert_eq!(rust.frame_time_us(), c.frame_time());
    assert_eq!(rust.status(0, &mut link), status::PENDING);
    assert_eq!(rust.raw(Sbus::CHANNELS), 0.0);
    assert_eq!(rust.raw(100), 0.0);
    // SBUS hat keinen PROCESSING_REQUIRED; `nullProcessFrame` gibt true zurück.
    assert!(c.process());
    assert_eq!(link, LinkReport::default());

    let cfg = test_config();
    let settings = Sbus::settings(cfg.get::<RxConfig>());
    let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(settings.baud, baud);
    assert_eq!(settings.baud, 100_000);
    assert_eq!(settings.tx, mode & 2 != 0);
    assert_eq!(settings.two_stop_bits, options & 2 != 0);
    assert_eq!(settings.even_parity, options & 4 != 0);
    assert_eq!(settings.inverted, options & 1 != 0);
    assert_eq!(settings.half_duplex, options & 8 != 0);
    assert_eq!(settings.push_pull, options & 16 != 0);

    let mut cfg_fast = test_config();
    cfg_fast.get_mut::<RxConfig>().sbus_baud_fast = 1;
    let c_fast = CReceiver::new(2, |cfg| cfg.get_mut::<RxConfig>().sbus_baud_fast = 1);
    let settings_fast = Sbus::settings(cfg_fast.get::<RxConfig>());
    assert_eq!(settings_fast.baud, 200_000);
    assert_eq!(
        settings_fast.baud,
        c_fast.fc.uart_settings(0).expect("UART1 offen").0
    );

    let mut cfg_inv = test_config();
    cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
    let c_inv = CReceiver::new(2, |cfg| cfg.get_mut::<RxConfig>().serialrx_inverted = 1);
    let settings_inv = Sbus::settings(cfg_inv.get::<RxConfig>());
    assert_eq!(
        settings_inv.inverted,
        c_inv.fc.uart_settings(0).expect("UART1 offen").2 & 1 != 0
    );
    assert!(!settings_inv.inverted);

    let mut cfg_hd = test_config();
    cfg_hd.get_mut::<RxConfig>().halfDuplex = 1;
    let c_hd = CReceiver::new(2, |cfg| cfg.get_mut::<RxConfig>().halfDuplex = 1);
    let settings_hd = Sbus::settings(cfg_hd.get::<RxConfig>());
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
        let rust = Sbus::new(cfg.get::<RxConfig>());
        let c = CReceiver::new(2, |cfg| cfg.get_mut::<RxConfig>().midrc = midrc);
        for ch in 0..Sbus::CHANNELS {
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
fn decode_channels_and_channel_us() {
    let raw: [u16; 16] = [
        0, 1, 2, 173, 500, 1000, 1500, 1812, 2047, 2046, 999, 123, 42, 777, 2047, 0,
    ];
    for &(flags, expected) in &[
        (0u8, status::COMPLETE),
        (1, status::COMPLETE),
        (2, status::COMPLETE),
        (3, status::COMPLETE),
        (4, status::COMPLETE | status::DROPPED),
        (6, status::COMPLETE | status::DROPPED),
        (8, status::COMPLETE | status::FAILSAFE),
        (10, status::COMPLETE | status::FAILSAFE),
        (15, status::COMPLETE | status::FAILSAFE),
        (0xF0, status::COMPLETE),
    ] {
        let mut channels = [0u16; 18];
        let result = decode_channels(&pack_channels(&raw, flags), &mut channels);
        assert_eq!(result, expected, "Flags {flags:#X}");
        for ch in 0..16 {
            assert_eq!(channels[ch], raw[ch], "Flags {flags:#X} Kanal {ch}");
        }
        assert_eq!(
            channels[16],
            if flags & 1 != 0 { 1812 } else { 173 },
            "Flags {flags:#X} Kanal 16"
        );
        assert_eq!(
            channels[17],
            if flags & 2 != 0 { 1812 } else { 173 },
            "Flags {flags:#X} Kanal 17"
        );
    }
    assert_eq!(channel_us(0).to_bits(), 880.0f32.to_bits());
    assert_eq!(channel_us(173).to_bits(), 988.125f32.to_bits());
    assert_eq!(channel_us(1000).to_bits(), 1505.0f32.to_bits());
    assert_eq!(channel_us(1812).to_bits(), 2012.5f32.to_bits());
    assert_eq!(channel_us(2047).to_bits(), 2159.375f32.to_bits());
}

#[test]
fn flag_bits_individually_and_combined() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x855_0101);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut now = 10_000u32;

    for bit in 0..4 {
        let raw: [u16; 16] = std::array::from_fn(|_| rng.range(0, 2047) as u16);
        let flags = 1u8 << bit;
        let expected = match bit {
            0 | 1 => status::COMPLETE,
            2 => status::COMPLETE | status::DROPPED,
            _ => status::COMPLETE | status::FAILSAFE,
        };
        let last = feed_frame(
            &mut rust,
            &c,
            &build_frame(&raw, flags),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(last, expected, "Flagbit {bit}");
        assert_eq!(
            rust.raw(16).to_bits(),
            channel_us(if flags & 1 != 0 { 1812 } else { 173 }).to_bits(),
            "Flagbit {bit} Kanal 16"
        );
        assert_eq!(
            rust.raw(17).to_bits(),
            channel_us(if flags & 2 != 0 { 1812 } else { 173 }).to_bits(),
            "Flagbit {bit} Kanal 17"
        );
        now += 4_000;
    }

    for &(flags, expected) in &[
        (0b1111u8, status::COMPLETE | status::FAILSAFE),
        (0b0110, status::COMPLETE | status::DROPPED),
        (0b1010, status::COMPLETE | status::FAILSAFE),
        (0b1110, status::COMPLETE | status::FAILSAFE),
        (0b0011, status::COMPLETE),
        (0b0100, status::COMPLETE | status::DROPPED),
        (0b1000, status::COMPLETE | status::FAILSAFE),
    ] {
        let raw: [u16; 16] = std::array::from_fn(|_| rng.range(0, 2047) as u16);
        let last = feed_frame(
            &mut rust,
            &c,
            &build_frame(&raw, flags),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(last, expected, "Flags {flags:#X}");
        now += 4_000;
    }
    assert!(counters.0 > 0, "kein gültiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
    assert_eq!(
        link,
        LinkReport::default(),
        "SBUS muss den Bericht unverändert lassen"
    );
}

#[test]
fn frame_time_is_start_and_only_for_good_frames() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;

    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(&[1000; 16], 0),
        20_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    assert_eq!(rust.frame_time_us(), 20_000);
    assert_eq!(c.frame_time(), 20_000);

    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(&[1000; 16], 0b0100),
        30_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::DROPPED);
    assert_eq!(
        rust.frame_time_us(),
        20_000,
        "verworfener Rahmen darf die Zeit nicht setzen"
    );

    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(&[1000; 16], 0b1000),
        40_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::FAILSAFE);
    assert_eq!(
        rust.frame_time_us(),
        20_000,
        "Failsafe-Rahmen darf die Zeit nicht setzen"
    );

    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(&[1000; 16], 0),
        50_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    assert_eq!(rust.frame_time_us(), 50_000);
    assert_eq!(c.frame_time(), 50_000);
}

#[test]
fn valid_corrupted_truncated_duplicate_stretched() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x855_5001);
    let mut counters = (0usize, 0usize);
    let mut aborted = 0usize;
    let mut step = 0usize;
    let mut now = 10_000u32;

    for _ in 0..500 {
        let raw: [u16; 16] = std::array::from_fn(|_| rng.range(0, 2047) as u16);
        feed_frame(
            &mut rust,
            &c,
            &build_frame(&raw, 0),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Beschädigte Rahmen: falsches Startbyte wird verworfen.
    for _ in 0..20 {
        let mut frame = build_frame(&[1000; 16], 0);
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
        assert_eq!(
            last,
            status::PENDING,
            "falsches Startbyte muss verworfen werden"
        );
        now += 4_000;
    }

    // Falsches Endbyte: C prüft es nicht, der Rahmen wird fertig.
    let mut frame = build_frame(&[1000; 16], 0);
    frame[24] = 0xFF;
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
    assert_eq!(last, status::COMPLETE, "Endbyte wird von C nicht geprüft");
    now += 4_000;

    // Abgeschnittene Rahmen: nur die Hälfte, dann ein neuer Rahmen.
    for _ in 0..10 {
        let frame = build_frame(&[1000; 16], 0);
        for (i, &b) in frame[..10].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        aborted += 1;
        now += 4_000;
        feed_frame(
            &mut rust,
            &c,
            &build_frame(&[1000; 16], 0),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Duplikate: derselbe Rahmen zweimal hintereinander.
    let frame = build_frame(&[1000; 16], 0);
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
    now += 4_000;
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
    now += 4_000;

    // Zeitgedehnte Rahmen: Pause über 600 µs mitten im Rahmen.
    for _ in 0..10 {
        let frame = build_frame(&[1000; 16], 0);
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        aborted += 1;
        let rest_start = now + 13 * 120 + 3_000;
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
        now = rest_start + 4_000;
        feed_frame(
            &mut rust,
            &c,
            &build_frame(&[1000; 16], 0),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Verworfen: Signalverlust-Flag (Bit 2).
    for _ in 0..5 {
        let last = feed_frame(
            &mut rust,
            &c,
            &build_frame(&[1000; 16], 0b0100),
            now,
            120,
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

    // Müllbytes.
    for _ in 0..100 {
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
        step += 1;
        now += 120;
    }

    assert!(counters.0 > 0, "kein gültiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
    assert!(aborted > 0, "kein abgebrochener Rahmen");
}

#[test]
fn interbyte_timeout_boundary() {
    // Pause exakt 600 µs: noch kein Abbruch.
    {
        let (mut rust, c, mut link) = make();
        let frame = build_frame(&[1000; 16], 0);
        let mut step = 0usize;
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        let last_byte = 10_000 + 12 * 120;
        let mut last = status::PENDING;
        for &b in &frame[13..] {
            last = feed_byte(&mut rust, &c, last_byte + 600, b, &mut link, step);
            step += 1;
        }
        assert_eq!(last, status::COMPLETE, "600 µs muss weiterlaufen");
    }
    // Pause 601 µs: Abbruch.
    {
        let (mut rust, c, mut link) = make();
        let frame = build_frame(&[1000; 16], 0);
        let mut step = 0usize;
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        let last_byte = 10_000 + 12 * 120;
        let mut last = status::PENDING;
        for &b in &frame[13..] {
            last = feed_byte(&mut rust, &c, last_byte + 601, b, &mut link, step);
            step += 1;
        }
        assert_ne!(last, status::COMPLETE, "601 µs muss abbrechen");
    }
}

#[test]
fn random_bytes_match_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x855_200_000);
    let mut now = 1_000u32;
    for step in 0..200_000 {
        now = now.wrapping_add(rng.range(0, 3_000));
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
    }
}
