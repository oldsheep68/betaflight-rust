// SPDX-License-Identifier: GPL-3.0-or-later
// Tests: SRXL2 gegen das C-Original (Provider 13), nach jedem Byte
// Status, alle Kanäle (per `to_bits`) und Rahmenzeit vergleichen.

use bf_common::crc::crc16_ccitt_update;
use bf_config::gen_pg::RxConfig;
use bf_oracle_fc::flight::{test_config, CReceiver};
use bf_rx::frame::{status, LinkReport, Report};
use bf_rx::srxl2::Srxl2;

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        self.0 >> 16
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

struct Pair {
    rust: Srxl2,
    c: CReceiver,
    link: LinkReport,
    now: u32,
}

fn make(unit_id: u8, baud_fast: u8) -> Pair {
    let c = CReceiver::new(13, |cfg| {
        cfg.get_mut::<RxConfig>().srxl2_unit_id = unit_id;
        cfg.get_mut::<RxConfig>().srxl2_baud_fast = baud_fast;
    });
    // `srxl2RxInit` setzt `timeoutTimestamp = micros() + 50000` beim Boot;
    // die Rust-Instanz mit derselben Basiszeit erzeugen.
    let timeout: u32 = c.fc.read("srxl2.c:timeoutTimestamp");
    let base = timeout.wrapping_sub(50_000);
    let mut cfg = test_config();
    cfg.get_mut::<RxConfig>().srxl2_unit_id = unit_id;
    cfg.get_mut::<RxConfig>().srxl2_baud_fast = baud_fast;
    Pair {
        rust: Srxl2::new(cfg.get::<RxConfig>(), base),
        c,
        link: LinkReport::default(),
        now: base,
    }
}

fn check_status(p: &mut Pair, now: u32, step: u32) -> u8 {
    let r = p.rust.status(now, &mut p.link);
    let cst = p.c.status();
    assert_eq!(
        r, cst,
        "status bei t={now} Schritt {step}: Rust {r} != C {cst}"
    );
    assert_eq!(
        Srxl2::CHANNELS as u8,
        p.c.channel_count(),
        "Kanalzahl bei t={now} Schritt {step}"
    );
    for ch in 0..Srxl2::CHANNELS {
        assert_eq!(
            p.rust.raw(ch).to_bits(),
            p.c.raw(ch as u8).to_bits(),
            "Kanal {ch} bei t={now} Schritt {step}"
        );
    }
    assert_eq!(
        p.rust.frame_time_us(),
        p.c.frame_time(),
        "Rahmenzeit bei t={now} Schritt {step}"
    );
    r
}

fn feed_byte(p: &mut Pair, now: u32, b: u8, step: u32) -> u8 {
    p.now = now;
    p.rust.byte(now, b);
    p.c.byte(now as u64, b);
    check_status(p, now, step)
}

fn idle_status(p: &mut Pair, now: u32, step: u32) -> u8 {
    p.now = now;
    p.rust.idle(now);
    p.c.fc.set_time(now as u64);
    p.c.fc.call("srxl2Idle");
    check_status(p, now, step)
}

fn feed_bytes(p: &mut Pair, bytes: &[u8], step: u32) -> u8 {
    let mut last = p.now;
    for (i, b) in bytes.iter().enumerate() {
        last = p.now + (i as u32) * 100 + 100;
        feed_byte(p, last, *b, step);
    }
    idle_status(p, last + 2_000, step)
}

fn status_at(p: &mut Pair, now: u32, step: u32) -> u8 {
    p.now = now;
    p.c.fc.set_time(now as u64);
    check_status(p, now, step)
}

fn assert_state(p: &Pair, expected: u8) {
    assert_eq!(p.c.fc.read::<u8>("srxl2.c:state"), expected, "C-Zustand");
}

fn with_crc(payload: &[u8]) -> Vec<u8> {
    let crc = crc16_ccitt_update(0, payload);
    let mut out = payload.to_vec();
    out.push((crc >> 8) as u8);
    out.push((crc & 0xFF) as u8);
    out
}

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

fn channel_frame(own_id: u8, rssi: i8, channels: &[(u8, u16)]) -> Vec<u8> {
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
    with_crc(&payload)
}

fn failsafe_frame(own_id: u8) -> Vec<u8> {
    with_crc(&[0xA6, 0xCD, 7, 0x01, own_id])
}

fn expected_raw(data: u16) -> f32 {
    ((data >> 2) as f32 / 16.0) + 988.0
}

#[test]
fn initial_channels_and_settings() {
    let mut p = make(1, 1);
    let base = p.now;
    assert_eq!(status_at(&mut p, base, 0), status::PENDING);
    assert_state(&p, 1); // ListenForActivity
    for ch in 0..Srxl2::CHANNELS {
        assert_eq!(p.rust.raw(ch).to_bits(), expected_raw(0x8000).to_bits());
    }
    assert_eq!(p.rust.frame_time_us(), 0);

    let cfg = test_config();
    let s = Srxl2::settings(cfg.get::<RxConfig>());
    assert_eq!(s.baud, 115_200);
    assert!(s.tx);
    assert!(!s.two_stop_bits);
    assert!(!s.even_parity);
    assert!(!s.inverted);
    assert!(s.half_duplex);
    assert!(!s.push_pull);

    let (baud, mode, options) = p.c.fc.uart_settings(0).expect("UART1 offen");
    assert_eq!(baud, 115_200);
    assert!(mode & 2 != 0, "Mode RXTX");
    assert_eq!(options & 2, 0, "Stopbits 1");
    assert_eq!(options & 4, 0, "Parität nein");
    assert_eq!(options & 1, 0, "nicht invertiert");
    assert!(options & 8 != 0, "Bidirektional");
    assert_eq!(options & 16, 0, "kein Bidirektional-Push-Pull");

    let mut cfg_inv = test_config();
    cfg_inv.get_mut::<RxConfig>().serialrx_inverted = 1;
    assert!(Srxl2::settings(cfg_inv.get::<RxConfig>()).inverted);
}

#[test]
fn handshake_broadcast_baud_supported_0_and_1() {
    for baud_supported in [0u8, 1u8] {
        for unit_id in [0u8, 1u8] {
            let mut p = make(unit_id, 1);
            let st = feed_bytes(&mut p, &handshake_frame(0x31, 0xFF, baud_supported), 1);
            assert_eq!(
                st,
                status::PENDING,
                "Broadcast-Händshake unit {unit_id} baud {baud_supported}"
            );
            assert_state(&p, 4); // Running
            if baud_supported == 1 {
                assert_eq!(p.rust.take_baud(), Some(400_000));
                assert_eq!(p.c.fc.uart_settings(0).expect("UART1 offen").0, 400_000);
            } else {
                assert_eq!(p.rust.take_baud(), None);
                assert_eq!(p.c.fc.uart_settings(0).expect("UART1 offen").0, 115_200);
            }
        }
    }
}

#[test]
fn handshake_own_id_response_and_other_id() {
    for unit_id in [0u8, 1u8] {
        let own_id = 0x30 | unit_id;
        let mut p = make(unit_id, 1);
        let st = feed_bytes(&mut p, &handshake_frame(0x31, own_id, 1), 1);
        assert_eq!(
            st,
            status::PROCESSING_REQUIRED,
            "Händshake an eigene Kennung {own_id:#x}"
        );
        let send_now = p.now + 1_000;
        let mut out = [0u8; 80];
        let n = p.rust.process(send_now, &mut out);
        p.c.fc.set_time(send_now as u64);
        assert!(p.c.process(), "C sendet Antwort");
        let sent = p.c.fc.serial_tx(0);
        assert_eq!(n, sent.len());
        assert_eq!(&out[..n], &sent[..]);
        assert_eq!(n, 14);
        assert_eq!(sent[0], 0xA6);
        assert_eq!(sent[1], 0x21);
        assert_eq!(sent[2], 14);
        assert_eq!(sent[3], own_id);
        assert_eq!(sent[4], 0x31);
        assert_eq!(sent[5], 10);
        assert_eq!(sent[6], 1); // srxl2_baud_fast
        assert_eq!(sent[7], 0);
        assert_eq!(&sent[8..12], &[0, 0, 0, 0]);
        assert_eq!(crc16_ccitt_update(0, &sent), 0, "Antwort-CRC");
        assert_eq!(idle_status(&mut p, send_now, 2), status::PENDING);
        assert_eq!(p.rust.process(send_now + 10, &mut out), 0);

        // Händshake an eine fremde Kennung: keine Antwort.
        let mut p2 = make(unit_id, 1);
        let st2 = feed_bytes(&mut p2, &handshake_frame(0x31, 0x30 | (1 - unit_id), 1), 1);
        assert_eq!(st2, status::PENDING);
        let mut out2 = [0u8; 80];
        assert_eq!(p2.rust.process(p2.now + 1_000, &mut out2), 0);
        p2.c.fc.set_time((p2.now + 1_000) as u64);
        assert!(p2.c.process());
        assert!(p2.c.fc.serial_tx(0).is_empty());
    }
}

#[test]
fn channel_data_mask_zero_and_failsafe() {
    for unit_id in [0u8, 1u8] {
        let own_id = 0x30 | unit_id;
        let mut p = make(unit_id, 1);
        let channels = [(0u8, 0x8000u16), (1, 0xC000), (2, 0x4000), (5, 0xFFFF)];
        let frame_time_before = p.rust.frame_time_us();
        let st = feed_bytes(&mut p, &channel_frame(own_id, 75, &channels), 1);
        assert_eq!(st, status::COMPLETE);
        assert_state(&p, 4); // Running
        for &(idx, value) in &channels {
            assert_eq!(
                p.rust.raw(idx as usize).to_bits(),
                expected_raw(value).to_bits()
            );
        }
        assert_eq!(p.link.rssi, Some(Report::Filtered(767))); // 1023 * 75 / 100
        assert!(p.rust.frame_time_us() != frame_time_before);

        // Maske 0: COMPLETE | DROPPED, Kanäle unverändert.
        let frame_time_before = p.rust.frame_time_us();
        let st = feed_bytes(&mut p, &channel_frame(own_id, 10, &[]), 2);
        assert_eq!(st, status::COMPLETE | status::DROPPED);
        assert_eq!(p.link.rssi, Some(Report::Filtered(102))); // 1023 * 10 / 100
        assert_eq!(p.rust.frame_time_us(), frame_time_before);

        // Negativer RSSI: keine RSSI-Meldung.
        let st = feed_bytes(&mut p, &channel_frame(own_id, -5, &[(3, 0x9000)]), 3);
        assert_eq!(st, status::COMPLETE);
        assert_eq!(p.link.rssi, Some(Report::Filtered(102)));

        // Failsafe: FAILSAFE, RSSI direkt 0, Rahmenzeit unverändert.
        let frame_time_before = p.rust.frame_time_us();
        let st = feed_bytes(&mut p, &failsafe_frame(own_id), 4);
        assert_eq!(st, status::FAILSAFE);
        assert_eq!(p.link.rssi, Some(Report::Direct(0)));
        assert_eq!(p.rust.frame_time_us(), frame_time_before);
    }
}

#[test]
fn running_timeout_and_return() {
    for unit_id in [0u8, 1u8] {
        let own_id = 0x30 | unit_id;
        let mut p = make(unit_id, 1);
        let st = feed_bytes(&mut p, &channel_frame(own_id, 50, &[(0, 0x8000)]), 1);
        assert_eq!(st, status::COMPLETE);
        assert_state(&p, 4); // Running
        let last_valid = p.now; // Status-Zeit des letzten gültigen Pakets
        assert_eq!(status_at(&mut p, last_valid + 49_999, 2), status::PENDING);
        assert_state(&p, 4);
        assert_eq!(status_at(&mut p, last_valid + 50_000, 3), status::FAILSAFE);
        assert_state(&p, 1); // ListenForActivity
        assert_eq!(p.rust.take_baud(), None); // bereits Standard-Baudrate
        let st = feed_bytes(&mut p, &channel_frame(own_id, 50, &[(0, 0x9000)]), 4);
        assert_eq!(st, status::COMPLETE);
        assert_state(&p, 4); // Running
    }
}

#[test]
fn listen_timeout_unit_0_and_1() {
    // unit_id 0: ListenForActivity -> SendHandshake; unit_id 1: -> ListenForHandshake.
    for unit_id in [0u8, 1u8] {
        let mut p = make(unit_id, 0);
        let base = p.now;
        assert_eq!(status_at(&mut p, base + 50_000, 1), status::PENDING);
        assert_state(&p, if unit_id == 0 { 2 } else { 3 });
        if unit_id == 0 {
            // SendHandshake: nach 50 ms PROCESSING_REQUIRED, aber kein Schreibpuffer.
            assert_eq!(
                status_at(&mut p, base + 100_000, 2),
                status::PROCESSING_REQUIRED
            );
            let mut out = [0u8; 80];
            assert_eq!(p.rust.process(base + 100_000, &mut out), 0);
            p.c.fc.set_time((base + 100_000) as u64);
            assert!(p.c.process());
            assert!(p.c.fc.serial_tx(0).is_empty());
        }
        // Nach der vollen Wartezeit (200 ms nach dem Übergang): FAILSAFE, Rückkehr.
        // In SendHandshake bleibt PROCESSING_REQUIRED zusätzlich gesetzt.
        let expected = if unit_id == 0 {
            status::FAILSAFE | status::PROCESSING_REQUIRED
        } else {
            status::FAILSAFE
        };
        assert_eq!(status_at(&mut p, base + 250_000, 3), expected);
        assert_state(&p, 1); // ListenForActivity
    }
}

#[test]
fn random_bytes_match_c() {
    let mut rng = Rng(0x1234_5678);
    let mut p = make(1, 1);
    let mut now = p.now + 1_000;
    for step in 0..200_000 {
        now = now.wrapping_add(rng.below(3_000));
        feed_byte(&mut p, now, rng.next() as u8, step);
    }
}

#[test]
fn sequence_valid_corrupted_truncated_duplicate_stretched() {
    let own_id = 0x31;
    let mut rng = Rng(0x9876_5432);
    let mut p = make(1, 1);
    let mut valid = 0u32;
    let mut dropped = 0u32;
    let mut aborted = 0u32;

    for i in 0..500 {
        // Gültiges Rahmen mit zufälligen Kanälen.
        let mut channels = Vec::new();
        let mut mask = 0u32;
        while mask == 0 {
            mask = rng.next() & 0xFFFF; // nur Kanäle 0..15 verwenden
        }
        for idx in 0..16 {
            if mask & (1 << idx) != 0 {
                channels.push((idx as u8, rng.next() as u16));
            }
        }
        let st = feed_bytes(
            &mut p,
            &channel_frame(own_id, rng.below(101) as i8, &channels),
            i,
        );
        assert_eq!(st, status::COMPLETE, "gültiges Rahmen {i}");
        valid += 1;

        match i % 10 {
            2 => {
                // Zeitlich gedehnt: mitten im Rahmen 60 ms Pause, Status zeigt
                // Zeitüberschreitung (abgebrochen), der Rest wird noch gesendet.
                let frame = channel_frame(own_id, 50, &[(0, 0x8000), (1, 0xC000)]);
                let half = frame.len() / 2;
                let mut last = p.now;
                for (j, b) in frame[..half].iter().enumerate() {
                    last = p.now + (j as u32) * 100 + 100;
                    feed_byte(&mut p, last, *b, i);
                }
                let mid = last + 60_000;
                let mid_st = status_at(&mut p, mid, i);
                if mid_st & status::FAILSAFE != 0 {
                    aborted += 1;
                }
                let mut last2 = mid;
                for (j, b) in frame[half..].iter().enumerate() {
                    last2 = mid + (j as u32) * 100 + 100;
                    feed_byte(&mut p, last2, *b, i);
                }
                assert_eq!(idle_status(&mut p, last2 + 2_000, i), status::COMPLETE);
                valid += 1;
            }
            4 => {
                // Korruptes Rahmen: ein Nutzeintrag-Byte verändert, CRC falsch.
                let mut frame = channel_frame(own_id, 50, &[(0, 0x8000)]);
                frame[12] ^= 0xFF;
                assert_eq!(feed_bytes(&mut p, &frame, i), status::DROPPED);
                dropped += 1;
            }
            7 => {
                // Abgebrochenes (trunciertes) Rahmen: nur die Hälfte gesendet.
                let frame = channel_frame(own_id, 50, &[(0, 0x8000), (1, 0xC000)]);
                let half = frame.len() / 2;
                assert_eq!(feed_bytes(&mut p, &frame[..half], i), status::DROPPED);
                dropped += 1;
                aborted += 1;
            }
            9 => {
                // Duplikat: dasselbe Rahmen zweimal.
                let frame = channel_frame(own_id, 50, &[(2, 0xA000)]);
                assert_eq!(feed_bytes(&mut p, &frame, i), status::COMPLETE);
                assert_eq!(feed_bytes(&mut p, &frame, i), status::COMPLETE);
                valid += 2;
                // Müll: zufällige Bytes ohne Rahmen, danach Leerlauf verwirft sie.
                let mut garbage = Vec::new();
                for _ in 0..20 {
                    garbage.push(rng.next() as u8);
                }
                let mut last = p.now;
                for (j, b) in garbage.iter().enumerate() {
                    last = p.now + (j as u32) * 100 + 100;
                    feed_byte(&mut p, last, *b, i);
                }
                let st = idle_status(&mut p, last + 2_000, i);
                assert!(
                    st & status::DROPPED != 0 || st == status::PENDING,
                    "Müll-Status {st}"
                );
                if st & status::DROPPED != 0 {
                    dropped += 1;
                }
            }
            _ => {}
        }
    }

    assert!(valid > 0, "gültige Rahmen: {valid}");
    assert!(dropped > 0, "verworfene Rahmen: {dropped}");
    assert!(aborted > 0, "abgebrochene Rahmen: {aborted}");
}

// Idle mit 0 oder 1 Byte: ein Einzelbyte muss als Paket (DROPPED) verarbeitet
// werden, Leerlauf ohne Bytes darf `last_idle` / die Rahmenzeit nicht setzen.
#[test]
fn idle_single_byte_and_empty() {
    // Kein Byte: Idle darf die Rahmenzeit (0) nicht auf die Idle-Zeit setzen.
    let mut p = make(1, 1);
    let base = p.now;
    assert_eq!(idle_status(&mut p, base + 1_000, 0), status::PENDING);
    assert_eq!(p.rust.frame_time_us(), 0);
    assert_eq!(p.c.frame_time(), 0);

    // Genau ein Byte: nach Idle muss das Paket geprüft und verworfen werden.
    for b in [0xA6u8, 0x00, 0xFF] {
        let mut p = make(1, 1);
        let base = p.now;
        assert_eq!(feed_byte(&mut p, base + 100, b, 1), status::PENDING);
        assert_eq!(idle_status(&mut p, base + 200, 2), status::DROPPED);
    }

    // Zwei Bytes (Kontrolle): ebenfalls DROPPED, `header_length` fehlt.
    let mut p = make(1, 1);
    let base = p.now;
    assert_eq!(feed_byte(&mut p, base + 100, 0xA6, 1), status::PENDING);
    assert_eq!(feed_byte(&mut p, base + 200, 0xCD, 2), status::PENDING);
    assert_eq!(idle_status(&mut p, base + 300, 3), status::DROPPED);
}

// `process` mit leerem Schreibpuffer darf `transmitting_telemetry` nicht setzen:
// sonst würde das nächste Idle ein gültiges Paket schlucken.
#[test]
fn process_empty_buffer_does_not_swallow_next_packet() {
    let mut p = make(0, 0);
    let st = feed_bytes(&mut p, &channel_frame(0x30, 50, &[(0, 0x8000)]), 1);
    assert_eq!(st, status::COMPLETE);
    // Quiescence ist erfüllt (Idle > letzter Byte, +3000 µs), aber Puffer leer.
    let send_now = p.now + 1_000;
    let mut out = [0u8; 80];
    assert_eq!(p.rust.process(send_now, &mut out), 0);
    p.c.fc.set_time(send_now as u64);
    assert!(p.c.process());
    assert!(p.c.fc.serial_tx(0).is_empty());
    // Das nächste gültige Paket muss normal verarbeitet werden.
    let st = feed_bytes(&mut p, &channel_frame(0x30, 50, &[(0, 0x9000)]), 2);
    assert_eq!(st, status::COMPLETE);
    assert_eq!(p.rust.raw(0).to_bits(), expected_raw(0x9000).to_bits());
}

// `process`-Grenzen: Idle-Differenz 1 (nicht 0) und Quiescence 173/174 µs.
#[test]
fn handshake_process_quiescence_and_idle_boundaries() {
    // Idle 1 µs nach dem letzten Byte: Differenz 1, Quiescence bei +173 noch
    // nicht, bei +174 erfüllt.
    let mut p = make(0, 1);
    let frame = handshake_frame(0x31, 0x30, 1);
    let start = p.now;
    let mut last_byte = start;
    for (i, b) in frame.iter().enumerate() {
        last_byte = start + (i as u32) * 100 + 100;
        feed_byte(&mut p, last_byte, *b, 1);
    }
    assert_eq!(
        idle_status(&mut p, last_byte + 1, 2),
        status::PROCESSING_REQUIRED
    );
    let mut out = [0u8; 80];
    assert_eq!(p.rust.process(last_byte + 173, &mut out), 0);
    p.c.fc.set_time((last_byte + 173) as u64);
    assert!(p.c.process());
    assert!(p.c.fc.serial_tx(0).is_empty());
    let n = p.rust.process(last_byte + 174, &mut out);
    p.c.fc.set_time((last_byte + 174) as u64);
    assert!(p.c.process());
    let sent = p.c.fc.serial_tx(0);
    assert_eq!(n, sent.len());
    assert_eq!(&out[..n], &sent[..]);
    assert_eq!(n, 14);

    // Idle zur selben Zeit wie das letzte Byte: Differenz 0, nie senden.
    let mut p = make(0, 1);
    let frame = handshake_frame(0x31, 0x30, 1);
    let start = p.now;
    let mut last_byte = start;
    for (i, b) in frame.iter().enumerate() {
        last_byte = start + (i as u32) * 100 + 100;
        feed_byte(&mut p, last_byte, *b, 1);
    }
    assert_eq!(
        idle_status(&mut p, last_byte, 2),
        status::PROCESSING_REQUIRED
    );
    let mut out = [0u8; 80];
    assert_eq!(p.rust.process(last_byte + 174, &mut out), 0);
    p.c.fc.set_time((last_byte + 174) as u64);
    assert!(p.c.process());
    assert!(p.c.fc.serial_tx(0).is_empty());
    assert_eq!(p.rust.process(last_byte + 1_000, &mut out), 0);
    p.c.fc.set_time((last_byte + 1_000) as u64);
    assert!(p.c.process());
    assert!(p.c.fc.serial_tx(0).is_empty());
}

// Kanäle 16..31 (Masken-Bytes 10 und 11) und Kanal 32 ausserhalb des Bereichs.
#[test]
fn high_channels_and_out_of_range() {
    let mut p = make(1, 1);
    assert_eq!(p.rust.raw(32).to_bits(), 0.0f32.to_bits());
    assert_eq!(p.rust.raw(33).to_bits(), 0.0f32.to_bits());
    assert_eq!(p.rust.raw(100).to_bits(), 0.0f32.to_bits());
    assert_eq!(p.rust.raw(usize::MAX).to_bits(), 0.0f32.to_bits());

    // Nur Kanäle 16..23 (Masken-Byte 10, Byte 11 = 0).
    let channels = [(16u8, 0x8000u16), (17, 0xC000), (23, 0x4000)];
    assert_eq!(
        feed_bytes(&mut p, &channel_frame(0x31, 50, &channels), 1),
        status::COMPLETE
    );
    for &(idx, value) in &channels {
        assert_eq!(
            p.rust.raw(idx as usize).to_bits(),
            expected_raw(value).to_bits()
        );
    }
    // Nur Kanäle 24..31 (Masken-Byte 11).
    let channels = [(24u8, 0x8000u16), (31, 0xFFFF)];
    assert_eq!(
        feed_bytes(&mut p, &channel_frame(0x31, 50, &channels), 2),
        status::COMPLETE
    );
    for &(idx, value) in &channels {
        assert_eq!(
            p.rust.raw(idx as usize).to_bits(),
            expected_raw(value).to_bits()
        );
    }
    // Gemischt: 16..23 und 24..31 mit unterschiedlichen Werten.
    let channels = [
        (15u8, 0x9000u16),
        (16, 0x8000),
        (23, 0xC000),
        (24, 0x4000),
        (30, 0xA000),
        (31, 0xFFFF),
    ];
    assert_eq!(
        feed_bytes(&mut p, &channel_frame(0x31, 50, &channels), 3),
        status::COMPLETE
    );
    for &(idx, value) in &channels {
        assert_eq!(
            p.rust.raw(idx as usize).to_bits(),
            expected_raw(value).to_bits()
        );
    }
    // Kanal 32 bleibt 0, auch nach gültigen Rahmen.
    assert_eq!(p.rust.raw(32).to_bits(), 0.0f32.to_bits());
}

// RSSI-Grenze 0: muss als `Filtered(0)` gemeldet werden (nicht `>= 1` / `> 0`).
#[test]
fn rssi_zero_and_one_boundaries() {
    let mut p = make(1, 1);
    assert_eq!(
        feed_bytes(&mut p, &channel_frame(0x31, 75, &[(0, 0x8000)]), 1),
        status::COMPLETE
    );
    assert_eq!(p.link.rssi, Some(Report::Filtered(767)));
    assert_eq!(
        feed_bytes(&mut p, &channel_frame(0x31, 0, &[(0, 0x9000)]), 2),
        status::COMPLETE
    );
    assert_eq!(p.link.rssi, Some(Report::Filtered(0)));
    assert_eq!(
        feed_bytes(&mut p, &channel_frame(0x31, 1, &[(0, 0xA000)]), 3),
        status::COMPLETE
    );
    assert_eq!(p.link.rssi, Some(Report::Filtered(10))); // 1023 * 1 / 100
                                                         // Nach Failsafe (`Direct(0)`) muss RSSI 0 wieder `Filtered(0)` setzen.
    assert_eq!(
        feed_bytes(&mut p, &failsafe_frame(0x31), 4),
        status::FAILSAFE
    );
    assert_eq!(p.link.rssi, Some(Report::Direct(0)));
    assert_eq!(
        feed_bytes(&mut p, &channel_frame(0x31, 0, &[(0, 0xB000)]), 5),
        status::COMPLETE
    );
    assert_eq!(p.link.rssi, Some(Report::Filtered(0)));
}

// Header-Mismatch mit gültiger CRC: falsche ID oder falsche Länge muss
// verworfen werden, auch wenn die CRC über das Paket gültig ist.
#[test]
fn header_mismatch_with_valid_crc_is_dropped() {
    let mut p = make(1, 1);
    // Sentinel: Kanal 0 = 0x8000.
    assert_eq!(
        feed_bytes(&mut p, &channel_frame(0x31, 50, &[(0, 0x8000)]), 1),
        status::COMPLETE
    );
    let frame = channel_frame(0x31, 50, &[(0, 0x9000)]);
    let mut payload = frame[..frame.len() - 2].to_vec();
    // Falsche Länge, CRC neu berechnet.
    payload[2] = payload[2].wrapping_add(1);
    assert_eq!(feed_bytes(&mut p, &with_crc(&payload), 2), status::DROPPED);
    assert_eq!(p.rust.raw(0).to_bits(), expected_raw(0x8000).to_bits());
    // Falsche ID, Länge korrekt, CRC neu berechnet.
    let mut payload = frame[..frame.len() - 2].to_vec();
    payload[0] = 0xA7;
    assert_eq!(feed_bytes(&mut p, &with_crc(&payload), 3), status::DROPPED);
    assert_eq!(p.rust.raw(0).to_bits(), expected_raw(0x8000).to_bits());
    // Beides falsch: ebenfalls DROPPED.
    let mut payload = frame[..frame.len() - 2].to_vec();
    payload[0] = 0xA7;
    payload[2] = payload[2].wrapping_add(1);
    assert_eq!(feed_bytes(&mut p, &with_crc(&payload), 4), status::DROPPED);
    // Original bleibt gültig.
    assert_eq!(feed_bytes(&mut p, &frame, 5), status::COMPLETE);
    assert_eq!(p.rust.raw(0).to_bits(), expected_raw(0x9000).to_bits());
}

// Nach vollem SendHandshake-Timeout wird `last_receive_timestamp` auf 0
// gesetzt: mit `last_idle = 1` muss der nächste Status die Baudrate umschalten.
#[test]
fn send_handshake_full_timeout_resets_last_receive() {
    let mut p = make(0, 1);
    let base = p.now;
    // Byte bei 0, Idle bei 1: `last_idle = 1`, `last_receive = 0`.
    feed_byte(&mut p, 0, 0xA6, 1);
    idle_status(&mut p, 1, 2);
    // Byte bei 2 ohne Idle: `last_receive = 2`, damit der Timeout-Status
    // (nicht der Baud-Umschalter) den Übergang auslöst.
    feed_byte(&mut p, 2, 0xA6, 3);
    assert_eq!(status_at(&mut p, base + 50_000, 4), status::PENDING);
    assert_state(&p, 2); // SendHandshake
    assert_eq!(
        status_at(&mut p, base + 250_000, 5),
        status::FAILSAFE | status::PROCESSING_REQUIRED
    );
    assert_state(&p, 1); // ListenForActivity
                         // Zweiter Status zur selben Zeit: `last_idle (1) > last_receive (0)` =>
                         // Baudrate umschalten. Mit `last_receive = 1` bliebe sie Standard.
    assert_eq!(status_at(&mut p, base + 250_000, 6), status::PENDING);
    assert_eq!(p.rust.take_baud(), Some(400_000));
    assert_eq!(p.c.fc.uart_settings(0).expect("UART1 offen").0, 400_000);
}
