// SPDX-License-Identifier: GPL-3.0-or-later
//! T-850: CRSF gegen den C-Code, Byte für Byte.

use bf_common::crc::crc8_dvb_s2_update;
use bf_config::gen_pg::RxConfig;
use bf_oracle_fc::flight::{crsf_rc_frame, test_config, CReceiver};
use bf_rx::crsf::Crsf;
use bf_rx::frame::{status, LinkReport, Report};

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

fn build_frame(address: u8, frame_type: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![address, (1 + payload.len() + 1) as u8, frame_type];
    frame.extend_from_slice(payload);
    let crc = crc8_dvb_s2_update(
        0,
        [frame_type]
            .iter()
            .copied()
            .chain(payload.iter().copied())
            .collect::<Vec<_>>()
            .as_slice(),
    );
    frame.push(crc);
    frame
}

fn build_subset(start: u8, resolution_conf: u8, values: &[u16]) -> Vec<u8> {
    let bits = match resolution_conf {
        0 => 10,
        1 => 11,
        2 => 12,
        _ => 13,
    };
    let mask = match resolution_conf {
        0 => 0x03FF,
        1 => 0x07FF,
        2 => 0x0FFF,
        _ => 0x1FFF,
    };
    let mut payload = vec![start | (resolution_conf << 5)];
    let (mut acc, mut bits_left) = (0u32, 0usize);
    for &v in values {
        acc |= (v as u32 & mask) << bits_left;
        bits_left += bits;
        while bits_left >= 8 {
            payload.push(acc as u8);
            acc >>= 8;
            bits_left -= 8;
        }
    }
    build_frame(0xC8, 0x17, &payload)
}

fn make() -> (Crsf, CReceiver, LinkReport) {
    let cfg = test_config();
    let rust = Crsf::new(cfg.get::<RxConfig>());
    let c = CReceiver::new(9, |_| ());
    (rust, c, LinkReport::default())
}

/// Ein Byte in beide Decoder, danach Status, Kanäle und Rahmenzeit vergleichen.
fn feed_byte(
    rust: &mut Crsf,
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
    for ch in 0..Crsf::CHANNELS {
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

#[allow(clippy::too_many_arguments)]
fn feed_frame(
    rust: &mut Crsf,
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
        } else if last == status::DROPPED {
            counters.1 += 1;
        }
    }
    last
}

fn feed_seq(
    rust: &mut Crsf,
    c: &CReceiver,
    bytes: &[u8],
    start: u32,
    step_us: u32,
    link: &mut LinkReport,
    step: &mut usize,
) -> u8 {
    let mut last = status::PENDING;
    for (i, &b) in bytes.iter().enumerate() {
        last = feed_byte(rust, c, start + step_us * i as u32, b, link, *step);
        *step += 1;
    }
    last
}

#[test]
fn initial_channels_and_settings() {
    let (mut rust, c, mut link) = make();
    assert_eq!(c.channel_count(), Crsf::CHANNELS as u8);
    for ch in 0..Crsf::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Startkanal {ch}"
        );
    }
    assert_eq!(rust.frame_time_us(), c.frame_time());
    assert_eq!(rust.status(0, &mut link), status::PENDING);
    assert_eq!(rust.raw(Crsf::CHANNELS), 0.0);
    assert_eq!(rust.raw(100), 0.0);

    let cfg = test_config();
    let settings = Crsf::settings(cfg.get::<RxConfig>());
    let (_, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(settings.baud, 420_000);
    assert_eq!(settings.tx, mode & 2 != 0);
    assert_eq!(settings.two_stop_bits, options & 2 != 0);
    assert_eq!(settings.even_parity, options & 4 != 0);
    assert_eq!(settings.inverted, options & 1 != 0);
    assert_eq!(settings.half_duplex, options & 8 != 0);
    assert_eq!(settings.push_pull, options & 16 != 0);

    let mut cfg_inv = test_config();
    cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
    let c_inv = CReceiver::new(9, |cfg| cfg.get_mut::<RxConfig>().serialrx_inverted = 1);
    let settings_inv = Crsf::settings(cfg_inv.get::<RxConfig>());
    let (_, _, options_inv) = c_inv.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(settings_inv.inverted, options_inv & 1 != 0);
}

#[test]
fn valid_corrupted_truncated_duplicate_stretched() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0xC850_8501);
    let mut counters = (0usize, 0usize);
    let mut aborted = 0usize;
    let mut step = 0usize;
    let mut now = 10_000u32;

    for _ in 0..500 {
        let us: [u16; 16] = std::array::from_fn(|_| rng.range(988, 2012) as u16);
        feed_frame(
            &mut rust,
            &c,
            &crsf_rc_frame(&us),
            now,
            24,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Beschädigte Rahmen: Nutzeintrag und CRC verfälscht.
    for _ in 0..20 {
        let mut frame = crsf_rc_frame(&[1500; 16]).to_vec();
        frame[10] ^= 0xFF;
        let last = feed_frame(
            &mut rust,
            &c,
            &frame,
            now,
            24,
            &mut link,
            &mut counters,
            &mut step,
        );
        assert_ne!(last, status::COMPLETE, "beschädigter Rahmen wurde fertig");
        now += 4_000;
        let mut frame2 = crsf_rc_frame(&[1500; 16]).to_vec();
        frame2[25] ^= 0xFF;
        let last2 = feed_frame(
            &mut rust,
            &c,
            &frame2,
            now,
            24,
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
        let frame = crsf_rc_frame(&[1500; 16]);
        for (i, &b) in frame[..10].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 24 * i as u32, b, &mut link, step);
            step += 1;
        }
        aborted += 1;
        now += 4_000;
        feed_frame(
            &mut rust,
            &c,
            &crsf_rc_frame(&[1500; 16]),
            now,
            24,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Duplikate: derselbe Rahmen zweimal hintereinander.
    let frame = crsf_rc_frame(&[1500; 16]);
    feed_frame(
        &mut rust,
        &c,
        &frame,
        now,
        24,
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
        24,
        &mut link,
        &mut counters,
        &mut step,
    );
    now += 4_000;

    // Zeitgedehnte Rahmen: Pause über 1748 µs mitten im Rahmen.
    for _ in 0..10 {
        let frame = crsf_rc_frame(&[1500; 16]);
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, now + 24 * i as u32, b, &mut link, step);
            step += 1;
        }
        aborted += 1;
        let rest_start = now + 13 * 24 + 3_000;
        for (i, &b) in frame[13..].iter().enumerate() {
            feed_byte(
                &mut rust,
                &c,
                rest_start + 24 * i as u32,
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        now = rest_start + 4_000;
        feed_frame(
            &mut rust,
            &c,
            &crsf_rc_frame(&[1500; 16]),
            now,
            24,
            &mut link,
            &mut counters,
            &mut step,
        );
        now += 4_000;
    }

    // Verworfen: 0x17 mit Startkanal 16 und mit null Kanälen.
    let dropped_start = build_subset(16, 1, &[1000]);
    let last = feed_frame(
        &mut rust,
        &c,
        &dropped_start,
        now,
        24,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last, status::DROPPED, "Startkanal 16 muss verworfen werden");
    now += 4_000;
    let dropped_empty = build_frame(0xC8, 0x17, &[0]);
    let last2 = feed_frame(
        &mut rust,
        &c,
        &dropped_empty,
        now,
        24,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(
        last2,
        status::DROPPED,
        "null Kanäle müssen verworfen werden"
    );
    now += 4_000;

    // 0x17 gültig, Startkanal 4, 11 Bit.
    let subset = build_subset(
        4,
        1,
        &[
            1000, 1100, 1200, 1300, 1400, 1500, 1600, 1700, 1800, 1900, 2000, 2012,
        ],
    );
    let last3 = feed_frame(
        &mut rust,
        &c,
        &subset,
        now,
        24,
        &mut link,
        &mut counters,
        &mut step,
    );
    assert_eq!(last3, status::COMPLETE, "gültiger 0x17 muss fertig werden");

    // Müllbytes.
    for _ in 0..100 {
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
        step += 1;
        now += 24;
    }

    assert!(counters.0 > 0, "kein gültiger Rahmen");
    assert!(counters.1 > 0, "kein verworfener Rahmen");
    assert!(aborted > 0, "kein abgebrochener Rahmen");
}

#[test]
fn random_bytes_match_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng(0x850_200_000);
    let mut now = 1_000u32;
    for step in 0..200_000 {
        now = now.wrapping_add(rng.range(0, 3_000));
        feed_byte(&mut rust, &c, now, rng.byte(), &mut link, step);
    }
}

#[allow(clippy::explicit_counter_loop)]
#[test]
fn link_statistics_0x14() {
    let (mut rust, c, mut link) = make();
    let payload = [40u8, 55, 80, (-12i8) as u8, 1, 2, 5, 60, 70, (-8i8) as u8];
    let frame = build_frame(0xC8, 0x14, &payload);
    let mut step = 0;
    for (i, &b) in frame.iter().enumerate() {
        feed_byte(&mut rust, &c, 10_000 + 24 * i as u32, b, &mut link, step);
        step += 1;
    }
    assert_eq!(
        link.rssi,
        Some(Report::Filtered(c.fc.read::<u16>("rssiRaw")))
    );
    assert_eq!(
        link.rssi_dbm,
        Some(Report::Filtered(c.fc.read::<i16>("rssiDbmRaw")))
    );
    assert_eq!(
        link.rsnr,
        Some(Report::Filtered(c.fc.read::<i16>("rsnrRaw")))
    );
    assert_eq!(link.link_quality, Some(c.fc.read::<u16>("linkQuality")));
    assert_eq!(link.rf_mode, Some(c.fc.read::<u8>("rfMode")));
    assert_eq!(link.uplink_mw, Some(c.fc.read::<u16>("uplinkTxPwrMw")));
    assert_eq!(link.antenna, Some(c.fc.read::<i8>("activeAntenna") as u8));
}

#[allow(clippy::explicit_counter_loop)]
#[test]
fn link_statistics_tx_0x1d() {
    let (mut rust, c, mut link) = make();
    let payload = [30u8, 100, 90, (-5i8) as u8, 3, 15];
    let frame = build_frame(0xC8, 0x1D, &payload);
    let mut step = 0;
    for (i, &b) in frame.iter().enumerate() {
        feed_byte(&mut rust, &c, 10_000 + 24 * i as u32, b, &mut link, step);
        step += 1;
    }
    // Der Oracle-Build schaltet USE_CRSF_V3 ab (SITL undef USE_TELEMETRY_CRSF),
    // also ignoriert C 0x1D. Der Decoder übernimmt es trotzdem; Werte direkt prüfen.
    // 100 Prozent skaliert mit DEFINE_SCALE_FN zu 1022.9999, also 1022 (nicht 1023).
    assert_eq!(link.rssi, Some(Report::Filtered(1022)));
    assert_eq!(link.rssi_dbm, Some(Report::Filtered(-30)));
    assert_eq!(link.rsnr, Some(Report::Filtered(-5)));
    assert_eq!(link.link_quality, Some(90));
    assert_eq!(link.rf_mode, None);
    assert_eq!(link.uplink_mw, None);
    assert_eq!(link.antenna, None);
}

#[test]
fn link_statistics_timeout() {
    let (mut rust, c, mut link) = make();
    c.fc.set_time(300_000);
    assert_eq!(rust.status(300_000, &mut link), status::PENDING);
    assert_eq!(c.status(), status::PENDING);
    assert_eq!(link.rssi, Some(Report::Direct(0)));
    assert_eq!(link.rssi_dbm, Some(Report::Direct(-130)));
    assert_eq!(link.rsnr, Some(Report::Direct(-30)));
    assert_eq!(link.link_quality, Some(0));
    assert_eq!(c.fc.read::<u16>("rssiRaw"), 0);
    assert_eq!(c.fc.read::<i16>("rssiDbmRaw"), -130);
    assert_eq!(c.fc.read::<i16>("rsnrRaw"), -30);
    assert_eq!(c.fc.read::<u16>("linkQuality"), 0);
}

#[test]
fn uplink_power_states_all_indices() {
    let expected: [u16; 9] = [0, 10, 25, 100, 500, 1000, 2000, 250, 50];
    for (index, &mw) in expected.iter().enumerate() {
        let (mut rust, c, mut link) = make();
        let payload = [
            40u8,
            55,
            80,
            (-12i8) as u8,
            1,
            2,
            index as u8,
            60,
            70,
            (-8i8) as u8,
        ];
        let frame = build_frame(0xC8, 0x14, &payload);
        let mut step = 0;
        let last = feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
        assert_eq!(last, status::PENDING, "Index {index}");
        assert_eq!(link.uplink_mw, Some(mw), "Index {index}");
        assert_eq!(
            link.uplink_mw,
            Some(c.fc.read::<u16>("uplinkTxPwrMw")),
            "Index {index} gegen C"
        );
        assert_eq!(link.antenna, Some(1), "Index {index}");
        assert_eq!(link.rf_mode, Some(2), "Index {index}");
    }
    for &index in &[9u8, 255] {
        let (mut rust, c, mut link) = make();
        let payload = [
            40u8,
            55,
            80,
            (-12i8) as u8,
            1,
            2,
            index,
            60,
            70,
            (-8i8) as u8,
        ];
        let frame = build_frame(0xC8, 0x14, &payload);
        let mut step = 0;
        feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
        assert_eq!(link.uplink_mw, Some(0), "Index {index} muss auf 0 fallen");
        assert_eq!(link.uplink_mw, Some(c.fc.read::<u16>("uplinkTxPwrMw")));
    }
}

#[test]
fn link_statistics_antenna_and_rssi_clamp() {
    // Antenne 1 und Antenne 2 wählen unterschiedliche RSSI-Werte.
    for &(antenna, rssi_dbm) in &[(0u8, -40i16), (1, -55), (2, -55)] {
        let (mut rust, c, mut link) = make();
        let payload = [
            40u8,
            55,
            80,
            (-12i8) as u8,
            antenna,
            2,
            5,
            60,
            70,
            (-8i8) as u8,
        ];
        let frame = build_frame(0xC8, 0x14, &payload);
        let mut step = 0;
        feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
        assert_eq!(
            link.rssi,
            Some(Report::Filtered(c.fc.read::<u16>("rssiRaw"))),
            "Antenne {antenna}"
        );
        assert_eq!(
            link.rssi_dbm,
            Some(Report::Filtered(rssi_dbm)),
            "Antenne {antenna}"
        );
        assert_eq!(link.antenna, Some(antenna));
    }
    // dBm unter CRSF_RSSI_MIN: rssi_dbm bleibt unverändert, rssi wird geklemmt.
    let (mut rust, c, mut link) = make();
    let payload = [200u8, 55, 80, (-12i8) as u8, 0, 2, 5, 60, 70, (-8i8) as u8];
    let frame = build_frame(0xC8, 0x14, &payload);
    let mut step = 0;
    feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
    assert_eq!(link.rssi_dbm, Some(Report::Filtered(-200)));
    assert_eq!(link.rssi, Some(Report::Filtered(0)));
    assert_eq!(
        link.rssi,
        Some(Report::Filtered(c.fc.read::<u16>("rssiRaw")))
    );
    assert_eq!(
        link.rssi_dbm,
        Some(Report::Filtered(c.fc.read::<i16>("rssiDbmRaw")))
    );
    // dBm an der Obergrenze CRSF_RSSI_MAX = 0.
    let (mut rust, c, mut link) = make();
    let payload = [0u8, 55, 80, (-12i8) as u8, 0, 2, 5, 60, 70, (-8i8) as u8];
    let frame = build_frame(0xC8, 0x14, &payload);
    let mut step = 0;
    feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
    assert_eq!(link.rssi_dbm, Some(Report::Filtered(0)));
    assert_eq!(link.rssi, Some(Report::Filtered(1023)));
    assert_eq!(
        link.rssi,
        Some(Report::Filtered(c.fc.read::<u16>("rssiRaw")))
    );
}

#[test]
fn link_statistics_wrong_address_or_length_ignored() {
    let full_0x14 = [
        40u8,
        55,
        80,
        (-12i8) as u8,
        1,
        2,
        5,
        60,
        70,
        (-8i8) as u8,
        42,
    ];
    for &(address, len) in &[(0xEAu8, 10usize), (0xC8, 9), (0xC8, 11), (0xEA, 9)] {
        let (mut rust, c, mut link) = make();
        let frame = build_frame(address, 0x14, &full_0x14[..len]);
        let mut step = 0;
        let last = feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
        assert_eq!(last, status::PENDING, "Adresse {address:#X} Länge {len}");
        assert_eq!(
            link,
            LinkReport::default(),
            "0x14 Adresse {address:#X} Länge {len} muss ignoriert werden"
        );
    }
    let full_0x1d = [30u8, 100, 90, (-5i8) as u8, 3, 15, 42];
    for &(address, len) in &[(0xEAu8, 6usize), (0xC8, 5), (0xC8, 7)] {
        let (mut rust, c, mut link) = make();
        let frame = build_frame(address, 0x1D, &full_0x1d[..len]);
        let mut step = 0;
        let last = feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
        assert_eq!(last, status::PENDING, "Adresse {address:#X} Länge {len}");
        assert_eq!(
            link,
            LinkReport::default(),
            "0x1D Adresse {address:#X} Länge {len} muss ignoriert werden"
        );
    }
}

#[test]
fn link_statistics_tx_percentage_clamp_and_values() {
    for &pct in &[0u8, 1, 50, 99, 100, 101, 255] {
        let (mut rust, c, mut link) = make();
        let payload = [30u8, pct, 90, (-5i8) as u8, 3, 15];
        let frame = build_frame(0xC8, 0x1D, &payload);
        let mut step = 0;
        feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
        // Erwartung mit geklemmtem Prozentwert, wie in der Portierung.
        let expected = (pct.min(100) as f32 * (1023.0f32 / 100.0f32)) as u16;
        assert_eq!(link.rssi, Some(Report::Filtered(expected)), "Prozent {pct}");
        assert_eq!(link.rssi_dbm, Some(Report::Filtered(-30)));
        assert_eq!(link.rsnr, Some(Report::Filtered(-5)));
        assert_eq!(link.link_quality, Some(90));
    }
    // Feste Anker: 0 -> 0, 100 -> 1022 (Float-Kürzung, nicht 1023).
    let (mut rust, c, mut link) = make();
    let frame = build_frame(0xC8, 0x1D, &[30u8, 0, 90, (-5i8) as u8, 3, 15]);
    let mut step = 0;
    feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
    assert_eq!(link.rssi, Some(Report::Filtered(0)));
    let (mut rust, c, mut link) = make();
    let frame = build_frame(0xC8, 0x1D, &[30u8, 100, 90, (-5i8) as u8, 3, 15]);
    let mut step = 0;
    feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
    assert_eq!(link.rssi, Some(Report::Filtered(1022)));
}

#[test]
fn short_frame_length_two_completes_immediately() {
    let (mut rust, c, mut link) = make();
    let frame = build_frame(0xC8, 0x16, &[]);
    assert_eq!(frame.len(), 4);
    let mut step = 0;
    let last = feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
    assert_eq!(last, status::COMPLETE, "Länge 2 muss sofort fertig werden");
}

#[test]
fn invalid_frame_lengths_recover_with_valid_frame() {
    for &bad_len in &[0u8, 1, 63] {
        let (mut rust, c, mut link) = make();
        let mut step = 0;
        feed_seq(
            &mut rust,
            &c,
            &[0xC8, bad_len, 0xAA],
            10_000,
            24,
            &mut link,
            &mut step,
        );
        let last = feed_seq(
            &mut rust,
            &c,
            &crsf_rc_frame(&[1500; 16]),
            10_100,
            24,
            &mut link,
            &mut step,
        );
        assert_eq!(
            last,
            status::COMPLETE,
            "schlechte Länge {bad_len} muss zurücksetzen"
        );
    }
}

#[test]
fn max_frame_length_62_is_accepted() {
    let (mut rust, c, mut link) = make();
    let payload = vec![0xAA; 60];
    let frame = build_frame(0xC8, 0x02, &payload);
    assert_eq!(frame.len(), 64);
    let mut step = 0;
    let last = feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
    assert_eq!(last, status::PENDING, "Länge 62 muss angenommen werden");
    assert_eq!(rust.frame_time_us(), 0);
    let last2 = feed_seq(
        &mut rust,
        &c,
        &crsf_rc_frame(&[1500; 16]),
        30_000,
        24,
        &mut link,
        &mut step,
    );
    assert_eq!(
        last2,
        status::COMPLETE,
        "nach Länge 62 muss ein gültiger Rahmen gehen"
    );
}

#[test]
fn subset_resolutions_all() {
    for (res, values) in [
        (
            0u8,
            &[0u16, 1, 2, 100, 255, 512, 1023, 42, 999, 511, 256, 128] as &[u16],
        ),
        (
            1,
            &[
                0u16, 1, 2, 100, 500, 1024, 2047, 42, 1999, 511, 256, 128, 2046,
            ] as &[u16],
        ),
        (
            2,
            &[0u16, 1, 2, 100, 500, 1024, 2047, 4095, 42, 3000, 1023, 128] as &[u16],
        ),
        (
            3,
            &[
                0u16, 1, 2, 100, 500, 1024, 2047, 4095, 8191, 42, 7000, 1023, 128,
            ] as &[u16],
        ),
    ] {
        let (mut rust, c, mut link) = make();
        let frame = build_subset(0, res, values);
        let mut step = 0;
        let last = feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
        assert_eq!(last, status::COMPLETE, "Auflösung {res}");
    }
    // Startkanal 4, 10 Bit.
    let (mut rust, c, mut link) = make();
    let frame = build_subset(4, 0, &[0, 1023, 1, 512, 999, 256]);
    let mut step = 0;
    assert_eq!(
        feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step),
        status::COMPLETE
    );
    // Startkanal 12: nur 4 von 8 Kanälen passen.
    let (mut rust, c, mut link) = make();
    let frame = build_subset(12, 1, &[1000, 1100, 1200, 1300, 1400, 1500, 1600, 1700]);
    let mut step = 0;
    assert_eq!(
        feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step),
        status::COMPLETE
    );
    // Startkanal 15: nur 1 von 2 Kanälen passt.
    let (mut rust, c, mut link) = make();
    let frame = build_subset(15, 1, &[1000, 1100]);
    let mut step = 0;
    assert_eq!(
        feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step),
        status::COMPLETE
    );
}

#[test]
fn link_status_timeout_boundary() {
    // Frisch: exakt 250_000 ist noch kein Timeout, 250_001 ist es.
    let (mut rust, _c, mut link) = make();
    assert_eq!(rust.status(250_000, &mut link), status::PENDING);
    assert_eq!(link, LinkReport::default());
    let mut after = LinkReport::default();
    assert_eq!(rust.status(250_001, &mut after), status::PENDING);
    assert_eq!(after.rssi, Some(Report::Direct(0)));
    assert_eq!(after.rssi_dbm, Some(Report::Direct(-130)));
    assert_eq!(after.rsnr, Some(Report::Direct(-30)));
    assert_eq!(after.link_quality, Some(0));
    // Nach einem Statistikrahmen: exakt +250_000 behält die Filterwerte.
    let (mut rust, c, mut link) = make();
    let payload = [40u8, 55, 80, (-12i8) as u8, 0, 2, 5, 60, 70, (-8i8) as u8];
    let frame = build_frame(0xC8, 0x14, &payload);
    let mut step = 0;
    feed_seq(&mut rust, &c, &frame, 10_000, 24, &mut link, &mut step);
    let last_byte = 10_000 + 24 * 13;
    let mut boundary = LinkReport::default();
    assert_eq!(
        rust.status(last_byte + 250_000, &mut boundary),
        status::PENDING
    );
    assert_eq!(boundary, LinkReport::default());
    let mut after2 = LinkReport::default();
    assert_eq!(
        rust.status(last_byte + 250_001, &mut after2),
        status::PENDING
    );
    assert_eq!(after2.rssi, Some(Report::Direct(0)));
    assert_eq!(after2.rssi_dbm, Some(Report::Direct(-130)));
    assert_eq!(after2.rsnr, Some(Report::Direct(-30)));
    assert_eq!(after2.link_quality, Some(0));
    // C an derselben Grenze.
    c.fc.set_time((last_byte + 250_000) as u64);
    assert_eq!(c.status(), status::PENDING);
    assert_ne!(c.fc.read::<u16>("rssiRaw"), 0);
    c.fc.set_time((last_byte + 250_001) as u64);
    assert_eq!(c.status(), status::PENDING);
    assert_eq!(c.fc.read::<u16>("rssiRaw"), 0);
    assert_eq!(c.fc.read::<i16>("rssiDbmRaw"), -130);
    assert_eq!(c.fc.read::<i16>("rsnrRaw"), -30);
    assert_eq!(c.fc.read::<u16>("linkQuality"), 0);
}

#[test]
fn frame_time_needed_boundary() {
    // Exakt 1748 µs nach Rahmenstart: noch kein Abbruch.
    let (mut rust, c, mut link) = make();
    let frame = crsf_rc_frame(&[1500; 16]);
    let mut step = 0;
    for (i, &b) in frame[..13].iter().enumerate() {
        feed_byte(&mut rust, &c, 10_000 + 24 * i as u32, b, &mut link, step);
        step += 1;
    }
    let mut last = status::PENDING;
    for &b in &frame[13..] {
        last = feed_byte(&mut rust, &c, 10_000 + 1748, b, &mut link, step);
        step += 1;
    }
    assert_eq!(last, status::COMPLETE, "1748 muss weiterlaufen");
    // 1749 µs nach Rahmenstart: Abbruch.
    let (mut rust, c, mut link) = make();
    let frame = crsf_rc_frame(&[1500; 16]);
    let mut step = 0;
    for (i, &b) in frame[..13].iter().enumerate() {
        feed_byte(&mut rust, &c, 10_000 + 24 * i as u32, b, &mut link, step);
        step += 1;
    }
    let mut last = status::PENDING;
    for &b in &frame[13..] {
        last = feed_byte(&mut rust, &c, 10_000 + 1749, b, &mut link, step);
        step += 1;
    }
    assert_ne!(last, status::COMPLETE, "1749 muss abbrechen");
}

#[test]
fn initial_channels_with_other_midrc() {
    for &midrc in &[1000u16, 2000] {
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().midrc = midrc;
        let rust = Crsf::new(cfg.get::<RxConfig>());
        let c = CReceiver::new(9, |cfg| cfg.get_mut::<RxConfig>().midrc = midrc);
        for ch in 0..Crsf::CHANNELS {
            assert_eq!(
                rust.raw(ch).to_bits(),
                c.raw(ch as u8).to_bits(),
                "midrc {midrc} Kanal {ch}"
            );
        }
        assert_eq!(rust.frame_time_us(), c.frame_time());
    }
}
