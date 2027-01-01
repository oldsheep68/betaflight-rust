// SPDX-License-Identifier: GPL-3.0-or-later
// Tests: GHST gegen das C-Original (Provider 14), nach jedem Byte
// Status, alle Kanäle (per `to_bits`) und Rahmenzeit vergleichen.

use bf_common::crc::crc8_dvb_s2;
use bf_config::gen_pg::RxConfig;
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_rx::frame::{status, LinkReport, Report};
use bf_rx::ghst::Ghst;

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
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n)) as u32
    }
    fn byte(&mut self) -> u8 {
        (self.next() & 0xFF) as u8
    }
}

fn pack_primary(channels: &[u16; 4]) -> [u8; 6] {
    [
        channels[0] as u8,
        (((channels[0] >> 8) & 0x0F) | ((channels[1] & 0x0F) << 4)) as u8,
        (channels[1] >> 4) as u8,
        channels[2] as u8,
        (((channels[2] >> 8) & 0x0F) | ((channels[3] & 0x0F) << 4)) as u8,
        (channels[3] >> 4) as u8,
    ]
}

fn build_frame(addr: u8, frame_type: u8, payload: &[u8; 10]) -> Vec<u8> {
    let mut frame = vec![addr, 12, frame_type];
    frame.extend_from_slice(payload);
    let mut crc = crc8_dvb_s2(0, frame_type);
    for &b in payload {
        crc = crc8_dvb_s2(crc, b);
    }
    frame.push(crc);
    frame
}

fn channel_frame(frame_type: u8, primary: &[u16; 4], aux: &[u8; 4]) -> Vec<u8> {
    let mut payload = [0u8; 10];
    payload[..6].copy_from_slice(&pack_primary(primary));
    payload[6..].copy_from_slice(aux);
    build_frame(0x82, frame_type, &payload)
}

fn rssi_frame(frame_type: u8, primary: &[u16; 4], dbm: i16, lq: u8, rf_protocol: u8) -> Vec<u8> {
    let mut payload = [0u8; 10];
    payload[..6].copy_from_slice(&pack_primary(primary));
    payload[6] = lq;
    payload[7] = (-dbm) as u8;
    payload[8] = rf_protocol;
    payload[9] = 0;
    build_frame(0x82, frame_type, &payload)
}

fn make() -> (Ghst, CReceiver, LinkReport) {
    let cfg = test_config();
    let rust = Ghst::new(cfg.get::<RxConfig>());
    let c = CReceiver::new(14, |_| ());
    (rust, c, LinkReport::default())
}

fn check_after_byte(
    rust: &mut Ghst,
    c: &CReceiver,
    link: &mut LinkReport,
    _now: u32,
    step: usize,
    r_status: u8,
) {
    assert_eq!(r_status, c.status(), "Status an Schritt {step}");
    if r_status & status::PROCESSING_REQUIRED != 0 {
        rust.process(link);
        c.process();
    }
    assert_eq!(
        Ghst::CHANNELS as u8,
        c.channel_count(),
        "Kanalzahl an Schritt {step}"
    );
    for ch in 0..Ghst::CHANNELS {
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
}

fn feed_byte(
    rust: &mut Ghst,
    c: &CReceiver,
    now: u32,
    b: u8,
    link: &mut LinkReport,
    step: &mut usize,
) -> u8 {
    rust.byte(now, b);
    c.byte(u64::from(now), b);
    let r_status = rust.status(now, link);
    check_after_byte(rust, c, link, now, *step, r_status);
    *step += 1;
    r_status
}

fn feed_frame(
    rust: &mut Ghst,
    c: &CReceiver,
    frame: &[u8],
    start: u32,
    link: &mut LinkReport,
    counters: &mut (usize, usize),
    step: &mut usize,
) -> u8 {
    let mut last = status::PENDING;
    for (i, &b) in frame.iter().enumerate() {
        last = feed_byte(rust, c, start + 24 * i as u32, b, link, step);
    }
    if last & status::COMPLETE != 0 {
        counters.0 += 1;
    } else if last == status::DROPPED {
        counters.1 += 1;
    }
    last
}

fn feed_rust_frame(rust: &mut Ghst, frame: &[u8], start: u32, link: &mut LinkReport) -> u8 {
    let mut last = status::PENDING;
    for (i, &b) in frame.iter().enumerate() {
        rust.byte(start + 24 * i as u32, b);
        last = rust.status(start + 24 * i as u32, link);
        if last & status::PROCESSING_REQUIRED != 0 {
            rust.process(link);
        }
    }
    last
}

// Nur Bytes ohne Status: der fertig eingehende Rahmen muss im
// geprüften Puffer bleiben, während der nächste Rahmen in den
// anderen Puffer läuft (C: `rxSwapFrameBuffers`).
fn feed_bytes_no_status(rust: &mut Ghst, frame: &[u8], start: u32) {
    for (i, &b) in frame.iter().enumerate() {
        rust.byte(start + 24 * i as u32, b);
    }
}

fn feed_slice_with_status(rust: &mut Ghst, frame: &[u8], start: u32, link: &mut LinkReport) -> u8 {
    let mut last = status::PENDING;
    for (i, &b) in frame.iter().enumerate() {
        rust.byte(start + 24 * i as u32, b);
        last = rust.status(start + 24 * i as u32, link);
        if last & status::PROCESSING_REQUIRED != 0 {
            rust.process(link);
        }
    }
    last
}

#[test]
fn initial_channels_and_settings() {
    let (mut rust, c, mut link) = make();
    assert_eq!(c.channel_count(), Ghst::CHANNELS as u8);
    for ch in 0..Ghst::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Startkanal {ch}"
        );
        assert_eq!(rust.raw(ch), 1500.0, "Startkanal {ch}");
    }
    assert_eq!(rust.frame_time_us(), c.frame_time());
    assert_eq!(rust.status(0, &mut link), status::PENDING);
    assert_eq!(rust.raw(Ghst::CHANNELS), 0.0);
    assert_eq!(rust.raw(100), 0.0);

    let cfg = test_config();
    let settings = Ghst::settings(cfg.get::<RxConfig>());
    let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(settings.baud, 420_000);
    assert_eq!(settings.baud, baud);
    assert_eq!(settings.tx, mode & 2 != 0);
    assert_eq!(settings.two_stop_bits, options & 2 != 0);
    assert_eq!(settings.even_parity, options & 4 != 0);
    assert_eq!(settings.inverted, options & 1 != 0);
    assert_eq!(settings.half_duplex, options & 8 != 0);
    assert_eq!(settings.push_pull, options & 16 != 0);

    let mut cfg_inv = test_config();
    cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
    let c_inv = CReceiver::new(14, |cfg| cfg.get_mut::<RxConfig>().serialrx_inverted = 1);
    let settings_inv = Ghst::settings(cfg_inv.get::<RxConfig>());
    assert_eq!(
        settings_inv.inverted,
        c_inv.fc.uart_settings(0).expect("UART1 offen").2 & 1 != 0
    );
    assert!(settings_inv.inverted);
}

#[test]
fn channels_discarded_before_first_rssi() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let now = 10_000u32;
    let last = feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x30, &[4095, 0, 2048, 1024], &[255, 0, 128, 64]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::PROCESSING_REQUIRED);
    for ch in 0..Ghst::CHANNELS {
        assert_eq!(rust.raw(ch), 1500.0, "Kanal {ch} vor erstem RSSI-Rahmen");
    }
    let last = feed_frame(
        &mut rust,
        &c,
        &rssi_frame(0x33, &[2048, 2048, 2048, 2048], -80, 70, 0x05),
        now + 4_000,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::PROCESSING_REQUIRED);
    assert_eq!(link.rssi, Some(Report::Filtered(664)));
    assert_eq!(link.rssi_dbm, Some(Report::Filtered(-80)));
    assert_eq!(link.link_quality, Some(70));
}

#[test]
fn twelve_bit_and_legacy_frames() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut now = 10_000u32;
    feed_frame(
        &mut rust,
        &c,
        &rssi_frame(0x33, &[2048; 4], -80, 70, 0x05),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;

    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x30, &[2048, 4095, 0, 1024], &[128, 255, 0, 64]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(0), 1500.0);
    assert_eq!(rust.raw(1), 0.25 * 4095.0 + 988.0);
    assert_eq!(rust.raw(2), 988.0);
    assert_eq!(rust.raw(3), 0.25 * 1024.0 + 988.0);
    assert_eq!(rust.raw(4), 512.0 + 988.0);
    assert_eq!(rust.raw(5), 1020.0 + 988.0);
    assert_eq!(rust.raw(6), 988.0);
    assert_eq!(rust.raw(7), 256.0 + 988.0);

    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x10, &[1024; 4], &[128; 4]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(0), 0.25 * 850.0 + 988.0);
    assert_eq!(rust.raw(4), 532.0 + 988.0);

    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x12, &[1024; 4], &[128; 4]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(rust.raw(12), 532.0 + 988.0);
    assert_eq!(rust.raw(15), 532.0 + 988.0);
}

#[test]
fn valid_corrupted_truncated_duplicate_stretched() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x875_87501);
    let mut counters = (0usize, 0usize);
    let mut aborted = 0usize;
    let mut step = 0usize;
    let mut now = 10_000u32;

    feed_frame(
        &mut rust,
        &c,
        &rssi_frame(0x33, &[2048; 4], -80, 70, 0x05),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;

    for _ in 0..500 {
        let primary: [u16; 4] = std::array::from_fn(|_| rng.below(4096) as u16);
        let aux: [u8; 4] = std::array::from_fn(|_| rng.byte());
        if rng.below(5) == 0 {
            let dbm = -117 + rng.below(58) as i16; // -117..-60
            feed_frame(
                &mut rust,
                &c,
                &rssi_frame(0x33, &primary, dbm, rng.byte(), 0x05 + rng.below(4) as u8),
                now,
                &mut link,
                &mut counters,
                &mut step,
            );
        } else {
            let frame_type = match rng.below(3) {
                0 => 0x30,
                1 => 0x31,
                _ => 0x32,
            };
            feed_frame(
                &mut rust,
                &c,
                &channel_frame(frame_type, &primary, &aux),
                now,
                &mut link,
                &mut counters,
                &mut step,
            );
        }
        now += 4_000;
    }

    // Beschädigte Rahmen: Nutzeintrag und CRC verfälscht.
    for _ in 0..20 {
        let mut frame = channel_frame(0x30, &[1500; 4], &[128; 4]);
        frame[10] ^= 0xFF;
        let last = feed_frame(
            &mut rust,
            &c,
            &frame,
            now,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_ne!(last, status::COMPLETE, "beschädigter Rahmen wurde fertig");
        now += 4_000;
        let mut frame2 = channel_frame(0x30, &[1500; 4], &[128; 4]);
        frame2[13] ^= 0xFF;
        let last2 = feed_frame(
            &mut rust,
            &c,
            &frame2,
            now,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_ne!(
            last2,
            status::COMPLETE,
            "CRC-beschädigter Rahmen wurde fertig"
        );
        now += 4_000;
    }

    // Abgeschnittene Rahmen: nur die Hälfte, dann ein neuer Rahmen.
    for _ in 0..10 {
        let frame = channel_frame(0x30, &[1500; 4], &[128; 4]);
        for (i, &b) in frame[..7].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 24 * i as u32, b, &mut link, &mut step);
        }
        aborted += 1;
        now += 4_000;
        feed_frame(
            &mut rust,
            &c,
            &channel_frame(0x30, &[1500; 4], &[128; 4]),
            now,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Duplikate: derselbe Rahmen zweimal hintereinander.
    let frame = channel_frame(0x30, &[1500; 4], &[128; 4]);
    feed_frame(
        &mut rust,
        &c,
        &frame,
        now,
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
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;

    // Zeitgedehnte Rahmen: Pause über 500 µs mitten im Rahmen.
    for _ in 0..10 {
        let frame = channel_frame(0x30, &[1500; 4], &[128; 4]);
        for (i, &b) in frame[..7].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 24 * i as u32, b, &mut link, &mut step);
        }
        aborted += 1;
        let rest_start = now + 7 * 24 + 600;
        for (i, &b) in frame[7..].iter().enumerate() {
            feed_byte(
                &mut rust,
                &c,
                rest_start + 24 * i as u32,
                b,
                &mut link,
                &mut step,
            );
        }
        now = rest_start + 4_000;
        feed_frame(
            &mut rust,
            &c,
            &channel_frame(0x30, &[1500; 4], &[128; 4]),
            now,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Länge über Puffergröße: kein Abschluss.
    let mut long_frame = channel_frame(0x30, &[1500; 4], &[128; 4]);
    long_frame[1] = 20;
    let last = feed_frame(
        &mut rust,
        &c,
        &long_frame,
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::PENDING, "zu langer Rahmen wurde fertig");
    now += 4_000;

    // Nicht-FC-Adresse: CRC ok, aber kein Pufferwechsel.
    let last = feed_frame(
        &mut rust,
        &c,
        &build_frame(0x89, 0x30, &[0; 10]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::PENDING, "Nicht-FC-Rahmen wurde fertig");
    now += 4_000;

    // Zufällige Bytes als Müll.
    for _ in 0..100 {
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, &mut step);
        now += 24;
    }

    assert!(counters.0 > 0, "kein gültiger Rahmen: {counters:?}");
    assert!(counters.1 > 0, "kein verworfener Rahmen: {counters:?}");
    assert!(aborted > 0, "kein abgebrochener Rahmen");
}

#[test]
fn rssi_weak_signal_fix_f021() {
    let cfg = test_config();
    let mut rust = Ghst::new(cfg.get::<RxConfig>());
    let mut link;
    let mut now = 10_000u32;
    let cases: &[(i16, u16)] = &[
        (-117, 0),
        (-116, 17),
        (-60, 1023),
        (-59, 1023),
        (-118, 0),
        (-125, 0),
    ];
    for &(dbm, expected) in cases {
        link = LinkReport::default();
        let last = feed_rust_frame(
            &mut rust,
            &rssi_frame(0x33, &[2048; 4], dbm, 42, 0x05),
            now,
            &mut link,
        );
        assert_eq!(
            last,
            status::COMPLETE | status::PROCESSING_REQUIRED,
            "dBm {dbm}"
        );
        assert_eq!(link.rssi, Some(Report::Filtered(expected)), "dBm {dbm}");
        assert_eq!(link.rssi_dbm, Some(Report::Filtered(dbm)), "dBm {dbm}");
        assert_eq!(link.link_quality, Some(42), "dBm {dbm}");
        now += 4_000;
    }
}

#[test]
fn random_bytes_never_panic() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x875_12345);
    let mut step = 0usize;
    let mut now = 10_000u32;
    for i in 0..200_000 {
        let interval = 1 + rng.below(50);
        if i % 997 == 0 {
            now += 600;
        }
        now += interval;
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, &mut step);
    }
    // Nach 200.000 Zufallsbytes muss ein gültiger Rahmen noch funktionieren.
    let mut counters = (0usize, 0usize);
    let last = feed_frame(
        &mut rust,
        &c,
        &rssi_frame(0x33, &[2048; 4], -80, 70, 0x05),
        now + 4_000,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::PROCESSING_REQUIRED);
}

// Grenztypen der Legacy-Reihe: 0x1e und 0x1f gehören noch dazu
// (C: `GHST_UL_RC_CHANS_HS4_LAST` = 0x1f), 0x20 gehört nicht dazu.
// Die Legacy-Umrechnung der Primärkanaele muss bei 0x1f greifen,
// sonst bleiben die vorherigen Werte stehen.
#[test]
fn legacy_boundary_types_0x1e_0x1f_and_outside() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut now = 10_000u32;
    feed_frame(
        &mut rust,
        &c,
        &rssi_frame(0x33, &[2048; 4], -80, 70, 0x05),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;

    // 0x1f: Primärkanäle legacy, Aux-Kanäle unverändert (start_idx = 0).
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x1f, &[1024, 2048, 512, 4095], &[255, 128, 0, 64]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(0), 0.25 * 850.0 + 988.0);
    assert_eq!(rust.raw(1), 0.25 * 2130.0 + 988.0);
    assert_eq!(rust.raw(2), 0.25 * 210.0 + 988.0);
    assert_eq!(rust.raw(3), 0.25 * 4688.0 + 988.0);
    assert_eq!(rust.raw(4), 1500.0, "0x1f darf Aux nicht anfassen");

    // 0x1e und 0x14: ebenfalls Legacy-Reihe, Primärkanäle umgerechnet.
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x1e, &[2048, 512, 4095, 1024], &[128; 4]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(0), 0.25 * 2130.0 + 988.0);
    assert_eq!(rust.raw(3), 0.25 * 850.0 + 988.0);
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x14, &[512, 4095, 1024, 2048], &[128; 4]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(0), 0.25 * 210.0 + 988.0);
    assert_eq!(rust.raw(1), 0.25 * 4688.0 + 988.0);

    // 0x20: ausserhalb beider Reihen, Kanäle bleiben unverändert.
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x20, &[4095, 0, 0, 4095], &[255; 4]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(0), 0.25 * 210.0 + 988.0);
    assert_eq!(rust.raw(1), 0.25 * 4688.0 + 988.0);

    // 0x3f: letzter 12-Bit-Typ, keine Legacy-Umrechnung.
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x3f, &[4095, 0, 1024, 2048], &[255; 4]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(0), 0.25 * 4095.0 + 988.0);
    assert_eq!(rust.raw(1), 988.0);
    assert_eq!(rust.raw(2), 0.25 * 1024.0 + 988.0);
    assert_eq!(rust.raw(3), 0.25 * 2048.0 + 988.0);
    assert_eq!(rust.raw(4), 1500.0, "0x3f darf Aux nicht anfassen");

    // 0x13: Legacy-RSSI setzt Protokoll, RSSI und legacy Primärkanäle.
    feed_frame(
        &mut rust,
        &c,
        &rssi_frame(0x13, &[1024, 2048, 512, 4095], -80, 70, 0x05),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(link.rssi, Some(Report::Filtered(664)));
    assert_eq!(link.rssi_dbm, Some(Report::Filtered(-80)));
    assert_eq!(link.link_quality, Some(70));
    assert_eq!(rust.raw(0), 0.25 * 850.0 + 988.0);
    assert_eq!(rust.raw(3), 0.25 * 4688.0 + 988.0);
}

// Alle Kanalgruppen (start_idx 4, 8, 12) in beiden Skalierungen,
// mit Aux-Werten, deren Legacy-Umrechnung nicht überläuft.
#[test]
fn all_channel_groups_legacy_and_12bit() {
    let (mut rust, c, mut link) = make();
    let mut counters = (0usize, 0usize);
    let mut step = 0usize;
    let mut now = 10_000u32;
    feed_frame(
        &mut rust,
        &c,
        &rssi_frame(0x33, &[2048; 4], -80, 70, 0x05),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;

    // 12-Bit: 0x30 (CH5-8), 0x31 (CH9-12), 0x32 (CH13-16).
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x30, &[2048, 0, 4095, 1024], &[0, 128, 255, 64]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(0), 1500.0);
    assert_eq!(rust.raw(1), 988.0);
    assert_eq!(rust.raw(2), 0.25 * 4095.0 + 988.0);
    assert_eq!(rust.raw(3), 0.25 * 1024.0 + 988.0);
    assert_eq!(rust.raw(4), 988.0);
    assert_eq!(rust.raw(5), 512.0 + 988.0);
    assert_eq!(rust.raw(6), 1020.0 + 988.0);
    assert_eq!(rust.raw(7), 256.0 + 988.0);
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x31, &[2048, 0, 4095, 1024], &[0, 128, 255, 64]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(8), 988.0);
    assert_eq!(rust.raw(9), 512.0 + 988.0);
    assert_eq!(rust.raw(10), 1020.0 + 988.0);
    assert_eq!(rust.raw(11), 256.0 + 988.0);
    assert_eq!(rust.raw(4), 988.0, "0x31 darf CH5-8 nicht anfassen");
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x32, &[2048, 0, 4095, 1024], &[0, 128, 255, 64]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(12), 988.0);
    assert_eq!(rust.raw(13), 512.0 + 988.0);
    assert_eq!(rust.raw(14), 1020.0 + 988.0);
    assert_eq!(rust.raw(15), 256.0 + 988.0);

    // Legacy: 0x10 (CH5-8), 0x11 (CH9-12), 0x12 (CH13-16).
    // Aux legacy: 5 * byte - 108, Primär legacy: (5 * v >> 2) - 430.
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x10, &[1024, 2048, 512, 4095], &[128, 255, 64, 128]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(0), 0.25 * 850.0 + 988.0);
    assert_eq!(rust.raw(1), 0.25 * 2130.0 + 988.0);
    assert_eq!(rust.raw(4), 532.0 + 988.0);
    assert_eq!(rust.raw(5), 1167.0 + 988.0);
    assert_eq!(rust.raw(6), 212.0 + 988.0);
    assert_eq!(rust.raw(7), 532.0 + 988.0);
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x11, &[1024, 2048, 512, 4095], &[64, 128, 255, 64]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;
    assert_eq!(rust.raw(8), 212.0 + 988.0);
    assert_eq!(rust.raw(9), 532.0 + 988.0);
    assert_eq!(rust.raw(10), 1167.0 + 988.0);
    assert_eq!(rust.raw(11), 212.0 + 988.0);
    assert_eq!(rust.raw(4), 532.0 + 988.0, "0x11 darf CH5-8 nicht anfassen");
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x12, &[2048, 512, 1024, 4095], &[255, 64, 128, 255]),
        now,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(rust.raw(0), 0.25 * 2130.0 + 988.0);
    assert_eq!(rust.raw(1), 0.25 * 210.0 + 988.0);
    assert_eq!(rust.raw(12), 1167.0 + 988.0);
    assert_eq!(rust.raw(13), 212.0 + 988.0);
    assert_eq!(rust.raw(14), 532.0 + 988.0);
    assert_eq!(rust.raw(15), 1167.0 + 988.0);
}

// RSSI-Prozent für jeden dBm-Wert -117..-60 nach der Vertrag Formel,
// plus Klammerung über -60 und Fix F-021 unter -117.
#[test]
fn rssi_percent_all_dbm_values() {
    let cfg = test_config();
    let mut rust = Ghst::new(cfg.get::<RxConfig>());
    let mut now = 10_000u32;
    for dbm in -125i16..=-59i16 {
        let mut link = LinkReport::default();
        let last = feed_rust_frame(
            &mut rust,
            &rssi_frame(0x33, &[2048; 4], dbm, 42, 0x05),
            now,
            &mut link,
        );
        assert_eq!(
            last,
            status::COMPLETE | status::PROCESSING_REQUIRED,
            "dBm {dbm}"
        );
        let expected = if dbm < -117 {
            0
        } else {
            ((1023i32 * (i32::from(dbm) + 117)) / 57).min(1023) as u16
        };
        assert_eq!(link.rssi, Some(Report::Filtered(expected)), "dBm {dbm}");
        assert_eq!(link.rssi_dbm, Some(Report::Filtered(dbm)), "dBm {dbm}");
        assert_eq!(link.link_quality, Some(42), "dBm {dbm}");
        now += 4_000;
    }
}

fn short_frame(len: u8, frame_type: u8, payload: &[u8]) -> Vec<u8> {
    // len = Typ + Nutzeintrag + CRC; Nutzeintragslänge = len - 2
    // (bei len > 12: nur die 10 verfügbaren Nutzeinträge).
    let p = ((len - 2) as usize).min(10);
    let mut frame = vec![0x82, len, frame_type];
    frame.extend_from_slice(&payload[..p]);
    let mut crc = crc8_dvb_s2(0, frame_type);
    for &b in &payload[..p] {
        crc = crc8_dvb_s2(crc, b);
    }
    frame.push(crc);
    frame
}

#[test]
fn short_frames_len_2_to_12() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    let mut now = 10_000u32;
    // Erst Protokoll setzen (voller Rahmen).
    feed_frame(
        &mut rust,
        &c,
        &rssi_frame(0x33, &[2048; 4], -80, 70, 0x05),
        now,
        &mut link,
        &mut (0usize, 0usize),
        &mut step,
    );
    now += 4_000;
    for len in 2u8..=12 {
        let mut payload = [0u8; 10];
        payload[..6].copy_from_slice(&pack_primary(&[1024, 2048, 512, 4095]));
        payload[6..].copy_from_slice(&[128, 255, 64, 128]);
        let frame = short_frame(len, 0x30, &payload);
        let mut last = status::PENDING;
        for (i, &b) in frame.iter().enumerate() {
            last = feed_byte(&mut rust, &c, now + 24 * i as u32, b, &mut link, &mut step);
        }
        assert_eq!(
            last,
            status::COMPLETE | status::PROCESSING_REQUIRED,
            "len {len}"
        );
        now += 4_000;
    }
    // len 13 und 14: full = 15/16 > Puffergröße, kein Abschluss.
    for len in [13u8, 14] {
        let mut payload = [0u8; 10];
        payload[..6].copy_from_slice(&pack_primary(&[1024; 4]));
        let frame = short_frame(len, 0x30, &payload);
        let last = feed_frame(
            &mut rust,
            &c,
            &frame,
            now,
            &mut link,
            &mut (0usize, 0usize),
            &mut step,
        );
        assert_eq!(last, status::PENDING, "len {len} wurde fertig");
        now += 4_000;
    }
}

#[test]
fn timeout_boundary_500_and_501() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    let frame = rssi_frame(0x33, &[2048; 4], -80, 70, 0x05);
    // Genau 500 µs nach dem ersten Byte: kein Neustart (C: `> 500`).
    feed_byte(&mut rust, &c, 10_000, frame[0], &mut link, &mut step);
    feed_byte(&mut rust, &c, 10_500, frame[1], &mut link, &mut step);
    for (i, &b) in frame[2..].iter().enumerate() {
        feed_byte(
            &mut rust,
            &c,
            10_500 + 24 * (i as u32 + 1),
            b,
            &mut link,
            &mut step,
        );
    }
    assert_eq!(rust.raw(0).to_bits(), c.raw(0).to_bits());
    assert_eq!(rust.frame_time_us(), c.frame_time());
    // 501 µs nach dem ersten Byte: Neustart, zweites Byte wird Adresse.
    let frame2 = channel_frame(0x30, &[1024; 4], &[128; 4]);
    let start = 20_000u32;
    feed_byte(&mut rust, &c, start, frame2[0], &mut link, &mut step);
    feed_byte(&mut rust, &c, start + 501, frame2[1], &mut link, &mut step);
    for (i, &b) in frame2[2..].iter().enumerate() {
        feed_byte(
            &mut rust,
            &c,
            start + 501 + 24 * (i as u32 + 1),
            b,
            &mut link,
            &mut step,
        );
    }
    assert_eq!(rust.status(start + 600, &mut link), status::PENDING);
    // Nach der Pause funktioniert ein neuer voller Rahmen wieder.
    let last = feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x30, &[1024; 4], &[128; 4]),
        start + 4_000,
        &mut link,
        &mut (0usize, 0usize),
        &mut step,
    );
    assert_eq!(last, status::COMPLETE | status::PROCESSING_REQUIRED);
}

#[test]
fn legacy_overflow_wrapping() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    let mut now = 10_000u32;
    feed_frame(
        &mut rust,
        &c,
        &rssi_frame(0x33, &[2048; 4], -80, 70, 0x05),
        now,
        &mut link,
        &mut (0usize, 0usize),
        &mut step,
    );
    now += 4_000;
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x10, &[0, 0, 0, 0], &[0, 21, 22, 255]),
        now,
        &mut link,
        &mut (0usize, 0usize),
        &mut step,
    );
    // Primär 0: (0 >> 2) - 430 -> uint16-Wrap 65106.
    assert_eq!(rust.raw(0), 0.25 * 65106.0 + 988.0);
    // Aux 0: -108 -> 65428; Aux 21: -3 -> 65533; Aux 22: 2; Aux 255: 1167.
    assert_eq!(rust.raw(4), 65428.0 + 988.0);
    assert_eq!(rust.raw(5), 65533.0 + 988.0);
    assert_eq!(rust.raw(6), 2.0 + 988.0);
    assert_eq!(rust.raw(7), 1167.0 + 988.0);
}

#[test]
fn rf_protocol_undefined_discards() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    let mut now = 10_000u32;
    // RSSI mit rfProtocol 0x00: Protokoll bleibt UNDEFINED.
    feed_frame(
        &mut rust,
        &c,
        &rssi_frame(0x33, &[4095; 4], -80, 70, 0x00),
        now,
        &mut link,
        &mut (0usize, 0usize),
        &mut step,
    );
    now += 4_000;
    feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x30, &[4095; 4], &[255; 4]),
        now,
        &mut link,
        &mut (0usize, 0usize),
        &mut step,
    );
    for ch in 0..Ghst::CHANNELS {
        assert_eq!(rust.raw(ch), 1500.0, "Kanal {ch} mit UNDEFINED");
    }
}

#[test]
fn status_twice_and_process_twice() {
    let (mut rust, c, mut link) = make();
    let frame = rssi_frame(0x33, &[2048, 4095, 0, 1024], -80, 70, 0x05);
    for (i, &b) in frame.iter().enumerate() {
        rust.byte(10_000 + 24 * i as u32, b);
        c.byte(u64::from(10_000 + 24 * i as u32), b);
    }
    assert_eq!(
        rust.status(10_400, &mut link),
        status::COMPLETE | status::PROCESSING_REQUIRED
    );
    assert_eq!(c.status(), status::COMPLETE | status::PROCESSING_REQUIRED);
    assert_eq!(rust.status(10_400, &mut link), status::PENDING);
    assert_eq!(c.status(), status::PENDING);
    rust.process(&mut link);
    c.process();
    for ch in 0..Ghst::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Kanal {ch}"
        );
    }
    // Zweites process() darf nichts mehr ändern.
    let before: Vec<f32> = (0..Ghst::CHANNELS).map(|ch| rust.raw(ch)).collect();
    rust.process(&mut link);
    c.process();
    for (ch, expected) in before.iter().enumerate() {
        assert_eq!(rust.raw(ch), *expected);
        assert_eq!(rust.raw(ch).to_bits(), c.raw(ch as u8).to_bits());
    }
}

// Fertiger Rahmen im geprüften Puffer muss durch die ersten Bytes
// des nächsten Rahmens unverändert bleiben: initial (incoming 0,
// validated 1) und nach einem Pufferwechsel.
#[test]
fn validated_frame_survives_partial_next_frame() {
    let cfg = test_config();
    let mut rust = Ghst::new(cfg.get::<RxConfig>());
    let mut link = LinkReport::default();
    let mut now = 10_000u32;

    // Erster Rahmen ganz ohne Status, dann drei Bytes des zweiten.
    let first = rssi_frame(0x33, &[2048, 4095, 0, 1024], -80, 70, 0x05);
    feed_bytes_no_status(&mut rust, &first, now);
    let second = channel_frame(0x31, &[1024; 4], &[128, 255, 0, 64]);
    let partial_start = now + 14 * 24;
    feed_bytes_no_status(&mut rust, &second[..3], partial_start);
    let last = rust.status(partial_start + 3 * 24, &mut link);
    assert_eq!(
        last,
        status::COMPLETE | status::PROCESSING_REQUIRED,
        "erster Rahmen wurde durch Teilrahmen zerstört"
    );
    rust.process(&mut link);
    assert_eq!(link.rssi, Some(Report::Filtered(664)));
    assert_eq!(link.rssi_dbm, Some(Report::Filtered(-80)));
    assert_eq!(link.link_quality, Some(70));
    assert_eq!(rust.raw(0), 1500.0);
    assert_eq!(rust.raw(1), 0.25 * 4095.0 + 988.0);
    assert_eq!(rust.raw(2), 988.0);
    assert_eq!(rust.raw(3), 0.25 * 1024.0 + 988.0);
    // Rest des zweiten Rahmens vervollständigen.
    let rest_start = partial_start + 3 * 24 + 24;
    let last = feed_slice_with_status(&mut rust, &second[3..], rest_start, &mut link);
    assert_eq!(last, status::COMPLETE | status::PROCESSING_REQUIRED);
    assert_eq!(rust.raw(8), 512.0 + 988.0);
    assert_eq!(rust.raw(9), 1020.0 + 988.0);
    assert_eq!(rust.raw(10), 988.0);
    assert_eq!(rust.raw(11), 256.0 + 988.0);

    // Zweite Runde nach Pufferwechsel: Rahmen 0x30, dann Teilrahmen 0x32.
    now = rest_start + 14 * 24 + 4_000;
    let third = channel_frame(0x30, &[4095, 0, 1024, 2048], &[0, 128, 255, 64]);
    feed_bytes_no_status(&mut rust, &third, now);
    let fourth = channel_frame(0x32, &[1024; 4], &[128, 255, 0, 64]);
    let partial_start = now + 14 * 24;
    feed_bytes_no_status(&mut rust, &fourth[..3], partial_start);
    let last = rust.status(partial_start + 3 * 24, &mut link);
    assert_eq!(
        last,
        status::COMPLETE | status::PROCESSING_REQUIRED,
        "dritter Rahmen wurde durch Teilrahmen zerstört"
    );
    rust.process(&mut link);
    assert_eq!(rust.raw(0), 0.25 * 4095.0 + 988.0);
    assert_eq!(rust.raw(4), 988.0);
    assert_eq!(rust.raw(5), 512.0 + 988.0);
    let rest_start = partial_start + 3 * 24 + 24;
    let last = feed_slice_with_status(&mut rust, &fourth[3..], rest_start, &mut link);
    assert_eq!(last, status::COMPLETE | status::PROCESSING_REQUIRED);
    assert_eq!(rust.raw(12), 512.0 + 988.0);
    assert_eq!(rust.raw(15), 256.0 + 988.0);
}
