// SPDX-License-Identifier: GPL-3.0-or-later
//! T-898: Funkstärke und Verbindungsqualität gegen den C-Code, je 20 s.

use bf_common::crc::crc8_dvb_s2_update;
use bf_config::gen_pg::RxConfig;
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_oracle_fc::Fc;
use bf_rx::crsf::Crsf;
use bf_rx::frame::{status, LinkReport, Report};
use bf_rx::link::{Link, LqSource, RssiSource};
use bf_rx::sbus::Sbus;

fn base_cfg() -> bf_config::pg::Config {
    let mut cfg = test_config();
    let rx = cfg.get_mut::<RxConfig>();
    rx.rssi_scale = 100;
    rx.rssi_offset = 0;
    rx.rssi_invert = 0;
    rx.rssi_channel = 0;
    rx.rssi_smoothing = 125;
    rx.rssi_src_frame_lpf_period = 30;
    rx.rssi_src_frame_errors = 0;
    cfg
}

// C-Helfer: Signaturen aus rx.h.
unsafe fn c_update_rssi(fc: &Fc, now: u32) {
    fc.set_time(now as u64);
    fc.func::<extern "C" fn(u32)>("updateRSSI")(now);
}
unsafe fn c_get_rssi(fc: &Fc) -> u16 {
    fc.func::<extern "C" fn() -> u16>("getRssi")()
}
unsafe fn c_get_rssi_percent(fc: &Fc) -> u8 {
    fc.func::<extern "C" fn() -> u8>("getRssiPercent")()
}
unsafe fn c_get_rssi_dbm(fc: &Fc) -> i16 {
    fc.func::<extern "C" fn() -> i16>("getRssiDbm")()
}
unsafe fn c_get_rsnr(fc: &Fc) -> i16 {
    fc.func::<extern "C" fn() -> i16>("getRsnr")()
}
unsafe fn c_link_quality(fc: &Fc) -> u16 {
    fc.func::<extern "C" fn() -> u16>("rxGetLinkQuality")()
}
unsafe fn c_link_quality_percent(fc: &Fc) -> u16 {
    fc.func::<extern "C" fn() -> u16>("rxGetLinkQualityPercent")()
}

fn build_crsf_frame(address: u8, frame_type: u8, payload: &[u8]) -> Vec<u8> {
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

fn check_link(link: &Link, rx: &RxConfig, fc: &Fc, step: usize) {
    assert_eq!(
        link.rssi(rx),
        unsafe { c_get_rssi(fc) },
        "rssi an Schritt {step}"
    );
    assert_eq!(
        link.rssi_percent(rx),
        unsafe { c_get_rssi_percent(fc) },
        "rssi_percent an Schritt {step}"
    );
    assert_eq!(
        link.rssi_dbm(),
        unsafe { c_get_rssi_dbm(fc) },
        "rssi_dbm an Schritt {step}"
    );
    assert_eq!(
        link.rsnr(),
        unsafe { c_get_rsnr(fc) },
        "rsnr an Schritt {step}"
    );
    assert_eq!(
        link.link_quality(),
        unsafe { c_link_quality(fc) },
        "link_quality an Schritt {step}"
    );
    assert_eq!(
        link.link_quality_percent(),
        unsafe { c_link_quality_percent(fc) },
        "link_quality_percent an Schritt {step}"
    );
}

#[test]
fn source_selection() {
    let cases: &[(u8, bool, u8, u8, RssiSource, LqSource)] = &[
        (9, false, 0, 0, RssiSource::Crsf, LqSource::Crsf),
        (9, false, 3, 0, RssiSource::RxChannel, LqSource::Crsf),
        (9, true, 0, 0, RssiSource::Adc, LqSource::Crsf),
        (14, false, 0, 0, RssiSource::RxProtocol, LqSource::Ghst),
        (12, false, 0, 0, RssiSource::RxProtocol, LqSource::None),
        (13, false, 0, 0, RssiSource::RxProtocol, LqSource::None),
        (15, false, 0, 0, RssiSource::RxProtocol, LqSource::None),
        (5, false, 0, 0, RssiSource::RxProtocol, LqSource::None), // SPI: Spektrum
        (16, false, 0, 0, RssiSource::Mavlink, LqSource::Mavlink),
        (2, false, 0, 1, RssiSource::FrameErrors, LqSource::None),
        (2, false, 0, 0, RssiSource::None, LqSource::None),
        (3, false, 0, 0, RssiSource::Crsf, LqSource::Crsf), // SERIAL: serialrx_provider
        (4, false, 0, 0, RssiSource::None, LqSource::None), // MSP
        (0, false, 0, 0, RssiSource::None, LqSource::None),
    ];
    for &(provider, adc, channel, frame_errors, want_rssi, want_lq) in cases {
        let mut cfg = base_cfg();
        cfg.get_mut::<RxConfig>().rssi_channel = channel;
        cfg.get_mut::<RxConfig>().rssi_src_frame_errors = frame_errors;
        let link = Link::new(cfg.get::<RxConfig>(), provider, adc);
        assert_eq!(link.rssi_source, want_rssi, "provider {provider}");
        assert_eq!(link.lq_source, want_lq, "provider {provider}");
    }
}

#[test]
fn adc_fixed_values() {
    let cfg = base_cfg();
    let mut link = Link::new(cfg.get::<RxConfig>(), 3, true);
    assert_eq!(link.rssi_source, RssiSource::Adc);
    link.update(0, cfg.get::<RxConfig>(), Some(4095), 1500.0);
    assert_eq!(link.rssi_raw(), 1023);
    // Innerhalb von 20 ms wird nicht erneut gelesen.
    link.update(10_000, cfg.get::<RxConfig>(), Some(2048), 1500.0);
    assert_eq!(link.rssi_raw(), 1023);
    link.update(20_000, cfg.get::<RxConfig>(), Some(2048), 1500.0);
    assert_eq!(link.rssi_raw(), 512);
    link.update(40_000, cfg.get::<RxConfig>(), None, 1500.0);
    assert_eq!(link.rssi_raw(), 512);
    // rssi wird nur geglättet, nicht direkt gesetzt.
    assert!(link.rssi(cfg.get::<RxConfig>()) > 0);
    assert!(link.rssi(cfg.get::<RxConfig>()) < 1023);
}

#[test]
fn protocol_reports() {
    let cfg = base_cfg();
    // GHST: RxProtocol / Ghst.
    let mut ghst = Link::new(cfg.get::<RxConfig>(), 14, false);
    ghst.report(&LinkReport {
        rssi: Some(Report::Filtered(500)),
        rssi_dbm: Some(Report::Filtered(-40)),
        rsnr: Some(Report::Filtered(10)),
        link_quality: Some(77),
        ..Default::default()
    });
    assert_eq!(ghst.rssi_raw(), 500);
    assert_eq!(ghst.rssi_dbm_raw(), -40);
    assert_eq!(ghst.rsnr_raw(), 10);
    assert_eq!(ghst.link_quality(), 77);
    ghst.report(&LinkReport {
        rssi: Some(Report::Direct(600)),
        rssi_dbm: Some(Report::Direct(-41)),
        rsnr: Some(Report::Direct(11)),
        link_quality: None,
        ..Default::default()
    });
    assert_eq!(ghst.rssi(cfg.get::<RxConfig>()), 600);
    assert_eq!(ghst.rssi_dbm(), -41);
    assert_eq!(ghst.rsnr(), 11);
    // FPORT: RxProtocol, keine Link-Qualitäts-Quelle.
    let mut fport = Link::new(cfg.get::<RxConfig>(), 12, false);
    fport.report(&LinkReport {
        rssi: Some(Report::Direct(300)),
        rssi_dbm: Some(Report::Filtered(-20)),
        link_quality: Some(50),
        ..Default::default()
    });
    assert_eq!(fport.rssi(cfg.get::<RxConfig>()), 300);
    assert_eq!(fport.rssi_dbm_raw(), -20);
    assert_eq!(fport.link_quality(), 0);
    // MAVLINK: Mavlink / Mavlink.
    let mut mavlink = Link::new(cfg.get::<RxConfig>(), 16, false);
    mavlink.report(&LinkReport {
        rssi: Some(Report::Filtered(700)),
        link_quality: Some(33),
        ..Default::default()
    });
    assert_eq!(mavlink.rssi_raw(), 700);
    assert_eq!(mavlink.link_quality(), 33);
    // CRSF mit Kanal-Quelle: ganzer Bericht verworfen.
    let mut cfg_ch = base_cfg();
    cfg_ch.get_mut::<RxConfig>().rssi_channel = 3;
    let mut blocked = Link::new(cfg_ch.get::<RxConfig>(), 9, false);
    assert_eq!(blocked.rssi_source, RssiSource::RxChannel);
    blocked.report(&LinkReport {
        rssi: Some(Report::Filtered(1023)),
        rssi_dbm: Some(Report::Filtered(-10)),
        rsnr: Some(Report::Filtered(5)),
        link_quality: Some(90),
        rf_mode: Some(2),
        uplink_mw: Some(100),
        antenna: Some(1),
    });
    assert_eq!(blocked.rssi_raw(), 0);
    assert_eq!(blocked.rssi_dbm_raw(), -130);
    assert_eq!(blocked.rsnr_raw(), -30);
    assert_eq!(blocked.link_quality(), 0);
    assert_eq!(blocked.rf_mode, 0);
    assert_eq!(blocked.uplink_mw, 0);
    assert_eq!(blocked.antenna, 0);
}

#[test]
fn frame_samples_and_smoothing_gap() {
    let cfg = base_cfg();
    let mut link = Link::new(cfg.get::<RxConfig>(), 12, false);
    for _ in 0..16 {
        link.frame(true, 1000);
    }
    assert_eq!(link.link_quality(), 1023);
    assert_eq!(link.link_quality_percent(), 100);
    for _ in 0..16 {
        link.frame(false, 1000);
    }
    assert_eq!(link.link_quality(), 0);
    for _ in 0..8 {
        link.frame(true, 1000);
    }
    for _ in 0..8 {
        link.frame(false, 1000);
    }
    assert_eq!(link.link_quality(), 511);
    // Glättung: nach > 250 ms nur die Zeit, Filterzustand bleibt.
    let mut crsf = Link::new(cfg.get::<RxConfig>(), 9, false);
    crsf.report(&LinkReport {
        rssi: Some(Report::Filtered(1023)),
        ..Default::default()
    });
    crsf.update(0, cfg.get::<RxConfig>(), None, 1500.0);
    crsf.update(10_000, cfg.get::<RxConfig>(), None, 1500.0);
    let mid = crsf.rssi(cfg.get::<RxConfig>());
    assert!(mid > 0 && mid < 1023);
    crsf.update(300_000, cfg.get::<RxConfig>(), None, 1500.0);
    assert_eq!(crsf.rssi(cfg.get::<RxConfig>()), mid);
}

#[test]
fn crsf_20s() {
    let cfg = base_cfg();
    let mut link = Link::new(cfg.get::<RxConfig>(), 9, false);
    let mut decoder = Crsf::new(cfg.get::<RxConfig>());
    let c = CReceiver::new(9, |cfg| {
        cfg.get_mut::<RxConfig>().rssi_scale = 100;
        cfg.get_mut::<RxConfig>().rssi_smoothing = 125;
    });
    assert_eq!(link.rssi_source, RssiSource::Crsf);
    assert_eq!(link.lq_source, LqSource::Crsf);
    assert_eq!(c.fc.read::<u8>("rssiSource"), 6);
    assert_eq!(c.fc.read::<u8>("linkQualitySource"), 1);
    let mut steps = 0;
    for i in 0..1000usize {
        let start = 10_000 + (i as u32) * 20_000;
        let payload = [
            40u8,
            ((i * 37) % 101) as u8,
            ((i * 53) % 101) as u8,
            (-(((i % 40) as i32) + 10) as i8) as u8,
            (i % 4) as u8,
            (i % 9) as u8,
            (i % 2) as u8,
            60,
            70,
            (-8i8) as u8,
        ];
        let frame = build_crsf_frame(0xC8, 0x14, &payload);
        let mut report = LinkReport::default();
        for (j, &b) in frame.iter().enumerate() {
            let now = start + 24 * j as u32;
            decoder.byte(now, b);
            c.byte(now as u64, b);
            decoder.status(now, &mut report);
            link.report(&report);
        }
        let now = start + 24 * (frame.len() - 1) as u32;
        assert_eq!(link.rssi_raw(), c.fc.read::<u16>("rssiRaw"), "Schritt {i}");
        assert_eq!(
            link.rssi_dbm_raw(),
            c.fc.read::<i16>("rssiDbmRaw"),
            "Schritt {i}"
        );
        assert_eq!(link.rsnr_raw(), c.fc.read::<i16>("rsnrRaw"), "Schritt {i}");
        assert_eq!(
            link.link_quality(),
            c.fc.read::<u16>("linkQuality"),
            "Schritt {i}"
        );
        assert_eq!(link.rf_mode, c.fc.read::<u8>("rfMode"), "Schritt {i}");
        assert_eq!(
            link.uplink_mw,
            c.fc.read::<u16>("uplinkTxPwrMw"),
            "Schritt {i}"
        );
        assert_eq!(
            link.antenna,
            c.fc.read::<i8>("activeAntenna") as u8,
            "Schritt {i}"
        );
        link.update(now, cfg.get::<RxConfig>(), None, 1500.0);
        unsafe { c_update_rssi(&c.fc, now) };
        check_link(&link, cfg.get::<RxConfig>(), &c.fc, i);
        steps += 1;
    }
    assert!(steps > 0);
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

fn sbus_frame(raw: &[u16; 16], flags: u8) -> [u8; 25] {
    let data = pack_channels(raw, flags);
    let mut frame = [0u8; 25];
    frame[0] = 0x0F;
    frame[1..24].copy_from_slice(&data);
    frame[24] = 0x00;
    frame
}

#[test]
fn sbus_frame_errors_20s() {
    let mut cfg = base_cfg();
    cfg.get_mut::<RxConfig>().rssi_src_frame_errors = 1;
    let mut link = Link::new(cfg.get::<RxConfig>(), 2, false);
    let mut decoder = Sbus::new(cfg.get::<RxConfig>());
    let c = CReceiver::new(2, |cfg| {
        cfg.get_mut::<RxConfig>().rssi_src_frame_errors = 1;
    });
    assert_eq!(link.rssi_source, RssiSource::FrameErrors);
    assert_eq!(c.fc.read::<u8>("rssiSource"), 5);
    let mut valid_count = 0;
    let mut invalid_count = 0;
    for i in 0..200usize {
        let start = 10_000 + (i as u32) * 100_000;
        let raw: [u16; 16] = [1000; 16];
        // SBUS_FLAG_SIGNAL_LOSS (1 << 2): verworfener Rahmen.
        let frame = sbus_frame(&raw, if i % 3 == 2 { 1 << 2 } else { 0 });
        let mut report = LinkReport::default();
        let mut last = status::PENDING;
        for (j, &b) in frame.iter().enumerate() {
            let now = start + 24 * j as u32;
            decoder.byte(now, b);
            c.byte(now as u64, b);
            last = decoder.status(now, &mut report);
        }
        let valid = last & status::COMPLETE != 0
            && last & status::FAILSAFE == 0
            && last & status::DROPPED == 0;
        if valid {
            valid_count += 1;
        } else {
            invalid_count += 1;
        }
        unsafe {
            c.fc.func::<extern "C" fn(i32) -> bool>("bf_rx_check")(100_000);
        }
        link.frame(valid, 100_000);
        let now = start + 24 * (frame.len() - 1) as u32;
        link.update(now, cfg.get::<RxConfig>(), None, 1500.0);
        unsafe { c_update_rssi(&c.fc, now) };
        assert_eq!(
            link.link_quality(),
            c.fc.read::<u16>("linkQuality"),
            "Schritt {i}"
        );
        assert_eq!(link.rssi_raw(), c.fc.read::<u16>("rssiRaw"), "Schritt {i}");
        check_link(&link, cfg.get::<RxConfig>(), &c.fc, i);
    }
    assert!(valid_count > 0 && invalid_count > 0);
    assert_ne!(link.rssi_raw(), 0);
}

#[test]
fn rx_channel_20s() {
    let mut cfg = base_cfg();
    cfg.get_mut::<RxConfig>().rssi_channel = 3;
    let mut link = Link::new(cfg.get::<RxConfig>(), 3, false);
    let fc = Fc::new();
    fc.boot(&cfg);
    assert_eq!(link.rssi_source, RssiSource::RxChannel);
    assert_eq!(fc.read::<u8>("rssiSource"), 2);
    // Normwerte -1..1 in 0.25-Schritten: µs 1000..2000 exakt.
    let steps_us = [
        1000f32, 1125.0, 1250.0, 1375.0, 1500.0, 1625.0, 1750.0, 1875.0, 2000.0,
    ];
    for i in 0..1000usize {
        let now = 10_000 + (i as u32) * 20_000;
        let us = steps_us[i % steps_us.len()];
        let mut rc_data = [0.0f32; 18];
        rc_data[2] = (us - 1500.0) / 500.0;
        fc.write("rcData", rc_data);
        link.update(now, cfg.get::<RxConfig>(), None, us);
        unsafe { c_update_rssi(&fc, now) };
        assert_eq!(link.rssi_raw(), fc.read::<u16>("rssiRaw"), "Schritt {i}");
        check_link(&link, cfg.get::<RxConfig>(), &fc, i);
    }
}

#[test]
fn msp_20s() {
    let mut cfg = base_cfg();
    // FEATURE_RX_MSP (1 << 14), ohne FEATURE_RX_SERIAL.
    cfg.get_mut::<bf_config::gen_pg::FeatureConfig>()
        .enabledFeatures = 1 << 14;
    let mut link = Link::new(cfg.get::<RxConfig>(), 4, false);
    let fc = Fc::new();
    fc.boot(&cfg);
    assert_eq!(link.rssi_source, RssiSource::None);
    assert_eq!(fc.read::<u8>("rssiSource"), 0);
    for i in 0..1000usize {
        let now = 10_000 + (i as u32) * 20_000;
        if i < 500 {
            let value = (i % 64) as u8;
            fc.set_time(now as u64);
            unsafe {
                fc.func::<extern "C" fn(u8)>("setRssiMsp")(value);
            }
            link.msp_rssi(now, value);
        }
        link.update(now, cfg.get::<RxConfig>(), None, 1500.0);
        unsafe { c_update_rssi(&fc, now) };
        assert_eq!(link.rssi_source, RssiSource::Msp);
        assert_eq!(fc.read::<u8>("rssiSource"), 4);
        check_link(&link, cfg.get::<RxConfig>(), &fc, i);
    }
    // Nach 1.5 s ohne MSP-Meldung ist rssi 0.
    assert_eq!(link.rssi(cfg.get::<RxConfig>()), 0);
}
