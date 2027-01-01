// SPDX-License-Identifier: GPL-3.0-or-later
//! T-885: XBUS (JR) gegen den C-Code, Byte für Byte.

use bf_common::crc::crc16_ccitt_update;
use bf_config::gen_pg::RxConfig;
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_rx::frame::{status, LinkReport};
use bf_rx::xbus::Xbus;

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

/// C: `XBUS_CONVERT_TO_USEC`.
fn expected_us(value: u16) -> f32 {
    (800 + ((value as i32 * 1400) >> 12)) as f32
}

/// Mode-B-Rahmen `0xA1` (27 Byte): 12 Kanäle (hohes Byte
/// zuerst) und CCITT-Prüfsumme über die ersten 25 Byte.
fn mode_b_a1_frame(channels: &[u16; 12]) -> Vec<u8> {
    let mut frame = vec![0xA1];
    for &ch in channels {
        frame.push((ch >> 8) as u8);
        frame.push((ch & 0xFF) as u8);
    }
    let crc = crc16_ccitt_update(0, &frame);
    frame.push((crc >> 8) as u8);
    frame.push((crc & 0xFF) as u8);
    frame
}

/// Mode-B-Rahmen `0xA2` (35 Byte): 16 Kanäle und
/// CCITT-Prüfsumme über die ersten 33 Byte.
fn mode_b_a2_frame(channels: &[u16; 16]) -> Vec<u8> {
    let mut frame = vec![0xA2];
    for &ch in channels {
        frame.push((ch >> 8) as u8);
        frame.push((ch & 0xFF) as u8);
    }
    let crc = crc16_ccitt_update(0, &frame);
    frame.push((crc >> 8) as u8);
    frame.push((crc & 0xFF) as u8);
    frame
}

/// C: `xBusRj01CRC8` (`xbus.c:45`), Aufrufer übergibt die
/// bisherige Prüfsumme als erstes und das Byte als zweites
/// Argument.
fn rj01_crc8(in_data: u8, seed: u8) -> u8 {
    let mut seed = seed;
    let mut in_data = in_data;
    for _ in 0..8 {
        let temp = (seed ^ in_data) & 0x01;
        if temp == 0 {
            seed >>= 1;
        } else {
            seed ^= 0x18;
            seed >>= 1;
            seed |= 0x80;
        }
        in_data >>= 1;
    }
    seed
}

/// RJ01-Rahmen (33 Byte): `0xA1`, Länge 30, ein Byte,
/// eingebetteter Mode-B-Rahmen ab Offset 3, 2 Byte und
/// äußere Dallas-Prüfsumme über die ersten 32 Byte.
fn rj01_frame(channels: &[u16; 12], extra: u8, tail: (u8, u8)) -> Vec<u8> {
    let mut frame = vec![0xA1, 30, extra];
    frame.extend_from_slice(&mode_b_a1_frame(channels));
    frame.push(tail.0);
    frame.push(tail.1);
    let mut crc = 0u8;
    for &b in &frame[..32] {
        crc = rj01_crc8(crc, b);
    }
    frame.push(crc);
    frame
}

fn make(provider: u8) -> (Xbus, CReceiver, LinkReport) {
    let cfg = test_config();
    let rust = Xbus::new(cfg.get::<RxConfig>(), provider);
    let c = CReceiver::new(provider, |_| ());
    (rust, c, LinkReport::default())
}

/// Ein Byte in beide Decoder, danach Status, Kanäle und
/// Rahmenzeit vergleichen.
fn feed_byte(
    rust: &mut Xbus,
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
    for ch in 0..Xbus::CHANNELS {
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

/// Zähler: (gültig, verworfen). Nur der Status des letzten
/// Bytes zählt: `COMPLETE` ist gültig, sonst verworfen.
#[allow(clippy::too_many_arguments)]
fn feed_frame(
    rust: &mut Xbus,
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
    for &provider in &[5u8, 6] {
        let (mut rust, c, mut link) = make(provider);
        assert_eq!(c.channel_count(), Xbus::CHANNELS as u8);
        assert_eq!(Xbus::CHANNELS, 12);
        for ch in 0..Xbus::CHANNELS {
            assert_eq!(
                rust.raw(ch).to_bits(),
                c.raw(ch as u8).to_bits(),
                "Startkanal {ch}, Provider {provider}"
            );
            assert_eq!(rust.raw(ch), 0.0);
        }
        assert_eq!(rust.frame_time_us(), c.frame_time());
        assert_eq!(rust.frame_time_us(), 0);
        assert_eq!(rust.status(0, &mut link), status::PENDING);
        assert_eq!(rust.raw(Xbus::CHANNELS), 0.0);
        assert_eq!(rust.raw(100), 0.0);
        assert_eq!(link, LinkReport::default());

        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_provider = provider;
        let settings = Xbus::settings(cfg.get::<RxConfig>());
        let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
        assert_eq!(settings.baud, baud);
        assert_eq!(settings.baud, if provider == 6 { 250_000 } else { 115_200 });
        assert_eq!(settings.tx, mode & 2 != 0);
        assert_eq!(settings.two_stop_bits, options & 2 != 0);
        assert_eq!(settings.even_parity, options & 4 != 0);
        assert_eq!(settings.inverted, options & 1 != 0);
        assert_eq!(settings.half_duplex, options & 8 != 0);
        assert_eq!(settings.push_pull, options & 16 != 0);
        assert!(!settings.tx);
        assert!(!settings.two_stop_bits);
        assert!(!settings.even_parity);
        assert!(!settings.inverted);
        assert!(!settings.half_duplex);
        assert!(!settings.push_pull);
    }
}

#[test]
fn settings_inverted_and_half_duplex() {
    for &provider in &[5u8, 6] {
        let mut cfg_inv = test_config();
        cfg_inv.get_mut::<RxConfig>().serialrx_provider = provider;
        cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
        let c_inv = CReceiver::new(provider, |cfg| {
            cfg.get_mut::<RxConfig>().serialrx_inverted = 1;
        });
        let settings_inv = Xbus::settings(cfg_inv.get::<RxConfig>());
        assert_eq!(
            settings_inv.inverted,
            c_inv.fc.uart_settings(0).expect("UART1 offen").2 & 1 != 0
        );
        assert!(settings_inv.inverted);

        let mut cfg_hd = test_config();
        cfg_hd.get_mut::<RxConfig>().serialrx_provider = provider;
        cfg_hd.get_mut::<RxConfig>().halfDuplex = 1;
        let c_hd = CReceiver::new(provider, |cfg| {
            cfg.get_mut::<RxConfig>().halfDuplex = 1;
        });
        let settings_hd = Xbus::settings(cfg_hd.get::<RxConfig>());
        assert_eq!(
            settings_hd.half_duplex,
            c_hd.fc.uart_settings(0).expect("UART1 offen").2 & 8 != 0
        );
        assert!(settings_hd.half_duplex);
    }
}

#[test]
fn decode_mode_b_a1() {
    let (mut rust, c, mut link) = make(5);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let channels: [u16; 12] = [
        0, 1, 2, 100, 1000, 2048, 4095, 8192, 16383, 32767, 65535, 12345,
    ];
    let last = feed_frame(
        &mut rust,
        &c,
        &mode_b_a1_frame(&channels),
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    for (ch, &value) in channels.iter().enumerate() {
        assert_eq!(
            rust.raw(ch),
            expected_us(value),
            "Kanal {ch} mit Rohwert {value}"
        );
    }
    assert_eq!(counters.0, 1);
    assert_eq!(counters.1, 0);
    assert_eq!(link, LinkReport::default());
}

#[test]
fn decode_mode_b_a2_uses_first_12_channels() {
    let (mut rust, c, mut link) = make(5);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let channels: [u16; 16] = [
        0, 1, 100, 1000, 2048, 4095, 8192, 16383, 32767, 65535, 12345, 999, 1111, 2222, 3333, 4444,
    ];
    let last = feed_frame(
        &mut rust,
        &c,
        &mode_b_a2_frame(&channels),
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    for (ch, &value) in channels.iter().enumerate().take(12) {
        assert_eq!(rust.raw(ch), expected_us(value), "Kanal {ch}");
    }
    assert_eq!(counters.0, 1);
    assert_eq!(counters.1, 0);
}

#[test]
fn decode_rj01() {
    let (mut rust, c, mut link) = make(6);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let channels: [u16; 12] = [
        0, 1, 100, 1000, 2048, 4095, 8192, 16383, 32767, 65535, 12345, 999,
    ];
    let last = feed_frame(
        &mut rust,
        &c,
        &rj01_frame(&channels, 0x55, (0xAA, 0xBB)),
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    for (ch, &value) in channels.iter().enumerate() {
        assert_eq!(
            rust.raw(ch),
            expected_us(value),
            "Kanal {ch} mit Rohwert {value}"
        );
    }
    assert_eq!(counters.0, 1);
    assert_eq!(counters.1, 0);
    assert_eq!(link, LinkReport::default());
}

#[test]
fn mode_b_fallthrough_into_rj01() {
    // Rahmen mit Länge 30 an Stelle 1 und passender äußerer
    // Prüfsumme: der Fallthrough in `xBusUnpackRJ01Frame`
    // muss in beiden Decodern gleich wirken.
    let (mut rust, c, mut link) = make(5);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut found: Option<Vec<u8>> = None;
    for candidate in 0..=u16::MAX {
        let mut channels = [1000u16; 12];
        channels[0] = 0x1E00; // hohes Byte 30
        channels[1] = candidate;
        let frame = mode_b_a1_frame(&channels);
        let mut outer = 0u8;
        for &b in &frame[..26] {
            outer = rj01_crc8(outer, b);
        }
        if outer == *frame.get(26).unwrap_or(&0) {
            found = Some(frame);
            break;
        }
    }
    let frame = found.expect("kein Fallthrough-Rahmen gefunden");
    assert_eq!(frame[1], 30);
    let last = feed_frame(
        &mut rust,
        &c,
        &frame,
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    assert_eq!(counters.0, 1);
}

#[test]
fn mode_b_length_30_but_outer_crc_wrong_keeps_channels() {
    // Länge 30 an Stelle 1, aber äußere Prüfsumme falsch:
    // der Fallthrough darf die Kanäle nicht verändern.
    let (mut rust, c, mut link) = make(5);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut channels = [1000u16; 12];
    channels[0] = 0x1E00; // hohes Byte 30
    let mut frame = mode_b_a1_frame(&channels);
    while {
        let mut outer = 0u8;
        for &b in &frame[..26] {
            outer = rj01_crc8(outer, b);
        }
        outer == *frame.get(26).unwrap_or(&0)
    } {
        channels[1] = channels[1].wrapping_add(1);
        frame = mode_b_a1_frame(&channels);
    }
    let last = feed_frame(
        &mut rust,
        &c,
        &frame,
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    for (ch, &value) in channels.iter().enumerate() {
        assert_eq!(rust.raw(ch), expected_us(value), "Kanal {ch}");
    }
}

fn valid_frame(provider: u8, rng: &mut Rng, channels: &[u16; 12]) -> Vec<u8> {
    if provider == 6 {
        rj01_frame(channels, rng.byte(), (rng.byte(), rng.byte()))
    } else {
        mode_b_a1_frame(channels)
    }
}

/// 500 gültige Rahmen mit Zufallskanälen, dazwischen
/// verfälschte, abgeschnittene, doppelte und zeitgedehnte
/// Rahmen sowie Müllbytes.
fn run_sequence(provider: u8) {
    let (mut rust, c, mut link) = make(provider);
    let mut rng = Rng(0x885_5001 + provider as u64);
    let mut counters = (0usize, 0usize);
    let mut aborted = 0usize;
    let mut step = 0usize;
    let mut now = 10_000u32;

    for i in 0..500 {
        let channels: [u16; 12] = std::array::from_fn(|_| rng.range(0, 65535) as u16);
        let last = feed_frame(
            &mut rust,
            &c,
            &valid_frame(provider, &mut rng, &channels),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(last, status::COMPLETE, "gültiger Rahmen {i}");
        now += 13_000;

        // Verfälschte Rahmen: Kanalbyte und Prüfsummen-Byte.
        if i % 10 == 9 {
            let mut frame = valid_frame(provider, &mut rng, &[1000; 12]);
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
            now += 13_000;

            let mut frame = valid_frame(provider, &mut rng, &[1000; 12]);
            let last_pos = frame.len() - 1;
            frame[last_pos] ^= 1;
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
            now += 13_000;
        }

        // Abgeschnittener Rahmen: nur die Hälfte, dann nach
        // einer Pause über 8000 µs ein neuer Rahmen.
        if i % 25 == 24 {
            let frame = valid_frame(provider, &mut rng, &[1000; 12]);
            for (j, &b) in frame[..10].iter().enumerate() {
                feed_byte(&mut rust, &c, now + 120 * j as u32, b, &mut link, step);
                step += 1;
            }
            aborted += 1;
            now = now + 10 * 120 + 9_000;
            let last = feed_frame(
                &mut rust,
                &c,
                &valid_frame(provider, &mut rng, &[1000; 12]),
                now,
                120,
                &mut link,
                &mut counters,
                &mut step,
            );
            assert_eq!(last, status::COMPLETE, "Rahmen nach Abbruch");
            now += 13_000;
        }

        // Duplikat: derselbe Rahmen zweimal hintereinander.
        if i % 50 == 49 {
            let frame = valid_frame(provider, &mut rng, &[1000; 12]);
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
            now += 13_000;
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
            now += 13_000;
        }

        // Zeitgedehnter Rahmen: Pause über 8000 µs mitten
        // im Rahmen, der Rest wird verworfen.
        if i % 20 == 19 {
            let frame = valid_frame(provider, &mut rng, &[1000; 12]);
            let half = frame.len() / 2;
            for (j, &b) in frame[..half].iter().enumerate() {
                feed_byte(&mut rust, &c, now + 120 * j as u32, b, &mut link, step);
                step += 1;
            }
            aborted += 1;
            let rest_start = now + half as u32 * 120 + 9_000;
            let mut last = status::PENDING;
            for (j, &b) in frame[half..].iter().enumerate() {
                last = feed_byte(
                    &mut rust,
                    &c,
                    rest_start + 120 * j as u32,
                    b,
                    &mut link,
                    step,
                );
                step += 1;
            }
            assert_eq!(last, status::PENDING, "gedehnter Rahmen muss abbrechen");
            now = rest_start + 13_000;
        }

        // Müllbytes.
        if i % 100 == 99 {
            for _ in 0..20 {
                feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
                step += 1;
                now += 120;
            }
            now += 13_000;
        }

        // Mode B: zusätzlich 0xA2-Rahmen mit 16 Kanälen.
        if provider == 5 && i % 25 == 12 {
            let channels: [u16; 16] = std::array::from_fn(|_| rng.range(0, 65535) as u16);
            let last = feed_frame(
                &mut rust,
                &c,
                &mode_b_a2_frame(&channels),
                now,
                120,
                &mut link,
                &mut counters,
                &mut step,
            );
            assert_eq!(last, status::COMPLETE, "0xA2-Rahmen");
            now += 13_000;
        }
    }

    assert!(counters.0 > 0, "kein gültiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
    assert!(aborted > 0, "kein abgebrochener Rahmen");
    assert_eq!(
        link,
        LinkReport::default(),
        "XBUS muss den Bericht unverändert lassen"
    );
}

#[test]
fn sequence_mode_b() {
    run_sequence(5);
}

#[test]
fn sequence_rj01() {
    run_sequence(6);
}

#[test]
fn random_bytes_match_c_mode_b() {
    let (mut rust, c, mut link) = make(5);
    let mut rng = Rng(0x885_200_000);
    let mut now = 1_000u32;
    for step in 0..200_000 {
        now = now.wrapping_add(rng.range(0, 9_000));
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
    }
}

#[test]
fn random_bytes_match_c_rj01() {
    let (mut rust, c, mut link) = make(6);
    let mut rng = Rng(0x885_200_001);
    let mut now = 1_000u32;
    for step in 0..200_000 {
        now = now.wrapping_add(rng.range(0, 9_000));
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
    }
}

#[test]
fn rj01_outer_ok_but_embedded_crc_wrong() {
    // Äußere Dallas-Prüfsumme stimmt, eingebettete CCITT-
    // Prüfsumme nicht: der Rahmen muss verworfen werden und
    // die alten Kanäle bleiben.
    let (mut rust, c, mut link) = make(6);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let last = feed_frame(
        &mut rust,
        &c,
        &rj01_frame(&[1000; 12], 0x55, (0xAA, 0xBB)),
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    let mut bad = rj01_frame(&[2000; 12], 0x55, (0xAA, 0xBB));
    bad[10] ^= 1;
    let mut crc = 0u8;
    for &b in &bad[..32] {
        crc = rj01_crc8(crc, b);
    }
    bad[32] = crc;
    let last = feed_frame(
        &mut rust,
        &c,
        &bad,
        30_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(
        last,
        status::PENDING,
        "eingebettete Prüfsumme muss verwerfen"
    );
    for ch in 0..Xbus::CHANNELS {
        assert_eq!(
            rust.raw(ch),
            expected_us(1000),
            "Kanal {ch} muss alt bleiben"
        );
    }
}

#[test]
fn rj01_wrong_length_but_outer_crc_ok() {
    // Länge an Stelle 1 falsch, äußere Prüfsumme neu
    // berechnet: die Längenprüfung muss den Rahmen verwerfen.
    let (mut rust, c, mut link) = make(6);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let last = feed_frame(
        &mut rust,
        &c,
        &rj01_frame(&[1000; 12], 0x55, (0xAA, 0xBB)),
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    let mut bad = rj01_frame(&[2000; 12], 0x55, (0xAA, 0xBB));
    bad[1] = 31;
    let mut crc = 0u8;
    for &b in &bad[..32] {
        crc = rj01_crc8(crc, b);
    }
    bad[32] = crc;
    let last = feed_frame(
        &mut rust,
        &c,
        &bad,
        30_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::PENDING, "Länge 31 muss verwerfen");
    for ch in 0..Xbus::CHANNELS {
        assert_eq!(
            rust.raw(ch),
            expected_us(1000),
            "Kanal {ch} muss alt bleiben"
        );
    }
}

#[test]
fn mode_b_a2_fallthrough_embedded_success() {
    // 0xA2-Rahmen, der zugleich als Mode-B-Rahmen und als
    // eingebetteter RJ01-Rahmen gültig ist: der Fallthrough
    // muss die Kanäle mit dem eingebetteten Rahmen ersetzen.
    let embedded: [u16; 12] = [
        0, 1, 100, 1000, 2048, 4095, 8192, 16383, 32767, 65535, 12345, 999,
    ];
    let mut base = vec![0xA2, 30, 0x00, 0xA1];
    for &ch in &embedded {
        base.push((ch >> 8) as u8);
        base.push((ch & 0xFF) as u8);
    }
    let embedded_crc = crc16_ccitt_update(0, &base[3..]);
    base.push((embedded_crc >> 8) as u8);
    base.push((embedded_crc & 0xFF) as u8);
    base.push(0); // Byte 30
    let mut found: Option<Vec<u8>> = None;
    'search: for b31 in 0..=u8::MAX {
        for b32 in 0..=u8::MAX {
            let mut frame = base.clone();
            frame.push(b31);
            frame.push(b32);
            let mode_crc = crc16_ccitt_update(0, &frame);
            let mut outer = 0u8;
            for &b in &frame {
                outer = rj01_crc8(outer, b);
            }
            if rj01_crc8(outer, (mode_crc >> 8) as u8) == (mode_crc & 0xFF) as u8 {
                frame.push((mode_crc >> 8) as u8);
                frame.push((mode_crc & 0xFF) as u8);
                found = Some(frame);
                break 'search;
            }
        }
    }
    let frame = found.expect("kein Fallthrough-Rahmen gefunden");
    assert_eq!(frame.len(), 35);
    assert_eq!(frame[1], 30);
    let (mut rust, c, mut link) = make(5);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let last = feed_frame(
        &mut rust,
        &c,
        &frame,
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    assert_eq!(counters.0, 1);
    for (ch, &value) in embedded.iter().enumerate() {
        assert_eq!(rust.raw(ch), expected_us(value), "eingebetteter Kanal {ch}");
    }
}

#[test]
fn rj01_ignores_a2_start() {
    // 0xA2 ist nur für Mode B ein Rahmenstart; RJ01
    // muss ihn ignorieren und danach weiter funktionieren.
    let (mut rust, c, mut link) = make(6);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let last = feed_frame(
        &mut rust,
        &c,
        &mode_b_a2_frame(&[1000; 16]),
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::PENDING);
    for ch in 0..Xbus::CHANNELS {
        assert_eq!(rust.raw(ch), 0.0, "Kanal {ch} muss 0 bleiben");
    }
    let last = feed_frame(
        &mut rust,
        &c,
        &rj01_frame(&[1000; 12], 0x55, (0xAA, 0xBB)),
        30_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
}

#[test]
fn timeout_boundary_8000_and_8001() {
    let frame = mode_b_a1_frame(&[1000; 12]);
    // Pause von genau 8000 µs: `> XBUS_MAX_FRAME_TIME` ist
    // falsch, der Rahmen darf weiterlaufen.
    {
        let (mut rust, c, mut link) = make(5);
        let mut step = 0usize;
        for (j, &b) in frame[..10].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 120 * j as u32, b, &mut link, step);
            step += 1;
        }
        let rest_start = 10_000 + 9 * 120 + 8000;
        let mut last = status::PENDING;
        for (j, &b) in frame[10..].iter().enumerate() {
            last = feed_byte(
                &mut rust,
                &c,
                rest_start + 120 * j as u32,
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        assert_eq!(
            last,
            status::COMPLETE,
            "Pause von 8000 µs darf nicht abbrechen"
        );
    }
    // Pause von 8001 µs: der Rahmen muss abbrechen.
    {
        let (mut rust, c, mut link) = make(5);
        let mut step = 0usize;
        for (j, &b) in frame[..10].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 120 * j as u32, b, &mut link, step);
            step += 1;
        }
        let rest_start = 10_000 + 9 * 120 + 8001;
        let mut last = status::PENDING;
        for (j, &b) in frame[10..].iter().enumerate() {
            last = feed_byte(
                &mut rust,
                &c,
                rest_start + 120 * j as u32,
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        assert_eq!(last, status::PENDING, "Pause von 8001 µs muss abbrechen");
        for ch in 0..Xbus::CHANNELS {
            assert_eq!(rust.raw(ch), 0.0, "Kanal {ch} muss 0 bleiben");
        }
    }
}

#[test]
fn frame_at_u32_wrap() {
    // Rahmen über die Zeitwende: Intervalle müssen über
    // `wrapping_sub` stimmen.
    let (mut rust, c, mut link) = make(5);
    let start = u32::MAX - 1000;
    let mut last = status::PENDING;
    for (i, &b) in mode_b_a1_frame(&[1000; 12]).iter().enumerate() {
        last = feed_byte(
            &mut rust,
            &c,
            start.wrapping_add(120 * i as u32),
            b,
            &mut link,
            i,
        );
    }
    assert_eq!(last, status::COMPLETE);
    for ch in 0..Xbus::CHANNELS {
        assert_eq!(rust.raw(ch), expected_us(1000), "Kanal {ch}");
    }
}

#[test]
fn status_twice_after_frame() {
    // Ohne `status` zwischen den Bytes: der erste Aufruf
    // meldet `COMPLETE`, der zweite `PENDING`.
    let (mut rust, c, mut link) = make(5);
    let frame = mode_b_a1_frame(&[1000; 12]);
    for (i, &b) in frame.iter().enumerate() {
        let now = 10_000 + 120 * i as u32;
        rust.byte(now, b);
        c.byte(u64::from(now), b);
    }
    let r1 = rust.status(10_000 + 120 * 26, &mut link);
    let c1 = c.status();
    assert_eq!(r1, c1);
    assert_eq!(r1, status::COMPLETE);
    let r2 = rust.status(10_000 + 120 * 26, &mut link);
    let c2 = c.status();
    assert_eq!(r2, c2);
    assert_eq!(r2, status::PENDING);
}

#[test]
fn raw_out_of_range_matches_c() {
    let (mut rust, c, mut link) = make(5);
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let last = feed_frame(
        &mut rust,
        &c,
        &mode_b_a1_frame(&[1000; 12]),
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    for ch in [12u8, 13, 100, 255] {
        assert_eq!(
            rust.raw(ch as usize).to_bits(),
            c.raw(ch).to_bits(),
            "Kanal {ch} außerhalb"
        );
        assert_eq!(rust.raw(ch as usize), 0.0);
    }
}
