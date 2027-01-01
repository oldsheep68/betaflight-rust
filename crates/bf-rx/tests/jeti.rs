// SPDX-License-Identifier: GPL-3.0-or-later
//! T-1325: Jeti EX Bus gegen den C-Code, Byte für Byte.
//!
//! Die C-Seite nutzt `Fc::full`, weil die Basis-Bibliothek (`Fc::new`) ohne
//! `USE_SERIALRX_JETIEXBUS` gebaut ist und Provider 8 dort keinen UART öffnet
//! (`CReceiver::new(8, …)` würde an seiner Assertion scheitern). Die volle
//! Bibliothek enthält denselben Decoder aus `rx/jetiexbus.c`.

use bf_config::gen_pg::RxConfig;
use bf_config::pg::Config;
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;
use bf_rx::frame::{status, LinkReport};
use bf_rx::jeti::{crc16, Jeti};

/// C-Seite: der Flugcode mit Jeti EX Bus (Provider 8) an UART1.
struct CJeti {
    fc: Fc,
}

impl CJeti {
    fn new(edit: impl FnOnce(&mut Config)) -> Self {
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_provider = 8;
        edit(&mut cfg);
        let fc = Fc::full();
        fc.boot(&cfg);
        fc.serial_tx(0);
        assert!(
            fc.serial_rx(0, &[]) && fc.uart_settings(0).is_some(),
            "UART1 nicht offen"
        );
        Self { fc }
    }

    /// Ein Byte trifft zur Zeit `now_us` ein (`microsISR`).
    fn byte(&self, now_us: u32, b: u8) {
        self.fc.set_time(u64::from(now_us));
        self.fc.serial_rx(0, &[b]);
    }

    /// `rxFrameState_e` als Bits.
    fn status(&self) -> u8 {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.fc.func::<extern "C" fn() -> u8>("bf_rx_status")() }
    }

    /// Kanalwert in µs (`rcReadRawFn`).
    fn raw(&self, ch: u8) -> f32 {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.fc.func::<extern "C" fn(u8) -> f32>("bf_rx_raw")(ch) }
    }

    /// `lastRcFrameTimeUs`.
    fn frame_time(&self) -> u32 {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.fc.func::<extern "C" fn() -> u32>("bf_rx_frame_time")() }
    }

    fn channel_count(&self) -> u8 {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.fc.func::<extern "C" fn() -> u8>("bf_rx_channels")() }
    }

    /// C: `jetiExBusRequestState` (u8).
    fn request_state(&self) -> u8 {
        self.fc.read::<u8>("jetiExBusRequestState")
    }

    /// C: `jetiExBusCanTx` (bool, statisch in jetiexbus.c).
    fn can_tx(&self) -> bool {
        self.fc.read::<u8>("jetiExBusCanTx") != 0
    }
}

fn make() -> (Jeti, CJeti, LinkReport) {
    let cfg = test_config();
    let rust = Jeti::new(cfg.get::<RxConfig>());
    let c = CJeti::new(|_| ());
    (rust, c, LinkReport::default())
}

/// Rahmen mit vorgegebener Länge und Sublen zusammensetzen und die CRC16
/// (Low-Byte zuerst) anhängen, so dass die Prüfsumme über den ganzen
/// Rahmen 0 ergibt.
fn finish_frame(mut frame: Vec<u8>) -> Vec<u8> {
    let crc = crc16(&frame);
    frame.push((crc & 0xFF) as u8);
    frame.push((crc >> 8) as u8);
    assert_eq!(crc16(&frame), 0, "Rahmen muss Prüfsumme 0 ergeben");
    frame
}

/// Kanalrahmen: 0x3E, Req, Länge, Paketnummer, 0x31, Sublen, Kanäle je 2 Byte
/// (Low-Byte zuerst, Rohwert = Kanalwert << 3), CRC16.
fn channel_frame(req: u8, packet: u8, channels: &[u16]) -> Vec<u8> {
    let sublen = (channels.len() * 2) as u8;
    let mut frame = vec![0x3E, req, 6 + sublen + 2, packet, 0x31, sublen];
    for &ch in channels {
        let raw = ch << 3;
        frame.push((raw & 0xFF) as u8);
        frame.push((raw >> 8) as u8);
    }
    finish_frame(frame)
}

/// Telemetrieanfrage: 0x3D, Req, 0x08, Paketnummer, Data-ID, 0x00, CRC16.
fn request_frame(packet: u8, second: u8, data_id: u8) -> Vec<u8> {
    finish_frame(vec![0x3D, second, 0x08, packet, data_id, 0x00])
}

/// Ein Byte in beide Decoder, danach Status, Kanäle, Rahmenzeit,
/// Anfragezustand und Sendeerlaubnis vergleichen.
fn feed_byte(
    rust: &mut Jeti,
    c: &CJeti,
    now: u32,
    b: u8,
    link: &mut LinkReport,
    step: usize,
) -> u8 {
    rust.byte(now, b);
    c.byte(now, b);
    let r_status = rust.status(now, link);
    let c_status = c.status();
    assert_eq!(r_status, c_status, "Status an Schritt {step}");
    for ch in 0..Jeti::CHANNELS {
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
    assert_eq!(
        rust.request_state(),
        c.request_state(),
        "Anfragezustand an Schritt {step}"
    );
    assert_eq!(
        rust.can_tx(),
        c.can_tx(),
        "Sendeerlaubnis an Schritt {step}"
    );
    r_status
}

/// Einen ganzen Rahmen byteweise in beide Decoder geben; liefert den Status
/// des letzten Bytes.
fn feed_frame(
    rust: &mut Jeti,
    c: &CJeti,
    frame: &[u8],
    start: u32,
    step_us: u32,
    link: &mut LinkReport,
    step: &mut usize,
) -> u8 {
    let mut last = status::PENDING;
    for (i, &b) in frame.iter().enumerate() {
        last = feed_byte(
            rust,
            c,
            start.wrapping_add(step_us.wrapping_mul(i as u32)),
            b,
            link,
            *step,
        );
        *step += 1;
    }
    last
}

#[test]
fn initial_channels_and_settings() {
    let (mut rust, c, mut link) = make();
    assert_eq!(c.channel_count(), Jeti::CHANNELS as u8);
    assert_eq!(Jeti::CHANNELS, 16);
    for ch in 0..Jeti::CHANNELS {
        assert_eq!(
            rust.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Startkanal {ch}"
        );
        assert_eq!(rust.raw(ch), 0.0);
    }
    assert_eq!(rust.frame_time_us(), c.frame_time());
    assert_eq!(rust.status(0, &mut link), status::PENDING);
    assert_eq!(rust.raw(Jeti::CHANNELS), 0.0);
    assert_eq!(rust.raw(100), 0.0);
    assert_eq!(rust.request_state(), c.request_state());
    assert_eq!(rust.can_tx(), c.can_tx());
    assert!(!rust.can_tx());
    assert_eq!(link, LinkReport::default());

    // Einstellungen gegen den geöffneten UART in C.
    let cfg = test_config();
    let settings = Jeti::settings(cfg.get::<RxConfig>());
    let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(settings.baud, baud);
    assert_eq!(settings.baud, 125_000);
    assert_eq!(settings.tx, mode & 2 != 0);
    assert!(settings.tx, "Jeti sendet auch (MODE_RXTX)");
    assert_eq!(settings.two_stop_bits, options & 2 != 0);
    assert!(!settings.two_stop_bits);
    assert_eq!(settings.even_parity, options & 4 != 0);
    assert!(!settings.even_parity);
    assert_eq!(settings.inverted, options & 1 != 0);
    assert!(!settings.inverted);
    assert_eq!(settings.half_duplex, options & 8 != 0);
    assert!(settings.half_duplex, "SERIAL_BIDIR immer");
    assert_eq!(settings.push_pull, options & 16 != 0);
    assert!(!settings.push_pull);

    // Invertiert nach serialrx_inverted.
    let mut cfg_inv = test_config();
    cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
    let c_inv = CJeti::new(|cfg| cfg.get_mut::<RxConfig>().serialrx_inverted = 1);
    let settings_inv = Jeti::settings(cfg_inv.get::<RxConfig>());
    assert!(settings_inv.inverted);
    assert_eq!(
        settings_inv.inverted,
        c_inv.fc.uart_settings(0).expect("UART1 offen").2 & 1 != 0
    );

    // halfDuplex änderte bei C nichts: SERIAL_BIDIR steht immer.
    let mut cfg_hd = test_config();
    cfg_hd.get_mut::<RxConfig>().halfDuplex = 0;
    let settings_hd = Jeti::settings(cfg_hd.get::<RxConfig>());
    assert!(settings_hd.half_duplex);
}

#[test]
fn states_and_channel_counts() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    let mut now = 10_000u32;

    // Req 0x03 (antwortet nicht): fertig, Kanäle dekodiert, keine Sendeerlaubnis.
    let channels: Vec<u16> = (0..6).map(|i| (i * 250) as u16).collect();
    let last = feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x03, 1, &channels),
        now,
        100,
        &mut link,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE, "Req 0x03");
    for (ch, &v) in channels.iter().enumerate() {
        assert_eq!(rust.raw(ch), v as f32, "Req 0x03 Kanal {ch}");
    }
    assert!(!rust.can_tx(), "0x03 verbietet das Antworten");
    now += 5_000;

    // Req 0x01 (mit Telemetrieanfrage): fertig, Sendeerlaubnis gesetzt.
    let last = feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x01, 2, &[1000; 4]),
        now,
        100,
        &mut link,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE, "Req 0x01");
    assert_eq!(rust.raw(0), 1000.0);
    assert!(rust.can_tx(), "0x01 erlaubt das Antworten");
    now += 5_000;

    // Unbekanntes zweites Byte (0x02) mit gültiger Prüfsumme: fertig, aber
    // die Kanäle werden nicht dekodiert (C: switch ohne passenden Fall).
    let before = rust.raw(0);
    let last = feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x02, 3, &[2000; 4]),
        now,
        100,
        &mut link,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE, "0x3E02 mit gültiger CRC ist fertig");
    assert_eq!(rust.raw(0), before, "0x3E02 dekodiert keine Kanäle");
    assert!(!rust.can_tx());
    now += 5_000;

    // Telemetrieanfrage: kein Kanalstatus, Anfragezustand RECEIVED (2).
    let last = feed_frame(
        &mut rust,
        &c,
        &request_frame(0x42, 0x01, 0x3A),
        now,
        100,
        &mut link,
        &mut step,
    );
    assert_eq!(last, status::PENDING, "Anfrage ist kein Kanalrahmen");
    assert_eq!(rust.request_state(), 2, "Anfrage empfangen");
    assert_eq!(rust.request_state(), c.request_state());
    assert!(rust.can_tx());
    now += 5_000;

    // Anfrage mit zweitem Byte 0x00: empfangen, aber keine Sendeerlaubnis.
    let last = feed_frame(
        &mut rust,
        &c,
        &request_frame(0x43, 0x00, 0x3A),
        now,
        100,
        &mut link,
        &mut step,
    );
    assert_eq!(last, status::PENDING);
    assert_eq!(rust.request_state(), 2);
    assert!(!rust.can_tx(), "zweites Byte 0x00 verbietet das Antworten");
    now += 5_000;

    // 16 Kanäle: alle Kanäle belegt.
    let channels16: Vec<u16> = (0..16).map(|i| (i * 100) as u16).collect();
    let last = feed_frame(
        &mut rust,
        &c,
        &channel_frame(0x01, 4, &channels16),
        now,
        100,
        &mut link,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE);
    assert_eq!(rust.raw(15), 1500.0);
    assert_eq!(rust.raw(16), 0.0);
    now += 5_000;

    // C-COMPAT: Sublen meldet 16 Kanäle, die Nachricht enthält aber nur 4.
    // decode liest über das Nachrichtenende hinaus in die Bytes des vorherigen
    // Rahmens (hier: die 16-Kanal-Nachricht von eben).
    let mut stale = vec![0x3E, 0x01, 16, 5, 0x31, 32];
    for &v in &[1000u16, 1100, 1200, 1300] {
        let raw = v << 3;
        stale.push((raw & 0xFF) as u8);
        stale.push((raw >> 8) as u8);
    }
    let last = feed_frame(
        &mut rust,
        &c,
        &finish_frame(stale),
        now,
        100,
        &mut link,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE, "Sublen über Nachrichtenende");
    assert_eq!(rust.raw(0), 1000.0);
    assert_eq!(rust.raw(3), 1300.0);
    // Kanal 4 steht bei Index 14/15: von der kurzen Nachricht überschrieben,
    // Kanal 5 ab Index 16: alter Inhalt des 16-Kanal-Rahmens (Wert 500).
    assert_eq!(rust.raw(5), 500.0, "C-COMPAT: alte Pufferbytes");
    assert_eq!(rust.raw(5).to_bits(), c.raw(5).to_bits());
    now += 5_000;

    // Ungerade Sublen: 5/2 = 2 Kanäle.
    let mut odd = vec![0x3E, 0x03, 13, 6, 0x31, 5];
    for &v in &[700u16, 800] {
        let raw = v << 3;
        odd.push((raw & 0xFF) as u8);
        odd.push((raw >> 8) as u8);
    }
    odd.push(0xAA); // fünftes Datenbyte, von der Dekodierung ungenutzt
    let last = feed_frame(
        &mut rust,
        &c,
        &finish_frame(odd),
        now,
        100,
        &mut link,
        &mut step,
    );
    assert_eq!(last, status::COMPLETE, "ungerade Sublen");
    assert_eq!(rust.raw(0), 700.0);
    assert_eq!(rust.raw(1), 800.0);
    assert_eq!(rust.raw(2), 1200.0, "Kanal 2 bleibt vom vorigen Rahmen");

    assert_eq!(
        link,
        LinkReport::default(),
        "Jeti muss den Bericht unverändert lassen"
    );
}

#[test]
fn valid_corrupted_truncated_duplicate_stretched() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng::new(0x1325_0001);
    let mut valid = 0usize;
    let mut discarded = 0usize;
    let mut aborted = 0usize;
    let mut requests_seen = 0usize;
    let mut step = 0usize;
    let mut now = 10_000u32;

    // 500 gültige Kanalrahmen mit 4 bis 16 Kanälen, dazwischen Anfragen.
    for n in 0..500 {
        if n % 7 == 3 {
            let frame = request_frame(rng.next_u32() as u8, 0x01, 0x3A);
            feed_frame(&mut rust, &c, &frame, now, 80, &mut link, &mut step);
            if rust.request_state() == 2 {
                requests_seen += 1;
            }
        } else {
            let count = 4 + (rng.next_u32() % 13) as usize;
            let channels: Vec<u16> = (0..count).map(|_| (rng.next_u32() % 8192) as u16).collect();
            let req = if rng.next_u32().is_multiple_of(2) {
                0x01
            } else {
                0x03
            };
            let last = feed_frame(
                &mut rust,
                &c,
                &channel_frame(req, rng.next_u32() as u8, &channels),
                now,
                80,
                &mut link,
                &mut step,
            );
            if last & status::COMPLETE != 0 {
                valid += 1;
            } else {
                discarded += 1;
            }
        }
        now = now.wrapping_add(80 * 40 + 2_000);
    }

    // Verfälschte Rahmen: Datenbyte und Prüfsummenbyte geändert.
    for _ in 0..20 {
        let mut frame = channel_frame(0x01, 1, &[1000; 8]);
        let at = 6 + (rng.next_u32() % 16) as usize;
        frame[at] ^= 1;
        let last = feed_frame(&mut rust, &c, &frame, now, 80, &mut link, &mut step);
        assert_eq!(last, status::PENDING, "Datenbyte muss verwerfen");
        discarded += 1;
        now = now.wrapping_add(5_000);
    }
    for _ in 0..20 {
        let mut frame = channel_frame(0x01, 1, &[1000; 8]);
        let last_index = frame.len() - 1;
        frame[last_index] ^= 1;
        let last = feed_frame(&mut rust, &c, &frame, now, 80, &mut link, &mut step);
        assert_eq!(last, status::PENDING, "Prüfsumme muss verwerfen");
        discarded += 1;
        now = now.wrapping_add(5_000);
    }

    // Zu lange Rahmen: Länge 41 bis 255 wird schon im Kopf verworfen.
    for _ in 0..20 {
        let len = 41 + (rng.next_u32() % 215) as u8;
        let mut frame = vec![0x3E, 0x01, len, 9, 0x31, 32];
        for _ in 0..8 {
            frame.push(rng.next_u32() as u8);
        }
        let last = feed_frame(&mut rust, &c, &frame, now, 80, &mut link, &mut step);
        assert_eq!(last, status::PENDING, "Länge {len} muss verwerfen");
        discarded += 1;
        now = now.wrapping_add(5_000);
    }

    // Abgeschnittene Rahmen: nur die Hälfte, dann Pause und ein neuer Rahmen.
    for _ in 0..10 {
        let frame = channel_frame(0x01, 1, &[1000; 16]);
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(
                &mut rust,
                &c,
                now.wrapping_add(80 * i as u32),
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        aborted += 1;
        now = now.wrapping_add(5_000);
        let last = feed_frame(
            &mut rust,
            &c,
            &channel_frame(0x01, 2, &[2000; 16]),
            now,
            80,
            &mut link,
            &mut step,
        );
        assert_eq!(last, status::COMPLETE, "Rahmen nach Abbruch");
        valid += 1;
        now = now.wrapping_add(5_000);
    }

    // Duplikate: derselbe Rahmen zweimal hintereinander.
    let frame = channel_frame(0x01, 3, &[1500; 16]);
    for _ in 0..2 {
        let last = feed_frame(&mut rust, &c, &frame, now, 80, &mut link, &mut step);
        assert_eq!(last, status::COMPLETE, "Duplikat");
        valid += 1;
        now = now.wrapping_add(2_000);
    }

    // Zeitlich gedehnte Rahmen: Pause über 1000 µs mitten im Rahmen.
    for _ in 0..10 {
        let frame = channel_frame(0x01, 1, &[1000; 16]);
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(
                &mut rust,
                &c,
                now.wrapping_add(80 * i as u32),
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        aborted += 1;
        let rest_start = now.wrapping_add(13 * 80 + 5_000);
        let mut last = status::PENDING;
        for (i, &b) in frame[13..].iter().enumerate() {
            last = feed_byte(
                &mut rust,
                &c,
                rest_start.wrapping_add(80 * i as u32),
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        assert_eq!(last, status::PENDING, "gedehnter Rahmen muss abbrechen");
        now = rest_start.wrapping_add(5_000);
        let last = feed_frame(
            &mut rust,
            &c,
            &channel_frame(0x01, 2, &[2000; 16]),
            now,
            80,
            &mut link,
            &mut step,
        );
        assert_eq!(last, status::COMPLETE, "Rahmen nach Dehnung");
        valid += 1;
        now = now.wrapping_add(5_000);
    }

    // Müllbytes.
    for _ in 0..100 {
        feed_byte(&mut rust, &c, now, rng.next_u32() as u8, &mut link, step);
        step += 1;
        now = now.wrapping_add(80);
    }

    assert!(valid > 0, "kein gültiger Rahmen");
    assert!(discarded > 0, "kein verworfener Rahmen");
    assert!(aborted > 0, "kein abgebrochener Rahmen");
    assert!(requests_seen > 0, "keine empfangene Anfrage");
    assert_eq!(
        link,
        LinkReport::default(),
        "Jeti muss den Bericht unverändert lassen"
    );
}

#[test]
fn gap_boundary() {
    // Pause exakt 1000 µs: noch kein Abbruch.
    {
        let (mut rust, c, mut link) = make();
        let frame = channel_frame(0x01, 1, &[1000; 16]);
        let mut step = 0usize;
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 100 * i as u32, b, &mut link, step);
            step += 1;
        }
        let last_byte = 10_000 + 12 * 100;
        let mut last = status::PENDING;
        for (i, &b) in frame[13..].iter().enumerate() {
            last = feed_byte(
                &mut rust,
                &c,
                last_byte + 1000 + 100 * i as u32,
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        assert_eq!(last, status::COMPLETE, "1000 µs muss weiterlaufen");
    }
    // Pause 1001 µs: Abbruch.
    {
        let (mut rust, c, mut link) = make();
        let frame = channel_frame(0x01, 1, &[1000; 16]);
        let mut step = 0usize;
        for (i, &b) in frame[..13].iter().enumerate() {
            feed_byte(&mut rust, &c, 10_000 + 100 * i as u32, b, &mut link, step);
            step += 1;
        }
        let last_byte = 10_000 + 12 * 100;
        let mut last = status::PENDING;
        for (i, &b) in frame[13..].iter().enumerate() {
            last = feed_byte(
                &mut rust,
                &c,
                last_byte + 1001 + 100 * i as u32,
                b,
                &mut link,
                step,
            );
            step += 1;
        }
        assert_eq!(last, status::PENDING, "1001 µs muss abbrechen");
    }
}

#[test]
fn time_wrap() {
    // now_us läuft über: ein Rahmen über den Überlauf hinweg bleibt zusammen.
    let (mut rust, c, mut link) = make();
    let frame = channel_frame(0x01, 1, &[1000; 8]);
    let start = u32::MAX - 500;
    let mut step = 0usize;
    let last = feed_frame(&mut rust, &c, &frame, start, 100, &mut link, &mut step);
    assert_eq!(last, status::COMPLETE, "Rahmen über den Überlauf");
    assert_eq!(rust.raw(0), 1000.0);
    assert_eq!(
        rust.frame_time_us(),
        start.wrapping_add(100 * (frame.len() - 1) as u32)
    );
}

#[test]
fn random_bytes_match_c() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng::new(0x1325_2000);
    let mut now = 1_000u32;
    for step in 0..200_000 {
        now = now.wrapping_add(rng.next_u32() % 3_000);
        // Gehäufte Startbytes 0x3E und 0x3D.
        let r = rng.next_u32();
        let b = match r % 8 {
            0..=2 => 0x3E,
            3..=4 => 0x3D,
            _ => (r >> 8) as u8,
        };
        feed_byte(&mut rust, &c, now, b, &mut link, step);
    }
    assert_eq!(link, LinkReport::default());
}

/// Füttert eine Anfrage, deren letztes Byte zur Zeit `end` ankommt.
fn feed_request(rust: &mut Jeti, packet: u8, second: u8, data_id: u8, end: u32) {
    let frame = request_frame(packet, second, data_id);
    let first = end.wrapping_sub(100 * (frame.len() - 1) as u32);
    for (i, &b) in frame.iter().enumerate() {
        rust.byte(first.wrapping_add(100 * i as u32), b);
    }
}

#[test]
fn request_without_c() {
    // Gültige Anfrage: Paketnummer, Zustand PROCESSED (3), zweimal hintereinander.
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x01, 0x3A, 100_000);
        assert!(rust.can_tx());
        assert_eq!(rust.request_state(), 2);
        assert_eq!(rust.request(101_000, false), Some(0x42));
        assert_eq!(rust.request_state(), 3, "nach Some verarbeitet");
        assert_eq!(rust.request(101_100, false), None, "zweimal hintereinander");
        assert_eq!(rust.request_state(), 3);
    }

    // Grenze 3000 µs: 3000 gilt noch, 3001 verfällt.
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x01, 0x3A, 100_000);
        assert_eq!(
            rust.request(103_000, false),
            Some(0x42),
            "3000 µs gilt noch"
        );
    }
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x01, 0x3A, 100_000);
        assert_eq!(rust.request(103_001, false), None, "3001 µs verfällt");
        assert_eq!(rust.request_state(), 0, "verfallen verwirft die Anfrage");
    }

    // Überlauf von now_us: die Differenz rechnet unsigned wie in C.
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x01, 0x3A, u32::MAX - 15);
        assert_eq!(rust.request(0x10, false), Some(0x42), "32 µs nach Überlauf");
    }
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x01, 0x3A, u32::MAX - 15);
        assert_eq!(
            rust.request(0x1000, false),
            None,
            "4112 µs nach Überlauf verfällt"
        );
        assert_eq!(rust.request_state(), 0);
    }

    // Weitere Bytes liegen an: die Anfrage bleibt stehen.
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x01, 0x3A, 100_000);
        assert_eq!(rust.request(100_500, true), None, "Bytes liegen an");
        assert_eq!(rust.request_state(), 2, "Anfrage bleibt stehen");
        assert_eq!(rust.request(100_600, false), Some(0x42));
    }

    // Falsche Art (Jetibox 0x3B statt EX 0x3A): verworfen.
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x01, 0x3B, 100_000);
        assert_eq!(rust.request_state(), 2);
        assert_eq!(rust.request(100_500, false), None, "falsche Art");
        assert_eq!(rust.request_state(), 0, "falsche Art verwirft");
    }

    // Falsche Prüfsumme: verworfen.
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        let mut frame = request_frame(0x42, 0x01, 0x3A);
        let last_index = frame.len() - 1;
        frame[last_index] ^= 1;
        let first = 100_000u32.wrapping_sub(100 * (frame.len() - 1) as u32);
        for (i, &b) in frame.iter().enumerate() {
            rust.byte(first.wrapping_add(100 * i as u32), b);
        }
        assert_eq!(rust.request_state(), 2);
        assert_eq!(rust.request(100_500, false), None, "falsche Prüfsumme");
        assert_eq!(rust.request_state(), 0, "falsche Prüfsumme verwirft");
    }

    // Ohne Sendeerlaubnis (zweites Byte 0x00): nichts, Zustand bleibt.
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x00, 0x3A, 100_000);
        assert!(!rust.can_tx());
        assert_eq!(rust.request_state(), 2);
        assert_eq!(rust.request(100_500, false), None, "ohne Sendeerlaubnis");
        assert_eq!(rust.request_state(), 2, "Zustand bleibt unangetastet");
    }

    // answered: die Sendeerlaubnis ist danach weg.
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x01, 0x3A, 100_000);
        assert_eq!(rust.request(100_500, false), Some(0x42));
        assert!(rust.can_tx(), "C löscht die Erlaubnis erst mit TxDone");
        rust.answered();
        assert!(!rust.can_tx());
        assert_eq!(rust.request(100_600, false), None);
    }
}

/// Review-T-5325: Bytes ohne `status` dazwischen, plus Anfrage-Rahmen
/// verschiedener Länge. Vergleicht nach jeder Charge `status` (einmal),
/// Kanäle, Rahmenzeit, Anfragezustand und Sendeerlaubnis.
#[test]
fn review_no_status_between_bytes() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng::new(0x5325_0001);
    let mut now = 1_000u32;
    for batch in 0..2000 {
        let n = 1 + (rng.next_u32() % 12) as usize;
        for _ in 0..n {
            now = now.wrapping_add(rng.next_u32() % 300);
            let r = rng.next_u32();
            let b = match r % 8 {
                0..=2 => 0x3E,
                3..=4 => 0x3D,
                _ => (r >> 8) as u8,
            };
            rust.byte(now, b);
            c.byte(now, b);
            assert_eq!(
                rust.request_state(),
                c.request_state(),
                "Anfragezustand Charge {batch}"
            );
            assert_eq!(rust.can_tx(), c.can_tx(), "Sendeerlaubnis Charge {batch}");
        }
        assert_eq!(
            rust.status(now, &mut link),
            c.status(),
            "Status Charge {batch}"
        );
        for ch in 0..Jeti::CHANNELS {
            assert_eq!(
                rust.raw(ch).to_bits(),
                c.raw(ch as u8).to_bits(),
                "Kanal {ch} Charge {batch}"
            );
        }
        assert_eq!(
            rust.frame_time_us(),
            c.frame_time(),
            "Rahmenzeit Charge {batch}"
        );
    }
}

/// Review-T-5325: Anfrage-Rahmen mit Länge 9..=34 (nicht nur 8).
#[test]
fn review_long_request_frames() {
    let (mut rust, c, mut link) = make();
    let mut step = 0usize;
    let mut now = 10_000u32;
    for len in [9u8, 12, 20, 34] {
        let mut frame = vec![0x3D, 0x01, len, 0x42, 0x3A, 0x00];
        while frame.len() < (len - 2) as usize {
            frame.push(0x55);
        }
        let frame = finish_frame(frame);
        let last = feed_frame(&mut rust, &c, &frame, now, 100, &mut link, &mut step);
        assert_eq!(last, status::PENDING, "Anfrage Länge {len}");
        assert_eq!(rust.request_state(), 2, "Anfrage Länge {len} empfangen");
        now = now.wrapping_add(5_000);
    }
    // Lange Anfrage: request() muss die Paketnummer liefern.
    {
        let cfg = test_config();
        let mut rust = Jeti::new(cfg.get::<RxConfig>());
        let mut frame = vec![0x3D, 0x01, 34, 0x77, 0x3A, 0x1A];
        while frame.len() < 32 {
            frame.push(0x55);
        }
        let frame = finish_frame(frame);
        let first = 200_000u32.wrapping_sub(100 * (frame.len() - 1) as u32);
        for (i, &b) in frame.iter().enumerate() {
            rust.byte(first.wrapping_add(100 * i as u32), b);
        }
        assert_eq!(rust.request_state(), 2, "lange Anfrage empfangen");
        assert_eq!(
            rust.request(200_100, false),
            Some(0x77),
            "lange Anfrage beantwortbar"
        );
        assert_eq!(rust.request_state(), 3);
    }
    // msg_len 7 und 0: Kopf verwirft.
    for len in [7u8, 0] {
        let frame = vec![0x3E, 0x01, len, 1, 0x31, 0];
        let last = feed_frame(&mut rust, &c, &frame, now, 100, &mut link, &mut step);
        assert_eq!(last, status::PENDING, "Kopf Länge {len} verwirft");
        now = now.wrapping_add(5_000);
    }
    // Kanalrahmen msg_len 8 (keine Daten): fertig, Kanäle unverändert.
    let before = rust.raw(0);
    let frame = finish_frame(vec![0x3E, 0x03, 8, 1, 0x31, 0]);
    let last = feed_frame(&mut rust, &c, &frame, now, 100, &mut link, &mut step);
    assert_eq!(last, status::COMPLETE, "Leerer Kanalrahmen");
    assert_eq!(rust.raw(0), before);
}

/// Review-T-5325: Starkes Differential-Fuzzing: Pausen 0..=2000 µs,
/// `status` nur zufällig, mehrfaches `status` hintereinander.
#[test]
fn review_strong_fuzz() {
    let (mut rust, c, mut link) = make();
    let mut rng = Rng::new(0x5325_4242);
    let mut now = 50_000u32;
    for step in 0..200_000 {
        let r = rng.next_u32();
        now = now.wrapping_add(r % 2001);
        let b = match r % 16 {
            0..=4 => 0x3E,
            5..=8 => 0x3D,
            9 => 0x3B,
            10 => 0x01,
            11 => 0x03,
            _ => (r >> 8) as u8,
        };
        rust.byte(now, b);
        c.byte(now, b);
        if r.is_multiple_of(3) {
            assert_eq!(
                rust.status(now, &mut link),
                c.status(),
                "Status Schritt {step}"
            );
        }
        if r.is_multiple_of(7) {
            assert_eq!(
                rust.status(now, &mut link),
                c.status(),
                "Status doppelt Schritt {step}"
            );
        }
        assert_eq!(
            rust.request_state(),
            c.request_state(),
            "Anfragezustand Schritt {step}"
        );
        assert_eq!(rust.can_tx(), c.can_tx(), "Sendeerlaubnis Schritt {step}");
        if step % 97 == 0 {
            for ch in 0..Jeti::CHANNELS {
                assert_eq!(
                    rust.raw(ch).to_bits(),
                    c.raw(ch as u8).to_bits(),
                    "Kanal {ch} Schritt {step}"
                );
            }
            assert_eq!(
                rust.frame_time_us(),
                c.frame_time(),
                "Rahmenzeit Schritt {step}"
            );
        }
    }
}

/// Review-T-5325: `handleJetiExBusTelemetry` gegen C, wenn der Orakel
/// die Funktion exportiert.
#[test]
fn review_handle_c() {
    let fc = Fc::full();
    let cfg = test_config();
    let mut cfg = cfg;
    cfg.get_mut::<RxConfig>().serialrx_provider = 8;
    fc.boot(&cfg);
    assert!(
        fc.serial_rx(0, &[]) && fc.uart_settings(0).is_some(),
        "UART1 nicht offen"
    );
    // SAFETY: `void handleJetiExBusTelemetry(void)` aus telemetry/jetiexbus.c:556.
    let handle = unsafe { fc.func::<extern "C" fn()>("handleJetiExBusTelemetry") };
    let read_state = |fc: &Fc| fc.read::<u8>("jetiExBusRequestState");
    let read_can = |fc: &Fc| fc.read::<u8>("jetiExBusCanTx") != 0;
    let frame = request_frame(0x42, 0x01, 0x3A);
    let first = 100_000u32.wrapping_sub(100 * (frame.len() - 1) as u32);
    for (i, &b) in frame.iter().enumerate() {
        fc.set_time(first.wrapping_add((100 * i) as u32) as u64);
        fc.serial_rx(0, &[b]);
    }
    assert_eq!(read_state(&fc), 2, "Anfrage empfangen");
    fc.set_time(100_500);
    handle();
    assert_eq!(read_state(&fc), 3, "handle: PROCESSED");
    assert!(!read_can(&fc), "handle: TxDone loescht Erlaubnis");
}

/// Review-T-5325: `handleJetiExBusTelemetry` in Fehlerfaellen gegen Rust.
#[test]
fn review_handle_c_errors() {
    // Falsche Art 0x3B: C setzt den Zustand auf ZERO, Rust auch.
    {
        let fc = Fc::full();
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_provider = 8;
        fc.boot(&cfg);
        assert!(fc.serial_rx(0, &[]) && fc.uart_settings(0).is_some());
        let handle = unsafe { fc.func::<extern "C" fn()>("handleJetiExBusTelemetry") };
        let frame = request_frame(0x42, 0x01, 0x3B);
        let first = 100_000u32.wrapping_sub(100 * (frame.len() - 1) as u32);
        for (i, &b) in frame.iter().enumerate() {
            fc.set_time(first.wrapping_add((100 * i) as u32) as u64);
            fc.serial_rx(0, &[b]);
        }
        assert_eq!(fc.read::<u8>("jetiExBusRequestState"), 2);
        fc.set_time(100_500);
        handle();
        assert_eq!(
            fc.read::<u8>("jetiExBusRequestState"),
            0,
            "falsche Art: C verwirft"
        );
        // Rust: gleicher Rahmen verwirft.
        let cfg_r = test_config();
        let mut rust = Jeti::new(cfg_r.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x01, 0x3B, 100_000);
        assert_eq!(rust.request(100_500, false), None);
        assert_eq!(rust.request_state(), 0);
    }
    // Abgelaufen (3001 µs): C setzt ZERO, Rust auch.
    {
        let fc = Fc::full();
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_provider = 8;
        fc.boot(&cfg);
        assert!(fc.serial_rx(0, &[]) && fc.uart_settings(0).is_some());
        let handle = unsafe { fc.func::<extern "C" fn()>("handleJetiExBusTelemetry") };
        let frame = request_frame(0x42, 0x01, 0x3A);
        let first = 100_000u32.wrapping_sub(100 * (frame.len() - 1) as u32);
        for (i, &b) in frame.iter().enumerate() {
            fc.set_time(first.wrapping_add((100 * i) as u32) as u64);
            fc.serial_rx(0, &[b]);
        }
        assert_eq!(fc.read::<u8>("jetiExBusRequestState"), 2);
        fc.set_time(103_001);
        handle();
        assert_eq!(
            fc.read::<u8>("jetiExBusRequestState"),
            0,
            "abgelaufen: C verwirft"
        );
        let cfg_r = test_config();
        let mut rust = Jeti::new(cfg_r.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x01, 0x3A, 100_000);
        assert_eq!(rust.request(103_001, false), None);
        assert_eq!(rust.request_state(), 0);
    }
    // Zweites Byte 0x00: keine Sendeerlaubnis, C laesst Zustand stehen.
    {
        let fc = Fc::full();
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_provider = 8;
        fc.boot(&cfg);
        assert!(fc.serial_rx(0, &[]) && fc.uart_settings(0).is_some());
        let handle = unsafe { fc.func::<extern "C" fn()>("handleJetiExBusTelemetry") };
        let frame = request_frame(0x42, 0x00, 0x3A);
        let first = 100_000u32.wrapping_sub(100 * (frame.len() - 1) as u32);
        for (i, &b) in frame.iter().enumerate() {
            fc.set_time(first.wrapping_add((100 * i) as u32) as u64);
            fc.serial_rx(0, &[b]);
        }
        assert_eq!(fc.read::<u8>("jetiExBusRequestState"), 2);
        assert_eq!(fc.read::<u8>("jetiExBusCanTx"), 0);
        fc.set_time(100_500);
        handle();
        assert_eq!(
            fc.read::<u8>("jetiExBusRequestState"),
            2,
            "ohne Erlaubnis: C laesst stehen"
        );
        let cfg_r = test_config();
        let mut rust = Jeti::new(cfg_r.get::<RxConfig>());
        feed_request(&mut rust, 0x42, 0x00, 0x3A, 100_000);
        assert_eq!(rust.request(100_500, false), None);
        assert_eq!(rust.request_state(), 2);
    }
}

#[test]
fn crc16_matches_c() {
    let fc = Fc::full();
    // SAFETY: `extern "C" fn(*const u8, u8) -> u16` aus rx/jetiexbus.c:96.
    let c_crc = unsafe { fc.func::<extern "C" fn(*const u8, u8) -> u16>("jetiExBusCalcCRC16") };
    let mut rng = Rng::new(0x1325_3000);
    assert_eq!(crc16(&[]), 0);
    for _ in 0..1000 {
        let len = 1 + (rng.next_u32() % 255) as usize;
        let mut data = vec![0u8; len];
        rng.bytes(&mut data);
        // `data` ist gültig für `len` Byte; C liest genau `len` Byte.
        let c = c_crc(data.as_ptr(), len as u8);
        assert_eq!(crc16(&data), c, "Länge {len}");
    }
}
