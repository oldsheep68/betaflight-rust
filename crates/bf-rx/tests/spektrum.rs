// SPDX-License-Identifier: GPL-3.0-or-later
// Aufgabe T-865: Empfänger Spektrum (DSM2, DSMX, SRXL).
// REQ-RX-001: Status, Kanäle und Rahmenzeit nach jedem Byte gegen den
// C-Decoder (200000 Zufallsbytes je Provider), dazu 500 gültige Rahmen
// mit Zufallskanälen sowie verfälschte, abgeschnittene, doppelte und
// zeitlich gedehnte Rahmen und Müll. Zusätzlich je gegen C: die ganze
// dBm-Tabelle samt Nachbarwerten, alle Systemkennungen, die Grenze der
// Aussetzer je Sekunde, die Übergänge an vollen Sekunden, die höchste
// Kanalnummer und die `rssi_channel`-Konfiguration.

use bf_config::gen_pg::RxConfig;
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_rx::frame::{status, LinkReport, SerialSettings};
use bf_rx::spektrum::{dbm2range, map, Spektrum, MAX_SUPPORTED_CHANNEL_COUNT};

/// C: `SERIALRX_SPEKTRUM2048`.
const P2048: u8 = 1;
/// C: `SERIALRX_SRXL`.
const PSRXL: u8 = 10;
/// C: `SERIALRX_SPEKTRUM1024`.
const P1024: u8 = 15;

/// C: `SPEKTRUM_DSM2_22`.
const DSM2_22: u8 = 0x01;
/// C: `SPEKTRUM_DSM2_11`.
const DSM2_11: u8 = 0x12;
/// C: `SPEKTRUM_DSMX_22`.
const DSMX_22: u8 = 0xa2;
/// C: `SPEKTRUM_DSMX_11`.
const DSMX_11: u8 = 0xb2;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn byte(&mut self) -> u8 {
        (self.next() & 0xff) as u8
    }
    fn range(&mut self, min: u32, max: u32) -> u32 {
        min + (self.next() % (max - min + 1) as u64) as u32
    }
}

/// Decoder und C-Gegenstück mit Standardkonfiguration.
fn make(provider: u8) -> (Spektrum, CReceiver, LinkReport) {
    let cfg = test_config();
    let rx = Spektrum::new(cfg.get::<RxConfig>(), provider);
    let c = CReceiver::new(provider, |_| ());
    (rx, c, LinkReport::default())
}

/// Wie `make`, aber mit gesetztem `rssi_channel` (1-basiert wie in C).
fn make_rssi(provider: u8, rssi_channel: u8) -> (Spektrum, CReceiver, LinkReport) {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().rssi_channel = rssi_channel;
    let rx = Spektrum::new(cfg.get::<RxConfig>(), provider);
    let c = CReceiver::new(provider, |cfg| {
        cfg.get_mut::<RxConfig>().rssi_channel = rssi_channel;
    });
    (rx, c, LinkReport::default())
}

/// Kanalzahl je Provider (C: `SPEKTRUM_2048_CHANNEL_COUNT` / `SPEKTRUM_1024_CHANNEL_COUNT`).
fn channel_count(provider: u8) -> usize {
    if provider == P1024 {
        7
    } else {
        12
    }
}

/// Shift, Maske und Höchstwert je Provider (C: `spektrumInit`).
fn format(provider: u8) -> (u32, u32, u32) {
    if provider == P1024 {
        (2, 0x03, 1023)
    } else {
        (3, 0x07, 2047)
    }
}

/// Gültiger Rahmen: Fade-Byte, Systemtyp, 7 Slots mit den gegebenen
/// Kanalnummern und dem gegebenen Wert (auf die Maske begrenzt).
/// Bit 7 in Byte 2 bleibt klar, die VTX-Maske wird nicht getroffen.
fn build_frame_ch(provider: u8, fade: u8, system: u8, channels: &[u8; 7], value: u32) -> [u8; 16] {
    let (shift, mask, max) = format(provider);
    let value = value.min(max);
    let mut frame = [0u8; 16];
    frame[0] = fade;
    frame[1] = system;
    for (slot, &ch) in channels.iter().enumerate() {
        let b = 3 + 2 * slot;
        frame[b - 1] = (((ch as u32) << shift) | ((value >> 8) & mask)) as u8;
        frame[b] = (value & 0xFF) as u8;
    }
    frame
}

/// Gültiger Rahmen mit Zufallskanälen (0..15) und Zufallswerten.
fn build_frame_random(rng: &mut Rng, provider: u8, fade: u8, system: u8) -> [u8; 16] {
    let (_, _, max) = format(provider);
    let mut channels = [0u8; 7];
    for ch in channels.iter_mut() {
        *ch = rng.range(0, 15) as u8;
    }
    let mut frame = [0u8; 16];
    frame[0] = fade;
    frame[1] = system;
    let (shift, mask, _) = format(provider);
    for (slot, &ch) in channels.iter().enumerate() {
        let value = rng.range(0, max);
        let b = 3 + 2 * slot;
        frame[b - 1] = (((ch as u32) << shift) | ((value >> 8) & mask)) as u8;
        frame[b] = (value & 0xFF) as u8;
    }
    frame
}

/// Gültiger Rahmen mit Zufallskanälen (0..15), Zufallswerten und
/// zufälligem Fade-Byte bei Systemtyp `DSMX_22`.
fn random_frame(rng: &mut Rng, provider: u8) -> [u8; 16] {
    let fade = rng.byte();
    build_frame_random(rng, provider, fade, DSMX_22)
}

/// Ein Byte in beide Decoder, danach Status, alle Kanäle (`to_bits`)
/// und Rahmenzeit vergleichen. Liefert den Rust-Status.
fn feed_byte(rx: &mut Spektrum, c: &CReceiver, link: &mut LinkReport, now: u32, b: u8) -> u8 {
    rx.byte(now, b);
    c.byte(u64::from(now), b);
    let rust_status = rx.status(now, link);
    let c_status = c.status();
    assert_eq!(rust_status, c_status, "Status nach Byte {b:#x} bei {now}");
    for ch in 0..Spektrum::CHANNELS {
        assert_eq!(
            rx.raw(ch).to_bits(),
            c.raw(ch as u8).to_bits(),
            "Kanal {ch} nach Byte {b:#x} bei {now}"
        );
    }
    assert_eq!(
        rx.frame_time_us(),
        c.frame_time(),
        "Rahmenzeit nach Byte {b:#x} bei {now}"
    );
    rust_status
}

/// Ein ganzer Rahmen ab `start` mit `step` µs Abstand; liefert Zeit
/// und Status des letzten Bytes.
fn feed_frame(
    rx: &mut Spektrum,
    c: &CReceiver,
    link: &mut LinkReport,
    start: u32,
    frame: &[u8; 16],
    step: u32,
) -> (u32, u8) {
    let mut last = status::PENDING;
    for (i, b) in frame.iter().enumerate() {
        last = feed_byte(rx, c, link, start.wrapping_add(i as u32 * step), *b);
    }
    (start.wrapping_add(15 * step), last)
}

/// Rahmen, dessen letztes Byte genau auf `last_us` fällt (120 µs Schritt).
fn feed_frame_at(
    rx: &mut Spektrum,
    c: &CReceiver,
    link: &mut LinkReport,
    last_us: u32,
    frame: &[u8; 16],
) -> u8 {
    feed_frame(rx, c, link, last_us.wrapping_sub(15 * 120), frame, 120).1
}

fn expected_settings(cfg: &RxConfig) -> SerialSettings {
    SerialSettings {
        baud: 115_200,
        tx: false,
        two_stop_bits: false,
        even_parity: false,
        inverted: cfg.serialrx_inverted != 0,
        half_duplex: cfg.halfDuplex != 0,
        push_pull: false,
    }
}

#[test]
fn initial_state_and_settings() {
    for provider in [P2048, PSRXL, P1024] {
        let (mut rx, c, mut link) = make(provider);
        let count = channel_count(provider);
        assert_eq!(rx.channel_count(), count, "Provider {provider}");
        assert_eq!(
            rx.channel_count(),
            c.channel_count() as usize,
            "Provider {provider}"
        );
        assert_eq!(MAX_SUPPORTED_CHANNEL_COUNT, 12);
        // Keine SRXL-Telemetrie: keine Nachbearbeitung, nie Bit 2.
        assert!(c.process(), "Provider {provider}");
        for ch in 0..count {
            // Startwert der Kanäle ist 0, raw also 988.
            assert_eq!(
                rx.raw(ch).to_bits(),
                988.0f32.to_bits(),
                "Provider {provider}"
            );
            assert_eq!(
                rx.raw(ch).to_bits(),
                c.raw(ch as u8).to_bits(),
                "Provider {provider}"
            );
        }
        for ch in [count, Spektrum::CHANNELS, 200usize] {
            assert_eq!(
                rx.raw(ch).to_bits(),
                0.0f32.to_bits(),
                "Provider {provider}"
            );
            assert_eq!(
                rx.raw(ch).to_bits(),
                c.raw(ch as u8).to_bits(),
                "Provider {provider}"
            );
        }
        assert_eq!(rx.frame_time_us(), 0, "Provider {provider}");
        assert_eq!(rx.frame_time_us(), c.frame_time(), "Provider {provider}");
        assert_eq!(
            rx.status(0, &mut link),
            status::PENDING,
            "Provider {provider}"
        );
        assert_eq!(rx.status(0, &mut link), c.status(), "Provider {provider}");
        // Settings gegen die von C geöffnete Schnittstelle.
        let cfg = test_config();
        let settings = Spektrum::settings(cfg.get::<RxConfig>());
        assert_eq!(
            settings,
            expected_settings(cfg.get::<RxConfig>()),
            "Provider {provider}"
        );
        let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
        assert_eq!(settings.baud, baud, "Provider {provider}");
        assert_eq!(settings.baud, 115_200, "Provider {provider}");
        assert_eq!(settings.tx, mode & 2 != 0, "Provider {provider}");
        assert_eq!(
            settings.two_stop_bits,
            options & 2 != 0,
            "Provider {provider}"
        );
        assert_eq!(
            settings.even_parity,
            options & 4 != 0,
            "Provider {provider}"
        );
        assert_eq!(settings.inverted, options & 1 != 0, "Provider {provider}");
        assert_eq!(
            settings.half_duplex,
            options & 8 != 0,
            "Provider {provider}"
        );
        assert_eq!(settings.push_pull, options & 16 != 0, "Provider {provider}");
        assert!(
            !settings.tx && !settings.two_stop_bits && !settings.even_parity,
            "Provider {provider}"
        );
        assert!(
            !settings.push_pull && !settings.inverted && !settings.half_duplex,
            "Provider {provider}"
        );
    }
}

#[test]
fn settings_inverted_and_half_duplex() {
    for provider in [P2048, PSRXL, P1024] {
        let mut cfg_inv = test_config();
        cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
        let c_inv = CReceiver::new(provider, |cfg| {
            cfg.get_mut::<RxConfig>().serialrx_inverted = 1;
        });
        let settings_inv = Spektrum::settings(cfg_inv.get::<RxConfig>());
        assert_eq!(settings_inv, expected_settings(cfg_inv.get::<RxConfig>()));
        let (baud, mode, options) = c_inv.fc.uart_settings(0).expect("UART1 offen");
        assert_eq!(settings_inv.baud, baud);
        assert_eq!(settings_inv.tx, mode & 2 != 0);
        assert_eq!(settings_inv.inverted, options & 1 != 0);
        assert!(settings_inv.inverted);
        assert!(!settings_inv.half_duplex);

        let mut cfg_hd = test_config();
        cfg_hd.get_mut::<RxConfig>().halfDuplex = 1;
        let c_hd = CReceiver::new(provider, |cfg| {
            cfg.get_mut::<RxConfig>().halfDuplex = 1;
        });
        let settings_hd = Spektrum::settings(cfg_hd.get::<RxConfig>());
        assert_eq!(settings_hd, expected_settings(cfg_hd.get::<RxConfig>()));
        let (baud, mode, options) = c_hd.fc.uart_settings(0).expect("UART1 offen");
        assert_eq!(settings_hd.baud, baud);
        assert_eq!(settings_hd.tx, mode & 2 != 0);
        assert_eq!(settings_hd.half_duplex, options & 8 != 0);
        assert!(settings_hd.half_duplex);
        assert!(!settings_hd.inverted);
    }
}

/// Zufallsbytes mit gemischten Abständen: meist klein, oft mittel,
/// manchmal über der Rahmenpause (5000 µs), damit Rahmen fertig
/// werden und der Rücksprung auf Position 0 häufig läuft.
fn random_gap(rng: &mut Rng) -> u32 {
    let r = rng.range(0, 99);
    if r < 70 {
        rng.range(0, 400)
    } else if r < 90 {
        rng.range(401, 6000)
    } else {
        rng.range(6001, 100_000)
    }
}

#[test]
fn random_bytes_match_c() {
    for provider in [P2048, PSRXL, P1024] {
        let (mut rx, c, mut link) = make(provider);
        let mut rng = Rng(0x1234_5678_9abc_def1 ^ u64::from(provider));
        let mut now = 0u32;
        let mut completes = 0usize;
        for _ in 0..200_000 {
            now = now.wrapping_add(random_gap(&mut rng));
            let b = rng.byte();
            let s = feed_byte(&mut rx, &c, &mut link, now, b);
            if s == status::COMPLETE {
                completes += 1;
            }
            assert_eq!(s & status::PROCESSING_REQUIRED, 0, "Provider {provider}");
        }
        assert!(
            completes > 100,
            "zu wenige fertige Rahmen (Provider {provider})"
        );
        // Spektrum meldet keine Funkstrecken-Aussagen über den Bericht.
        assert_eq!(link, LinkReport::default(), "Provider {provider}");
    }
}

#[test]
fn random_bytes_time_wrap_match_c() {
    // now_us läuft über: Zeitdifferenzen müssen mit wrapping_sub
    // gerechnet werden, auf beiden Seiten gleich.
    for provider in [P2048, P1024] {
        let (mut rx, c, mut link) = make(provider);
        let mut rng = Rng(0x77aa_11bb_22cc_33dd ^ u64::from(provider));
        let mut now = u32::MAX - 1_000_000;
        let mut completes = 0usize;
        for _ in 0..50_000 {
            now = now.wrapping_add(random_gap(&mut rng));
            let s = feed_byte(&mut rx, &c, &mut link, now, rng.byte());
            if s == status::COMPLETE {
                completes += 1;
            }
        }
        assert!(completes > 10, "Provider {provider}");
    }
}

#[test]
fn valid_frames_and_corrupted_frames() {
    for provider in [P2048, PSRXL, P1024] {
        let (mut rx, c, mut link) = make(provider);
        let mut rng = Rng(0x4234_5678_9abc_def1 ^ u64::from(provider));
        let (mut valid, mut dropped, mut aborted) = (0usize, 0usize, 0usize);
        let mut now = 0u32;

        // 500 gültige Rahmen mit Zufallskanälen und Zufallswerten.
        for _ in 0..500 {
            let frame = random_frame(&mut rng, provider);
            let (t, s) = feed_frame(&mut rx, &c, &mut link, now, &frame, 120);
            now = t.wrapping_add(7000);
            if s == status::COMPLETE {
                valid += 1;
            } else {
                dropped += 1;
            }
        }

        // Verfälschte Rahmen: Bitfehler an zufälligen Positionen.
        for _ in 0..30 {
            let mut frame = random_frame(&mut rng, provider);
            for _ in 0..rng.range(1, 3) {
                let i = rng.range(0, 15) as usize;
                frame[i] ^= 1 << rng.range(0, 7);
            }
            let (t, s) = feed_frame(&mut rx, &c, &mut link, now, &frame, 120);
            now = t.wrapping_add(7000);
            if s == status::COMPLETE {
                valid += 1;
            } else {
                dropped += 1;
            }
        }

        // Abgeschnittene Rahmen: nur die ersten Bytes, dann Pause.
        for len in [1usize, 5, 10, 15] {
            let frame = random_frame(&mut rng, provider);
            for (i, b) in frame.iter().take(len).enumerate() {
                feed_byte(&mut rx, &c, &mut link, now.wrapping_add(i as u32 * 120), *b);
            }
            aborted += 1;
            now = now.wrapping_add(len as u32 * 120 + 7000);
        }

        // Doppelte Rahmen: mit Pause sind beide Kopien gültig.
        let frame = random_frame(&mut rng, provider);
        let (t, s) = feed_frame(&mut rx, &c, &mut link, now, &frame, 120);
        if s == status::COMPLETE {
            valid += 1;
        } else {
            dropped += 1;
        }
        let (t, s) = feed_frame(&mut rx, &c, &mut link, t.wrapping_add(7000), &frame, 120);
        if s == status::COMPLETE {
            valid += 1;
        } else {
            dropped += 1;
        }
        // Ohne Pause trifft die dritte Kopie auf Position 16 und wird
        // verworfen (nie fertig).
        let (t, s) = feed_frame(&mut rx, &c, &mut link, t.wrapping_add(120), &frame, 120);
        if s == status::COMPLETE {
            valid += 1;
        } else {
            dropped += 1;
        }
        now = t.wrapping_add(7000);

        // Zeitlich gedehnte Rahmen: Pause über 5000 µs mitten drin.
        for _ in 0..10 {
            let frame = random_frame(&mut rng, provider);
            for (i, b) in frame.iter().take(8).enumerate() {
                feed_byte(&mut rx, &c, &mut link, now.wrapping_add(i as u32 * 120), *b);
            }
            let rest = now.wrapping_add(7 * 120 + 6001);
            for (i, b) in frame.iter().skip(8).enumerate() {
                feed_byte(
                    &mut rx,
                    &c,
                    &mut link,
                    rest.wrapping_add(i as u32 * 120),
                    *b,
                );
            }
            // Die zweite Hälfte füllt nur die Positionen 0..7.
            dropped += 1;
            now = rest.wrapping_add(7 * 120 + 7000);
        }

        // Müll zwischen den Rahmen.
        for _ in 0..100 {
            now = now.wrapping_add(120);
            feed_byte(&mut rx, &c, &mut link, now, rng.byte());
        }
        now = now.wrapping_add(7000);

        // Danach wieder ein gültiger Rahmen.
        let frame = random_frame(&mut rng, provider);
        let (_, s) = feed_frame(&mut rx, &c, &mut link, now, &frame, 120);
        if s == status::COMPLETE {
            valid += 1;
        } else {
            dropped += 1;
        }

        assert!(
            valid >= 500,
            "zu wenige gültige Rahmen (Provider {provider})"
        );
        assert!(
            dropped > 0,
            "keine verworfenen Rahmen (Provider {provider})"
        );
        assert!(
            aborted > 0,
            "keine abgebrochenen Rahmen (Provider {provider})"
        );
    }
}

#[test]
fn interbyte_timeout_boundary() {
    for provider in [P2048, PSRXL, P1024] {
        for gap in [4999u32, 5000, 5001] {
            let (mut rx, c, mut link) = make(provider);
            let mut rng = Rng(0x5234_5678_9abc_def1 ^ u64::from(provider) ^ u64::from(gap));
            let frame = build_frame_random(&mut rng, provider, 0, DSMX_22);
            let now = 0u32;
            for (i, b) in frame.iter().take(8).enumerate() {
                feed_byte(&mut rx, &c, &mut link, now + i as u32 * 120, *b);
            }
            // Pause von genau `gap` µs zwischen Byte 8 und Byte 9.
            let rest = now + 7 * 120 + gap;
            let mut last = status::PENDING;
            for (i, b) in frame.iter().skip(8).enumerate() {
                last = feed_byte(&mut rx, &c, &mut link, rest + i as u32 * 120, *b);
            }
            if gap <= 5000 {
                // C: `spekTimeInterval > SPEKTRUM_NEEDED_FRAME_INTERVAL`
                // erst ab 5001 µs zurück auf Position 0.
                assert_eq!(
                    last,
                    status::COMPLETE,
                    "Pause {gap} µs, Provider {provider}"
                );
            } else {
                assert_eq!(last, status::PENDING, "Pause {gap} µs, Provider {provider}");
            }
        }
    }
}

#[test]
fn vtx_control_frames_match_c() {
    // VTX-Steuerung wird nur erkannt, nicht ausgeführt. Mit den
    // echten Shifts (2/3) ergeben die VTX-Bytes 0xE? immer Kanalnummern
    // >= channelCount; recognised/unrecognised ist über `raw` dann
    // nicht unterscheidbar. Beobachtbar sind die Fast-Treffer (Kanal
    // < channelCount in den letzten Slots); der Erkennungszweig selbst
    // ist im Unit-Test mit Shift 0 auf beiden Seiten gegen C geprüft.
    for provider in [P2048, PSRXL, P1024] {
        let (mut rx, c, mut link) = make(provider);
        let mut rng = Rng(0x6234_5678_9abc_def1 ^ u64::from(provider));
        let mut now = 0u32;
        let mut completes = 0usize;

        // (a) VTX-Maske passt, Bit 7 in Byte 2 klar.
        let mut f = build_frame_random(&mut rng, provider, 0, DSMX_22);
        f[12] = 0xE0;
        f[13] = 0x00;
        f[14] = 0xE0;
        f[15] = 0x00;
        let (t, s) = feed_frame(&mut rx, &c, &mut link, now, &f, 120);
        now = t.wrapping_add(7000);
        if s == status::COMPLETE {
            completes += 1;
        }

        // (b) Maske passt, aber Bit 7 in Byte 2 gesetzt.
        let mut f = build_frame_random(&mut rng, provider, 0, DSMX_22);
        f[12] = 0xE0;
        f[14] = 0xE0;
        f[2] |= 0x80;
        let (t, s) = feed_frame(&mut rx, &c, &mut link, now, &f, 120);
        now = t.wrapping_add(7000);
        if s == status::COMPLETE {
            completes += 1;
        }

        // (c) Fast-Treffer: oberes Nibble von Byte 12 falsch, die
        // letzten Slots tragen gültige Kanalnummern (beobachtbar).
        let mut f = build_frame_random(&mut rng, provider, 0, DSMX_22);
        f[12] = 0xD0;
        f[13] = 0x11;
        f[14] = 0x50;
        f[15] = 0x22;
        let (t, s) = feed_frame(&mut rx, &c, &mut link, now, &f, 120);
        now = t.wrapping_add(7000);
        if s == status::COMPLETE {
            completes += 1;
        }

        // (d) Maske passt, Byte 2 mit gesetzten unteren Bits, Bit 7 klar.
        let mut f = build_frame_random(&mut rng, provider, 0, DSMX_22);
        f[12] = 0xE0;
        f[14] = 0xE0;
        f[2] = 0x01;
        let (_, s) = feed_frame(&mut rx, &c, &mut link, now, &f, 120);
        if s == status::COMPLETE {
            completes += 1;
        }

        assert_eq!(completes, 4, "Provider {provider}");
    }
}

#[test]
fn map_matches_c() {
    // Wie der frühere Unit-Test in src/spektrum.rs, dort aber durch
    // `#![forbid(unsafe_code)]` nicht möglich: alle Argumentkombinationen
    // der realen Aufrufstellen plus Grenzfälle (negative Spannen,
    // Abschneiden zum Nullpunkt) gegen das statische C-`map`.
    let c = CReceiver::new(P2048, |_| ());
    let c_map = unsafe {
        c.fc.func::<extern "C" fn(i32, i32, i32, i32, i32) -> i32>("spektrum_rssi.c:map")
    };
    let spans = [
        (20, 0, 0, 2048),
        (20, 0, 0, 1024),
        (0, 100, 0, 2048),
        (0, 100, 0, 1024),
        (-42, -49, 101, 100),
        (-49, -56, 100, 98),
        (-77, -92, 60, 0),
        (5, 20, 0, 100),
        (0, 20, 10, 110),
    ];
    for (in_min, in_max, out_min, out_max) in spans {
        for x in [
            -65535, -1000, -21, -20, -1, 0, 1, 19, 20, 21, 100, 1000, 65535,
        ] {
            assert_eq!(
                map(x, in_min, in_max, out_min, out_max),
                c_map(x, in_min, in_max, out_min, out_max),
                "map({x}, {in_min}, {in_max}, {out_min}, {out_max})"
            );
        }
    }
}

#[test]
fn dbm_table_matches_c() {
    // Jeder Eintrag der dBm-Tabelle (C: `dbmTable` in
    // io/spektrum_rssi.c) samt Nachbarwerten im Vergleich mit dem
    // statischen C-`dBm2range`; der Sweep über alle 256 Werte deckt
    // Einträge, Nachbarn und die Begrenzung ausserhalb ab.
    let c = CReceiver::new(P2048, |_| ());
    let c_dbm2range = unsafe {
        c.fc.func::<extern "C" fn(i8) -> i8>("spektrum_rssi.c:dBm2range")
    };
    let mut distinct = std::collections::BTreeSet::new();
    for dbm in -128i8..=127 {
        let rust = dbm2range(dbm);
        let c_val = c_dbm2range(dbm);
        assert_eq!(rust, c_val, "dBm {dbm}");
        distinct.insert(rust);
    }
    assert!(distinct.len() > 10, "zu wenige verschiedene Prozentwerte");
    // Die Tabellenpunkte selbst (C-Werte nach `constrain(retval, 0, 100)`).
    for (dbm, percent) in [
        (-42i8, 100i8),
        (-49, 100),
        (-56, 98),
        (-61, 95),
        (-66, 89),
        (-69, 83),
        (-71, 78),
        (-73, 72),
        (-74, 69),
        (-75, 66),
        (-76, 63),
        (-77, 60),
        (-92, 0),
    ] {
        assert_eq!(dbm2range(dbm), percent, "Tabellenpunkt {dbm}");
        assert_eq!(
            dbm2range(dbm),
            c_dbm2range(dbm),
            "Tabellenpunkt {dbm} gegen C"
        );
        // Nachbarwerte je Tabellenpunkt.
        for neighbour in [dbm.wrapping_sub(1), dbm.wrapping_add(1)] {
            assert_eq!(
                dbm2range(neighbour),
                c_dbm2range(neighbour),
                "Nachbar {neighbour}"
            );
        }
    }
}

#[test]
fn system_types_match_c() {
    // Alle 256 Systemkennungen in Byte 1: die vier DSM-Kennungen
    // bleiben interne Satelliten (Fade nur aus Byte 0), alle anderen
    // schalten auf externe Satelliten um (Fade = Byte 0 << 8 | Byte 1).
    // Fade 0 → 1 über genau eine Sekunde: intern ergibt delta 1, extern
    // delta 256 + Kennung — disjunkte Wertebereiche, daher ist die
    // Klassifikation eindeutig beobachtbar.
    for provider in [P2048, P1024] {
        // Referenzlauf mit bekannter interner Kennung.
        let (mut rx, c, mut link) = make_rssi(provider, 2);
        let f1 = build_frame_ch(provider, 0, DSMX_22, &[0, 1, 2, 3, 4, 5, 6], 100);
        let f2 = build_frame_ch(provider, 1, DSMX_22, &[0, 1, 2, 3, 4, 5, 6], 200);
        feed_frame_at(&mut rx, &c, &mut link, 500_000, &f1);
        feed_frame_at(&mut rx, &c, &mut link, 1_000_000, &f2);
        let reference = rx.raw(1);
        assert_eq!(
            reference.to_bits(),
            c.raw(1).to_bits(),
            "Provider {provider}"
        );
        assert!(reference != 988.0, "Provider {provider}");

        let (mut internal, mut external) = (0usize, 0usize);
        for system in 0..=255u8 {
            let (mut rx, c, mut link) = make_rssi(provider, 2);
            let f1 = build_frame_ch(provider, 0, system, &[0, 1, 2, 3, 4, 5, 6], 100);
            let f2 = build_frame_ch(provider, 1, system, &[0, 1, 2, 3, 4, 5, 6], 200);
            // Letztes Byte exakt auf Sekunde 1 bzw. 2 (500000 µs Raster).
            feed_frame_at(&mut rx, &c, &mut link, 500_000, &f1);
            feed_frame_at(&mut rx, &c, &mut link, 1_000_000, &f2);
            if rx.raw(1).to_bits() == reference.to_bits() {
                internal += 1;
                assert!(
                    matches!(system, DSM2_22 | DSM2_11 | DSMX_22 | DSMX_11),
                    "System {system:#x} fälschlich intern (Provider {provider})"
                );
            } else {
                external += 1;
                assert_eq!(
                    rx.raw(1).to_bits(),
                    c.raw(1).to_bits(),
                    "System {system:#x}"
                );
            }
        }
        assert_eq!(internal, 4, "Provider {provider}");
        assert_eq!(external, 252, "Provider {provider}");
    }
}

#[test]
fn fade_limit_per_second_matches_c() {
    // Grenze der Aussetzer je Sekunde: C rechnet mit
    // `SPEKTRUM_MAX_FADE_PER_SEC / SPEKTRUM_FADE_REPORTS_PER_SEC` = 20
    // als unterer Grenze der Abbildung. Deltas um 20 herum (auch
    // negative, wenn der Fade-Zähler sinkt) je gegen C.
    for provider in [P2048, P1024] {
        let mut boundary = [0u32; 3];
        let mut distinct = std::collections::BTreeSet::new();
        for (i, delta) in [-100i32, -1, 0, 1, 19, 20, 21, 40, 155].iter().enumerate() {
            let (mut rx, c, mut link) = make_rssi(provider, 2);
            let fade2 = (100 + delta) as u8;
            let f1 = build_frame_ch(provider, 100, DSMX_22, &[0, 1, 2, 3, 4, 5, 6], 100);
            let f2 = build_frame_ch(provider, fade2, DSMX_22, &[0, 1, 2, 3, 4, 5, 6], 200);
            feed_frame_at(&mut rx, &c, &mut link, 500_000, &f1);
            feed_frame_at(&mut rx, &c, &mut link, 1_000_000, &f2);
            let raw = rx.raw(1);
            assert_eq!(
                raw.to_bits(),
                c.raw(1).to_bits(),
                "Delta {delta}, Provider {provider}"
            );
            distinct.insert(raw.to_bits());
            if (4..=6).contains(&i) {
                boundary[i - 4] = raw.to_bits();
            }
            if *delta == 20 {
                // map(20, 20, 0, 0, resolution) = 0.
                assert_eq!(raw.to_bits(), 988.0f32.to_bits(), "Provider {provider}");
            }
            if *delta == 0 {
                // map(0, 20, 0, 0, resolution) = resolution.
                assert_eq!(raw.to_bits(), 2012.0f32.to_bits(), "Provider {provider}");
            }
        }
        // Die Grenze ist scharf: 19, 20, 21 liefern drei verschiedene Werte.
        assert_ne!(boundary[0], boundary[1], "Provider {provider}");
        assert_ne!(boundary[1], boundary[2], "Provider {provider}");
        assert_ne!(boundary[0], boundary[2], "Provider {provider}");
        assert!(distinct.len() >= 5, "Provider {provider}");
    }
}

#[test]
fn second_transitions_match_c() {
    // Übergänge an vollen Sekunden (500000 µs Raster bei
    // SPEKTRUM_FADE_REPORTS_PER_SEC = 2): gleiche Sekunde, genau eine
    // Sekunde, zwei Sekunden Lücke, Sentinel bei Sekunde 0, exakte
    // Grenze und Überlauf der Zeit.
    for provider in [P2048, P1024] {
        let mut writes = 0usize;
        let mut no_writes = 0usize;
        let channels = [0u8, 1, 2, 3, 4, 5, 6];

        // (a) Zwei Rahmen in derselben Sekunde: kein Schreiben.
        let (mut rx, c, mut link) = make_rssi(provider, 2);
        let f1 = build_frame_ch(provider, 0, DSMX_22, &channels, 100);
        let f2 = build_frame_ch(provider, 1, DSMX_22, &channels, 200);
        feed_frame_at(&mut rx, &c, &mut link, 500_000, &f1);
        feed_frame_at(&mut rx, &c, &mut link, 507_000, &f2);
        assert_eq!(
            rx.raw(1).to_bits(),
            988.0f32.to_bits(),
            "Provider {provider}"
        );
        assert_eq!(
            rx.raw(1).to_bits(),
            c.raw(1).to_bits(),
            "Provider {provider}"
        );
        no_writes += 1;

        // (b) Genau eine Sekunde Differenz: Schreiben.
        let (mut rx, c, mut link) = make_rssi(provider, 2);
        let f1 = build_frame_ch(provider, 0, DSMX_22, &channels, 100);
        let f2 = build_frame_ch(provider, 1, DSMX_22, &channels, 200);
        feed_frame_at(&mut rx, &c, &mut link, 500_000, &f1);
        feed_frame_at(&mut rx, &c, &mut link, 1_000_000, &f2);
        assert!(rx.raw(1) != 988.0, "Provider {provider}");
        assert_eq!(
            rx.raw(1).to_bits(),
            c.raw(1).to_bits(),
            "Provider {provider}"
        );
        writes += 1;

        // (c) Zwei Sekunden Lücke: kein Schreiben, aber der Zustand
        // wird weitergeschaltet; der nächste Rahmen nach einer Sekunde
        // schreibt wieder (Delta zum vorherigen Rahmen).
        let (mut rx, c, mut link) = make_rssi(provider, 2);
        let f1 = build_frame_ch(provider, 0, DSMX_22, &channels, 100);
        let f2 = build_frame_ch(provider, 5, DSMX_22, &channels, 200);
        let f3 = build_frame_ch(provider, 9, DSMX_22, &channels, 300);
        feed_frame_at(&mut rx, &c, &mut link, 500_000, &f1);
        feed_frame_at(&mut rx, &c, &mut link, 1_500_000, &f2);
        assert_eq!(
            rx.raw(1).to_bits(),
            988.0f32.to_bits(),
            "Provider {provider}"
        );
        no_writes += 1;
        feed_frame_at(&mut rx, &c, &mut link, 2_000_000, &f3);
        assert!(rx.raw(1) != 988.0, "Provider {provider}");
        assert_eq!(
            rx.raw(1).to_bits(),
            c.raw(1).to_bits(),
            "Provider {provider}"
        );
        writes += 1;

        // (d) Sentinel bei Sekunde 0: der erste Rahmen in Sekunde 0
        // lässt `fade_last_sec` auf 0, der nächste initialisiert nur
        // neu (kein Schreiben), erst der dritte schreibt.
        let (mut rx, c, mut link) = make_rssi(provider, 2);
        let f1 = build_frame_ch(provider, 0, DSMX_22, &channels, 100);
        let f2 = build_frame_ch(provider, 5, DSMX_22, &channels, 200);
        let f3 = build_frame_ch(provider, 9, DSMX_22, &channels, 300);
        feed_frame_at(&mut rx, &c, &mut link, 100_000, &f1);
        feed_frame_at(&mut rx, &c, &mut link, 500_000, &f2);
        assert_eq!(
            rx.raw(1).to_bits(),
            988.0f32.to_bits(),
            "Provider {provider}"
        );
        assert_eq!(
            rx.raw(1).to_bits(),
            c.raw(1).to_bits(),
            "Provider {provider}"
        );
        no_writes += 1;
        feed_frame_at(&mut rx, &c, &mut link, 1_000_000, &f3);
        assert!(rx.raw(1) != 988.0, "Provider {provider}");
        assert_eq!(
            rx.raw(1).to_bits(),
            c.raw(1).to_bits(),
            "Provider {provider}"
        );
        writes += 1;

        // (e) Exakte Grenze: 1 µs früher liegt der erste Rahmen noch
        // in Sekunde 0 (Sentinel, kein Schreiben), auf der Grenze in
        // Sekunde 1 (Schreiben beim nächsten Rahmen).
        let (mut rx, c, mut link) = make_rssi(provider, 2);
        let f1 = build_frame_ch(provider, 0, DSMX_22, &channels, 100);
        let f2 = build_frame_ch(provider, 1, DSMX_22, &channels, 200);
        feed_frame_at(&mut rx, &c, &mut link, 499_999, &f1);
        feed_frame_at(&mut rx, &c, &mut link, 999_999, &f2);
        assert_eq!(
            rx.raw(1).to_bits(),
            988.0f32.to_bits(),
            "Provider {provider}"
        );
        assert_eq!(
            rx.raw(1).to_bits(),
            c.raw(1).to_bits(),
            "Provider {provider}"
        );
        no_writes += 1;

        // (f) Überlauf der Zeit: Sekunde springt von 8589 auf 0, die
        // Differenz ist nie 1, also kein Schreiben; der Empfang setzt
        // durch die Pause trotzdem neu auf.
        let (mut rx, c, mut link) = make_rssi(provider, 2);
        let f1 = build_frame_ch(provider, 0, DSMX_22, &channels, 100);
        let f2 = build_frame_ch(provider, 1, DSMX_22, &channels, 200);
        feed_frame_at(&mut rx, &c, &mut link, 4_294_967_000, &f1);
        feed_frame_at(&mut rx, &c, &mut link, 8_504, &f2);
        assert_eq!(
            rx.raw(1).to_bits(),
            988.0f32.to_bits(),
            "Provider {provider}"
        );
        assert_eq!(
            rx.raw(1).to_bits(),
            c.raw(1).to_bits(),
            "Provider {provider}"
        );
        no_writes += 1;

        assert!(writes > 0, "Provider {provider}");
        assert!(no_writes > 0, "Provider {provider}");
    }
}

#[test]
fn highest_channel_number_matches_c() {
    // Höchste Kanalnummer: Kanalnummern 0..15 in den Slots; was unter
    // der Kanalzahl liegt, wird geschrieben (letzter Slot gewinnt),
    // was darüber liegt, verwirft C still.
    for provider in [P2048, P1024] {
        let count = channel_count(provider);
        let (_, _, max) = format(provider);
        let (mut written, mut ignored) = (0usize, 0usize);
        for ch in 0..=15u8 {
            let (mut rx, c, mut link) = make(provider);
            let frame = build_frame_ch(provider, 0, DSMX_22, &[ch; 7], max);
            feed_frame_at(&mut rx, &c, &mut link, 1_000_000, &frame);
            if (ch as usize) < count {
                let want = if provider == P1024 {
                    max as f32 + 988.0
                } else {
                    0.5 * max as f32 + 988.0
                };
                assert_eq!(rx.raw(ch as usize).to_bits(), want.to_bits(), "Kanal {ch}");
                assert_eq!(
                    rx.raw(ch as usize).to_bits(),
                    c.raw(ch).to_bits(),
                    "Kanal {ch} gegen C"
                );
                written += 1;
            } else {
                for other in 0..count {
                    assert_eq!(
                        rx.raw(other).to_bits(),
                        988.0f32.to_bits(),
                        "Kanal {other} durch Kanalnummer {ch} verändert (Provider {provider})"
                    );
                    assert_eq!(
                        rx.raw(other).to_bits(),
                        c.raw(other as u8).to_bits(),
                        "Provider {provider}"
                    );
                }
                ignored += 1;
            }
        }
        assert_eq!(written, count, "Provider {provider}");
        assert_eq!(ignored, 16 - count, "Provider {provider}");
    }
}

#[test]
fn rssi_channel_config_matches_c() {
    // rssi_channel zählt in der Konfiguration ab 1; minus 1 (u8,
    // Überlauf bei 0) mindestens die Kanalzahl oder gleich 0 heisst
    // aus. Der RSSI-Kanal wird in der Kanalschleife übersprungen.
    for provider in [P2048, P1024] {
        let count = channel_count(provider);
        let (mut active, mut inactive) = (0usize, 0usize);
        for cfg_value in [0u8, 1, 2, 3, 7, 8, 12, 13, 255] {
            let (mut rx, c, mut link) = make_rssi(provider, cfg_value);
            let index = cfg_value.wrapping_sub(1);
            let is_active = index != 0 && (index as usize) < count;
            // Slots mit festen kleinen Werten, damit ein Überschreiben
            // durch einen Slot vom RSSI-Wert unterscheidbar bleibt.
            let f1 = build_frame_ch(provider, 0, DSMX_22, &[0, 1, 2, 3, 4, 5, 6], 7);
            let f2 = build_frame_ch(provider, 10, DSMX_22, &[0, 1, 2, 3, 4, 5, 6], 7);
            feed_frame_at(&mut rx, &c, &mut link, 500_000, &f1);
            feed_frame_at(&mut rx, &c, &mut link, 1_000_000, &f2);
            if is_active {
                let k = index as usize;
                // RSSI geschrieben (Delta 10 → resolution/2) und der
                // Slot mit Kanalnummer k hat nicht überschrieben.
                let slot_raw: f32 = if provider == P1024 {
                    7.0 + 988.0
                } else {
                    0.5 * 7.0 + 988.0
                };
                assert!(rx.raw(k) != 988.0, "cfg {cfg_value}, Provider {provider}");
                assert_ne!(
                    rx.raw(k).to_bits(),
                    slot_raw.to_bits(),
                    "Slot überschrieb RSSI (cfg {cfg_value}, Provider {provider})"
                );
                assert_eq!(
                    rx.raw(k).to_bits(),
                    c.raw(k as u8).to_bits(),
                    "Provider {provider}"
                );
                active += 1;
            } else {
                inactive += 1;
            }
        }
        assert!(active > 0, "Provider {provider}");
        assert!(inactive > 0, "Provider {provider}");

        // Überspringen des RSSI-Kanals auch bei hoher Kanalnummer
        // (hier Index 11 beim 2048-Provider).
        if provider == P2048 {
            let (mut rx, c, mut link) = make_rssi(provider, 12);
            let f1 = build_frame_ch(provider, 0, DSMX_22, &[11, 0, 1, 2, 3, 4, 5], 7);
            let f2 = build_frame_ch(provider, 10, DSMX_22, &[11, 0, 1, 2, 3, 4, 5], 7);
            feed_frame_at(&mut rx, &c, &mut link, 500_000, &f1);
            feed_frame_at(&mut rx, &c, &mut link, 1_000_000, &f2);
            assert!(rx.raw(11) != 988.0);
            assert_ne!(rx.raw(11).to_bits(), (0.5 * 7.0 + 988.0f32).to_bits());
            assert_eq!(rx.raw(11).to_bits(), c.raw(11).to_bits());
        }
    }
}
