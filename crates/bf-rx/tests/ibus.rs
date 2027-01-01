// SPDX-License-Identifier: GPL-3.0-or-later
//! T-860: IBUS (FlySky, IA6B und IA6) gegen den C-Code, Byte für Byte.

use bf_config::gen_pg::RxConfig;
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_rx::frame::{status, LinkReport};
use bf_rx::ibus::{Ibus, MAX_CHANNEL};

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

/// IA6B-Rahmen (32 Byte): Beginn 32, 14 Slots zu je 12 Bit ab Offset 2,
/// Kanäle 14..17 in den oberen vier Bits der ersten Kanäle, Prüfsumme
/// ab 0xFFFF (niederwertiges Byte zuerst).
fn ia6b_frame(channels: &[u16; 18]) -> [u8; 32] {
    let mut frame = [0u8; 32];
    frame[0] = 32;
    for (i, &ch) in channels.iter().take(14).enumerate() {
        frame[2 + 2 * i] = (ch & 0xFF) as u8;
        frame[3 + 2 * i] = ((ch >> 8) & 0x0F) as u8;
    }
    for k in 0..4 {
        let extra = channels[14 + k];
        let offset = 3 + 6 * k;
        frame[offset] = (frame[offset] & 0x0F) | ((extra & 0x0F) << 4) as u8;
        frame[offset + 2] = (frame[offset + 2] & 0x0F) | (((extra >> 4) & 0x0F) << 4) as u8;
        frame[offset + 4] = (frame[offset + 4] & 0x0F) | (((extra >> 8) & 0x0F) << 4) as u8;
    }
    let mut checksum: u16 = 0xFFFF;
    for byte in frame[..30].iter() {
        checksum = checksum.wrapping_sub(*byte as u16);
    }
    frame[30] = (checksum & 0xFF) as u8;
    frame[31] = (checksum >> 8) as u8;
    frame
}

/// IA6-Rahmen (31 Byte): Beginn 0x55, 14 Slots zu je 12 Bit ab
/// Offset 1, Kanäle 14..17 in den oberen vier Bits, Prüfsumme als
/// Summe der Slots (niederwertiges Byte zuerst).
fn ia6_frame(channels: &[u16; 18]) -> [u8; 31] {
    let mut frame = [0u8; 31];
    frame[0] = 0x55;
    for (i, &ch) in channels.iter().take(14).enumerate() {
        frame[1 + 2 * i] = (ch & 0xFF) as u8;
        frame[2 + 2 * i] = ((ch >> 8) & 0x0F) as u8;
    }
    for k in 0..4 {
        let extra = channels[14 + k];
        let offset = 2 + 6 * k;
        frame[offset] = (frame[offset] & 0x0F) | ((extra & 0x0F) << 4) as u8;
        frame[offset + 2] = (frame[offset + 2] & 0x0F) | (((extra >> 4) & 0x0F) << 4) as u8;
        frame[offset + 4] = (frame[offset + 4] & 0x0F) | (((extra >> 8) & 0x0F) << 4) as u8;
    }
    let mut checksum: u16 = 0;
    for i in 0..14 {
        checksum = checksum
            .wrapping_add(frame[1 + 2 * i] as u16)
            .wrapping_add((frame[2 + 2 * i] as u16) << 8);
    }
    frame[29] = (checksum & 0xFF) as u8;
    frame[30] = (checksum >> 8) as u8;
    frame
}

/// Telemetrieanfrage (4 Byte): Beginn 4, Prüfsumme ab 0xFFFF.
fn telemetry_frame(second: u8) -> [u8; 4] {
    let mut frame = [4, second, 0, 0];
    let checksum = 0xFFFFu16.wrapping_sub(4).wrapping_sub(second as u16);
    frame[2] = (checksum & 0xFF) as u8;
    frame[3] = (checksum >> 8) as u8;
    frame
}

fn make() -> (Ibus, CReceiver, LinkReport) {
    let cfg = test_config();
    let rust = Ibus::new(cfg.get::<RxConfig>());
    let c = CReceiver::new(7, |_| ());
    (rust, c, LinkReport::default())
}

/// Ein Byte in beide Decoder, danach Status, Kanäle und Rahmenzeit vergleichen.
fn feed_byte(
    rust: &mut Ibus,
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
    for ch in 0..Ibus::CHANNELS {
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
/// Verworfene Rahmen sind vollständige Rahmen mit Status PENDING.
#[allow(clippy::too_many_arguments)]
fn feed_frame(
    rust: &mut Ibus,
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
        } else if last == status::PENDING {
            counters.1 += 1;
        }
    }
    last
}

#[test]
fn initial_channels_and_settings() {
    let (mut rust, c, mut link) = make();
    assert_eq!(c.channel_count(), Ibus::CHANNELS as u8);
    for ch in 0..Ibus::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Startkanal {ch}"
        );
        assert_eq!(rust.raw(ch), 0.0);
    }
    assert_eq!(rust.frame_time_us(), c.frame_time());
    assert_eq!(rust.status(0, &mut link), status::PENDING);
    assert_eq!(rust.raw(Ibus::CHANNELS), 0.0);
    assert_eq!(rust.raw(100), 0.0);
    assert_eq!(link, LinkReport::default());

    let cfg = test_config();
    let settings = Ibus::settings(cfg.get::<RxConfig>());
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
    let c_inv = CReceiver::new(7, |cfg| cfg.get_mut::<RxConfig>().serialrx_inverted = 1);
    let settings_inv = Ibus::settings(cfg_inv.get::<RxConfig>());
    assert_eq!(
        settings_inv.inverted,
        c_inv.fc.uart_settings(0).expect("UART1 offen").2 & 1 != 0
    );
    assert!(settings_inv.inverted);

    let mut cfg_hd = test_config();
    cfg_hd.get_mut::<RxConfig>().halfDuplex = 1;
    let c_hd = CReceiver::new(7, |cfg| cfg.get_mut::<RxConfig>().halfDuplex = 1);
    let settings_hd = Ibus::settings(cfg_hd.get::<RxConfig>());
    assert_eq!(
        settings_hd.half_duplex,
        c_hd.fc.uart_settings(0).expect("UART1 offen").2 & 8 != 0
    );
    assert!(settings_hd.half_duplex);
}

#[test]
fn ia6b_valid_corrupted_truncated_duplicate_stretched() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x860_5001);
    let mut counters = (0usize, 0usize);
    let mut aborted = 0usize;
    let mut step = 0usize;
    let mut now = 10_000u32;

    for _ in 0..500 {
        let channels: [u16; 18] = std::array::from_fn(|_| rng.range(0, 4095) as u16);
        let last = feed_frame(
            &mut rust,
            &c,
            &ia6b_frame(&channels),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(last, status::COMPLETE, "gültiger IA6B-Rahmen");
        now += 4_500;
    }

    // Verfälschte Rahmen: Prüfsummen-Byte geändert.
    for _ in 0..20 {
        let mut frame = ia6b_frame(&[1000; 18]);
        frame[30] ^= 1;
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
        assert_eq!(last, status::PENDING, "falsche Prüfsumme muss verwerfen");
        now += 4_500;
    }

    // Verfälschte Rahmen: Kanalbyte geändert.
    for _ in 0..20 {
        let mut frame = ia6b_frame(&[1000; 18]);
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
        now += 4_500;
    }

    // Abgeschnittene Rahmen: nur die Hälfte, dann ein neuer Rahmen.
    for _ in 0..10 {
        let frame = ia6b_frame(&[1000; 18]);
        for (i, &b) in frame[..10].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        aborted += 1;
        now += 4_500;
        feed_frame(
            &mut rust,
            &c,
            &ia6b_frame(&[1000; 18]),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_500;
    }

    // Duplikate: derselbe Rahmen zweimal hintereinander.
    let frame = ia6b_frame(&[1000; 18]);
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
    now += 4_500;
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
    now += 4_500;

    // Nach dem letzten Byte bleibt die Position stehen: dasselbe
    // letzte Byte ohne Lücke meldet erneut einen fertigen Rahmen.
    let dup_start = now;
    feed_frame(
        &mut rust,
        &c,
        &frame,
        dup_start,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(
        feed_byte(
            &mut rust,
            &c,
            dup_start + 31 * 120 + 120,
            frame[31],
            &mut link,
            step
        ),
        status::COMPLETE,
        "wiederholtes letztes Byte muss erneut fertig melden"
    );
    step += 1;
    now = dup_start + 4_500;

    // Zeitgedehnte Rahmen: Pause über 500 µs mitten im Rahmen.
    for _ in 0..10 {
        let frame = ia6b_frame(&[1000; 18]);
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
        now = rest_start + 4_500;
        feed_frame(
            &mut rust,
            &c,
            &ia6b_frame(&[1000; 18]),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_500;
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
        "IBUS muss den Bericht unverändert lassen"
    );
}

#[test]
fn ia6_valid_corrupted_truncated_duplicate_stretched() {
    // Eigener Lauf mit frischem Empfänger.
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x860_5002);
    let mut counters = (0usize, 0usize);
    let mut aborted = 0usize;
    let mut step = 0usize;
    let mut now = 10_000u32;

    for _ in 0..200 {
        let channels: [u16; 18] = std::array::from_fn(|_| rng.range(0, 4095) as u16);
        let last = feed_frame(
            &mut rust,
            &c,
            &ia6_frame(&channels),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_eq!(last, status::COMPLETE, "gültiger IA6-Rahmen");
        now += 4_500;
    }

    // Verfälschte Rahmen: Prüfsummen-Byte geändert.
    for _ in 0..20 {
        let mut frame = ia6_frame(&[1000; 18]);
        frame[29] ^= 1;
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
        assert_eq!(last, status::PENDING, "falsche Prüfsumme muss verwerfen");
        now += 4_500;
    }

    // Abgeschnittene Rahmen: nur die Hälfte, dann ein neuer Rahmen.
    for _ in 0..10 {
        let frame = ia6_frame(&[1000; 18]);
        for (i, &b) in frame[..10].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        aborted += 1;
        now += 4_500;
        feed_frame(
            &mut rust,
            &c,
            &ia6_frame(&[1000; 18]),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_500;
    }

    // Duplikate: derselbe Rahmen zweimal hintereinander.
    let frame = ia6_frame(&[1000; 18]);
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
    now += 4_500;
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
    now += 4_500;

    // Nach dem letzten Byte bleibt die Position stehen: dasselbe
    // letzte Byte ohne Lücke meldet erneut einen fertigen Rahmen.
    let dup_start = now;
    feed_frame(
        &mut rust,
        &c,
        &frame,
        dup_start,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(
        feed_byte(
            &mut rust,
            &c,
            dup_start + 30 * 120 + 120,
            frame[30],
            &mut link,
            step
        ),
        status::COMPLETE,
        "wiederholtes letztes Byte muss erneut fertig melden"
    );
    step += 1;
    now = dup_start + 4_500;

    // Zeitgedehnte Rahmen: Pause über 500 µs mitten im Rahmen.
    for _ in 0..10 {
        let frame = ia6_frame(&[1000; 18]);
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
        now = rest_start + 4_500;
        feed_frame(
            &mut rust,
            &c,
            &ia6_frame(&[1000; 18]),
            now,
            120,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_500;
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
        "IBUS muss den Bericht unverändert lassen"
    );
}

#[test]
fn telemetry_length_4_stays_pending() {
    let (mut rust, c, mut link) = make();

    // Ein gültiger IA6B-Rahmen zuerst, damit Kanäle und Rahmenzeit gesetzt sind.
    let mut step = 0usize;
    let mut counters = (0usize, 0usize);
    let last = feed_frame(
        &mut rust,
        &c,
        &ia6b_frame(&[1000; 18]),
        10_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    let frame_time = rust.frame_time_us();

    // 4-Byte-Telemetrieanfragen mit gültiger Prüfsumme: Status bleibt 0,
    // Kanäle und Rahmenzeit bleiben unverändert.
    for (idx, second) in [0x21u8, 0x01, 0x55, 0x00].iter().enumerate() {
        let mut last = status::PENDING;
        for (i, &b) in telemetry_frame(*second).iter().enumerate() {
            last = feed_byte(
                &mut rust,
                &c,
                20_000 + 2_000 * idx as u32 + 120 * i as u32,
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        assert_eq!(
            last,
            status::PENDING,
            "Telemetrieanfrage muss PENDING bleiben"
        );
        assert_eq!(rust.frame_time_us(), frame_time);
        for ch in 0..Ibus::CHANNELS {
            assert_eq!(rust.raw(ch), 1000.0, "Telemetrie darf Kanäle nicht ändern");
        }
    }

    // 4-Byte-Rahmen mit falscher Prüfsumme: ebenfalls PENDING.
    let mut bad = telemetry_frame(0x21);
    bad[2] ^= 1;
    let mut last = status::PENDING;
    for (i, &b) in bad.iter().enumerate() {
        last = feed_byte(&mut rust, &c, 50_000 + 120 * i as u32, b, &mut link, step);
        step += 1;
    }
    assert_eq!(last, status::PENDING);

    // Danach ein normaler IA6B-Rahmen nach einer Lücke.
    let last = feed_frame(
        &mut rust,
        &c,
        &ia6b_frame(&[1500; 18]),
        60_000,
        120,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
}

#[test]
fn gap_boundary() {
    // Pause exakt 500 µs: noch kein Abbruch.
    {
        let (mut rust, c, mut link) = make();
        let frame = ia6b_frame(&[1000; 18]);
        let mut step = 0usize;
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        let last_byte = 10_000 + 12 * 120;
        let mut last = status::PENDING;
        for &b in &frame[13..] {
            last = feed_byte(&mut rust, &c, last_byte + 500, b, &mut link, step);
            step += 1;
        }
        assert_eq!(last, status::COMPLETE, "500 µs muss weiterlaufen");
    }
    // Pause 501 µs: Abbruch.
    {
        let (mut rust, c, mut link) = make();
        let frame = ia6b_frame(&[1000; 18]);
        let mut step = 0usize;
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 120 * i as u32, b, &mut link, step);
            step += 1;
        }
        let last_byte = 10_000 + 12 * 120;
        let mut last = status::PENDING;
        for &b in &frame[13..] {
            last = feed_byte(&mut rust, &c, last_byte + 501, b, &mut link, step);
            step += 1;
        }
        assert_ne!(last, status::COMPLETE, "501 µs muss abbrechen");
    }
}

#[test]
fn channel_18_is_out_of_range_after_valid_frames() {
    assert_eq!(MAX_CHANNEL, 18);
    assert_eq!(MAX_CHANNEL, Ibus::CHANNELS);
    // IA6B: gültiger Rahmen, danach ist Kanal 18 (Index 18) weiter 0.
    {
        let (mut rust, c, mut link) = make();
        let mut step = 0usize;
        let mut counters = (0usize, 0usize);
        assert_eq!(
            feed_frame(
                &mut rust,
                &c,
                &ia6b_frame(&[4095; 18]),
                10_000,
                120,
                &mut link,
                &mut counters,
                &mut step,
            ),
            status::COMPLETE
        );
        assert_eq!(rust.raw(18), 0.0);
        assert_eq!(rust.raw(19), 0.0);
        assert_eq!(rust.raw(100), 0.0);
        assert_eq!(rust.raw(usize::MAX), 0.0);
    }
    // IA6 mit frischem Empfänger, ebenfalls Kanal 18 weiter 0.
    {
        let (mut rust, c, mut link) = make();
        let mut step = 0usize;
        let mut counters = (0usize, 0usize);
        assert_eq!(
            feed_frame(
                &mut rust,
                &c,
                &ia6_frame(&[4095; 18]),
                10_000,
                120,
                &mut link,
                &mut counters,
                &mut step,
            ),
            status::COMPLETE
        );
        assert_eq!(rust.raw(18), 0.0);
        assert_eq!(rust.raw(19), 0.0);
    }
}

#[test]
fn zero_bytes_frame_size_zero_matches_c() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    // 256 Null-Bytes: erstes Byte stimmt mit sync_byte 0 überein,
    // frame_size bleibt 0, die Position läuft bis 255 und meldet
    // einen Rahmen, der durch die Prüfsumme/Sync-Gate verworfen wird.
    let mut last = status::PENDING;
    for i in 0..256 {
        last = feed_byte(&mut rust, &c, 10_000 + 120 * i as u32, 0, &mut link, step);
        step += 1;
    }
    assert_eq!(last, status::PENDING);
    // Danach ein gültiger Rahmen nach einer Lücke.
    let mut counters = (0usize, 0usize);
    assert_eq!(
        feed_frame(
            &mut rust,
            &c,
            &ia6b_frame(&[1500; 18]),
            50_000,
            120,
            &mut link,
            &mut counters,
            &mut step,
        ),
        status::COMPLETE
    );
}

#[test]
fn random_bytes_match_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x860_200_000);
    let mut now = 1_000u32;
    for step in 0..200_000 {
        now = now.wrapping_add(rng.range(0, 3_000));
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
    }
}
