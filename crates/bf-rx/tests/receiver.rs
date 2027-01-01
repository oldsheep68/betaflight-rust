// SPDX-License-Identifier: GPL-3.0-or-later
//! T-888: Protokollauswahl (`Receiver`) gegen den C-Code.
//!
//! Je Provider: Einstellung der Schnittstelle gegen `uart_settings`,
//! 50 gültige Rahmen Byte für Byte gegen `CReceiver` (Status, Kanalzahl,
//! Kanäle, Rahmenzeit, Nachbearbeitung), dazu eine Phase beliebiger Bytes
//! ohne Absturz (REQ-RX-001). Außerdem: unbekannte Provider, MSP-Empfänger
//! und die Feature-Auswahl.

use bf_common::crc::{crc16_ccitt_update, crc8_dvb_s2};
use bf_config::gen_pg::{FeatureConfig, RxConfig};
use bf_config::pg::Config;
use bf_flight::shared::feature;
use bf_oracle_fc::flight::{crsf_rc_frame, test_config, CReceiver};
use bf_oracle_fc::Fc;
use bf_rx::frame::{status, LinkReport};
use bf_rx::receiver::Receiver;

/// Alle seriellen Provider des Oracle-Builds (`shim/target.h`).
const PROVIDERS: &[u8] = &[1, 2, 3, 4, 5, 6, 7, 9, 10, 12, 13, 14, 15];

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
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + self.below(hi - lo + 1)
    }
    fn byte(&mut self) -> u8 {
        (self.next() & 0xFF) as u8
    }
}

// --- Rahmenbauer (wie in den Protokoll-Tests) ---

/// 16 Kanäle zu 11 Bit (LSB zuerst) plus Flagsbyte, wie `sbusChannels_t`.
fn pack_11bit(raw: &[u16; 16], flags: u8) -> [u8; 23] {
    let mut data = [0u8; 23];
    let (mut acc, mut bits, mut pos) = (0u32, 0usize, 0usize);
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

/// SBUS-Rahmen (25 Byte): Start 0x0F, Kanäle, Flags, Ende 0x00.
fn sbus_frame(rng: &mut Rng) -> [u8; 25] {
    let raw: [u16; 16] = std::array::from_fn(|_| rng.below(2048) as u16);
    let data = pack_11bit(&raw, 0);
    let mut frame = [0u8; 25];
    frame[0] = 0x0F;
    frame[1..24].copy_from_slice(&data);
    frame
}

/// SUMD-Rahmen: 0xA8, Zustand, Kanalzahl, Kanäle (hohes Byte zuerst),
/// CCITT-Prüfsumme über Kopf und Kanäle.
fn sumd_frame(rng: &mut Rng) -> Vec<u8> {
    let channels: Vec<u16> = (0..8).map(|_| rng.range(0, 16000) as u16).collect();
    let mut frame = vec![0xA8, 0x01, channels.len() as u8];
    for &ch in &channels {
        frame.push((ch >> 8) as u8);
        frame.push((ch & 0xFF) as u8);
    }
    let crc = crc16_ccitt_update(0, &frame);
    frame.push((crc >> 8) as u8);
    frame.push((crc & 0xFF) as u8);
    frame
}

/// SUMH-Rahmen (21 Byte): 0xA8, zwei freie Byte, 8 Kanäle (hohes Byte
/// zuerst), Nullbyte an Position 19, freies letztes Byte.
fn sumh_frame(rng: &mut Rng) -> [u8; 21] {
    let mut frame = [0u8; 21];
    frame[0] = 0xA8;
    for i in 0..8 {
        let ch = rng.range(2400, 65535) as u16;
        frame[(i << 1) + 3] = (ch >> 8) as u8;
        frame[(i << 1) + 4] = (ch & 0xFF) as u8;
    }
    frame
}

/// XBUS Mode B `0xA1` (27 Byte): 12 Kanäle (hohes Byte zuerst) und
/// CCITT-Prüfsumme über die ersten 25 Byte.
fn xbus_mode_b_frame(channels: &[u16; 12]) -> Vec<u8> {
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

/// C: `xBusRj01CRC8` (`xbus.c:45`).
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

/// RJ01-Rahmen (33 Byte): `0xA1`, Länge 30, ein Byte, eingebetteter
/// Mode-B-Rahmen ab Offset 3, 2 Byte und äußere Dallas-Prüfsumme.
fn xbus_rj01_frame(rng: &mut Rng, channels: &[u16; 12]) -> Vec<u8> {
    let mut frame = vec![0xA1, 30, rng.byte()];
    frame.extend_from_slice(&xbus_mode_b_frame(channels));
    frame.push(rng.byte());
    frame.push(rng.byte());
    let mut crc = 0u8;
    for &b in &frame[..32] {
        crc = rj01_crc8(crc, b);
    }
    frame.push(crc);
    frame
}

/// IBUS-IA6B-Rahmen (32 Byte).
fn ibus_frame(rng: &mut Rng) -> [u8; 32] {
    let channels: [u16; 18] = std::array::from_fn(|_| rng.range(0, 4095) as u16);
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

/// Spektrum-Rahmen (16 Byte): Fade 0, System DSMX_22 (0xA2), 7 Slots
/// mit Kanalnummern 0..6 und Zufallswerten.
fn spektrum_frame(rng: &mut Rng, provider: u8) -> [u8; 16] {
    let (shift, mask, max) = if provider == 15 {
        (2u32, 0x03u32, 1023u32)
    } else {
        (3, 0x07, 2047)
    };
    let mut frame = [0u8; 16];
    frame[1] = 0xA2;
    for slot in 0..7usize {
        let value = rng.range(0, max);
        let b = 3 + 2 * slot;
        frame[b - 1] = (((slot as u32) << shift) | ((value >> 8) & mask)) as u8;
        frame[b] = (value & 0xFF) as u8;
    }
    frame
}

/// FrSky-Prüfsumme über den Nutzeintrag.
fn frsky_checksum(payload: &[u8]) -> u8 {
    let mut checksum = 0u16;
    for &b in payload {
        checksum += u16::from(b);
        checksum = (checksum & 0xFF) + (checksum >> 8);
    }
    (0xFFu16 - checksum) as u8
}

/// Nutzeintrag mit Länge, Typ, Prüfsumme, Escape und Markern auf dem Draht.
fn fport_wire(payload: &[u8]) -> Vec<u8> {
    let mut wire = vec![0x7E];
    let mut body = payload.to_vec();
    body.push(frsky_checksum(payload));
    for byte in body {
        if byte == 0x7E || byte == 0x7D {
            wire.push(0x7D);
            wire.push(byte ^ 0x20);
        } else {
            wire.push(byte);
        }
    }
    wire.push(0x7E);
    wire
}

/// FPORT-Steuerrahmen: Länge 25, Typ 0x00, 23 Byte Kanäle, RSSI-Byte.
fn fport_frame(rng: &mut Rng) -> Vec<u8> {
    let raw: [u16; 16] = std::array::from_fn(|_| rng.below(2048) as u16);
    let mut payload = vec![25u8, 0x00];
    payload.extend_from_slice(&pack_11bit(&raw, 0));
    payload.push(rng.byte());
    fport_wire(&payload)
}

/// SRXL2-Paket mit CCITT-Prüfsumme (CRC über den ganzen Rahmen = 0).
fn srxl2_with_crc(payload: &[u8]) -> Vec<u8> {
    let crc = crc16_ccitt_update(0, payload);
    let mut out = payload.to_vec();
    out.push((crc >> 8) as u8);
    out.push((crc & 0xFF) as u8);
    out
}

/// SRXL2-KanalDaten-Paket von `own_id` mit RSSI und Kanälen.
fn srxl2_channel_frame(own_id: u8, rssi: i8, channels: &[(u8, u16)]) -> Vec<u8> {
    let mut mask: u32 = 0;
    for &(idx, _) in channels {
        mask |= 1 << idx;
    }
    let len = (14 + 2 * channels.len()) as u8;
    let mut payload = vec![0xA6, 0xCD, len, 0x00, own_id, rssi as u8, 0, 0];
    payload.extend_from_slice(&mask.to_le_bytes());
    for &(_, value) in channels {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    srxl2_with_crc(&payload)
}

/// GHST-Rahmen: Adresse, Länge 12, Typ, 10 Byte Nutzeintrag, CRC.
fn ghst_frame(frame_type: u8, payload: &[u8; 10]) -> Vec<u8> {
    let mut frame = vec![0x82, 12, frame_type];
    frame.extend_from_slice(payload);
    let mut crc = crc8_dvb_s2(0, frame_type);
    for &b in payload {
        crc = crc8_dvb_s2(crc, b);
    }
    frame.push(crc);
    frame
}

/// GHST-Kanalrahmen mit den vier Primärkanälen (je 12 Bit gepackt).
fn ghst_channel_frame(frame_type: u8, primary: &[u16; 4], aux: &[u8; 4]) -> Vec<u8> {
    let mut payload = [0u8; 10];
    payload[0] = primary[0] as u8;
    payload[1] = (((primary[0] >> 8) & 0x0F) | ((primary[1] & 0x0F) << 4)) as u8;
    payload[2] = (primary[1] >> 4) as u8;
    payload[3] = primary[2] as u8;
    payload[4] = (((primary[2] >> 8) & 0x0F) | ((primary[3] & 0x0F) << 4)) as u8;
    payload[5] = (primary[3] >> 4) as u8;
    payload[6..].copy_from_slice(aux);
    ghst_frame(frame_type, &payload)
}

/// GHST-RSSI-Rahmen (Typ 0x33): setzt das RF-Protokoll und die Linkwerte.
fn ghst_rssi_frame(primary: &[u16; 4], dbm: i16, lq: u8, rf_protocol: u8) -> Vec<u8> {
    let mut payload = [0u8; 10];
    payload[0] = primary[0] as u8;
    payload[1] = (((primary[0] >> 8) & 0x0F) | ((primary[1] & 0x0F) << 4)) as u8;
    payload[2] = (primary[1] >> 4) as u8;
    payload[3] = primary[2] as u8;
    payload[4] = (((primary[2] >> 8) & 0x0F) | ((primary[3] & 0x0F) << 4)) as u8;
    payload[5] = (primary[3] >> 4) as u8;
    payload[6] = lq;
    payload[7] = (-dbm) as u8;
    payload[8] = rf_protocol;
    ghst_frame(0x33, &payload)
}

/// Ein gültiger Rahmen je Provider (wie in `frames_match_c`) für
/// `process_forwarding`. SRXL2 (13) und GHST (14) werden dort nicht
/// aufgerufen, ihre Nachbearbeitung ist echte Arbeit.
fn valid_frame(provider: u8, rng: &mut Rng) -> Vec<u8> {
    match provider {
        1 | 10 | 15 => spektrum_frame(rng, provider).to_vec(),
        2 => sbus_frame(rng).to_vec(),
        3 => sumd_frame(rng),
        4 => sumh_frame(rng).to_vec(),
        5 => {
            let channels: [u16; 12] = std::array::from_fn(|_| rng.next() as u16);
            xbus_mode_b_frame(&channels)
        }
        6 => {
            let channels: [u16; 12] = std::array::from_fn(|_| rng.next() as u16);
            xbus_rj01_frame(rng, &channels)
        }
        7 => ibus_frame(rng).to_vec(),
        9 => {
            let us: [u16; 16] = std::array::from_fn(|_| rng.range(988, 2012) as u16);
            crsf_rc_frame(&us).to_vec()
        }
        12 => fport_frame(rng),
        _ => unreachable!("Provider {provider} hat keinen No-op-Rahmen"),
    }
}

// --- Vergleichsgerüst ---

struct Pair {
    rust: Receiver,
    c: CReceiver,
    link: LinkReport,
}

/// Erzeugt Rust-Empfänger und C-Empfänger mit gleicher Konfiguration.
/// `edit` ändert bei beiden dieselben Felder. Liefert auch die Startzeit:
/// bei SRXL2 die C-Bootzeit (aus `timeoutTimestamp`), sonst 10_000 µs.
fn make(provider: u8, edit: impl Fn(&mut Config)) -> (Pair, u32) {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().serialrx_provider = provider;
    edit(&mut cfg);
    let c = CReceiver::new(provider, |c_cfg| edit(c_cfg));
    // Features so, wie die C-Validierung sie hinterlassen hat.
    let features = c.fc.read::<u32>("featureConfig_System");
    let base = if provider == 13 {
        // `srxl2RxInit` setzt `timeoutTimestamp = micros() + 50000`.
        let timeout: u32 = c.fc.read("srxl2.c:timeoutTimestamp");
        timeout.wrapping_sub(50_000)
    } else {
        10_000
    };
    let rust = Receiver::new(cfg.get::<RxConfig>(), features, base);
    (
        Pair {
            rust,
            c,
            link: LinkReport::default(),
        },
        base,
    )
}

/// Vergleicht Kanalzahl, alle Kanäle und Rahmenzeit.
fn check_state(p: &Pair, step: usize) {
    assert_eq!(
        p.rust.channel_count(),
        p.c.channel_count() as usize,
        "Kanalzahl an Schritt {step}"
    );
    for ch in 0..p.rust.channel_count() {
        assert_eq!(
            p.rust.raw(ch).to_bits(),
            p.c.raw(ch as u8).to_bits(),
            "Kanal {ch} an Schritt {step}"
        );
    }
    assert_eq!(
        p.rust.frame_time_us(),
        p.c.frame_time(),
        "Rahmenzeit an Schritt {step}"
    );
}

/// Ein Byte in beide Decoder, danach Status vergleichen; bei
/// `PROCESSING_REQUIRED` die Nachbearbeitung auf beiden Seiten und die
/// Antwort auf dem UART. Liefert den Rust-Status.
fn feed_byte(p: &mut Pair, now: u32, b: u8, step: usize) -> u8 {
    p.rust.byte(now, b);
    p.c.byte(u64::from(now), b);
    let r = p.rust.status(now, &mut p.link);
    let cst = p.c.status();
    assert_eq!(r, cst, "Status an Schritt {step}");
    if r & status::PROCESSING_REQUIRED != 0 {
        let mut out = [0u8; 80];
        let n = p.rust.process(now, &mut p.link, &mut out);
        p.c.process();
        let sent = p.c.fc.serial_tx(0);
        assert_eq!(n, sent.len(), "Antwortlänge an Schritt {step}");
        assert_eq!(&out[..n], &sent[..], "Antwort an Schritt {step}");
    }
    check_state(p, step);
    r
}

/// Füttert einen Rahmen byteweise; zählt `COMPLETE`-Meldungen.
/// Liefert die Startzeit des nächsten Rahmens.
fn feed(
    p: &mut Pair,
    frame: &[u8],
    start: u32,
    step_us: u32,
    gap_us: u32,
    step: &mut usize,
    complete: &mut usize,
) -> u32 {
    for (i, &b) in frame.iter().enumerate() {
        let s = feed_byte(p, start + step_us * i as u32, b, *step);
        *step += 1;
        if s & status::COMPLETE != 0 {
            *complete += 1;
        }
    }
    start + gap_us
}

/// SRXL2-Rahmen: Bytes, dann Leerlauf (Paketverarbeitung) und Status.
fn feed_srxl2(
    p: &mut Pair,
    frame: &[u8],
    start: u32,
    step: &mut usize,
    complete: &mut usize,
) -> u32 {
    let mut last = start;
    for (i, &b) in frame.iter().enumerate() {
        last = start + 100 * i as u32 + 100;
        let s = feed_byte(p, last, b, *step);
        *step += 1;
        if s & status::COMPLETE != 0 {
            *complete += 1;
        }
    }
    let idle = last + 2_000;
    p.rust.idle(idle);
    p.c.fc.set_time(u64::from(idle));
    p.c.fc.call("srxl2Idle");
    let s = p.rust.status(idle, &mut p.link);
    let cst = p.c.status();
    assert_eq!(s, cst, "SRXL2-Status nach Leerlauf an Schritt {step}");
    if s & status::COMPLETE != 0 {
        *complete += 1;
    }
    check_state(p, *step);
    *step += 1;
    idle + 1_000
}

// --- Tests ---

/// Schnittstelleneinstellung je Provider gegen `uart_settings(0)`:
/// Baud, Betriebsart (1 = RX, 3 = RXTX) und Optionen als Bits aus
/// `drivers/serial.h` (1 invertiert, 2 Stopbits 2, 4 Parität gerade,
/// 8 Eindraht, 16 Gegentakt).
#[test]
fn settings_match_c() {
    for &provider in PROVIDERS {
        for (inverted, half_duplex) in [(0u8, 0u8), (1, 0), (0, 1), (1, 1)] {
            let mut cfg = test_config();
            cfg.get_mut::<RxConfig>().serialrx_provider = provider;
            cfg.get_mut::<RxConfig>().serialrx_inverted = inverted;
            cfg.get_mut::<RxConfig>().halfDuplex = half_duplex;
            let c = CReceiver::new(provider, |c_cfg| {
                c_cfg.get_mut::<RxConfig>().serialrx_inverted = inverted;
                c_cfg.get_mut::<RxConfig>().halfDuplex = half_duplex;
            });
            let settings = Receiver::settings(cfg.get::<RxConfig>())
                .unwrap_or_else(|| panic!("Provider {provider}: keine Einstellung"));
            let (baud, mode, options) =
                c.fc.uart_settings(0)
                    .unwrap_or_else(|| panic!("Provider {provider}: UART1 nicht offen"));
            let tag = format!("Provider {provider} inv {inverted} hd {half_duplex}");
            assert_eq!(settings.baud, baud, "Baud, {tag}");
            assert!(mode == 1 || mode == 3, "Betriebsart {mode}, {tag}");
            assert_eq!(settings.tx, mode & 2 != 0, "RXTX, {tag}");
            assert_eq!(settings.inverted, options & 1 != 0, "invertiert, {tag}");
            assert_eq!(settings.two_stop_bits, options & 2 != 0, "Stopbits, {tag}");
            assert_eq!(settings.even_parity, options & 4 != 0, "Parität, {tag}");
            assert_eq!(settings.half_duplex, options & 8 != 0, "Eindraht, {tag}");
            assert_eq!(settings.push_pull, options & 16 != 0, "Gegentakt, {tag}");
        }
    }
}

/// 50 gültige Rahmen je Provider Byte für Byte gegen C, danach eine
/// Phase beliebiger Bytes ohne Absturz (REQ-RX-001).
#[test]
fn frames_match_c() {
    for &provider in PROVIDERS {
        // SRXL2: Einheitenkennung und schnelle Baudrate wie im
        // SRXL2-Test gesetzt, damit die Rahmenadresse feststeht.
        let (mut p, base) = make(provider, |cfg| {
            if provider == 13 {
                cfg.get_mut::<RxConfig>().srxl2_unit_id = 1;
                cfg.get_mut::<RxConfig>().srxl2_baud_fast = 1;
            }
        });
        let mut rng = Rng(0x7888_0000_0000_0000u64 ^ u64::from(provider));
        let mut step = 0usize;
        let mut complete = 0usize;
        let mut now = base;

        // GHST decodiert Kanäle erst nach dem ersten RSSI-Rahmen.
        if provider == 14 {
            let mut pre = 0usize;
            let frame = ghst_rssi_frame(&[2048; 4], -80, 70, 0x05);
            now = feed(&mut p, &frame, now, 24, 4_000, &mut step, &mut pre);
            assert_eq!(pre, 1, "GHST: RSSI-Rahmen nicht vollständig");
        }

        for _ in 0..50 {
            now = match provider {
                1 | 10 | 15 => {
                    let frame = spektrum_frame(&mut rng, provider);
                    feed(&mut p, &frame, now, 120, 7_000, &mut step, &mut complete)
                }
                2 => {
                    let frame = sbus_frame(&mut rng);
                    feed(&mut p, &frame, now, 120, 4_000, &mut step, &mut complete)
                }
                3 => {
                    let frame = sumd_frame(&mut rng);
                    feed(&mut p, &frame, now, 120, 5_000, &mut step, &mut complete)
                }
                4 => {
                    let frame = sumh_frame(&mut rng);
                    feed(&mut p, &frame, now, 120, 8_000, &mut step, &mut complete)
                }
                5 => {
                    let channels: [u16; 12] = std::array::from_fn(|_| rng.next() as u16);
                    let frame = xbus_mode_b_frame(&channels);
                    feed(&mut p, &frame, now, 120, 13_000, &mut step, &mut complete)
                }
                6 => {
                    let channels: [u16; 12] = std::array::from_fn(|_| rng.next() as u16);
                    let frame = xbus_rj01_frame(&mut rng, &channels);
                    feed(&mut p, &frame, now, 120, 13_000, &mut step, &mut complete)
                }
                7 => {
                    let frame = ibus_frame(&mut rng);
                    feed(&mut p, &frame, now, 120, 4_500, &mut step, &mut complete)
                }
                9 => {
                    let us: [u16; 16] = std::array::from_fn(|_| rng.range(988, 2012) as u16);
                    let frame = crsf_rc_frame(&us);
                    feed(&mut p, &frame, now, 24, 4_000, &mut step, &mut complete)
                }
                12 => {
                    let frame = fport_frame(&mut rng);
                    feed(&mut p, &frame, now, 60, 4_000, &mut step, &mut complete)
                }
                13 => {
                    // Einheitenkennung 1 (siehe `make`), eigene ID 0x31.
                    let channels: Vec<(u8, u16)> =
                        (0..4u8).map(|i| (i, rng.next() as u16)).collect();
                    let frame = srxl2_channel_frame(0x31, 50, &channels);
                    feed_srxl2(&mut p, &frame, now, &mut step, &mut complete)
                }
                14 => {
                    let primary: [u16; 4] = std::array::from_fn(|_| rng.range(0, 4095) as u16);
                    let aux: [u8; 4] = std::array::from_fn(|_| rng.byte());
                    let frame = ghst_channel_frame(0x30, &primary, &aux);
                    feed(&mut p, &frame, now, 24, 4_000, &mut step, &mut complete)
                }
                _ => unreachable!("Provider {provider} nicht in der Tabelle"),
            };
        }
        assert_eq!(
            complete, 50,
            "Provider {provider}: zu wenige vollständige Rahmen"
        );

        // Beliebige Bytes: kein Absturz (REQ-RX-001). Nur Rust, die
        // Protokoll-Tests vergleichen Müll bereits gegen C.
        for i in 0..64 {
            let t = now + 120 * i as u32;
            p.rust.byte(t, rng.byte());
            p.rust.status(t, &mut p.link);
        }
    }
}

/// Unbekannte Provider (0, 8 Jeti, 11 eigene, 16 MAVLink, andere):
/// `None` wie der `default`-Zweig von `serialRxInit` — kein UART,
/// 0 Kanäle, Status 0, Rohwert `PPM_RCVR_TIMEOUT`.
#[test]
fn unknown_provider() {
    for &provider in &[0u8, 8, 11, 16, 17, 255] {
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_provider = provider;
        // CReceiver::new verlangt einen offenen UART; hier bleibt er zu.
        let fc = Fc::new();
        fc.boot(&cfg);
        let c = CReceiver { fc };
        let features = c.fc.read::<u32>("featureConfig_System");
        let mut rust = Receiver::new(cfg.get::<RxConfig>(), features, 0);
        assert!(matches!(rust, Receiver::None), "Provider {provider}");
        assert_eq!(
            Receiver::settings(cfg.get::<RxConfig>()),
            None,
            "Provider {provider}: Einstellung"
        );
        assert_eq!(rust.channel_count(), 0, "Provider {provider}: Kanäle");
        assert_eq!(c.channel_count(), 0, "Provider {provider}: C-Kanäle");
        assert_eq!(c.fc.uart_settings(0), None, "Provider {provider}: UART");
        let mut link = LinkReport::default();
        assert_eq!(rust.status(10_000, &mut link), status::PENDING);
        assert_eq!(c.status(), status::PENDING, "Provider {provider}: C-Status");
        for ch in [0usize, 5, 17, 100] {
            assert_eq!(
                rust.raw(ch).to_bits(),
                0.0f32.to_bits(),
                "Provider {provider} Kanal {ch}"
            );
            assert_eq!(
                c.raw(ch as u8).to_bits(),
                0.0f32.to_bits(),
                "Provider {provider}: C-Kanal {ch}"
            );
        }
        assert_eq!(rust.frame_time_us(), 0);
        assert_eq!(c.frame_time(), 0, "Provider {provider}: C-Rahmenzeit");
        // Bytes und Leerlauf ändern nichts.
        rust.byte(10_000, 0xA8);
        rust.idle(10_000);
        assert_eq!(rust.status(10_000, &mut link), status::PENDING);
        assert_eq!(c.status(), status::PENDING);
        let mut out = [0u8; 80];
        assert_eq!(rust.process(10_000, &mut link, &mut out), 0);
        // C: `serialRxInit` blieb im `default`-Zweig, es gilt
        // `nullProcessFrame` (`rx.c:190`) — es wird nichts gesendet.
        c.fc.set_time(10_000);
        c.process();
        assert!(
            c.fc.serial_tx(0).is_empty(),
            "Provider {provider}: C sendete bei process"
        );
    }
}

/// Feature-Auswahl wie `rxInit`: RX_SERIAL vor RX_MSP, sonst None;
/// `rx_uart == -1` ergibt None.
#[test]
fn feature_selection() {
    let cfg = test_config();
    let rx = cfg.get::<RxConfig>();

    // RX_SERIAL vor RX_MSP (Reihenfolge wie `rxInit`).
    let both = feature::RX_SERIAL | feature::RX_MSP;
    assert!(matches!(Receiver::new(rx, both, 0), Receiver::Crsf(_)));
    // Nur MSP.
    assert!(matches!(
        Receiver::new(rx, feature::RX_MSP, 0),
        Receiver::Msp(_)
    ));
    // Kein RX-Feature.
    assert!(matches!(Receiver::new(rx, 0, 0), Receiver::None));
    assert!(matches!(
        Receiver::new(rx, feature::MOTOR_STOP, 0),
        Receiver::None
    ));
    // Kein UART: None, auch bei bekanntem Provider.
    let mut cfg_none = test_config();
    cfg_none.get_mut::<RxConfig>().rx_uart = -1;
    let rx_none = cfg_none.get::<RxConfig>();
    assert!(matches!(
        Receiver::new(rx_none, feature::RX_SERIAL, 0),
        Receiver::None
    ));
    assert_eq!(Receiver::settings(rx_none), None);
    // None-Verhalten: Status 0, Rohwert 0.0, 0 Kanäle.
    let mut none = Receiver::new(rx_none, feature::RX_SERIAL, 0);
    let mut link = LinkReport::default();
    assert_eq!(none.status(1_000, &mut link), status::PENDING);
    assert_eq!(none.raw(0).to_bits(), 0.0f32.to_bits());
    assert_eq!(none.channel_count(), 0);
    assert_eq!(none.frame_time_us(), 0);
    none.byte(1_000, 0xFF);
    none.idle(1_000);
    let mut out = [0u8; 80];
    assert_eq!(none.process(1_000, &mut link, &mut out), 0);
    assert_eq!(none.status(1_000, &mut link), status::PENDING);
}

/// MSP-Empfänger gegen C: Kanalwerte über `rxMspFrameReceive`, Status
/// einmal `COMPLETE` je Rahmen, fehlende Kanäle auf 0.
#[test]
fn msp_receiver() {
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures = feature::RX_MSP;
    let fc = Fc::new();
    fc.boot(&cfg);
    let c = CReceiver { fc };
    let features = c.fc.read::<u32>("featureConfig_System");
    assert_eq!(features & feature::RX_MSP, feature::RX_MSP, "C: RX_MSP an");
    assert_eq!(features & feature::RX_SERIAL, 0, "C: RX_SERIAL aus");

    let mut rust = Receiver::new(cfg.get::<RxConfig>(), features, 0);
    assert!(matches!(rust, Receiver::Msp(_)));
    assert_eq!(rust.channel_count(), 18);
    assert_eq!(c.channel_count(), 18, "C: Kanalzahl");
    let mut link = LinkReport::default();

    // Anfangszustand: nichts empfangen.
    assert_eq!(rust.status(10_000, &mut link), status::PENDING);
    c.fc.set_time(10_000);
    assert_eq!(c.status(), status::PENDING);
    for ch in 0..18usize {
        assert_eq!(rust.raw(ch).to_bits(), 0.0f32.to_bits(), "Startkanal {ch}");
        assert_eq!(
            c.raw(ch as u8).to_bits(),
            0.0f32.to_bits(),
            "C-Startkanal {ch}"
        );
    }
    assert_eq!(rust.frame_time_us(), 0);
    assert_eq!(c.frame_time(), 0);

    // Kanalgrenze: 0..17 sind gültig, ab 18 liefert der Vertrag 0.0.
    // C liest `mspFrame` dort ohne Grenze (undefiniert), deshalb kein
    // C-Vergleich — wie in den Protokoll-Tests der anderen Decoder.
    for ch in [18usize, 19, 100, usize::MAX] {
        assert_eq!(
            rust.raw(ch).to_bits(),
            0.0f32.to_bits(),
            "Startkanal außerhalb {ch}"
        );
    }

    // Drei Rahmen mit 8, 18 und 3 Kanälen.
    for (frame_no, channels) in [
        vec![1000u16, 1500, 2000, 1200, 1800, 1100, 1900, 1400],
        (0..18).map(|i| 900 + 50 * i as u16).collect::<Vec<u16>>(),
        vec![2000u16, 1000, 1500],
    ]
    .into_iter()
    .enumerate()
    {
        let now = 20_000 + 10_000 * frame_no as u32;
        // Rust: Rahmen über die MSP-Schnittstelle.
        match &mut rust {
            Receiver::Msp(m) => m.frame(&channels),
            _ => panic!("kein MSP-Empfänger"),
        }
        // C: `rxMspFrameReceive` wie aus `MSP_SET_RAW_RC`.
        c.fc.set_time(u64::from(now));
        unsafe {
            c.fc.func::<extern "C" fn(*const u16, i32)>("rxMspFrameReceive")(
                channels.as_ptr(),
                channels.len() as i32,
            )
        };
        // Status: einmal COMPLETE, Rahmenzeit = jetzt.
        assert_eq!(
            rust.status(now, &mut link),
            status::COMPLETE,
            "Rahmen {frame_no}: Status"
        );
        c.fc.set_time(u64::from(now));
        assert_eq!(c.status(), status::COMPLETE, "Rahmen {frame_no}: C-Status");
        assert_eq!(rust.frame_time_us(), now, "Rahmen {frame_no}: Rahmenzeit");
        assert_eq!(c.frame_time(), now, "Rahmen {frame_no}: C-Rahmenzeit");
        // Kanäle: Werte übernommen, fehlende auf 0.
        for ch in 0..18usize {
            let expected = channels.get(ch).copied().unwrap_or(0);
            assert_eq!(
                rust.raw(ch).to_bits(),
                (expected as f32).to_bits(),
                "Rahmen {frame_no} Kanal {ch}"
            );
            assert_eq!(
                c.raw(ch as u8).to_bits(),
                (expected as f32).to_bits(),
                "Rahmen {frame_no}: C-Kanal {ch}"
            );
        }
        // Zweiter Status ohne neuen Rahmen: PENDING.
        for ch in [18usize, 19, 100, usize::MAX] {
            assert_eq!(
                rust.raw(ch).to_bits(),
                0.0f32.to_bits(),
                "Rahmen {frame_no} Kanal außerhalb {ch}"
            );
        }
        let later = now + 5_000;
        assert_eq!(rust.status(later, &mut link), status::PENDING);
        c.fc.set_time(u64::from(later));
        assert_eq!(c.status(), status::PENDING, "Rahmen {frame_no}: C-PENDING");
        assert_eq!(rust.frame_time_us(), now, "Rahmenzeit bleibt");
    }

    // Mehr als 18 Kanäle: Werte darüber hinaus ignorieren (Rust-only;
    // der C-Handler begrenzt auf 18, ein längerer Rahmen wäre dort ein
    // Pufferüberlauf).
    let wide: Vec<u16> = (0..24).map(|i| 1000 + i as u16).collect();
    match &mut rust {
        Receiver::Msp(m) => m.frame(&wide),
        _ => panic!("kein MSP-Empfänger"),
    }
    let now = 100_000;
    assert_eq!(rust.status(now, &mut link), status::COMPLETE);
    for ch in 0..18usize {
        assert_eq!(
            rust.raw(ch).to_bits(),
            ((1000 + ch as u16) as f32).to_bits(),
            "weiter Rahmen Kanal {ch}"
        );
    }
    for ch in [18usize, 19, 100, usize::MAX] {
        assert_eq!(
            rust.raw(ch).to_bits(),
            0.0f32.to_bits(),
            "weiter Rahmen Kanal außerhalb {ch}"
        );
    }

    // Bytes auf der seriellen Schnittstelle ändern beim MSP-Empfänger
    // nichts (C: kein Port offen).
    rust.byte(now, 0xA8);
    assert_eq!(rust.status(now + 1_000, &mut link), status::PENDING);
}

/// `process` leitet nur an SRXL2 und GHST weiter (Vertrag der Aufgabe; C:
/// `nullProcessFrame` `rx.c:190` für alle anderen Provider). Für jeden
/// Provider im frischen Zustand und nach einem gültigen Rahmen: Rust gibt 0
/// zurück und verändert weder `out` noch den LinkReport, C sendet nichts
/// auf dem UART. SRXL2 (13) und GHST (14) verarbeiten in `process` echte
/// Daten und sind in `frames_match_c` gegen C geprüft.
#[test]
fn process_forwarding() {
    /// Provider, deren `process` auch nach einem Rahmen ein No-op bleibt
    /// (alle außer SRXL2 und GHST).
    const NO_OP: &[u8] = &[1, 2, 3, 4, 5, 6, 7, 9, 10, 12, 15];

    for &provider in PROVIDERS {
        let (mut p, base) = make(provider, |cfg| {
            if provider == 13 {
                cfg.get_mut::<RxConfig>().srxl2_unit_id = 1;
                cfg.get_mut::<RxConfig>().srxl2_baud_fast = 1;
            }
        });
        // Der Test prüft den Zweig des gewählten Providers; ein falscher
        // Empfängertyp würde die Prüfung wirkungslos machen.
        let variant_ok = match provider {
            1 | 10 | 15 => matches!(&p.rust, Receiver::Spektrum(_)),
            2 => matches!(&p.rust, Receiver::Sbus(_)),
            3 => matches!(&p.rust, Receiver::Sumd(_)),
            4 => matches!(&p.rust, Receiver::Sumh(_)),
            5 | 6 => matches!(&p.rust, Receiver::Xbus(_)),
            7 => matches!(&p.rust, Receiver::Ibus(_)),
            9 => matches!(&p.rust, Receiver::Crsf(_)),
            12 => matches!(&p.rust, Receiver::Fport(_)),
            13 => matches!(&p.rust, Receiver::Srxl2(_)),
            14 => matches!(&p.rust, Receiver::Ghst(_)),
            _ => unreachable!("Provider {provider} nicht in der Tabelle"),
        };
        assert!(variant_ok, "Provider {provider}: falscher Empfängertyp");

        // Frischer Zustand: auf beiden Seiten gibt es nichts zu verarbeiten.
        let mut out = [0xA5u8; 80];
        let mut link = LinkReport::default();
        let n = p.rust.process(base, &mut link, &mut out);
        p.c.fc.set_time(u64::from(base));
        p.c.process();
        let sent = p.c.fc.serial_tx(0);
        assert_eq!(n, 0, "Provider {provider}: Rückgabe frisch");
        assert_eq!(out, [0xA5u8; 80], "Provider {provider}: out frisch");
        assert_eq!(
            link,
            LinkReport::default(),
            "Provider {provider}: Link frisch"
        );
        assert!(
            sent.is_empty(),
            "Provider {provider}: C sendete {sent:?} frisch"
        );

        if !NO_OP.contains(&provider) {
            continue;
        }

        // Nach einem gültigen Rahmen bleibt `process` für diese Provider
        // ein No-op (C: `nullProcessFrame`; FPORT: keine Telemetrie
        // anstehend, `clearToSend` ist false).
        let mut rng = Rng(0x5EED_0000_0000_0000u64 ^ u64::from(provider));
        let frame = valid_frame(provider, &mut rng);
        let step_us = match provider {
            9 => 24,
            12 => 60,
            _ => 120,
        };
        let mut step = 0usize;
        let mut complete = 0usize;
        let next = feed(
            &mut p,
            &frame,
            base,
            step_us,
            4_000,
            &mut step,
            &mut complete,
        );
        assert_eq!(complete, 1, "Provider {provider}: Rahmen nicht vollständig");
        let mut out = [0xA5u8; 80];
        let mut link = LinkReport::default();
        let n = p.rust.process(next, &mut link, &mut out);
        p.c.fc.set_time(u64::from(next));
        p.c.process();
        let sent = p.c.fc.serial_tx(0);
        assert_eq!(n, 0, "Provider {provider}: Rückgabe nach Rahmen");
        assert_eq!(out, [0xA5u8; 80], "Provider {provider}: out nach Rahmen");
        assert_eq!(
            link,
            LinkReport::default(),
            "Provider {provider}: Link nach Rahmen"
        );
        assert!(
            sent.is_empty(),
            "Provider {provider}: C sendete {sent:?} nach Rahmen"
        );
    }

    // MSP-Empfänger: `process` ist No-op, auch nach einem Rahmen (C:
    // `rxMspInit` setzt keinen Prozess-Funktionszeiger, es bleibt
    // `nullProcessFrame`).
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures = feature::RX_MSP;
    let fc = Fc::new();
    fc.boot(&cfg);
    let c = CReceiver { fc };
    let features = c.fc.read::<u32>("featureConfig_System");
    let mut rust = Receiver::new(cfg.get::<RxConfig>(), features, 0);
    assert!(
        matches!(rust, Receiver::Msp(_)),
        "MSP: falscher Empfängertyp"
    );
    let mut link = LinkReport::default();
    let mut out = [0xA5u8; 80];
    assert_eq!(rust.process(10_000, &mut link, &mut out), 0, "MSP frisch");
    assert_eq!(out, [0xA5u8; 80], "MSP: out frisch");
    c.fc.set_time(10_000);
    c.process();
    assert!(c.fc.serial_tx(0).is_empty(), "MSP: C sendete frisch");
    match &mut rust {
        Receiver::Msp(m) => m.frame(&[1000, 1500, 2000]),
        _ => panic!("kein MSP-Empfänger"),
    }
    assert_eq!(rust.status(20_000, &mut link), status::COMPLETE);
    let mut out = [0xA5u8; 80];
    assert_eq!(
        rust.process(20_000, &mut link, &mut out),
        0,
        "MSP nach Rahmen"
    );
    assert_eq!(out, [0xA5u8; 80], "MSP: out nach Rahmen");
    assert_eq!(link, LinkReport::default(), "MSP: Link nach Rahmen");
    c.fc.set_time(20_000);
    c.process();
    assert!(c.fc.serial_tx(0).is_empty(), "MSP: C sendete nach Rahmen");

    // Kein Empfänger: `process` ohne Wirkung.
    let mut none = Receiver::new(cfg.get::<RxConfig>(), 0, 0);
    assert!(matches!(none, Receiver::None), "None: falscher Typ");
    let mut out = [0xA5u8; 80];
    let mut link = LinkReport::default();
    assert_eq!(none.process(10_000, &mut link, &mut out), 0, "None");
    assert_eq!(out, [0xA5u8; 80], "None: out");
    assert_eq!(link, LinkReport::default(), "None: Link");
}
