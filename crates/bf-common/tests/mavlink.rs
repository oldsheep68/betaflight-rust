// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, lib/modules/mavlink/mavlink_helpers.h
//! Vergleich der MAVLink-Rahmen mit der C-Bibliothek über `bf_oracle_fc`:
//! `pack` auf Kanal 0, `CParser` auf Kanal 1, damit sich die Zustände nicht mischen.

use bf_common::mavlink::{kind, Encoder, Kind, Message, Parser, MAX_FRAME, MAX_PAYLOAD};
use bf_oracle::Rng;
use bf_oracle_fc::mavlink::{pack, CMessage, CParser};
use bf_oracle_fc::Fc;

/// C: crc_accumulate, checksum.h:35 (für den Rahmenbau im Test)
fn crc_accumulate(data: u8, crc: u16) -> u16 {
    let tmp = data ^ ((crc & 0xFF) as u8);
    let tmp = tmp ^ (tmp << 4);
    (crc >> 8) ^ ((tmp as u16) << 8) ^ ((tmp as u16) << 3) ^ ((tmp as u16) >> 4)
}

/// Prüfsumme über `body` (alles nach dem Startbyte) plus CRC-Zusatz.
/// C: crc_calculate, crc_accumulate_buffer, crc_accumulate
fn crc_of(body: &[u8], extra: u8) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in body {
        crc = crc_accumulate(b, crc);
    }
    crc_accumulate(extra, crc)
}

/// Körper eines Rahmens der Version 2 (alles nach dem Startbyte). C: _mav_header_pack
#[allow(clippy::too_many_arguments)]
fn body_v2(
    len: u8,
    incompat: u8,
    seq: u8,
    sysid: u32,
    compid: u8,
    msgid: u32,
    target: u32,
    payload: &[u8],
) -> Vec<u8> {
    let mut b = Vec::with_capacity(payload.len() + 14);
    b.push(len);
    b.push(incompat);
    b.push(0); // compat
    b.push(seq);
    b.push(sysid as u8);
    if incompat & 0x02 != 0 {
        b.extend_from_slice(&sysid.to_le_bytes()[1..]);
    }
    b.push(compid);
    b.extend_from_slice(&msgid.to_le_bytes()[..3]);
    if incompat & 0x04 != 0 {
        b.extend_from_slice(&target.to_le_bytes());
    }
    assert_eq!(payload.len(), len as usize);
    b.extend_from_slice(payload);
    b
}

/// Körper eines Rahmens der Version 1.
fn body_v1(len: u8, seq: u8, sysid: u8, compid: u8, msgid: u8, payload: &[u8]) -> Vec<u8> {
    let mut b = vec![len, seq, sysid, compid, msgid];
    assert_eq!(payload.len(), len as usize);
    b.extend_from_slice(payload);
    b
}

/// Baut einen Rahmen um `body`. `crc` überschreibt die Prüfbytes (sonst richtig gerechnet mit
/// `extra`); `signature` hängt 13 Bytes an.
fn build(
    stx: u8,
    body: &[u8],
    extra: u8,
    crc: Option<(u8, u8)>,
    signature: Option<&[u8; 13]>,
) -> Vec<u8> {
    let sum = crc_of(body, extra);
    let (lo, hi) = crc.unwrap_or((sum as u8, (sum >> 8) as u8));
    let mut out = Vec::with_capacity(body.len() + 15);
    out.push(stx);
    out.extend_from_slice(body);
    out.push(lo);
    out.push(hi);
    if let Some(sig) = signature {
        out.extend_from_slice(sig);
    }
    out
}

/// Prüfbytes, die sicher falsch sind und deren letztes Byte nicht 0xFD ist.
fn wrong_crc(body: &[u8], extra: u8) -> (u8, u8) {
    let sum = crc_of(body, extra);
    let hi = match (sum >> 8) as u8 {
        0xFD => 0x00,
        h => h,
    };
    ((sum as u8) ^ 0xFF, hi)
}

/// Vorspann nach einem Neustart mit stehender V1-Kennung: ein verworfener Version-1-Rahmen
/// mit bekannter Nummer und falscher Prüfsumme, dessen letztes Byte nicht 0xFD ist.
fn v1_prelude(rng: &mut Rng) -> Vec<u8> {
    let body = body_v1(
        0,
        rng.next_u32() as u8,
        rng.next_u32() as u8,
        rng.next_u32() as u8,
        0,
        &[],
    );
    let (lo, hi) = wrong_crc(&body, kind::HEARTBEAT.crc_extra);
    let mut out = body;
    out.push(lo);
    out.push(hi);
    out
}

/// Vergleicht eine Nachricht mit der C-Nachricht. C füllt die Nutzdaten ab der empfangenen
/// Länge bis zur vollen Länge der Art mit 0 auf und lässt danach alte Bytes stehen; verglichen
/// wird nur, was beide Seiten bestimmen: empfangene Bytes und die Nullfolge bis zur Art-Länge.
fn assert_msg_eq(r: &Message, c: &CMessage, k: Kind) {
    assert_eq!(r.id, c.id, "Nummer");
    assert_eq!(r.sysid, c.sysid, "System");
    assert_eq!(r.compid, c.compid, "Gerät");
    assert_eq!(r.len, c.len, "Länge");
    let determined = (r.len as usize).max(k.len as usize).min(MAX_PAYLOAD);
    for (i, (a, b)) in r
        .payload
        .iter()
        .zip(c.payload.iter())
        .take(determined)
        .enumerate()
    {
        assert_eq!(a, b, "Nutzdatenbyte {i} bei Art {}", k.id);
    }
}

/// Ein Byte durch beide Zerleger.
struct Both<'a> {
    rust: Parser,
    c: CParser<'a>,
    /// Gültige Nachrichten je Art aus [`kind::ALL`]
    valid: [u32; 7],
    pos: usize,
    recent: Vec<u8>,
    frame: usize,
}

impl<'a> Both<'a> {
    fn new(fc: &'a Fc) -> Self {
        Self {
            rust: Parser::default(),
            c: CParser::new(fc, 1),
            valid: [0; 7],
            pos: 0,
            recent: Vec::new(),
            frame: 0,
        }
    }

    fn push(&mut self, byte: u8) {
        self.pos += 1;
        self.recent.push(byte);
        if self.recent.len() > 40 {
            self.recent.remove(0);
        }
        let r = self.rust.push(byte);
        let cm = self.c.push(byte);
        match (r, cm) {
            (Some(r), Some(cm)) => {
                let k = kind::lookup(r.id).expect("Rust meldet nur Arten aus kind");
                assert_msg_eq(&r, &cm, k);
                if let Some(i) = kind::ALL.iter().position(|x| x.id == r.id) {
                    self.valid[i] += 1;
                }
            }
            (Some(r), None) => panic!(
                "Rust meldet Art {} bei Byte {} (Rahmen {}), zuletzt: {:02x?}",
                r.id, self.pos, self.frame, self.recent
            ),
            (None, Some(cm)) => {
                // C-Nachrichten mit Nummern ausserhalb von `kind` überspringen
                assert!(
                    kind::lookup(cm.id).is_none(),
                    "C meldet Art {} bei Byte {}, zuletzt: {:02x?}",
                    cm.id,
                    self.pos,
                    self.recent
                );
            }
            (None, None) => {}
        }
    }
}

/// 13 Signaturbytes ohne 0xFD/0xFE: Bei falscher Prüfsumme endet der Rahmen am
/// zweiten Prüfbyte (C: mavlink_parse_char), die Signaturbytes werden dann als
/// normale Bytes gelesen und dürften keinen Rahmen beginnen.
fn clean_sig(rng: &mut Rng) -> [u8; 13] {
    let mut s = [0u8; 13];
    rng.bytes(&mut s);
    for b in s.iter_mut() {
        if *b == 0xFD || *b == 0xFE {
            *b = 0x00;
        }
    }
    s
}

/// Rahmen mit einer Nummer ausserhalb von `kind`. Das letzte Byte ist nie 0xFD (ausser bei
/// für C gültiger Prüfsumme), damit C und Rust danach im gleichen Zustand sind.
fn unknown_frame(rng: &mut Rng, i: usize) -> Vec<u8> {
    let seq = rng.next_u32() as u8;
    let compid = rng.next_u32() as u8;
    match (i / 20) % 3 {
        0 | 1 => {
            // Für C gültige Prüfsumme (C kennt diese Nummern): C meldet sie, der Vergleich
            // überspringt sie
            let (id, extra) = if (i / 20).is_multiple_of(3) {
                (148u32, 178u8)
            } else {
                (253u32, 83u8)
            };
            let len = rng.next_u32() as u8;
            let mut p = vec![0u8; len as usize];
            rng.bytes(&mut p);
            let body = body_v2(len, 0, seq, 1, compid, id, 0, &p);
            build(0xFD, &body, extra, None, None)
        }
        2 => {
            // Unbekannte Nummer, falsche Prüfsumme, letztes Prüfbyte nicht 0xFD.
            // Bei falscher Prüfsumme endet der Rahmen am zweiten Prüfbyte (C:
            // mavlink_parse_char), die Signaturbytes gelten als normale Bytes und
            // enthalten darum kein 0xFD/0xFE.
            let mut id = rng.next_u32() & 0xFF_FFFF;
            while kind::lookup(id).is_some() {
                id = rng.next_u32() & 0xFF_FFFF;
            }
            let len = rng.next_u32() as u8;
            let mut p = vec![0u8; len as usize];
            rng.bytes(&mut p);
            let signed = rng.next_u32().is_multiple_of(2);
            let incompat = if signed { 0x01 } else { 0 };
            let body = body_v2(len, incompat, seq, 1, compid, id, 0, &p);
            let (lo, hi) = wrong_crc(&body, 0);
            let sig = if signed { Some(clean_sig(rng)) } else { None };
            build(0xFD, &body, 0, Some((lo, hi)), sig.as_ref())
        }
        _ => {
            // Version 1 mit unbekannter Nummer (112..255, keine Art aus `kind`)
            let id = 112 + (rng.next_u32() % 144) as u8;
            let len = rng.next_u32() as u8;
            let mut p = vec![0u8; len as usize];
            rng.bytes(&mut p);
            let body = body_v1(len, seq, 1, compid, id, &p);
            let (lo, hi) = wrong_crc(&body, 0);
            build(0xFE, &body, 0, Some((lo, hi)), None)
        }
    }
}

/// Bytes für einen Rahmen samt Vorspann (nach einem Neustart) oder Nullen (nach dem
/// Abschneiden). Rezept und Art wechseln mit `i`; jedes Rezept lässt beide Zerleger am Ende
/// in Ruhe (Idle), damit der nächste Rahmen sauber beginnt.
fn gen_frame(fc: &Fc, rng: &mut Rng, i: usize) -> Vec<u8> {
    let k = kind::ALL[i % kind::ALL.len()];
    let seq = rng.next_u32() as u8;
    let compid = rng.next_u32() as u8;
    let payload = |rng: &mut Rng, len: usize| {
        let mut p = vec![0u8; len];
        rng.bytes(&mut p);
        p
    };
    match i % 20 {
        0 => {
            // Gültig, von C gepackt (Kanal 0)
            let targets = [0u32, 7, 255, 256, 0x01020304];
            let target = targets[(i / 20) % targets.len()];
            let p = payload(rng, k.len as usize);
            pack(fc, 0, k.id, k.crc_extra, target, &p)
        }
        1 => {
            // System 32 Bit (incompat 0x02)
            let sysid = rng.next_u32();
            let p = payload(rng, k.len as usize);
            let body = body_v2(k.len, 0x02, seq, sysid, compid, k.id, 0, &p);
            build(0xFD, &body, k.crc_extra, None, None)
        }
        2 => {
            // Ziel 32 Bit (incompat 0x04)
            let target = rng.next_u32();
            let p = payload(rng, k.len as usize);
            let body = body_v2(k.len, 0x04, seq, 1, compid, k.id, target, &p);
            build(0xFD, &body, k.crc_extra, None, None)
        }
        3 | 4 => {
            // Signatur (0x01, 13 Bytes am Ende); Rezept 4 mit allen Flags
            let incompat = if i % 20 == 3 { 0x01 } else { 0x07 };
            let sysid = if incompat & 0x02 != 0 {
                rng.next_u32()
            } else {
                1
            };
            let target = if incompat & 0x04 != 0 {
                rng.next_u32()
            } else {
                0
            };
            let p = payload(rng, k.len as usize);
            let body = body_v2(k.len, incompat, seq, sysid, compid, k.id, target, &p);
            let mut sig = [0u8; 13];
            rng.bytes(&mut sig);
            build(0xFD, &body, k.crc_extra, None, Some(&sig))
        }
        5 => {
            // Länge 0
            let body = body_v2(0, 0, seq, 1, compid, k.id, 0, &[]);
            build(0xFD, &body, k.crc_extra, None, None)
        }
        6 => {
            // Kürzer als die Art
            let len = (rng.next_u32() % k.len as u32) as u8;
            let p = payload(rng, len as usize);
            let body = body_v2(len, 0, seq, 1, compid, k.id, 0, &p);
            build(0xFD, &body, k.crc_extra, None, None)
        }
        7 => {
            // Länger als die Art, bis 255
            let len = (k.len as u32 + 1 + rng.next_u32() % (255 - k.len as u32)) as u8;
            let p = payload(rng, len as usize);
            let body = body_v2(len, 0, seq, 1, compid, k.id, 0, &p);
            build(0xFD, &body, k.crc_extra, None, None)
        }
        8 => {
            // Version 1
            let p = payload(rng, k.len as usize);
            let body = body_v1(k.len, seq, 1, compid, k.id as u8, &p);
            build(0xFE, &body, k.crc_extra, None, None)
        }
        9 => {
            // Version 1, Länge 0
            let body = body_v1(0, seq, 1, compid, k.id as u8, &[]);
            build(0xFE, &body, k.crc_extra, None, None)
        }
        10 => {
            // Version 1, beliebige Länge bis 255
            let len = rng.next_u32() as u8;
            let p = payload(rng, len as usize);
            let body = body_v1(len, seq, 1, compid, k.id as u8, &p);
            build(0xFE, &body, k.crc_extra, None, None)
        }
        11 => {
            // Falsche Prüfsumme
            let p = payload(rng, k.len as usize);
            let body = body_v2(k.len, 0, seq, 1, compid, k.id, 0, &p);
            let (lo, hi) = wrong_crc(&body, k.crc_extra);
            build(0xFD, &body, k.crc_extra, Some((lo, hi)), None)
        }
        12 => {
            // Falsche Prüfsumme, letztes Prüfbyte 0xFD: Neustart, dann Vorspann zur Ruhe
            let p = payload(rng, k.len as usize);
            let body = body_v2(k.len, 0, seq, 1, compid, k.id, 0, &p);
            let sum = crc_of(&body, k.crc_extra);
            let mut out = build(
                0xFD,
                &body,
                k.crc_extra,
                Some(((sum as u8) ^ 0xFF, 0xFD)),
                None,
            );
            out.extend_from_slice(&[0x00, 0x08]);
            out
        }
        13 => {
            // Version 1, falsche Prüfsumme mit letztem Prüfbyte 0xFD: Neustart mit stehender
            // V1-Kennung, dann ein verworfener V1-Rahmen als Vorspann
            let p = payload(rng, k.len as usize);
            let body = body_v1(k.len, seq, 1, compid, k.id as u8, &p);
            let sum = crc_of(&body, k.crc_extra);
            let mut out = build(
                0xFE,
                &body,
                k.crc_extra,
                Some(((sum as u8) ^ 0xFF, 0xFD)),
                None,
            );
            out.extend_from_slice(&v1_prelude(rng));
            out
        }
        14 => {
            // Gültige Prüfsumme, deren letztes Prüfbyte 0xFD ist
            let mut p = vec![0u8; k.len as usize];
            let body = loop {
                rng.bytes(&mut p);
                let b = body_v2(k.len, 0, seq, 1, compid, k.id, 0, &p);
                if (crc_of(&b, k.crc_extra) >> 8) as u8 == 0xFD {
                    break b;
                }
            };
            if (i / 20).is_multiple_of(2) {
                let mut sig = [0u8; 13];
                rng.bytes(&mut sig);
                build(0xFD, &body, k.crc_extra, None, Some(&sig))
            } else {
                build(0xFD, &body, k.crc_extra, None, None)
            }
        }
        15 => {
            // Unverstandenes incompat-Flag (0x08): Abbruch
            vec![0xFD, rng.next_u32() as u8, 0x08]
        }
        16 => {
            // Signatur bei falscher Prüfsumme: der Rahmen endet am zweiten
            // Prüfbyte (C: mavlink_parse_char), die Signaturbytes werden als
            // normale Bytes gelesen und beginnen darum keinen Rahmen.
            let p = payload(rng, k.len as usize);
            let body = body_v2(k.len, 0x01, seq, 1, compid, k.id, 0, &p);
            let (lo, hi) = wrong_crc(&body, k.crc_extra);
            build(
                0xFD,
                &body,
                k.crc_extra,
                Some((lo, hi)),
                Some(&clean_sig(rng)),
            )
        }
        17 => {
            // Wie 16, aber letztes Prüfbyte 0xFD: Neustart am zweiten Prüfbyte.
            // Das folgende Signaturbyte 0x08 lässt den angefangenen Rahmen an
            // den incompat-Flags abbrechen, der Rest beginnt keinen Rahmen.
            let p = payload(rng, k.len as usize);
            let body = body_v2(k.len, 0x01, seq, 1, compid, k.id, 0, &p);
            let sum = crc_of(&body, k.crc_extra);
            let mut sig = clean_sig(rng);
            sig[1] = 0x08;
            build(
                0xFD,
                &body,
                k.crc_extra,
                Some(((sum as u8) ^ 0xFF, 0xFD)),
                Some(&sig),
            )
        }
        18 => {
            // Abgeschnitten, dann Nullen bis zur Ruhe
            let len = rng.next_u32() as u8;
            let p = payload(rng, len as usize);
            let incompat = [0x00, 0x01, 0x02, 0x04, 0x07][(rng.next_u32() % 5) as usize];
            let sysid = if incompat & 0x02 != 0 {
                rng.next_u32()
            } else {
                1
            };
            let target = if incompat & 0x04 != 0 {
                rng.next_u32()
            } else {
                0
            };
            let body = body_v2(len, incompat, seq, sysid, compid, k.id, target, &p);
            let mut sig = [0u8; 13];
            rng.bytes(&mut sig);
            let full = build(
                0xFD,
                &body,
                k.crc_extra,
                None,
                (incompat & 0x01 != 0).then_some(&sig),
            );
            let cut = 1 + rng.next_u32() as usize % (full.len() - 1);
            let mut out = full[..cut].to_vec();
            out.extend_from_slice(&[0u8; 300]);
            out
        }
        _ => unknown_frame(rng, i),
    }
}

#[test]
fn encode_matches_c() {
    let fc = Fc::full();
    let mut rng = Rng::new(1621);
    let kinds = [
        kind::HEARTBEAT,
        kind::PING,
        kind::RC_CHANNELS_OVERRIDE,
        kind::COMMAND_INT,
        kind::COMMAND_LONG,
        kind::RADIO_STATUS,
        kind::TIMESYNC,
        Kind {
            id: 148,
            len: 78,
            crc_extra: 178,
        },
        Kind {
            id: 253,
            len: 54,
            crc_extra: 83,
        },
    ];
    let targets = [0u32, 7, 255, 256, 0x01020304];
    let mut enc = Encoder::default();
    let mut out = [0u8; MAX_FRAME];
    // 300 Rahmen hintereinander, die Laufnummer läuft über
    for i in 0..300usize {
        let k = kinds[i % kinds.len()];
        let target = targets[(i / kinds.len()) % targets.len()];
        let mut payload = vec![0u8; k.len as usize];
        match i % 3 {
            0 => rng.bytes(&mut payload),
            1 => {} // alles 0
            _ => {
                // nur letztes Byte 0
                rng.bytes(&mut payload);
                if let Some(last) = payload.last_mut() {
                    *last = 0;
                }
            }
        }
        let n = enc.encode(k, target, |w| w.data(&payload), &mut out);
        let expected = pack(&fc, 0, k.id, k.crc_extra, target, &payload);
        assert_eq!(
            &out[..n],
            expected.as_slice(),
            "Rahmen {i}: Art {}, Ziel {target:#x}",
            k.id
        );
    }
}

#[test]
fn parser_matches_c_over_frames() {
    let fc = Fc::full();
    let mut both = Both::new(&fc);
    let mut rng = Rng::new(1622);
    for i in 0..20_000usize {
        both.frame = i;
        let bytes = gen_frame(&fc, &mut rng, i);
        for &b in &bytes {
            both.push(b);
        }
    }
    for (n, k) in both.valid.iter().zip(kind::ALL.iter()) {
        assert!(*n >= 200, "Art {} nur {n} gültige Nachrichten", k.id);
    }
}

#[test]
fn parser_matches_c_over_garbage() {
    let fc = Fc::full();
    let mut both = Both::new(&fc);
    let mut rng = Rng::new(1623);
    const SPECIAL: [u8; 4] = [0xFD, 0xFE, 0, 9];
    for i in 0..2_000_000u32 {
        let byte = if i % 8 == 7 {
            SPECIAL[(rng.next_u32() % 4) as usize]
        } else {
            rng.next_u32() as u8
        };
        both.push(byte);
    }
}

/// Aufgabe T-1622: Nummern ausserhalb von `kind` werden bis zum Ende gelesen und verworfen;
/// danach beginnt der Zerleger von vorn, auch wenn das letzte Byte 0xFD ist (C begänne hier
/// sofort einen neuen Rahmen).
#[test]
fn unknown_id_discarded_without_restart() {
    let mut p = Parser::default();
    // Rahmen mit unbekannter Nummer, falscher Prüfsumme, letztes Byte 0xFD
    let body = body_v2(1, 0, 0, 1, 1, 0x123456, 0, &[0xAA]);
    let frame = build(0xFD, &body, 0, Some((0x00, 0xFD)), None);
    for &b in &frame {
        assert!(p.push(b).is_none());
    }
    // Ein gültiger HEARTBEAT danach wird erkannt: das 0xFD hat keinen neuen Rahmen begonnen
    let payload = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
    let hb = build(
        0xFD,
        &body_v2(9, 0, 0, 1, 1, 0, 0, &payload),
        kind::HEARTBEAT.crc_extra,
        None,
        None,
    );
    let mut found = None;
    for &b in &hb {
        if let Some(m) = p.push(b) {
            found = Some(m);
        }
    }
    let m = found.expect("HEARTBEAT nach unbekannter Nummer");
    assert_eq!(m.id, kind::HEARTBEAT.id);
    assert_eq!(m.len, 9);
    assert_eq!(&m.payload[..9], &payload);
}

/// Aufgabe T-1622: falsche Prüfsumme einer bekannten Art — mit letztem Byte 0xFD beginnt
/// sofort ein neuer Rahmen (wie in C).
#[test]
fn bad_crc_of_known_kind_restarts_on_stx() {
    let mut p = Parser::default();
    let payload = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
    let body = body_v2(9, 0, 0, 1, 1, 0, 0, &payload);
    let sum = crc_of(&body, kind::HEARTBEAT.crc_extra);
    // lo verdreht (sicher falsch), hi = 0xFD
    let bad = build(
        0xFD,
        &body,
        kind::HEARTBEAT.crc_extra,
        Some(((sum as u8) ^ 0xFF, 0xFD)),
        None,
    );
    for &b in &bad {
        assert!(p.push(b).is_none());
    }
    // Der Körper ohne Startbyte: das 0xFD des schlechten Rahmens gilt als Startbyte
    let mut rest = body.clone();
    rest.push(sum as u8);
    rest.push((sum >> 8) as u8);
    let mut found = None;
    for &b in &rest {
        if let Some(m) = p.push(b) {
            found = Some(m);
        }
    }
    let m = found.expect("Neustart nach letztem Byte 0xFD");
    assert_eq!(m.id, kind::HEARTBEAT.id);
    assert_eq!(&m.payload[..9], &payload);
}

/// Aufgabe T-1622: beim Neustart nach falscher Prüfsumme bleibt die Kennung für Version 1
/// stehen (wie in C); der folgende Körper wird als Version 1 gelesen.
#[test]
fn restart_keeps_v1_flag() {
    let mut p = Parser::default();
    let payload = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
    let body = body_v1(9, 0, 1, 1, 0, &payload);
    let sum = crc_of(&body, kind::HEARTBEAT.crc_extra);
    let bad = build(
        0xFE,
        &body,
        kind::HEARTBEAT.crc_extra,
        Some(((sum as u8) ^ 0xFF, 0xFD)),
        None,
    );
    for &b in &bad {
        assert!(p.push(b).is_none());
    }
    // Körper ohne Startbyte; nur als Version 1 gelesen ein gültiger Rahmen
    let mut rest = body.clone();
    rest.push(sum as u8);
    rest.push((sum >> 8) as u8);
    let mut found = None;
    for &b in &rest {
        if let Some(m) = p.push(b) {
            found = Some(m);
        }
    }
    let m = found.expect("Version-1-Rahmen nach Neustart");
    assert_eq!(m.id, kind::HEARTBEAT.id);
    assert_eq!(m.sysid, 1);
    assert_eq!(&m.payload[..9], &payload);
}

/// Nutzdaten über [`MAX_PAYLOAD`] zählen für Länge und Prüfsumme, werden aber nicht
/// gespeichert.
#[test]
fn payload_beyond_max_counted_not_stored() {
    let mut p = Parser::default();
    let payload: Vec<u8> = (0..100u8).collect();
    let body = body_v2(100, 0, 0, 1, 1, 0, 0, &payload);
    let frame = build(0xFD, &body, kind::HEARTBEAT.crc_extra, None, None);
    let mut found = None;
    for &b in &frame {
        if let Some(m) = p.push(b) {
            found = Some(m);
        }
    }
    let m = found.expect("Nachricht mit 100 Nutzdatenbytes");
    assert_eq!(m.len, 100);
    for (i, b) in m.payload.iter().enumerate() {
        assert_eq!(*b, i as u8, "Byte {i}");
    }
}

/// Nicht empfangene Bytes sind 0.
#[test]
fn short_payload_zero_filled() {
    let mut p = Parser::default();
    let body = body_v2(3, 0, 0, 1, 1, 0, 0, &[7, 8, 9]);
    let frame = build(0xFD, &body, kind::HEARTBEAT.crc_extra, None, None);
    let mut found = None;
    for &b in &frame {
        if let Some(m) = p.push(b) {
            found = Some(m);
        }
    }
    let m = found.expect("kurzer HEARTBEAT");
    assert_eq!(m.len, 3);
    assert_eq!(&m.payload[..3], &[7, 8, 9]);
    assert!(m.payload[3..].iter().all(|&b| b == 0));
}

/// Gegenprüfung T-5622: Bei falscher Prüfsumme und Signatur-Flag bleibt in C
/// `msg_received == MAVLINK_FRAMING_BAD_CRC` stehen, worauf `mavlink_parse_char` den
/// Zerleger sofort zurücksetzt (der Zustand SIGNATURE_WAIT_BAD_CRC ist dabei flüchtig).
/// Die Signaturbytes gelten darum als normale Bytes: Ein in der Signatur verborgener
/// gültiger Rahmen wird von beiden Zerlegern gefunden.
#[test]
fn bad_crc_signed_signature_bytes_are_normal() {
    let fc = Fc::full();
    let mut both = Both::new(&fc);
    // Außenrahmen: HEARTBEAT, Signatur-Flag, falsche Prüfsumme
    let payload = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
    let body = body_v2(9, 0x01, 7, 1, 1, 0, 0, &payload);
    let (lo, hi) = wrong_crc(&body, kind::HEARTBEAT.crc_extra);
    // Signatur: ein vollständiger gültiger Rahmen (Länge 0) plus ein Abschlussbyte
    let inner = build(
        0xFD,
        &body_v2(0, 0, 9, 1, 1, 0, 0, &[]),
        kind::HEARTBEAT.crc_extra,
        None,
        None,
    );
    let mut sig = [0u8; 13];
    sig[..12].copy_from_slice(&inner);
    let frame = build(
        0xFD,
        &body,
        kind::HEARTBEAT.crc_extra,
        Some((lo, hi)),
        Some(&sig),
    );
    for &b in &frame {
        both.push(b);
    }
    assert_eq!(
        both.valid[0], 1,
        "verborgerner Rahmen in der Signatur wurde nicht von beiden gefunden"
    );
    // Beide Zerleger sind danach in Ruhe; ein folgender Rahmen wird von beiden gemeldet
    let payload = [9u8, 8, 7, 6, 5, 4, 3, 2, 1];
    let hb = build(
        0xFD,
        &body_v2(9, 0, 3, 1, 1, 0, 0, &payload),
        kind::HEARTBEAT.crc_extra,
        None,
        None,
    );
    for &b in &hb {
        both.push(b);
    }
    assert_eq!(
        both.valid[0], 2,
        "folgender Rahmen nicht von beiden gemeldet"
    );
}

/// Gegenprüfung T-5622: Bei richtiger Prüfsumme und Signatur-Flag liest C die 13
/// Signaturbytes (MAVLINK_PARSE_STATE_SIGNATURE_WAIT) und meldet erst danach. Ein in der
/// Signatur verborgener gültiger Rahmen wird von keinem Zerleger gefunden.
#[test]
fn good_crc_signed_signature_is_not_parsed() {
    let fc = Fc::full();
    let mut both = Both::new(&fc);
    // Außenrahmen: HEARTBEAT, Signatur-Flag, richtige Prüfsumme
    let payload = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
    let body = body_v2(9, 0x01, 7, 1, 1, 0, 0, &payload);
    // Signatur: ein vollständiger gültiger Rahmen (Länge 0) plus ein Abschlussbyte
    let inner = build(
        0xFD,
        &body_v2(0, 0, 9, 1, 1, 0, 0, &[]),
        kind::HEARTBEAT.crc_extra,
        None,
        None,
    );
    let mut sig = [0u8; 13];
    sig[..12].copy_from_slice(&inner);
    let frame = build(0xFD, &body, kind::HEARTBEAT.crc_extra, None, Some(&sig));
    for &b in &frame {
        both.push(b);
    }
    // Nur der Außenrahmen wurde gemeldet (am letzten Signaturbyte), der verborgene nicht
    assert_eq!(
        both.valid[0], 1,
        "Signatur wurde gelesen statt als Signatur verbraucht"
    );
}
