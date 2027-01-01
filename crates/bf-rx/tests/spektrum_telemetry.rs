// SPDX-License-Identifier: GPL-3.0-or-later
// Aufgabe T-1623: Spektrum- und SRXL2-Empfänger: Telemetrie senden,
// Videosteuerung melden. REQ-RX-020: Zustand, Kanäle, gesendete Bytes
// und Steuerworte gegen das C-Original im Build mit Telemetrie und
// Videosteuerung (`Fc::full`, Feature TELEMETRY eingeschaltet).

use bf_common::crc::crc16_ccitt_update;
use bf_config::gen_pg::{FeatureConfig, RxConfig};
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_rx::frame::{status, LinkReport};
use bf_rx::spektrum::Spektrum;
use bf_rx::srxl2::Srxl2;
use std::ffi::c_void;

/// C: `SERIALRX_SPEKTRUM2048`.
const P2048: u8 = 1;
/// C: `SERIALRX_SRXL`.
const PSRXL: u8 = 10;
/// C: `SERIALRX_SRXL2`.
const PSRXL2: u8 = 13;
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
/// C: `FEATURE_TELEMETRY` (`config/feature.h:58`).
const FEATURE_TELEMETRY: u32 = 1 << 10;
/// C: `SPEK_FRAME_SIZE`.
const FRAME_SIZE: usize = 16;
/// C: `SRXL_FRAME_SIZE_MAX` (`SPEK_FRAME_SIZE + SRXL_FRAME_OVERHEAD`).
const TELEMETRY_MAX: usize = 21;
/// C: `SRXL2_MAX_PACKET_LENGTH`.
const MAX_PACKET: usize = 80;
/// Eigene Kennung des Flugcontrollers bei `srxl2_unit_id = 0`
/// (`FlightController << 4 | unitId`).
const OWN_ID: u8 = 0x30;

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
    fn chance(&mut self, percent: u32) -> bool {
        self.range(0, 99) < percent
    }
}

/// Decoder und C-Gegenstück mit Rückkanal: Provider SRXL, Telemetrie-Feature
/// an, eigener Port — `spektrumInit` setzt so `srxlEnabled`.
fn make_srxl(rssi_channel: u8) -> (Spektrum, CReceiver, LinkReport) {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().rssi_channel = rssi_channel;
    let mut rx = Spektrum::new(cfg.get::<RxConfig>(), PSRXL);
    rx.enable_telemetry();
    let c = CReceiver::full(PSRXL, |cfg| {
        cfg.get_mut::<RxConfig>().rssi_channel = rssi_channel;
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_TELEMETRY;
    });
    assert!(
        c.fc.read::<bool>("srxlEnabled"),
        "C: srxlEnabled nicht gesetzt"
    );
    (rx, c, LinkReport::default())
}

/// Paar aus Rust-Decoder und C-Empfänger für die SRXL-Prüfungen.
struct SpekPair {
    rust: Spektrum,
    c: CReceiver,
    link: LinkReport,
    now: u32,
    /// Zahl der gemeldeten Steuerworte (in `step` gezählt).
    words: usize,
}

impl SpekPair {
    /// Ein Schritt zur Zeit `now`: erst das C-Steuerwort nullen, dann
    /// optional ein Byte und auf beiden Seiten `status`; danach Steuerwort,
    /// Telemetriepuffer und — bei PROCESSING_REQUIRED — die gesendeten
    /// Bytes vergleichen. Liefert den Rust-Status.
    fn step(&mut self, byte: Option<u8>, what: &str) -> u8 {
        self.c
            .fc
            .write("spektrum_vtx_control.c:vtxControl_ipc", 0u32);
        match byte {
            Some(b) => {
                self.rust.byte(self.now, b);
                self.c.byte(u64::from(self.now), b);
            }
            None => self.c.fc.set_time(u64::from(self.now)),
        }
        let rust_status = self.rust.status(self.now, &mut self.link);
        let c_status = self.c.status();
        assert_eq!(rust_status, c_status, "Status {what} bei {}", self.now);
        let rust_word = self.rust.take_vtx_control();
        let c_word: u32 = self.c.fc.read("spektrum_vtx_control.c:vtxControl_ipc");
        assert_eq!(
            rust_word,
            (c_word != 0).then_some(c_word),
            "Steuerwort {what} bei {}",
            self.now
        );
        if rust_word.is_some() {
            self.words += 1;
        }
        // SAFETY: Signatur aus rx/spektrum.c:325.
        let c_empty = unsafe {
            self.c
                .fc
                .func::<extern "C" fn() -> bool>("srxlTelemetryBufferEmpty")()
        };
        assert_eq!(
            self.rust.telemetry_empty(),
            c_empty,
            "Telemetriepuffer {what} bei {}",
            self.now
        );
        if rust_status & status::PROCESSING_REQUIRED != 0 {
            self.compare_send(what);
        }
        rust_status
    }

    /// Nach PROCESSING_REQUIRED: `process` auf beiden Seiten, gesendete
    /// Bytes vergleichen.
    fn compare_send(&mut self, what: &str) {
        let mut out = [0u8; TELEMETRY_MAX];
        let n = self.rust.process(&mut out);
        assert!(self.c.process(), "C process {what} bei {}", self.now);
        let sent = self.c.fc.serial_tx(0);
        assert_eq!(n, sent.len(), "Sendelänge {what} bei {}", self.now);
        assert_eq!(&out[..n], &sent[..], "Sendebytes {what} bei {}", self.now);
    }

    /// Alle Kanäle (als Bits) und die Rahmenzeit vergleichen.
    fn compare_channels(&self, what: &str) {
        for ch in 0..Spektrum::CHANNELS {
            assert_eq!(
                self.rust.raw(ch).to_bits(),
                self.c.raw(ch as u8).to_bits(),
                "Kanal {ch} {what} bei {}",
                self.now
            );
        }
        assert_eq!(
            self.rust.raw(100).to_bits(),
            self.c.raw(100).to_bits(),
            "Kanal ausserhalb {what}"
        );
        assert_eq!(
            self.rust.frame_time_us(),
            self.c.frame_time(),
            "Rahmenzeit {what} bei {}",
            self.now
        );
    }

    /// Telemetrierahmen auf beiden Seiten bereitlegen. Länger als 21 Byte
    /// kürzen beide auf 21 (C: `MIN` in `srxlRxWriteTelemetryData`).
    fn write_telemetry(&mut self, data: &[u8]) {
        self.rust.write_telemetry(data);
        // SAFETY: Signatur aus rx/spektrum.c:334; C liest höchstens
        // min(len, 21) Byte aus dem Slice.
        unsafe {
            self.c
                .fc
                .func::<extern "C" fn(*const u8, i32)>("srxlRxWriteTelemetryData")(
                data.as_ptr(),
                data.len() as i32,
            )
        };
    }
}

/// 5000 Rahmen mit zufälligen Kanälen gegen C: dazwischen `status` alle
/// 0,3 bis 3 ms, Telemetrie zufällig bereit, erstes Kanalbyte mit und ohne
/// 0x80, jeder fünfte Rahmen mit Steuerwort. Zustand, Kanäle, gesendete
/// Bytes und Steuerwort müssen gleich sein.
#[test]
fn srxl_telemetry_and_vtx_control_match_c() {
    let (rust, c, link) = make_srxl(3); // RSSI-Kanal Index 2
    let mut p = SpekPair {
        rust,
        c,
        link,
        now: 1_000_000,
        words: 0,
    };
    let mut rng = Rng(0x1623_5EED_0001_0001);
    let (mut pr_count, mut sent_count) = (0usize, 0usize);
    for i in 0..5000u32 {
        // Telemetrie zufällig schon vor dem Rahmen bereitlegen.
        if rng.chance(30) {
            let mut data = [0u8; 32];
            for b in data.iter_mut() {
                *b = rng.byte();
            }
            let len = rng.range(0, 25) as usize;
            p.write_telemetry(&data[..len]);
        }

        // Rahmen mit zufälligen Kanälen (0..15) und Werten.
        let mut frame = [0u8; FRAME_SIZE];
        frame[0] = rng.byte(); // dBm der echten RSSI
        frame[1] = DSMX_22;
        for slot in 0..7usize {
            let b = 3 + 2 * slot;
            let ch = rng.range(0, 15);
            let value = rng.range(0, 2047);
            frame[b - 1] = ((ch << 3) | ((value >> 8) & 0x07)) as u8;
            frame[b] = (value & 0xFF) as u8;
        }
        // Jeder fünfte Rahmen trägt ein Steuerwort: 0xE im oberen
        // Halbbyte von Byte 12 und 14.
        if i % 5 == 0 {
            frame[12] = 0xE0 | (frame[12] & 0x0F);
            frame[14] = 0xE0 | (frame[14] & 0x0F);
        }
        // Erstes Kanalbyte mit und ohne 0x80 (steuert VTX-Erkennung und
        // Telemetrie-Anfrage, nicht die Kanaldaten).
        if rng.chance(50) {
            frame[2] |= 0x80;
        }

        // Rahmen senden; vor dem ersten Byte Pause über 5000 µs, damit
        // beide Decoder bei Position 0 beginnen.
        for (j, b) in frame.iter().enumerate() {
            p.now = p.now.wrapping_add(if j == 0 { 7000 } else { 120 });
            let s = p.step(Some(*b), "Rahmenbyte");
            p.compare_channels("Rahmenbyte");
            if j == FRAME_SIZE - 1 {
                assert_eq!(
                    s & status::COMPLETE,
                    status::COMPLETE,
                    "Rahmen {i} nicht fertig"
                );
            }
            if s & status::PROCESSING_REQUIRED != 0 {
                pr_count += 1;
                sent_count += 1;
            }
        }

        // Telemetrie zufällig nach dem Rahmen bereitlegen.
        if rng.chance(30) {
            let mut data = [0u8; 32];
            for b in data.iter_mut() {
                *b = rng.byte();
            }
            let len = rng.range(0, 25) as usize;
            p.write_telemetry(&data[..len]);
        }

        // Dazwischen status alle 0,3 bis 3 ms; ab 1000 µs seit der
        // Anfrage und bereit liegender Telemetrie muss PROCESSING_REQUIRED
        // kommen und process die Bytes senden.
        for _ in 0..rng.range(1, 3) {
            p.now = p.now.wrapping_add(rng.range(300, 3000));
            let s = p.step(None, "Zwischenstatus");
            if s & status::PROCESSING_REQUIRED != 0 {
                pr_count += 1;
                sent_count += 1;
            }
        }
    }
    assert!(pr_count > 0, "nie PROCESSING_REQUIRED");
    assert!(sent_count > 0, "nie gesendet");
    assert!(p.words > 0, "nie ein Steuerwort gemeldet");
}

/// RSSI-Kanal gesetzt (Index 2) und Byte 0 als dBm von -128 bis 0: der
/// echte RSSI-Zweig mit Fade-Zählung, Behalten des letzten guten Werts
/// und Linkverlust; Kanalwerte gegen C.
#[test]
fn srxl_rssi_dbm_sweep_matches_c() {
    let (rust, c, link) = make_srxl(3);
    let mut p = SpekPair {
        rust,
        c,
        link,
        now: 1_000_000,
        words: 0,
    };
    let mut distinct = std::collections::BTreeSet::new();
    let mut writes = 0usize;
    for dbm in -128i32..=0 {
        let mut frame = [0u8; FRAME_SIZE];
        frame[0] = dbm as i8 as u8;
        frame[1] = DSMX_22;
        // Slots schreiben die Kanäle 0,1,3,4,5,6,7 (nicht den
        // RSSI-Kanal 2) mit festen kleinen Werten.
        for (slot, ch) in [0u8, 1, 3, 4, 5, 6, 7].iter().enumerate() {
            let b = 3 + 2 * slot;
            let value = 100u32 + slot as u32;
            frame[b - 1] = ((u32::from(*ch) << 3) | ((value >> 8) & 0x07)) as u8;
            frame[b] = (value & 0xFF) as u8;
        }
        for (j, b) in frame.iter().enumerate() {
            p.now = p.now.wrapping_add(if j == 0 { 7000 } else { 120 });
            p.step(Some(*b), "RSSI-Rahmen");
        }
        p.compare_channels("RSSI-Rahmen");
        distinct.insert(p.rust.raw(2).to_bits());
        if p.rust.raw(2).to_bits() != 988.0f32.to_bits() {
            writes += 1;
        }
    }
    assert!(writes > 0, "RSSI nie in den Kanal geschrieben");
    assert!(distinct.len() > 8, "zu wenige verschiedene RSSI-Werte");
}

/// `settings_with_telemetry` gegen die von C geöffnete Schnittstelle,
/// dazu die Gegenproben ohne Feature und mit Provider 2048.
#[test]
fn settings_with_telemetry_matches_c() {
    let cfg = test_config();
    // Mit Rückkanal: MODE_RXTX und SERIAL_BIDIR.
    let c = CReceiver::full(PSRXL, |cfg| {
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_TELEMETRY;
    });
    assert!(c.fc.read::<bool>("srxlEnabled"), "C: srxlEnabled");
    let s = Spektrum::settings_with_telemetry(cfg.get::<RxConfig>());
    let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(s.baud, baud);
    assert_eq!(s.baud, 115_200);
    assert_eq!(s.tx, mode & 2 != 0);
    assert!(s.tx, "MODE_RXTX");
    assert_eq!(s.two_stop_bits, options & 2 != 0);
    assert_eq!(s.even_parity, options & 4 != 0);
    assert_eq!(s.inverted, options & 1 != 0);
    assert_eq!(s.half_duplex, options & 8 != 0);
    assert!(s.half_duplex, "SERIAL_BIDIR");
    assert_eq!(s.push_pull, options & 16 != 0);
    assert!(!s.push_pull);

    // Invertiert wie in C.
    let mut cfg_inv = test_config();
    cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
    let c_inv = CReceiver::full(PSRXL, |cfg| {
        cfg.get_mut::<RxConfig>().serialrx_inverted = 1;
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_TELEMETRY;
    });
    let s_inv = Spektrum::settings_with_telemetry(cfg_inv.get::<RxConfig>());
    let (_, _, options_inv) = c_inv.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(s_inv.inverted, options_inv & 1 != 0);
    assert!(s_inv.inverted);

    // Ohne Telemetrie-Feature bleibt C bei MODE_RX (Gegenprobe zu `settings`).
    let c_plain = CReceiver::full(PSRXL, |_| {});
    assert!(
        !c_plain.fc.read::<bool>("srxlEnabled"),
        "C: srxlEnabled ohne Feature"
    );
    let s_plain = Spektrum::settings(cfg.get::<RxConfig>());
    let (_, mode_plain, options_plain) = c_plain.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(s_plain.tx, mode_plain & 2 != 0);
    assert!(!s_plain.tx);
    assert_eq!(s_plain.half_duplex, options_plain & 8 != 0);

    // Nur SERIALRX_SRXL schaltet den Rückkanal ein: 2048 bleibt bei MODE_RX.
    let c_2048 = CReceiver::full(P2048, |cfg| {
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_TELEMETRY;
    });
    assert!(
        !c_2048.fc.read::<bool>("srxlEnabled"),
        "C: srxlEnabled bei Provider 2048"
    );
    let (_, mode_2048, _) = c_2048.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(mode_2048 & 2, 0, "Provider 2048 ohne Rückkanal");
}

/// Rahmen mit Prüfsumme hintendran (C: crc16_ccitt über alles davor).
fn with_crc(payload: &[u8]) -> Vec<u8> {
    let crc = crc16_ccitt_update(0, payload);
    let mut out = payload.to_vec();
    out.push((crc >> 8) as u8);
    out.push((crc & 0xFF) as u8);
    out
}

/// C: `Srxl2HandshakeFrame`.
fn handshake_frame(source: u8, destination: u8, baud_supported: u8) -> Vec<u8> {
    with_crc(&[
        0xA6,
        0x21,
        14,
        source,
        destination,
        10,
        baud_supported,
        0,
        0,
        0,
        0,
        0,
    ])
}

/// C: `Srxl2ChannelDataHeader` im Steuerrahmen; `reply_id` ist die
/// Antwortkennung (gleich der eigenen: Telemetrie-Anfrage).
fn channel_frame(reply_id: u8, rssi: i8, channels: &[(u8, u16)]) -> Vec<u8> {
    let mut mask: u32 = 0;
    for &(idx, _) in channels {
        mask |= 1 << idx;
    }
    let len = (14 + 2 * channels.len()) as u8;
    let mut payload = vec![0xA6, 0xCD, len, 0x00, reply_id, rssi as u8, 0, 0];
    payload.extend_from_slice(&mask.to_le_bytes());
    for &(_, value) in channels {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    with_crc(&payload)
}

/// C: Failsafe-Steuerrahmen.
fn failsafe_frame(reply_id: u8) -> Vec<u8> {
    with_crc(&[0xA6, 0xCD, 7, 0x01, reply_id])
}

/// C: `Srxl2VtxData` im Steuerrahmen (Befehl `VTXData`): Band, Kanal,
/// Pit, Leistung, Leistung in mW (2 Byte), Region ab Byte 5.
fn vtx_frame(reply_id: u8, fields: [u8; 7]) -> Vec<u8> {
    let mut payload = vec![0xA6, 0xCD, 14, 0x02, reply_id];
    payload.extend_from_slice(&fields);
    with_crc(&payload)
}

/// Paar aus Rust-Decoder und C-Empfänger für die SRXL2-Prüfungen.
struct Srxl2Pair {
    rust: Srxl2,
    c: CReceiver,
    link: LinkReport,
    now: u32,
}

/// Wie `make` in `tests/srxl2.rs`, aber im vollen Build.
fn make_srxl2(unit_id: u8, baud_fast: u8) -> Srxl2Pair {
    let c = CReceiver::full(PSRXL2, |cfg| {
        cfg.get_mut::<RxConfig>().srxl2_unit_id = unit_id;
        cfg.get_mut::<RxConfig>().srxl2_baud_fast = baud_fast;
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_TELEMETRY;
    });
    // `srxl2RxInit` setzt `timeoutTimestamp = micros() + 50000` beim Boot;
    // die Rust-Instanz mit derselben Basiszeit erzeugen.
    let timeout: u32 = c.fc.read("srxl2.c:timeoutTimestamp");
    let base = timeout.wrapping_sub(50_000);
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().srxl2_unit_id = unit_id;
    cfg.get_mut::<RxConfig>().srxl2_baud_fast = baud_fast;
    Srxl2Pair {
        rust: Srxl2::new(cfg.get::<RxConfig>(), base),
        c,
        link: LinkReport::default(),
        now: base,
    }
}

/// Status, alle Kanäle und Rahmenzeit auf beiden Seiten vergleichen.
fn check_status(p: &mut Srxl2Pair, frame: u32, step: u32) -> u8 {
    let r = p.rust.status(p.now, &mut p.link);
    let cst = p.c.status();
    assert_eq!(r, cst, "Status Rahmen {frame} Schritt {step} bei {}", p.now);
    for ch in 0..Srxl2::CHANNELS {
        assert_eq!(
            p.rust.raw(ch).to_bits(),
            p.c.raw(ch as u8).to_bits(),
            "Kanal {ch} Rahmen {frame} Schritt {step}"
        );
    }
    assert_eq!(
        p.rust.frame_time_us(),
        p.c.frame_time(),
        "Rahmenzeit Rahmen {frame} Schritt {step}"
    );
    r
}

fn feed_byte(p: &mut Srxl2Pair, now: u32, b: u8, frame: u32, step: u32) {
    p.now = now;
    p.rust.byte(now, b);
    p.c.byte(u64::from(now), b);
    check_status(p, frame, step);
}

fn idle_status(p: &mut Srxl2Pair, now: u32, frame: u32, step: u32) -> u8 {
    p.now = now;
    p.rust.idle(now);
    p.c.fc.set_time(u64::from(now));
    p.c.fc.call("srxl2Idle");
    check_status(p, frame, step)
}

fn feed_bytes(p: &mut Srxl2Pair, bytes: &[u8], frame: u32, step: u32) -> u8 {
    let mut last = p.now;
    for (i, b) in bytes.iter().enumerate() {
        last = p.now + (i as u32) * 100 + 100;
        feed_byte(p, last, *b, frame, step);
    }
    idle_status(p, last + 2_000, frame, step)
}

/// Handschlag wie in `tests/srxl2.rs`, dann 2000 Steuerrahmen mit und
/// ohne Anfrage an 0x30, dazwischen Telemetrie über den Rahmenkopf von
/// `srxl2InitializeFrame`; gesendete Bytes, `telemetryRequested` und
/// Steuerworte gegen C.
#[test]
fn srxl2_telemetry_and_vtx_control_match_c() {
    let mut p = make_srxl2(0, 1);
    let mut rng = Rng(0x1623_5EED_0002_0002);

    // Handschlag an die Rundruf-Kennung: Bus-Master 0x31, Zustand Running,
    // Baudrate hoch (wie `handshake_broadcast_baud_supported_0_and_1`).
    let st = feed_bytes(&mut p, &handshake_frame(0x31, 0xFF, 1), 0, 0);
    assert_eq!(st, status::PENDING, "Broadcast-Handschlag");
    assert_eq!(p.c.fc.read::<u8>("srxl2.c:state"), 4, "C-Zustand Running");
    assert_eq!(p.rust.take_baud(), Some(400_000));
    assert_eq!(p.c.fc.uart_settings(0).expect("UART1 offen").0, 400_000);
    assert_eq!(p.rust.bus_master(), 0x31);
    assert_eq!(
        p.rust.bus_master(),
        p.c.fc.read::<u8>("srxl2.c:busMasterDeviceId")
    );

    let (mut anfrage, mut keine_anfrage, mut sends, mut words) = (0usize, 0usize, 0usize, 0usize);
    for i in 0..2000u32 {
        // Steuerrahmen: jeder fünfte für den Videosender, jeder fünfzigste
        // Failsafe, sonst Kanaldaten; Anfrage an 0x30 zufällig.
        let reply_id = if rng.chance(50) {
            anfrage += 1;
            OWN_ID
        } else {
            keine_anfrage += 1;
            rng.byte()
        };
        let frame = if i % 5 == 0 {
            // Alle Feldwerte 0 bis 255 zufällig.
            let fields = [
                rng.byte(),
                rng.byte(),
                rng.byte(),
                rng.byte(),
                rng.byte(),
                rng.byte(),
                rng.byte(),
            ];
            vtx_frame(reply_id, fields)
        } else if i % 50 == 49 {
            failsafe_frame(reply_id)
        } else {
            let count = rng.range(1, 8) as usize;
            let mut channels = Vec::new();
            for _ in 0..count {
                channels.push((rng.range(0, 31) as u8, rng.next() as u16));
            }
            channel_frame(reply_id, rng.byte() as i8, &channels)
        };

        // Steuerwort vorher nullen, Rahmen senden, danach vergleichen.
        p.c.fc.write("spektrum_vtx_control.c:vtxControl_ipc", 0u32);
        feed_bytes(&mut p, &frame, i + 1, 1);
        let rust_word = p.rust.take_vtx_control();
        let c_word: u32 = p.c.fc.read("spektrum_vtx_control.c:vtxControl_ipc");
        assert_eq!(
            rust_word,
            (c_word != 0).then_some(c_word),
            "Steuerwort Rahmen {i}"
        );
        if rust_word.is_some() {
            words += 1;
        }
        assert_eq!(
            p.rust.telemetry_requested(),
            p.c.fc.read::<bool>("srxl2.c:telemetryRequested"),
            "telemetryRequested Rahmen {i}"
        );
        assert_eq!(
            p.rust.bus_master(),
            p.c.fc.read::<u8>("srxl2.c:busMasterDeviceId"),
            "busMasterDeviceId Rahmen {i}"
        );

        // Telemetrie zufällig: Rahmenkopf wie `srxl2InitializeFrame`
        // (ID, Typ, Länge, Bus-Master), 16 Byte Nutzdaten, 2 Byte für
        // die Prüfsumme.
        if rng.chance(30) {
            let mut tm = [0u8; 22];
            tm[0] = 0xA6;
            tm[1] = 0x80;
            tm[2] = 22;
            tm[3] = p.rust.bus_master();
            for b in &mut tm[4..20] {
                *b = rng.byte();
            }
            // C: `srxl2RxWriteData` rechnet die Prüfsumme und legt den
            // Rahmen in den Schreibpuffer; `srxl2FinalizeFrame` löscht
            // danach die Anfrage — beides zusammen bildet
            // `write_telemetry` ab.
            // SAFETY: Signatur aus rx/srxl2.c:467; Puffer hat 22 Byte,
            // C schreibt die Prüfsumme in die letzten zwei.
            unsafe {
                p.c.fc
                    .func::<extern "C" fn(*const c_void, i32)>("srxl2RxWriteData")(
                    tm.as_mut_ptr().cast::<c_void>(),
                    22,
                )
            };
            p.c.fc.write("srxl2.c:telemetryRequested", false);
            p.rust.write_telemetry(&tm);
            assert_eq!(
                p.rust.telemetry_requested(),
                p.c.fc.read::<bool>("srxl2.c:telemetryRequested"),
                "telemetryRequested nach Telemetrie Rahmen {i}"
            );

            // Status meldet Nachbearbeitung, process sendet nach der
            // Ruhezeit (Idle nach letztem Byte, > 173 µs seit Empfang).
            let send_now = p.now + 1_000;
            p.now = send_now;
            p.c.fc.set_time(u64::from(send_now));
            let st = check_status(&mut p, i + 1, 2);
            assert_eq!(
                st & status::PROCESSING_REQUIRED,
                status::PROCESSING_REQUIRED,
                "PROCESSING_REQUIRED Rahmen {i}"
            );
            let mut out = [0u8; MAX_PACKET];
            let n = p.rust.process(send_now, &mut out);
            assert!(p.c.process(), "C process Rahmen {i}");
            let sent = p.c.fc.serial_tx(0);
            assert_eq!(n, sent.len(), "Sendelänge Rahmen {i}");
            assert_eq!(&out[..n], &sent[..], "Sendebytes Rahmen {i}");
            // Nach einem Versand verwirft der nächste Idle den empfangenen
            // Rahmen (C: `transmittingTelemetry`), dann ist `lastIdle` älter
            // als `lastReceive` und beide Seiten senden nicht — gleiches
            // Verhalten, daher hier nur zählen, nicht fordern.
            if n > 0 {
                assert_eq!(n, 22, "Telemetrierahmen Rahmen {i}");
                sends += 1;
            }
        }
    }
    assert!(anfrage > 0, "nie eine Anfrage an 0x30");
    assert!(keine_anfrage > 0, "nie ohne Anfrage");
    assert!(sends > 0, "nie Telemetrie gesendet");
    assert!(words > 0, "nie ein Steuerwort gemeldet");
}

/// Gegenprüfung T-5623: Grenze der Sendeschwelle (999/1000 µs), Refresh der
/// Anfrage durch einen neuen Rahmen, Unterdrückung bei 0x80 in Byte 2 und
/// Leeren des Puffers mit Länge 0. Jeder Schritt vergleicht Status,
/// Steuerwort, Pufferzustand und Sendebytes mit C.
#[test]
fn telemetry_delay_boundary_refresh_and_suppression_match_c() {
    let (rust, c, link) = make_srxl(0); // RSSI-Kanal aus
    let mut p = SpekPair {
        rust,
        c,
        link,
        now: 1_000_000,
        words: 0,
    };

    // Rahmen ohne 0x80 in Byte 2; alle Slots schreiben Kanal 1 mit 0x055.
    // Die VTX-Bytes 12..15 (0x08/0x55) erfüllen die Maske nicht.
    let mut frame = [0u8; FRAME_SIZE];
    frame[1] = DSMX_22;
    for slot in 0..7usize {
        let b = 3 + 2 * slot;
        frame[b - 1] = 0x08; // Kanal 1 bei Shift 3, Wert-High 0
        frame[b] = 0x55;
    }
    let data = [0xA5u8; 21];

    // Erster Rahmen: Anfrage zur Zeit t1 (Status nach dem 16. Byte).
    for (j, b) in frame.iter().enumerate() {
        p.now = p.now.wrapping_add(if j == 0 { 7000 } else { 120 });
        p.step(Some(*b), "Rahmen 1");
    }
    let t1 = p.now;
    p.compare_channels("Rahmen 1");
    p.write_telemetry(&data);

    p.now = t1 + 999;
    let s = p.step(None, "999 us nach Anfrage");
    assert_eq!(
        s & status::PROCESSING_REQUIRED,
        0,
        "vor 1000 us kein Senden"
    );

    p.now = t1 + 1000;
    let s = p.step(None, "1000 us nach Anfrage");
    assert_eq!(
        s & status::PROCESSING_REQUIRED,
        status::PROCESSING_REQUIRED,
        "ab 1000 us senden"
    );
    assert!(p.rust.telemetry_empty(), "Puffer nach dem Senden leer");

    // Zweiter Rahmen refresht die Anfrage auf t2. Erst danach Telemetrie
    // schreiben: mit dem alten Zeitstempel t1 würde sofort gesendet.
    for (j, b) in frame.iter().enumerate() {
        p.now = p.now.wrapping_add(if j == 0 { 7000 } else { 120 });
        p.step(Some(*b), "Rahmen 2");
    }
    let t2 = p.now;
    p.write_telemetry(&data);

    p.now = t2 + 500;
    let s = p.step(None, "Refresh +500 us");
    assert_eq!(
        s & status::PROCESSING_REQUIRED,
        0,
        "Refresh: Zeitstempel muss neu sein"
    );

    p.now = t2 + 999;
    let s = p.step(None, "Refresh +999 us");
    assert_eq!(s & status::PROCESSING_REQUIRED, 0);

    p.now = t2 + 1000;
    let s = p.step(None, "Refresh +1000 us");
    assert_eq!(
        s & status::PROCESSING_REQUIRED,
        status::PROCESSING_REQUIRED,
        "Refresh: ab 1000 us senden"
    );

    // Dritter Rahmen mit 0x80 in Byte 2: keine neue Anfrage. Die vorige
    // wurde beim Senden gelöscht, also darf mit neuer Telemetrie nie
    // gesendet werden.
    let mut frame80 = frame;
    frame80[2] |= 0x80;
    for (j, b) in frame80.iter().enumerate() {
        p.now = p.now.wrapping_add(if j == 0 { 7000 } else { 120 });
        p.step(Some(*b), "Rahmen 3 (0x80)");
    }
    let t3 = p.now;
    p.compare_channels("Rahmen 3");
    p.write_telemetry(&data);

    p.now = t3 + 5000;
    let s = p.step(None, "0x80 +5000 us");
    assert_eq!(
        s & status::PROCESSING_REQUIRED,
        0,
        "0x80 in Byte 2: keine Anfrage, nie senden"
    );
    assert!(!p.rust.telemetry_empty(), "Puffer bleibt bereit");

    // Länge 0 leert den Puffer wie C (telemetryBufLen = 0).
    p.write_telemetry(&[]);
    assert!(p.rust.telemetry_empty(), "Länge 0 leert den Puffer");
    p.now = t3 + 6000;
    p.step(None, "nach Länge 0");
}

/// Gegenprüfung T-5623: kurze VTX-Rahmen (Länge 6..13) bei SRXL2. C liest
/// die Felder ab Byte 5 ungeprüft aus dem Paketpuffer (`Srxl2VtxData` auf
/// `controlData + 1`): beim ersten Paket sind fehlende Bytes 0, später alte
/// Bytes des Puffers. Rust muss dieselben Bytes lesen — der Aufgabentext
/// "fehlende Bytes zählen als 0" beschreibt C sonst falsch.
#[test]
fn srxl2_short_vtx_frame_reads_same_buffer_bytes_as_c() {
    // Fall 1: erstes Paket überhaupt — Puffer noch leer, fehlende Bytes 0.
    let mut p = make_srxl2(0, 1);
    let payload = [0xA6u8, 0xCD, 7, 0x02, 0x31];
    let frame = with_crc(&payload);
    assert_eq!(frame.len(), 7);
    let crc = crc16_ccitt_update(0, &payload);
    let expected = (0xE0u32 << 24)
        | (0xE0u32 << 8)
        | ((((crc >> 8) as u32) & 0x07) << 21)
        | (((crc as u32) & 0x0F) << 16);
    p.c.fc.write("spektrum_vtx_control.c:vtxControl_ipc", 0u32);
    let st = feed_bytes(&mut p, &frame, 1, 1);
    assert_eq!(st, status::PENDING, "kurzer VTX-Rahmen: Status");
    let rust_word = p.rust.take_vtx_control();
    let c_word: u32 = p.c.fc.read("spektrum_vtx_control.c:vtxControl_ipc");
    assert_eq!(rust_word, Some(expected), "Rust: frischer Puffer");
    assert_eq!(c_word, expected, "C: frischer Puffer");
    assert!(
        !p.rust.telemetry_requested(),
        "replyId 0x31 != eigene Kennung"
    );
    assert_eq!(
        p.rust.telemetry_requested(),
        p.c.fc.read::<bool>("srxl2.c:telemetryRequested"),
        "telemetryRequested"
    );

    // Fall 2: langer Rahmen füllt Puffer 0 mit bekannten Bytes, ein Füller
    // landet in Puffer 1, der kurze VTX-Rahmen landet wieder in Puffer 0
    // und liest dort alte Bytes (Byte 7 = 0xEF, Byte 8 = 0x19,
    // Byte 11 = 0x01).
    let mut p = make_srxl2(0, 1);
    let mut payload1 = vec![
        0xA6u8, 0xCD, 22, 0x00, 0x31, 50, 0x11, 0xEF, 0x19, 0x00, 0x00, 0x01,
    ];
    for value in [0x1000u16, 0x2000, 0x3000, 0x4000] {
        payload1.extend_from_slice(&value.to_le_bytes());
    }
    assert_eq!(payload1.len(), 20);
    let frame1 = with_crc(&payload1);
    assert_eq!(frame1.len(), 22);
    let st = feed_bytes(&mut p, &frame1, 1, 1);
    assert_eq!(st, status::COMPLETE, "Kanalrahmen gueltig");
    let st = feed_bytes(&mut p, &failsafe_frame(0x31), 2, 1);
    assert_eq!(st, status::FAILSAFE, "Fueller in Puffer 1");

    let payload3 = [0xA6u8, 0xCD, 7, 0x02, 0x30]; // replyId = eigene Kennung
    let frame3 = with_crc(&payload3);
    let crc3 = crc16_ccitt_update(0, &payload3);
    let expected3 = (0xE0u32 << 24)
        | (0xE0u32 << 8)
        | ((((crc3 >> 8) as u32) & 0x07) << 21)
        | (((crc3 as u32) & 0x0F) << 16)
        | (1u32 << 4) // pit: Byte 7 = 0xEF & 1
        | (1u32 << 3) // region: Byte 11 = 0x01 & 1
        | (0x19u32 & 0x07); // power: Byte 8 = 0x19 & 7
    p.c.fc.write("spektrum_vtx_control.c:vtxControl_ipc", 0u32);
    let st = feed_bytes(&mut p, &frame3, 3, 1);
    assert_eq!(st, status::PENDING, "kurzer VTX-Rahmen 2: Status");
    let rust_word = p.rust.take_vtx_control();
    let c_word: u32 = p.c.fc.read("spektrum_vtx_control.c:vtxControl_ipc");
    assert_eq!(rust_word, Some(expected3), "Rust: alte Pufferbytes");
    assert_eq!(c_word, expected3, "C: alte Pufferbytes");
    assert!(p.rust.telemetry_requested(), "replyId = eigene Kennung");
    assert_eq!(
        p.rust.telemetry_requested(),
        p.c.fc.read::<bool>("srxl2.c:telemetryRequested"),
        "telemetryRequested 2"
    );

    // Fall 3: 200 kurze VTX-Rahmen mit zufälliger Länge 6..13 und
    // zufälligem Inhalt, dazwischen je ein langer Füllerrahmen. Steuerwort,
    // Status und telemetryRequested müssen bei jedem Paket gleich sein.
    let mut p = make_srxl2(0, 1);
    let mut rng = Rng(0x5EED_5623_0003_0003);
    let mut words = 0usize;
    for i in 0..200u32 {
        // Füller: Kanalrahmen mit zufälligen Kanälen (füllt einen Puffer).
        let count = rng.range(1, 8) as usize;
        let mut channels = Vec::new();
        for _ in 0..count {
            channels.push((rng.range(0, 31) as u8, rng.next() as u16));
        }
        let filler = channel_frame(0x31, rng.byte() as i8, &channels);
        feed_bytes(&mut p, &filler, 2 * i + 1, 1);

        // Kurzer VTX-Rahmen: Länge 6..13, Befehl 0x02 ab Byte 3.
        // Bei Länge 6 steht die replyId schon in der Prüfsumme.
        let len = rng.range(6, 13) as usize;
        let mut payload = vec![0xA6u8, 0xCD, len as u8, 0x02];
        while payload.len() < len - 2 {
            payload.push(rng.byte());
        }
        let frame = with_crc(&payload);
        assert_eq!(frame.len(), len);
        p.c.fc.write("spektrum_vtx_control.c:vtxControl_ipc", 0u32);
        feed_bytes(&mut p, &frame, 2 * i + 2, 1);
        let rust_word = p.rust.take_vtx_control();
        let c_word: u32 = p.c.fc.read("spektrum_vtx_control.c:vtxControl_ipc");
        assert_eq!(
            rust_word,
            (c_word != 0).then_some(c_word),
            "Steuerwort kurzer VTX-Rahmen {i} (Länge {len})"
        );
        if rust_word.is_some() {
            words += 1;
        }
        assert_eq!(
            p.rust.telemetry_requested(),
            p.c.fc.read::<bool>("srxl2.c:telemetryRequested"),
            "telemetryRequested Rahmen {i}"
        );
    }
    assert!(words > 0, "nie ein Steuerwort bei kurzen VTX-Rahmen");
}

/// Status zu einer freien Zeit auf beiden Seiten vergleichen.
fn status_at(p: &mut Srxl2Pair, now: u32, frame: u32, step: u32) -> u8 {
    p.now = now;
    p.c.fc.set_time(u64::from(now));
    check_status(p, frame, step)
}

/// Telemetrierahmen auf beiden Seiten bereitlegen (C: `srxl2RxWriteData`,
/// danach `telemetryRequested` gelöscht wie in `srxl2FinalizeFrame`).
fn write_telemetry_srxl2(p: &mut Srxl2Pair, tm: &[u8; 22]) {
    let mut c_buf = *tm;
    // SAFETY: Signatur aus rx/srxl2.c:467; Puffer hat 22 Byte, C schreibt
    // die Prüfsumme in die letzten zwei.
    unsafe {
        p.c.fc
            .func::<extern "C" fn(*const c_void, i32)>("srxl2RxWriteData")(
            c_buf.as_mut_ptr().cast::<c_void>(),
            22,
        )
    };
    p.c.fc.write("srxl2.c:telemetryRequested", false);
    p.rust.write_telemetry(tm);
}

/// Gegenprüfung T-5623: Provider 1024 (Shift 2, Maske 0x03, 10 Bit,
/// 7 Kanäle, C: `spektrumInit`) wurde von den bisherigen Tests dieses
/// Befehls nicht dekodiert. Rahmendekodierung je Byte gegen C.
#[test]
fn spektrum1024_decode_matches_c() {
    let cfg = test_config();
    let mut rx = Spektrum::new(cfg.get::<RxConfig>(), P1024);
    let c = CReceiver::new(P1024, |_| ());
    assert_eq!(rx.channel_count(), 7);
    assert_eq!(c.channel_count(), 7);
    let mut link = LinkReport::default();
    let mut rng = Rng(0x1623_5EED_0004_0004);
    let mut now = 1_000_000u32;
    for i in 0..200u32 {
        let mut frame = [0u8; FRAME_SIZE];
        frame[0] = rng.byte();
        frame[1] = DSMX_22;
        for slot in 0..7usize {
            let b = 3 + 2 * slot;
            let ch = rng.range(0, 15);
            let value = rng.range(0, 1023);
            frame[b - 1] = ((ch << 2) | ((value >> 8) & 0x03)) as u8;
            frame[b] = (value & 0xFF) as u8;
        }
        // Jeder zehnte Rahmen mit bekannten Kanälen 0..6 und Werten.
        if i % 10 == 0 {
            for slot in 0..7usize {
                let b = 3 + 2 * slot;
                let value = 100 + 100 * slot as u32;
                frame[b - 1] = (((slot as u32) << 2) | ((value >> 8) & 0x03)) as u8;
                frame[b] = (value & 0xFF) as u8;
            }
        }
        for (j, b) in frame.iter().enumerate() {
            now = now.wrapping_add(if j == 0 { 7000 } else { 120 });
            rx.byte(now, *b);
            c.byte(u64::from(now), *b);
            let rs = rx.status(now, &mut link);
            let cs = c.status();
            assert_eq!(rs, cs, "Status Rahmen {i} Byte {j} bei {now}");
            for ch in 0..Spektrum::CHANNELS {
                assert_eq!(
                    rx.raw(ch).to_bits(),
                    c.raw(ch as u8).to_bits(),
                    "Kanal {ch} Rahmen {i} Byte {j}"
                );
            }
            assert_eq!(
                rx.frame_time_us(),
                c.frame_time(),
                "Rahmenzeit Rahmen {i} Byte {j}"
            );
        }
    }
}

/// Gegenprüfung T-5623: `settings` ohne Rückkanal mit invertierter
/// Schnittstelle gegen die von C geöffnete UART (bisher nur `tx` und
/// `half_duplex` verglichen, nicht `inverted`).
#[test]
fn settings_plain_inverted_matches_c() {
    for inverted in [0u8, 1] {
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_inverted = inverted;
        // Ohne Telemetrie-Feature bleibt C bei MODE_RX (srxlEnabled false).
        let c = CReceiver::full(PSRXL, |cfg| {
            cfg.get_mut::<RxConfig>().serialrx_inverted = inverted;
        });
        assert!(!c.fc.read::<bool>("srxlEnabled"), "C: srxlEnabled");
        let s = Spektrum::settings(cfg.get::<RxConfig>());
        let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
        assert_eq!(s.baud, baud, "inverted {inverted}");
        assert_eq!(s.tx, mode & 2 != 0, "inverted {inverted}");
        assert_eq!(s.two_stop_bits, options & 2 != 0, "inverted {inverted}");
        assert_eq!(s.even_parity, options & 4 != 0, "inverted {inverted}");
        assert_eq!(s.inverted, options & 1 != 0, "inverted {inverted}");
        assert_eq!(s.inverted, inverted != 0, "inverted {inverted}");
        assert_eq!(s.half_duplex, options & 8 != 0, "inverted {inverted}");
        assert_eq!(s.push_pull, options & 16 != 0, "inverted {inverted}");
    }
}

/// Paar ohne Rückkanal: es gilt die virtuelle RSSI aus den Fade-Zählern
/// (C: `spektrumHandleRSSI` mit `srxlEnabled` false, io/spektrum_rssi.c).
fn virtual_pair(rssi_channel: u8) -> SpekPair {
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().rssi_channel = rssi_channel;
    let rust = Spektrum::new(cfg.get::<RxConfig>(), P2048);
    let c = CReceiver::full(P2048, |cfg| {
        cfg.get_mut::<RxConfig>().rssi_channel = rssi_channel;
    });
    assert!(
        !c.fc.read::<bool>("srxlEnabled"),
        "C: srxlEnabled bei Provider 2048"
    );
    SpekPair {
        rust,
        c,
        link: LinkReport::default(),
        now: 1_000_000,
        words: 0,
    }
}

/// Rahmen für die virtuelle RSSI: Byte 0 Fade/dBm, Byte 1 Systemkennung,
/// Slots schreiben die Kanäle 0,1,3,4,5,6,7 (RSSI-Kanal Index 2 bleibt frei).
fn vframe(fade: u8, system: u8) -> [u8; FRAME_SIZE] {
    let mut frame = [0u8; FRAME_SIZE];
    frame[0] = fade;
    frame[1] = system;
    for (slot, ch) in [0u8, 1, 3, 4, 5, 6, 7].iter().enumerate() {
        let b = 3 + 2 * slot;
        let value = 100u32 + slot as u32;
        frame[b - 1] = ((u32::from(*ch) << 3) | ((value >> 8) & 0x07)) as u8;
        frame[b] = (value & 0xFF) as u8;
    }
    frame
}

/// Ein Rahmen, dessen letztes Byte genau auf `last_us` fällt (120 µs
/// Schritt); nach jedem Byte Status und Steuerwort gegen C, danach Kanäle.
fn feed_spek_frame(p: &mut SpekPair, last_us: u32, frame: &[u8; FRAME_SIZE], what: &str) {
    for (i, b) in frame.iter().enumerate() {
        p.now = last_us.wrapping_sub((FRAME_SIZE - 1 - i) as u32 * 120);
        p.step(Some(*b), what);
    }
    p.compare_channels(what);
}

/// Gegenprüfung T-5623: virtueller RSSI-Zweig (ohne Rückkanal) gegen C —
/// bisher lief in diesem Testbefehl nur der echte dBm-Zweig. Systemkennung
/// in Byte 1 (intern/extern) und externe Fade-Formel (Byte 0 << 8 | Byte 1).
#[test]
fn virtual_rssi_system_type_and_external_fade_match_c() {
    // Alle vier gültigen DSM-Kennungen bleiben intern (Fade nur Byte 0),
    // eine unbekannte Kennung schaltet auf extern um. Je ein Rahmen in
    // Sekunde 1 und 2: Differenz 1 schreibt den RSSI-Kanal.
    for system in [DSM2_22, DSM2_11, DSMX_22, DSMX_11, 0x00] {
        let mut p = virtual_pair(3); // RSSI-Kanal Index 2
        feed_spek_frame(&mut p, 500_000, &vframe(0, system), "System 1");
        feed_spek_frame(&mut p, 1_000_000, &vframe(1, system), "System 2");
        assert!(
            p.rust.raw(2).to_bits() != 988.0f32.to_bits(),
            "System {system:#x}: kein Schreibzugriff"
        );
        assert_eq!(
            p.rust.raw(2).to_bits(),
            p.c.raw(2).to_bits(),
            "System {system:#x}"
        );
    }
    // Gleiche Sekunde: kein Schreibzugriff.
    let mut p = virtual_pair(3);
    feed_spek_frame(&mut p, 500_000, &vframe(0, DSMX_22), "gleiche Sekunde 1");
    feed_spek_frame(&mut p, 510_000, &vframe(1, DSMX_22), "gleiche Sekunde 2");
    assert_eq!(p.rust.raw(2).to_bits(), 988.0f32.to_bits());
    assert_eq!(p.rust.raw(2).to_bits(), p.c.raw(2).to_bits());
    // Externer Satellit: Fade = Byte 0 << 8 | Byte 1, mit verschiedenen
    // Byte-0/Byte-1-Paaren (gleichen Bytes wäre die Formel nicht unterscheidbar).
    for (b0, b1) in [(0x12u8, 0x34u8), (0x00, 0x05), (0xAB, 0xCD)] {
        let mut p = virtual_pair(3);
        feed_spek_frame(&mut p, 500_000, &vframe(0, 0x77), "extern 1");
        feed_spek_frame(&mut p, 1_000_000, &vframe(b0, b1), "extern 2");
        assert!(
            p.rust.raw(2).to_bits() != 988.0f32.to_bits(),
            "Fade {b0:#x}/{b1:#x}: kein Schreibzugriff"
        );
        assert_eq!(
            p.rust.raw(2).to_bits(),
            p.c.raw(2).to_bits(),
            "Fade {b0:#x}/{b1:#x}"
        );
    }
}

/// Gegenprüfung T-5623: `Srxl2::settings` gegen die von C geöffnete UART
/// (bisher in diesem Testbefehl nicht verglichen).
#[test]
fn srxl2_settings_match_c() {
    for inverted in [0u8, 1] {
        let mut cfg = test_config();
        cfg.get_mut::<RxConfig>().serialrx_inverted = inverted;
        let c = CReceiver::full(PSRXL2, |cfg| {
            cfg.get_mut::<RxConfig>().serialrx_inverted = inverted;
        });
        let s = Srxl2::settings(cfg.get::<RxConfig>());
        let (baud, mode, options) = c.fc.uart_settings(0).expect("UART1 offen");
        assert_eq!(s.baud, baud, "inverted {inverted}");
        assert_eq!(s.baud, 115_200);
        assert_eq!(s.tx, mode & 2 != 0, "inverted {inverted}");
        assert!(s.tx, "MODE_RXTX");
        assert_eq!(s.two_stop_bits, options & 2 != 0, "inverted {inverted}");
        assert!(!s.two_stop_bits, "SERIAL_STOPBITS_1");
        assert_eq!(s.even_parity, options & 4 != 0, "inverted {inverted}");
        assert_eq!(s.inverted, options & 1 != 0, "inverted {inverted}");
        assert_eq!(s.inverted, inverted != 0, "inverted {inverted}");
        assert_eq!(s.half_duplex, options & 8 != 0, "inverted {inverted}");
        assert!(s.half_duplex, "SERIAL_BIDIR");
        assert_eq!(s.push_pull, options & 16 != 0, "inverted {inverted}");
    }
}

/// Gegenprüfung T-5623: Grenze der Sendeschwelle in `process` (C:
/// `SRXL2_REPLY_QUIESCENCE` = 2*10*1000000/115200 = 173 µs, Vergleich
/// mit `>`): bei +172/+173 µs nach dem letzten Empfangsbyte noch nicht
/// senden, bei +174 µs senden — Bytes gegen C.
#[test]
fn srxl2_process_quiescence_boundary_matches_c() {
    let mut p = make_srxl2(0, 1);
    let st = feed_bytes(&mut p, &channel_frame(OWN_ID, 50, &[(0, 0x8000)]), 1, 1);
    assert_eq!(st, status::COMPLETE);
    let last_receive: u32 = p.c.fc.read("srxl2.c:lastReceiveTimestamp");
    let last_idle: u32 = p.c.fc.read("srxl2.c:lastIdleTimestamp");
    assert!(last_idle > last_receive, "Idle nach dem letzten Byte");
    let mut tm = [0u8; 22];
    tm[0] = 0xA6;
    tm[1] = 0x80;
    tm[2] = 22;
    tm[3] = p.rust.bus_master();
    for b in &mut tm[4..20] {
        *b = 0x5A;
    }
    write_telemetry_srxl2(&mut p, &tm);
    let mut out = [0u8; MAX_PACKET];
    for (delta, want_send) in [(172u32, false), (173, false), (174, true)] {
        let now = last_receive + delta;
        p.now = now;
        let n = p.rust.process(now, &mut out);
        p.c.fc.set_time(u64::from(now));
        assert!(p.c.process(), "C process bei +{delta} µs");
        let sent = p.c.fc.serial_tx(0);
        assert_eq!(n, sent.len(), "Sendelänge bei +{delta} µs");
        assert_eq!(&out[..n], &sent[..], "Sendebytes bei +{delta} µs");
        assert_eq!(n != 0, want_send, "Senden bei +{delta} µs");
        if want_send {
            assert_eq!(n, 22, "Telemetrierahmen bei +{delta} µs");
        }
    }
}

/// Gegenprüfung T-5623: Baudumschaltung in `ListenForActivity` bei
/// `cmpTimeUs(lastIdle, lastReceive) > 0` (C: `srxl2FrameStatus`):
/// Differenz 0 schaltet nicht um, 1 und 2 µs schon — gegen C.
#[test]
fn srxl2_listen_activity_baud_boundary_matches_c() {
    for delta in [0u32, 1, 2] {
        let mut p = make_srxl2(1, 1);
        let tb = p.now + 1_000;
        feed_byte(&mut p, tb, 0x00, delta, 1);
        idle_status(&mut p, tb + delta, delta, 2);
        let want = if delta > 0 { Some(400_000) } else { None };
        assert_eq!(p.rust.take_baud(), want, "Differenz {delta} µs");
        let baud = p.c.fc.uart_settings(0).expect("UART1 offen").0;
        assert_eq!(
            baud,
            if delta > 0 { 400_000 } else { 115_200 },
            "C-Baudrate bei Differenz {delta} µs"
        );
    }
}

/// Gegenprüfung T-5623: nach dem vollen Handshake-Timeout setzt C
/// `lastReceiveTimestamp = 0` (rx/srxl2.c:396, 412). Beobachtbar über den
/// Baud-Zweig in `ListenForActivity`: mit `lastIdle = 1` (absolut) ist
/// `cmpTimeUs(1, 0) = 1 > 0` und schaltet um; mit Reset auf 1 bliebe sie
/// stehen. Für unit_id 0 (SendHandshake) und 1 (ListenForHandshake).
#[test]
fn srxl2_handshake_timeout_resets_last_receive_matches_c() {
    for unit_id in [0u8, 1] {
        let mut p = make_srxl2(unit_id, 1);
        let base = p.now;
        // Byte bei 0, Idle bei 1: last_receive = 0, last_idle = 1.
        feed_byte(&mut p, 0, 0xA6, u32::from(unit_id), 1);
        idle_status(&mut p, 1, u32::from(unit_id), 2);
        assert_eq!(
            p.rust.take_baud(),
            Some(400_000),
            "unit {unit_id}: Baudzweig bei 1 µs"
        );
        assert_eq!(p.c.fc.uart_settings(0).expect("UART1 offen").0, 400_000);
        // Byte bei 2 ohne Idle: last_receive = 2 > last_idle, damit der
        // Timeout-Zweig (nicht der Baud-Zweig) den Übergang auslöst.
        feed_byte(&mut p, 2, 0xA6, u32::from(unit_id), 3);
        assert_eq!(p.rust.take_baud(), None);
        // Übergang nach 50 ms: unit 0 → SendHandshake, sonst ListenForHandshake.
        let st = status_at(&mut p, base + 50_000, u32::from(unit_id), 4);
        assert_eq!(st, status::PENDING, "unit {unit_id}");
        assert_eq!(
            p.c.fc.read::<u8>("srxl2.c:state"),
            if unit_id == 0 { 2 } else { 3 },
            "unit {unit_id}"
        );
        // Voller Timeout: FAILSAFE, Rückkehr, Standard-Baudrate.
        let st = status_at(&mut p, base + 250_000, u32::from(unit_id), 5);
        let want = if unit_id == 0 {
            status::FAILSAFE | status::PROCESSING_REQUIRED
        } else {
            status::FAILSAFE
        };
        assert_eq!(st, want, "unit {unit_id}");
        assert_eq!(p.c.fc.read::<u8>("srxl2.c:state"), 1, "unit {unit_id}");
        assert_eq!(p.rust.take_baud(), Some(115_200), "unit {unit_id}");
        assert_eq!(p.c.fc.uart_settings(0).expect("UART1 offen").0, 115_200);
        // Beobachtungsstatus zur selben Zeit: last_idle (1) > last_receive (0)
        // schaltet um; mit last_receive = 1 bliebe die Baudrate stehen.
        let st = status_at(&mut p, base + 250_000, u32::from(unit_id), 6);
        assert_eq!(st, status::PENDING, "unit {unit_id}");
        assert_eq!(
            p.rust.take_baud(),
            Some(400_000),
            "unit {unit_id}: Reset-Wert von last_receive"
        );
        assert_eq!(p.c.fc.uart_settings(0).expect("UART1 offen").0, 400_000);
    }
}

/// Gegenprüfung T-5623: Handshake an die eigene Kennung (C:
/// `srxl2ProcessHandshake`, rx/srxl2.c:127) — bisher nur Rundruf. Antwort
/// mit Quelle in Byte 4, Priorität 10, Baud-Flag in Byte 6; eigene Kennung
/// aus `FlightController << 4 | unitId`. Dazu die Gegenprobe an eine
/// fremde Kennung (keine Antwort).
#[test]
fn srxl2_direct_handshake_response_matches_c() {
    for unit_id in [0u8, 1, 5] {
        let own_id = 0x30 | unit_id;
        let mut p = make_srxl2(unit_id, 1);
        let st = feed_bytes(
            &mut p,
            &handshake_frame(0x31, own_id, 1),
            u32::from(unit_id),
            1,
        );
        assert_eq!(
            st,
            status::PROCESSING_REQUIRED,
            "unit {unit_id}: Handshake an {own_id:#x}"
        );
        let send_now = p.now + 1_000;
        let mut out = [0u8; MAX_PACKET];
        let n = p.rust.process(send_now, &mut out);
        p.c.fc.set_time(u64::from(send_now));
        assert!(p.c.process(), "C sendet Antwort unit {unit_id}");
        let sent = p.c.fc.serial_tx(0);
        assert_eq!(n, sent.len(), "unit {unit_id}");
        assert_eq!(&out[..n], &sent[..], "unit {unit_id}");
        assert_eq!(n, 14, "unit {unit_id}");
        assert_eq!(sent[0], 0xA6);
        assert_eq!(sent[1], 0x21);
        assert_eq!(sent[2], 14);
        assert_eq!(sent[3], own_id, "unit {unit_id}: Ziel in Byte 3");
        assert_eq!(sent[4], 0x31, "unit {unit_id}: Quelle in Byte 4");
        assert_eq!(sent[5], 10, "unit {unit_id}: Priorität in Byte 5");
        assert_eq!(sent[6], 1, "unit {unit_id}: Baud-Flag in Byte 6");
        assert_eq!(&sent[7..12], &[0, 0, 0, 0, 0], "unit {unit_id}");
        assert_eq!(crc16_ccitt_update(0, &sent), 0, "unit {unit_id}: CRC");
        // Handshake an eine fremde Kennung: keine Antwort.
        let mut p2 = make_srxl2(unit_id, 1);
        let st2 = feed_bytes(
            &mut p2,
            &handshake_frame(0x31, 0x20, 1),
            u32::from(unit_id),
            2,
        );
        assert_eq!(st2, status::PENDING, "unit {unit_id}: fremde Kennung");
        let mut out2 = [0u8; MAX_PACKET];
        assert_eq!(p2.rust.process(p2.now + 1_000, &mut out2), 0);
        p2.c.fc.set_time(u64::from(p2.now + 1_000));
        assert!(p2.c.process());
        assert!(p2.c.fc.serial_tx(0).is_empty(), "unit {unit_id}");
    }
}
