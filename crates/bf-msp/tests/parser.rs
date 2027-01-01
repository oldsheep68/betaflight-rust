// SPDX-License-Identifier: GPL-3.0-or-later
// Tests fuer T-160: MSP-Empfang (src/main/msp/msp_serial.c)

use bf_common::crc::crc8_dvb_s2_update;
use bf_msp::parser::{Kind, Parser, Version};

/// Kleiner xorshift32-Generator, deterministisch je Startwert.
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn byte(&mut self) -> u8 {
        self.next_u32() as u8
    }

    fn u16(&mut self) -> u16 {
        self.next_u32() as u16
    }
}

/// V1: `$ M <|> size cmd daten xor`, XOR ueber size, cmd und Daten.
/// `cmd` darf nicht 255 sein (das waere ein V2-Rahmen ueber V1).
fn frame_v1(cmd: u8, payload: &[u8], direction: u8) -> Vec<u8> {
    let mut frame = vec![b'$', b'M', direction, payload.len() as u8, cmd];
    frame.extend_from_slice(payload);
    let mut xor = 0u8;
    for byte in &frame[3..] {
        xor ^= *byte;
    }
    frame.push(xor);
    frame
}

/// V2 nativ: `$ X <|> flags cmd16 size16 daten crc8-dvb-s2`,
/// CRC ueber V2-Kopf und Daten.
fn frame_v2_native(cmd: u16, flags: u8, payload: &[u8], direction: u8) -> Vec<u8> {
    let mut header = vec![flags];
    header.extend_from_slice(&cmd.to_le_bytes());
    header.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    let mut crc = crc8_dvb_s2_update(0, &header);
    crc = crc8_dvb_s2_update(crc, payload);
    let mut frame = vec![b'$', b'X', direction];
    frame.extend_from_slice(&header);
    frame.extend_from_slice(payload);
    frame.push(crc);
    frame
}

/// V2 ueber V1: V1-Rahmen mit cmd 255, darin V2-Kopf, Daten und CRC,
/// danach die XOR-Pruefsumme ueber V1-Kopf, V2-Kopf, Daten und CRC.
/// Die V1-Groesse ist V2-Kopf + Daten + CRC, also <= 192 nur bis
/// 186 Datenbytes.
fn frame_v2_over_v1(cmd: u16, flags: u8, payload: &[u8], direction: u8) -> Vec<u8> {
    let mut header = vec![flags];
    header.extend_from_slice(&cmd.to_le_bytes());
    header.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    let mut crc = crc8_dvb_s2_update(0, &header);
    crc = crc8_dvb_s2_update(crc, payload);
    let v1_size = header.len() + payload.len() + 1;
    let mut frame = vec![b'$', b'M', direction, v1_size as u8, 255];
    frame.extend_from_slice(&header);
    frame.extend_from_slice(payload);
    frame.push(crc);
    let mut xor = 0u8;
    for byte in &frame[3..] {
        xor ^= *byte;
    }
    frame.push(xor);
    frame
}

/// Fuettert `frame` Byte fuer Byte und meldet, ob ein Paket bereitlag.
/// Nach einem erkannten Paket wird `packet()` gelesen und `reset()`
/// aufgerufen, wie in der Schnittstelle vorgeschrieben.
fn feed(parser: &mut Parser, frame: &[u8]) -> bool {
    let mut ready = false;
    for byte in frame {
        if parser.push(*byte) {
            ready = true;
            let _ = parser.packet();
            parser.reset();
        }
    }
    ready
}

fn check_packet(
    parser: &mut Parser,
    frame: &[u8],
    version: Version,
    cmd: u16,
    flags: u8,
    payload: &[u8],
) {
    let mut ready = false;
    for byte in frame {
        if parser.push(*byte) {
            ready = true;
        }
    }
    assert!(ready, "Paket nicht erkannt: {frame:?}");
    let packet = parser.packet().expect("packet() nach push() == true");
    assert_eq!(packet.version, version);
    assert_eq!(packet.kind, Kind::Command);
    assert_eq!(packet.cmd, cmd);
    assert_eq!(packet.flags, flags);
    assert_eq!(packet.payload, payload);
    parser.reset();
}

fn assert_rejected(frame: &[u8]) {
    let mut parser = Parser::new();
    assert!(
        !feed(&mut parser, frame),
        "Paket mit gekippter Pruefsumme akzeptiert: {frame:?}"
    );
    assert!(parser.packet().is_none());
}

#[test]
fn formats_v1_random_requests() {
    let mut rng = Rng::new(1601);
    for _ in 0..1000 {
        let len = (rng.next_u32() % 193) as usize; // 0 bis 192 Byte
        let mut payload = vec![0u8; len];
        for byte in &mut payload {
            *byte = rng.byte();
        }
        let cmd = rng.byte() % 255; // 0 bis 254, nicht 255
        let frame = frame_v1(cmd, &payload, b'<');
        check_packet(
            &mut Parser::new(),
            &frame,
            Version::V1,
            cmd as u16,
            0,
            &payload,
        );
        // Gekipptes Pruefsummenbit: letzte Byte, XOR-Pruefsumme.
        let mut flipped = frame.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x01;
        assert_rejected(&flipped);
    }
}

#[test]
fn formats_v2_over_v1_random_requests() {
    let mut rng = Rng::new(1602);
    for _ in 0..1000 {
        // 0 bis 186 Byte: V1-Groesse = Daten + 5 (V2-Kopf) + 1 (CRC)
        // muss <= 192 bleiben.
        let len = (rng.next_u32() % 187) as usize;
        let mut payload = vec![0u8; len];
        for byte in &mut payload {
            *byte = rng.byte();
        }
        let cmd = rng.u16();
        let flags = rng.byte();
        let frame = frame_v2_over_v1(cmd, flags, &payload, b'<');
        check_packet(
            &mut Parser::new(),
            &frame,
            Version::V2OverV1,
            cmd,
            flags,
            &payload,
        );
        // Gekipptes Bit in der XOR-Pruefsumme (letztes Byte).
        let mut flipped = frame.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x01;
        assert_rejected(&flipped);
        // Gekipptes Bit in der CRC-Pruefsumme (zweitletztes Byte).
        let mut flipped_crc = frame.clone();
        let crc_pos = flipped_crc.len() - 2;
        flipped_crc[crc_pos] ^= 0x01;
        assert_rejected(&flipped_crc);
    }
}

#[test]
fn formats_v2_native_random_requests() {
    let mut rng = Rng::new(1603);
    for _ in 0..1000 {
        let len = (rng.next_u32() % 193) as usize; // 0 bis 192 Byte
        let mut payload = vec![0u8; len];
        for byte in &mut payload {
            *byte = rng.byte();
        }
        let cmd = rng.u16();
        let flags = rng.byte();
        let frame = frame_v2_native(cmd, flags, &payload, b'<');
        check_packet(
            &mut Parser::new(),
            &frame,
            Version::V2Native,
            cmd,
            flags,
            &payload,
        );
        // Gekipptes Pruefsummenbit: letzte Byte, CRC.
        let mut flipped = frame.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x01;
        assert_rejected(&flipped);
    }
}

#[test]
fn formats_reply_direction() {
    // `>` ist Antwort (Kind::Reply), Flags und Inhalt wie bei `<`.
    let payload = [1u8, 2, 3];
    let frame = frame_v1(7, &payload, b'>');
    let mut parser = Parser::new();
    let mut ready = false;
    for byte in &frame {
        if parser.push(*byte) {
            ready = true;
        }
    }
    assert!(ready);
    let packet = parser.packet().expect("Antwort erkannt");
    assert_eq!(packet.version, Version::V1);
    assert_eq!(packet.kind, Kind::Reply);
    assert_eq!(packet.cmd, 7);
    assert_eq!(packet.payload, &payload);
    parser.reset();

    let frame = frame_v2_native(42, 0x5a, &payload, b'>');
    let mut parser = Parser::new();
    let mut ready = false;
    for byte in &frame {
        if parser.push(*byte) {
            ready = true;
        }
    }
    assert!(ready);
    let packet = parser.packet().expect("Antwort erkannt");
    assert_eq!(packet.version, Version::V2Native);
    assert_eq!(packet.kind, Kind::Reply);
    assert_eq!(packet.cmd, 42);
    assert_eq!(packet.flags, 0x5a);
    assert_eq!(packet.payload, &payload);
    parser.reset();
}

#[test]
fn formats_oversize_rejected() {
    // V1-Groesse 193 und V2-Groesse 193 werden wie im C verworfen.
    let payload = vec![0u8; 193];
    let frame = frame_v1(1, &payload, b'<');
    // Die Hilfsfunktion schreibt 193 als u8, also ist der Rahmen
    // selbst noch fehlerhaft; der Parser muss ihn verwerfen.
    assert!(!feed(&mut Parser::new(), &frame));

    // V2 nativ mit Groesse 193: CRC stimmt, aber die Groesse ist
    // ueber der Grenze.
    let mut rng = Rng::new(7);
    let mut payload = vec![0u8; 193];
    for byte in &mut payload {
        *byte = rng.byte();
    }
    let frame = frame_v2_native(1, 0, &payload, b'<');
    assert!(!feed(&mut Parser::new(), &frame));
}

#[test]
fn formats_idle_and_packet_lifecycle() {
    let mut parser = Parser::new();
    assert!(parser.is_idle());
    assert!(parser.packet().is_none());

    assert!(!parser.push(b'$'));
    assert!(!parser.is_idle());
    assert!(parser.packet().is_none());

    // Ungueltiges Byte nach `$` bringt den Parser zurueck in den
    // Ruhezustand.
    assert!(!parser.push(b'Z'));
    assert!(parser.is_idle());

    let frame = frame_v1(1, &[], b'<');
    let mut ready = false;
    for byte in &frame {
        if parser.push(*byte) {
            ready = true;
        }
    }
    assert!(ready);
    assert!(!parser.is_idle());
    assert!(parser.packet().is_some());
    parser.reset();
    assert!(parser.is_idle());
    assert!(parser.packet().is_none());
}

#[test]
fn fuzz_random_bytes_then_valid_v1() {
    let mut parser = Parser::new();
    let mut rng = Rng::new(1604);
    for _ in 0..1_000_000 {
        let byte = rng.byte();
        if parser.push(byte) {
            let _ = parser.packet();
            parser.reset();
        }
    }
    // 300 Fuellbytes 0x00, dann eine gueltige V1-Anfrage.
    for _ in 0..300 {
        if parser.push(0) {
            let _ = parser.packet();
            parser.reset();
        }
    }
    let payload = [0xaa, 0xbb];
    let frame = frame_v1(1, &payload, b'<');
    let mut ready = false;
    for byte in &frame {
        if parser.push(*byte) {
            ready = true;
        }
    }
    assert!(
        ready,
        "letzte Anfrage nach Fuzz und Fuellbytes nicht erkannt"
    );
    let packet = parser.packet().expect("letzte Anfrage erkannt");
    assert_eq!(packet.version, Version::V1);
    assert_eq!(packet.kind, Kind::Command);
    assert_eq!(packet.cmd, 1);
    assert_eq!(packet.flags, 0);
    assert_eq!(packet.payload, &payload);
}

/// Deterministisches Muster mit vielen verschiedenen Bytewerten.
fn pattern_payload(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 37 + 11) as u8).collect()
}

/// V2 ueber V1, in dem die V1-Groesse frei wahlbar ist. Die Daten-
/// groesse im V2-Kopf kann so von der V1-Groesse abweichen, wie
/// der C-Parser sie tatsaechlich prueft (nur der V2-Kopf wird
/// nach dem V1-Kopf ausgewertet).
fn raw_v2_over_v1(v1_size: u8, cmd: u16, flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut header = vec![flags];
    header.extend_from_slice(&cmd.to_le_bytes());
    header.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    let mut crc = crc8_dvb_s2_update(0, &header);
    crc = crc8_dvb_s2_update(crc, payload);
    let mut frame = vec![b'$', b'M', b'<', v1_size, 255];
    frame.extend_from_slice(&header);
    frame.extend_from_slice(payload);
    frame.push(crc);
    let mut xor = 0u8;
    for byte in &frame[3..] {
        xor ^= *byte;
    }
    frame.push(xor);
    frame
}

/// Prueft, dass `push` erst beim letzten Byte `true` liefert und
/// dass danach `packet()` die erwarteten Felder liefert.
fn check_frame(
    parser: &mut Parser,
    frame: &[u8],
    version: Version,
    kind: Kind,
    cmd: u16,
    flags: u8,
    payload: &[u8],
) {
    for (index, byte) in frame.iter().enumerate() {
        let ready = parser.push(*byte);
        if index + 1 < frame.len() {
            assert!(
                !ready,
                "push() true vor dem letzten Byte {index}: {frame:?}"
            );
        } else {
            assert!(ready, "push() false beim letzten Byte: {frame:?}");
        }
    }
    assert!(!parser.is_idle(), "nach Fertigstellung Idle: {frame:?}");
    let packet = parser.packet().expect("packet() nach push() == true");
    assert_eq!(packet.version, version);
    assert_eq!(packet.kind, kind);
    assert_eq!(packet.cmd, cmd);
    assert_eq!(packet.flags, flags);
    assert_eq!(packet.payload, payload);
    parser.reset();
    assert!(parser.is_idle());
    assert!(parser.packet().is_none());
}

fn corrupt(frame: &[u8], index: usize, mask: u8) -> Vec<u8> {
    let mut corrupted = frame.to_vec();
    corrupted[index] ^= mask;
    corrupted
}

#[test]
fn formats_exact_size_boundaries() {
    // V1: 192 akzeptiert, 193 verworfen, 0 und 1 akzeptiert.
    let payload192 = pattern_payload(192);
    check_frame(
        &mut Parser::new(),
        &frame_v1(42, &payload192, b'<'),
        Version::V1,
        Kind::Command,
        42,
        0,
        &payload192,
    );
    let payload193 = pattern_payload(193);
    assert_rejected(&frame_v1(1, &payload193, b'<'));
    check_frame(
        &mut Parser::new(),
        &frame_v1(9, &[], b'<'),
        Version::V1,
        Kind::Command,
        9,
        0,
        &[],
    );
    check_frame(
        &mut Parser::new(),
        &frame_v1(9, &[1], b'<'),
        Version::V1,
        Kind::Command,
        9,
        0,
        &[1],
    );

    // V2 nativ: 192 akzeptiert, 193 verworfen, 0 und 1 akzeptiert.
    let payload192 = pattern_payload(192);
    check_frame(
        &mut Parser::new(),
        &frame_v2_native(0x1234, 0xab, &payload192, b'<'),
        Version::V2Native,
        Kind::Command,
        0x1234,
        0xab,
        &payload192,
    );
    let payload193 = pattern_payload(193);
    assert_rejected(&frame_v2_native(1, 0, &payload193, b'<'));
    check_frame(
        &mut Parser::new(),
        &frame_v2_native(9, 3, &[], b'<'),
        Version::V2Native,
        Kind::Command,
        9,
        3,
        &[],
    );
    check_frame(
        &mut Parser::new(),
        &frame_v2_native(9, 3, &[1], b'<'),
        Version::V2Native,
        Kind::Command,
        9,
        3,
        &[1],
    );

    // V2 ueber V1: 186 Datenbytes ergeben V1-Groesse 192
    // (akzeptiert), 187 ergeben 193 (verworfen).
    let payload186 = pattern_payload(186);
    check_frame(
        &mut Parser::new(),
        &frame_v2_over_v1(0x1234, 0xab, &payload186, b'<'),
        Version::V2OverV1,
        Kind::Command,
        0x1234,
        0xab,
        &payload186,
    );
    let payload187 = pattern_payload(187);
    assert_rejected(&frame_v2_over_v1(1, 0, &payload187, b'<'));
    check_frame(
        &mut Parser::new(),
        &frame_v2_over_v1(9, 3, &[], b'<'),
        Version::V2OverV1,
        Kind::Command,
        9,
        3,
        &[],
    );
    check_frame(
        &mut Parser::new(),
        &frame_v2_over_v1(9, 3, &[1], b'<'),
        Version::V2OverV1,
        Kind::Command,
        9,
        3,
        &[1],
    );
}

#[test]
fn formats_v2_over_v1_inner_size_boundary() {
    // Die innere V2-Groesse 192 muss akzeptiert werden, 193
    // verworfen werden, unabhaengig von der aeusseren V1-Groesse.
    let payload192 = pattern_payload(192);
    check_frame(
        &mut Parser::new(),
        &raw_v2_over_v1(6, 0x1234, 0xab, &payload192),
        Version::V2OverV1,
        Kind::Command,
        0x1234,
        0xab,
        &payload192,
    );
    let payload191 = pattern_payload(191);
    check_frame(
        &mut Parser::new(),
        &raw_v2_over_v1(6, 0x1234, 0xab, &payload191),
        Version::V2OverV1,
        Kind::Command,
        0x1234,
        0xab,
        &payload191,
    );
    let payload193 = pattern_payload(193);
    assert_rejected(&raw_v2_over_v1(6, 0x1234, 0xab, &payload193));
    // Nach den 10 Kopfbytes (3 Praefix + 2 V1 + 5 V2) ist der
    // Parser bei innerer Groesse 193 schon wieder Idle.
    let mut parser = Parser::new();
    for byte in &raw_v2_over_v1(6, 1, 0, &payload193)[..10] {
        assert!(!parser.push(*byte));
    }
    assert!(parser.is_idle());
    assert!(parser.packet().is_none());
}

#[test]
fn formats_v2_frame_id_size_threshold() {
    // V1-Rahmen mit cmd 255 braucht Groesse >= 6 (V2-Kopf + CRC).
    // 0 bis 5 werden verworfen: nach den 5 Kopfbytes ist der
    // Parser schon wieder Idle.
    for size in [0u8, 1, 2, 3, 4, 5] {
        let mut parser = Parser::new();
        for byte in &[b'$', b'M', b'<', size, 255] {
            assert!(!parser.push(*byte));
        }
        assert!(
            parser.is_idle(),
            "V2-Rahmen mit Groesse {size} nicht verworfen"
        );
        assert!(parser.packet().is_none());
    }
    // Groesse 6: leerer V2-Inhalt, akzeptiert.
    check_frame(
        &mut Parser::new(),
        &raw_v2_over_v1(6, 0x1234, 0xab, &[]),
        Version::V2OverV1,
        Kind::Command,
        0x1234,
        0xab,
        &[],
    );
    // Groesse 7: ein Datenbyte, akzeptiert.
    check_frame(
        &mut Parser::new(),
        &raw_v2_over_v1(7, 0x1234, 0xab, &[0x55]),
        Version::V2OverV1,
        Kind::Command,
        0x1234,
        0xab,
        &[0x55],
    );
    // cmd 254 ist ein echter V1-Rahmen und kein V2-Rahmen.
    check_frame(
        &mut Parser::new(),
        &frame_v1(254, &[1, 2], b'<'),
        Version::V1,
        Kind::Command,
        254,
        0,
        &[1, 2],
    );
}

#[test]
fn formats_corrupt_header_and_payload_rejected() {
    // Gekippte Bytes in Kopf, Inhalt oder Pruefsumme werden
    // verworfen, weil die Pruefsummen ueber Kopf und Inhalt laufen.
    let payload = [10u8, 20, 30, 40];
    let v1 = frame_v1(17, &payload, b'<');
    assert_rejected(&corrupt(&v1, 4, 0x01)); // cmd
    assert_rejected(&corrupt(&v1, 5, 0x80)); // erstes Datenbyte
    assert_rejected(&corrupt(&v1, 8, 0x01)); // letztes Datenbyte
    assert_rejected(&corrupt(&v1, v1.len() - 1, 0x01)); // XOR

    let v2n = frame_v2_native(0x1234, 0xab, &payload, b'<');
    assert_rejected(&corrupt(&v2n, 3, 0x01)); // flags
    assert_rejected(&corrupt(&v2n, 4, 0x01)); // cmd niedrig
    assert_rejected(&corrupt(&v2n, 5, 0x01)); // cmd hoch
    assert_rejected(&corrupt(&v2n, 8, 0x80)); // erstes Datenbyte
    assert_rejected(&corrupt(&v2n, v2n.len() - 1, 0x01)); // CRC

    let v2o = frame_v2_over_v1(0x1234, 0xab, &payload, b'<');
    assert_rejected(&corrupt(&v2o, 5, 0x01)); // flags
    assert_rejected(&corrupt(&v2o, 6, 0x01)); // cmd niedrig
    assert_rejected(&corrupt(&v2o, 7, 0x01)); // cmd hoch
    assert_rejected(&corrupt(&v2o, 10, 0x80)); // erstes Datenbyte
    assert_rejected(&corrupt(&v2o, v2o.len() - 2, 0x01)); // CRC
    assert_rejected(&corrupt(&v2o, v2o.len() - 1, 0x01)); // XOR
}

#[test]
fn formats_checksum_failure_resyncs() {
    // Nach einer fehlerhaften Pruefsumme ist der Parser Idle und
    // erkennt die naechste gueltige Anfrage.
    let mut parser = Parser::new();
    let v1 = frame_v1(17, &[1, 2], b'<');
    let bad = corrupt(&v1, v1.len() - 1, 0x01);
    assert!(!feed(&mut parser, &bad));
    assert!(parser.is_idle());
    check_frame(&mut parser, &v1, Version::V1, Kind::Command, 17, 0, &[1, 2]);

    let mut parser = Parser::new();
    let v2n = frame_v2_native(0x1234, 0xab, &[1, 2], b'<');
    let bad = corrupt(&v2n, v2n.len() - 1, 0x01);
    assert!(!feed(&mut parser, &bad));
    assert!(parser.is_idle());
    check_frame(
        &mut parser,
        &v2n,
        Version::V2Native,
        Kind::Command,
        0x1234,
        0xab,
        &[1, 2],
    );

    let mut parser = Parser::new();
    let v2o = frame_v2_over_v1(0x1234, 0xab, &[1, 2], b'<');
    let bad_crc = corrupt(&v2o, v2o.len() - 2, 0x01);
    assert!(!feed(&mut parser, &bad_crc));
    assert!(parser.is_idle());
    let bad_xor = corrupt(&v2o, v2o.len() - 1, 0x01);
    assert!(!feed(&mut parser, &bad_xor));
    assert!(parser.is_idle());
    check_frame(
        &mut parser,
        &v2o,
        Version::V2OverV1,
        Kind::Command,
        0x1234,
        0xab,
        &[1, 2],
    );
}

#[test]
fn formats_reply_v2_over_v1_and_extremes() {
    // `>` ist auch bei V2 ueber V1 Antwort.
    check_frame(
        &mut Parser::new(),
        &frame_v2_over_v1(0xffff, 0xff, &[1, 2, 3], b'>'),
        Version::V2OverV1,
        Kind::Reply,
        0xffff,
        0xff,
        &[1, 2, 3],
    );
    check_frame(
        &mut Parser::new(),
        &frame_v2_over_v1(0, 0, &[], b'>'),
        Version::V2OverV1,
        Kind::Reply,
        0,
        0,
        &[],
    );
    check_frame(
        &mut Parser::new(),
        &frame_v2_native(0xffff, 0xff, &[1], b'<'),
        Version::V2Native,
        Kind::Command,
        0xffff,
        0xff,
        &[1],
    );
    check_frame(
        &mut Parser::new(),
        &frame_v2_native(0, 0, &[], b'<'),
        Version::V2Native,
        Kind::Command,
        0,
        0,
        &[],
    );
    check_frame(
        &mut Parser::new(),
        &frame_v1(0, &[], b'<'),
        Version::V1,
        Kind::Command,
        0,
        0,
        &[],
    );
    // Datenbytes, die wie Rahmenbytes aussehen, bleiben Inhalt.
    let special = [b'$', b'M', b'X', b'<', b'>', 0x00, 0xff, b'R', b'#'];
    check_frame(
        &mut Parser::new(),
        &frame_v1(5, &special, b'<'),
        Version::V1,
        Kind::Command,
        5,
        0,
        &special,
    );
    check_frame(
        &mut Parser::new(),
        &frame_v2_native(5, 7, &special, b'<'),
        Version::V2Native,
        Kind::Command,
        5,
        7,
        &special,
    );
    check_frame(
        &mut Parser::new(),
        &frame_v2_over_v1(5, 7, &special, b'<'),
        Version::V2OverV1,
        Kind::Command,
        5,
        7,
        &special,
    );
}

#[test]
fn formats_invalid_direction_and_oversize_header_go_idle() {
    // Ungueltige Richtung nach `M`/`X` bringt den Parser in den
    // Ruhezustand.
    let mut parser = Parser::new();
    for byte in b"$M?" {
        assert!(!parser.push(*byte));
    }
    assert!(parser.is_idle());
    check_frame(
        &mut parser,
        &frame_v1(1, &[], b'<'),
        Version::V1,
        Kind::Command,
        1,
        0,
        &[],
    );

    let mut parser = Parser::new();
    for byte in b"$X?" {
        assert!(!parser.push(*byte));
    }
    assert!(parser.is_idle());
    check_frame(
        &mut parser,
        &frame_v2_native(1, 0, &[], b'<'),
        Version::V2Native,
        Kind::Command,
        1,
        0,
        &[],
    );

    // V1-Kopf mit Groesse 193: Idle schon nach den 5 Kopfbytes.
    let mut parser = Parser::new();
    for byte in &[b'$', b'M', b'<', 193, 1] {
        assert!(!parser.push(*byte));
    }
    assert!(parser.is_idle());
    check_frame(
        &mut parser,
        &frame_v1(1, &[], b'<'),
        Version::V1,
        Kind::Command,
        1,
        0,
        &[],
    );

    // V2-Kopf mit Groesse 193: Idle schon nach den 8 Kopfbytes.
    let mut parser = Parser::new();
    let header = [b'$', b'X', b'<', 0, 1, 0, 193, 0];
    for byte in &header {
        assert!(!parser.push(*byte));
    }
    assert!(parser.is_idle());
    check_frame(
        &mut parser,
        &frame_v2_native(1, 0, &[], b'<'),
        Version::V2Native,
        Kind::Command,
        1,
        0,
        &[],
    );
}

/// C: `mspSerialProcess` startet nur mit `$`, und `$$` bricht den Rahmen ab.
#[test]
fn formats_frame_needs_exactly_one_dollar() {
    for frame in [
        frame_v1(1, &[1, 2], b'<'),
        frame_v2_native(0, 1, &[1, 2], b'<'),
    ] {
        let mut parser = Parser::new();
        for byte in &frame[1..] {
            assert!(!parser.push(*byte));
            assert!(parser.is_idle(), "ohne `$` muss der Parser ruhen");
        }
        assert!(!parser.push(b'$'));
        assert!(frame.iter().all(|byte| !parser.push(*byte)));
        assert!(parser.is_idle());
        assert_eq!(frame.iter().filter(|byte| parser.push(**byte)).count(), 1);
    }
}
