// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die SimonK-Bootloader-Ansprache (STK500v2) mit dem C-Original
//! `serial_4way_stk500v2.c`: jeder Vorgang mit Kennung 0x930A und 0x940B, ohne
//! Regler und an einem BLHeli-Regler, alle Längen und Adressen, jede Störung an
//! jeder Anfrage eines Vorgangs, dazu 100 zufällige Abläufe. Nur Rust prüft
//! Antworten, die über den Puffer hinaus langen (F-092), und die Startzeiten
//! kurz vor dem Überlauf von `micros` (F-093).

use bf_io::esc4way::simonk::Simonk;
use bf_io::esc4way::Link;
use bf_oracle::Rng;
use bf_oracle_fc::esc4way::{Bench, Bootloader, CEsc, EscCall, Fault, LineOp, SimEsc};
use std::collections::VecDeque;

const SIMONK_A: Bootloader = Bootloader::Simonk(0x930A);
const SIMONK_B: Bootloader = Bootloader::Simonk(0x940B);
const MISSING: Bootloader = Bootloader::Missing;
/// Ein BLHeli-Regler antwortet auf das STK500v2-Protokoll nicht.
const BLHELI: Bootloader = Bootloader::Blheli(0x930A);

/// Startzeit der Vergleichsläufe; weit vom Überlauf der Uhr entfernt.
const START: u64 = 1_000_000;

/// Rust und C an je einem gleich eingerichteten Prüfstand, Regler am Motor 0.
/// Ein `Simonk` für den ganzen Ablauf, wie die statischen Variablen in C.
struct Both {
    c: CEsc,
    r: Bench,
    simonk: Simonk,
}

impl Both {
    fn new(start: u64, kind: Bootloader) -> Self {
        let escs = vec![SimEsc::new(kind)];
        Self {
            c: CEsc::new(Bench::new(start, escs.clone(), &[]), true),
            r: Bench::new(start, escs, &[]),
            simonk: Simonk::default(),
        }
    }

    /// Ein Vorgang auf beiden Seiten. Ergebnis, `info` und Puffer müssen gleich sein;
    /// am Ende prüft [`Both::assert_same`] Flanken, Speicher und Zeit.
    fn call(
        &mut self,
        what: EscCall,
        info: &mut [u8; 4],
        addr: u16,
        len: u8,
        buf: &mut [u8; 256],
    ) -> u8 {
        let mut info_c = *info;
        let mut buf_c = *buf;
        let result_c = self.c.call(what, 0, &mut info_c, addr, len, &mut buf_c);
        let [hi, lo] = addr.to_be_bytes();
        let mut buf_r = *buf;
        let (result_r, info_r) = {
            let mut link = Link {
                line: &mut self.r.line,
                esc: 0,
                info: *info,
            };
            let s = &mut self.simonk;
            let result_r = match what {
                EscCall::StkSignOn => u8::from(s.sign_on(&mut link)),
                EscCall::StkConnect => u8::from(s.connect(&mut link)),
                EscCall::StkChipErase => u8::from(s.chip_erase(&mut link)),
                EscCall::StkReadFlash => {
                    u8::from(s.read_flash(&mut link, [hi, lo], len, &mut buf_r))
                }
                EscCall::StkReadEeprom => {
                    u8::from(s.read_eeprom(&mut link, [hi, lo], len, &mut buf_r))
                }
                EscCall::StkWriteFlash => u8::from(s.write_flash(&mut link, [hi, lo], len, &buf_r)),
                EscCall::StkWriteEeprom => {
                    u8::from(s.write_eeprom(&mut link, [hi, lo], len, &buf_r))
                }
                other => panic!("kein SimonK-Vorgang: {other:?}"),
            };
            (result_r, link.info)
        };
        assert_eq!(
            result_r, result_c,
            "Ergebnis bei {what:?} (addr {addr:#06x}, len {len})"
        );
        assert_eq!(info_r, info_c, "info bei {what:?}");
        assert_eq!(buf_r, buf_c, "Puffer bei {what:?}");
        assert!(!self.c.overrun, "C schrieb über den Puffer hinaus");
        *info = info_r;
        *buf = buf_r;
        result_r
    }

    /// Störungen für die nächsten Anfragen des Reglers setzen, auf beiden Seiten gleich.
    fn set_faults(&mut self, faults: &[Fault]) {
        let deque: VecDeque<Fault> = faults.iter().copied().collect();
        self.r.line.escs[0].faults = deque.clone();
        self.c.bench.line.escs[0].faults = deque;
    }

    fn assert_same(&self) {
        self.r.assert_same(&self.c.bench);
    }
}

/// Alle Störungen der Aufgabenliste: `Late` mit 100, 400, 600, 30 000 und 40 000 µs,
/// `Cut` nach 0 bis 12 Bytes, `Status` 1 und 0xC0, dazu `Silent` und `BadChecksum`.
fn faults() -> Vec<Fault> {
    let mut list = vec![
        Fault::Silent,
        Fault::Late(100),
        Fault::Late(400),
        Fault::Late(600),
        Fault::Late(30_000),
        Fault::Late(40_000),
        Fault::BadChecksum,
        Fault::Status(1),
        Fault::Status(0xC0),
    ];
    for n in 0..=12 {
        list.push(Fault::Cut(n));
    }
    list
}

/// Die Vorgänge mit Adresse und Länge für die Störungsmatrix.
fn operations() -> Vec<(EscCall, u16, u8)> {
    vec![
        (EscCall::StkSignOn, 0, 0),
        (EscCall::StkConnect, 0, 0),
        (EscCall::StkChipErase, 0, 0),
        (EscCall::StkReadFlash, 0x1000, 16),
        (EscCall::StkReadEeprom, 0x1000, 16),
        (EscCall::StkWriteFlash, 0x1000, 16),
        (EscCall::StkWriteEeprom, 0x1000, 16),
    ]
}

/// Wie viele Anfragen der Vorgang an einem ungestörten Regler kaydiert.
fn request_count(what: EscCall, addr: u16, len: u8) -> usize {
    let mut b = Both::new(START, SIMONK_A);
    let mut info = [0; 4];
    let mut buf = [0; 256];
    let before = b.r.line.escs[0].requests.len();
    b.call(what, &mut info, addr, len, &mut buf);
    b.r.line.escs[0].requests.len() - before
}

#[test]
fn every_operation_at_every_bootloader() {
    for kind in [SIMONK_A, SIMONK_B, MISSING, BLHELI] {
        let alive = matches!(kind, Bootloader::Simonk(_));
        let mut b = Both::new(START, kind);
        let mut info = [0; 4];
        let mut buf = [0xA5; 256];
        let mem = SimEsc::new(kind);

        assert_eq!(
            b.call(EscCall::StkSignOn, &mut info, 0, 0, &mut buf),
            u8::from(alive),
            "{kind:?}: anmelden"
        );
        assert_eq!(
            b.call(EscCall::StkConnect, &mut info, 0, 0, &mut buf),
            u8::from(alive),
            "{kind:?}: Kennung lesen"
        );
        if let Bootloader::Simonk(id) = kind {
            let [hi, lo] = id.to_be_bytes();
            assert_eq!([info[0], info[1]], [lo, hi], "{kind:?}: Kennung in info");
        } else {
            assert_eq!(info, [0; 4], "{kind:?}: info bleibt unverändert");
        }

        assert_eq!(
            b.call(EscCall::StkReadFlash, &mut info, 0x1000, 16, &mut buf),
            u8::from(alive),
            "{kind:?}: Flash lesen"
        );
        if alive {
            assert_eq!(
                &buf[..16],
                &mem.flash[0x1000..0x1010],
                "{kind:?}: Flashbild"
            );
        }
        assert_eq!(
            b.call(EscCall::StkReadEeprom, &mut info, 0x2000, 16, &mut buf),
            u8::from(alive),
            "{kind:?}: EEPROM lesen"
        );
        if alive {
            assert_eq!(
                &buf[..16],
                &mem.eeprom[0x2000..0x2010],
                "{kind:?}: EEPROM-Bild"
            );
        }

        let mut data = [0u8; 256];
        for (i, d) in data.iter_mut().enumerate() {
            *d = (i as u8).wrapping_mul(7).wrapping_add(1);
        }
        assert_eq!(
            b.call(EscCall::StkWriteFlash, &mut info, 0x3000, 16, &mut data),
            u8::from(alive),
            "{kind:?}: Flash schreiben"
        );
        if alive {
            assert_eq!(
                &b.r.line.escs[0].flash[0x3000..0x3010],
                &data[..16],
                "{kind:?}: Flash gespeichert"
            );
            assert_eq!(
                b.call(EscCall::StkReadFlash, &mut info, 0x3000, 16, &mut buf),
                1
            );
            assert_eq!(&buf[..16], &data[..16], "{kind:?}: zurückgelesen");
        }
        assert_eq!(
            b.call(EscCall::StkWriteEeprom, &mut info, 0x4000, 16, &mut data),
            u8::from(alive),
            "{kind:?}: EEPROM schreiben"
        );
        if alive {
            assert_eq!(
                &b.r.line.escs[0].eeprom[0x4000..0x4010],
                &data[..16],
                "{kind:?}: EEPROM gespeichert"
            );
        }
        assert_eq!(
            b.call(EscCall::StkChipErase, &mut info, 0, 0, &mut buf),
            u8::from(alive),
            "{kind:?}: löschen"
        );
        if alive {
            assert!(
                b.r.line.escs[0].flash.iter().all(|&byte| byte == 0xFF),
                "{kind:?}: Flash ist gelöscht"
            );
        } else {
            assert_eq!(buf, [0xA5; 256], "{kind:?}: Puffer bleibt unverändert");
            assert_eq!(info, [0; 4], "{kind:?}: info bleibt unverändert");
            assert_eq!(
                b.r.line.escs[0].flash, mem.flash,
                "{kind:?}: Flash unverändert"
            );
            assert_eq!(
                b.r.line.escs[0].eeprom, mem.eeprom,
                "{kind:?}: EEPROM unverändert"
            );
        }
        b.assert_same();
    }
}

#[test]
fn lengths_and_addresses() {
    for len in [1u8, 2, 128, 255, 0] {
        for addr in [0u16, 0x1000, 0xFFFF] {
            let count = if len == 0 { 256 } else { usize::from(len) };
            // 0xFFFF wird nicht gesendet: der Regler arbeitet ab seiner eigenen
            // Adresse weiter, nach dem Verbinden ist das 0.
            let start = if addr == 0xFFFF { 0 } else { usize::from(addr) };
            let mem = SimEsc::new(SIMONK_A);

            let mut b = Both::new(START, SIMONK_A);
            let mut info = [0; 4];
            let mut buf = [0; 256];
            assert_eq!(b.call(EscCall::StkConnect, &mut info, 0, 0, &mut buf), 1);
            assert_eq!(
                b.call(EscCall::StkReadFlash, &mut info, addr, len, &mut buf),
                1,
                "len={len} addr={addr:#06x}: Flash lesen"
            );
            for (i, &byte) in buf.iter().take(count).enumerate() {
                assert_eq!(
                    byte,
                    mem.flash[(start + i) & 0xFFFF],
                    "len={len} addr={addr:#06x}: Byte {i}"
                );
            }
            b.assert_same();

            let mut b = Both::new(START, SIMONK_A);
            let mut info = [0; 4];
            let mut buf = [0; 256];
            assert_eq!(b.call(EscCall::StkConnect, &mut info, 0, 0, &mut buf), 1);
            assert_eq!(
                b.call(EscCall::StkReadEeprom, &mut info, addr, len, &mut buf),
                1,
                "len={len} addr={addr:#06x}: EEPROM lesen"
            );
            for (i, &byte) in buf.iter().take(count).enumerate() {
                assert_eq!(
                    byte,
                    mem.eeprom[(start + i) & 0xFFFF],
                    "len={len} addr={addr:#06x}: Byte {i}"
                );
            }
            b.assert_same();

            let mut b = Both::new(START, SIMONK_A);
            let mut info = [0; 4];
            let mut data = [0u8; 256];
            for (i, d) in data.iter_mut().enumerate() {
                *d = (i as u8) ^ 0x5A;
            }
            assert_eq!(b.call(EscCall::StkConnect, &mut info, 0, 0, &mut data), 1);
            assert_eq!(
                b.call(EscCall::StkWriteFlash, &mut info, addr, len, &mut data),
                1,
                "len={len} addr={addr:#06x}: Flash schreiben"
            );
            for (i, &byte) in data.iter().take(count).enumerate() {
                assert_eq!(
                    b.r.line.escs[0].flash[(start + i) & 0xFFFF],
                    byte,
                    "len={len} addr={addr:#06x}: gespeichert Byte {i}"
                );
            }
            b.assert_same();

            let mut b = Both::new(START, SIMONK_A);
            let mut info = [0; 4];
            let mut data = [0u8; 256];
            for (i, d) in data.iter_mut().enumerate() {
                *d = (i as u8).wrapping_mul(3);
            }
            assert_eq!(b.call(EscCall::StkConnect, &mut info, 0, 0, &mut data), 1);
            assert_eq!(
                b.call(EscCall::StkWriteEeprom, &mut info, addr, len, &mut data),
                1,
                "len={len} addr={addr:#06x}: EEPROM schreiben"
            );
            for (i, &byte) in data.iter().take(count).enumerate() {
                assert_eq!(
                    b.r.line.escs[0].eeprom[(start + i) & 0xFFFF],
                    byte,
                    "len={len} addr={addr:#06x}: gespeichert Byte {i}"
                );
            }
            b.assert_same();
        }
    }
}

#[test]
fn address_0xffff_continues_after_the_last_block() {
    let mut b = Both::new(START, SIMONK_A);
    let mut info = [0; 4];
    let mut buf = [0; 256];
    let mem = SimEsc::new(SIMONK_A);
    assert_eq!(b.call(EscCall::StkConnect, &mut info, 0, 0, &mut buf), 1);
    assert_eq!(
        b.call(EscCall::StkReadFlash, &mut info, 0x1000, 16, &mut buf),
        1
    );
    assert_eq!(&buf[..16], &mem.flash[0x1000..0x1010]);
    // 0xFFFF wird nicht gesendet: es geht hinter dem letzten Block weiter.
    assert_eq!(
        b.call(EscCall::StkReadFlash, &mut info, 0xFFFF, 16, &mut buf),
        1
    );
    assert_eq!(
        &buf[..16],
        &mem.flash[0x1010..0x1020],
        "liest hinter dem letzten Block weiter"
    );

    let mut data = [0u8; 256];
    for (i, d) in data.iter_mut().enumerate() {
        *d = (i as u8).wrapping_mul(7).wrapping_add(1);
    }
    assert_eq!(
        b.call(EscCall::StkWriteFlash, &mut info, 0x2000, 16, &mut data),
        1
    );
    let mut data2 = [0u8; 256];
    for (i, d) in data2.iter_mut().enumerate() {
        *d = (i as u8) ^ 0x5A;
    }
    assert_eq!(
        b.call(EscCall::StkWriteFlash, &mut info, 0xFFFF, 16, &mut data2),
        1
    );
    assert_eq!(
        &b.r.line.escs[0].flash[0x2010..0x2020],
        &data2[..16],
        "schreibt hinter dem letzten Block weiter"
    );
    b.assert_same();
}

#[test]
fn every_fault_at_every_request() {
    for (what, addr, len) in operations() {
        let requests = request_count(what, addr, len);
        for position in 0..requests {
            for fault in faults() {
                let mut b = Both::new(START, SIMONK_A);
                let mut info = [0; 4];
                let mut buf = [0; 256];
                let mut list = vec![Fault::None; position];
                list.push(fault);
                b.set_faults(&list);
                b.call(what, &mut info, addr, len, &mut buf);
                b.assert_same();
            }
        }
    }
}

#[test]
fn extra_byte_when_reading_up_to_255_bytes() {
    for len in [1u8, 2, 128, 255] {
        for what in [EscCall::StkReadFlash, EscCall::StkReadEeprom] {
            let mut b = Both::new(START, SIMONK_A);
            let mut info = [0; 4];
            let mut buf = [0; 256];
            assert_eq!(b.call(EscCall::StkConnect, &mut info, 0, 0, &mut buf), 1);
            // Ein Byte zu viel in der Antwort auf das Lesen; in den Puffer passt es noch.
            b.set_faults(&[Fault::None, Fault::Extra(1)]);
            assert_eq!(
                b.call(what, &mut info, 0x1000, len, &mut buf),
                1,
                "{what:?} len={len}: lesen mit Extra(1)"
            );
            b.assert_same();
        }
    }
}

#[test]
fn extra_bytes_beyond_the_buffer_are_discarded() {
    // Nur Rust: C schreibt dabei über den Puffer hinaus (F-092).
    for extra in [1usize, 200] {
        let mut bench = Bench::new(START, vec![SimEsc::new(SIMONK_A)], &[]);
        let mem = SimEsc::new(SIMONK_A);
        let mut simonk = Simonk::default();
        {
            let mut link = Link {
                line: &mut bench.line,
                esc: 0,
                info: [0; 4],
            };
            assert!(simonk.connect(&mut link), "Extra({extra}): verbinden");
        }
        bench.line.escs[0].faults = [Fault::None, Fault::Extra(extra)].into_iter().collect();
        let mut buf = [0; 256];
        let ok = {
            let mut link = Link {
                line: &mut bench.line,
                esc: 0,
                info: [0; 4],
            };
            simonk.read_flash(&mut link, [0x10, 0x00], 0, &mut buf)
        };
        assert!(ok, "Extra({extra}): Lesen von 256 Bytes gelingt");
        assert_eq!(
            &buf[..],
            &mem.flash[0x1000..0x1100],
            "Extra({extra}): die ersten 256 Bytes stimmen"
        );
    }

    // Extra(20) bei der Anmeldung: die Antwort ist länger als StkInBuf.
    let mut bench = Bench::new(START, vec![SimEsc::new(SIMONK_A)], &[]);
    bench.line.escs[0].faults = [Fault::Extra(20)].into_iter().collect();
    let ok = {
        let mut link = Link {
            line: &mut bench.line,
            esc: 0,
            info: [0; 4],
        };
        Simonk::default().sign_on(&mut link)
    };
    assert!(ok, "Extra(20) bei der Anmeldung");
}

#[test]
fn random_sequences() {
    for seed in 1..=100u32 {
        let mut rng = Rng::new(seed);
        let kind = match rng.next_u32() % 4 {
            0 => SIMONK_A,
            1 => SIMONK_B,
            2 => MISSING,
            _ => BLHELI,
        };
        let mut b = Both::new(START, kind);
        let mut info = [0; 4];
        let mut buf = [0; 256];
        for _ in 0..6 {
            let what = match rng.next_u32() % 7 {
                0 => EscCall::StkSignOn,
                1 => EscCall::StkConnect,
                2 => EscCall::StkChipErase,
                3 => EscCall::StkReadFlash,
                4 => EscCall::StkReadEeprom,
                5 => EscCall::StkWriteFlash,
                _ => EscCall::StkWriteEeprom,
            };
            let addr = (rng.next_u32() & 0xFFFF) as u16;
            let len = match rng.next_u32() % 16 {
                0 => 0,
                1 => 255,
                n => n as u8,
            };
            rng.bytes(&mut buf);
            let mut list = Vec::new();
            if rng.next_u32().is_multiple_of(2) {
                let all = faults();
                let fault = all[(rng.next_u32() as usize) % all.len()];
                let position = (rng.next_u32() % 4) as usize;
                list.resize(position, Fault::None);
                list.push(fault);
            }
            b.set_faults(&list);
            b.call(what, &mut info, addr, len, &mut buf);
        }
        b.assert_same();
    }
}

#[test]
fn more_than_256_packets_in_a_row() {
    // Die Paketnummer (C: SeqNumber) läuft nach 255 über.
    let mut b = Both::new(START, SIMONK_A);
    let mut info = [0; 4];
    let mut buf = [0; 256];
    let mut data = [0u8; 256];
    for (i, d) in data.iter_mut().enumerate() {
        *d = (i as u8).wrapping_mul(3).wrapping_add(1);
    }
    for round in 0..40 {
        // 9 Pakete je Runde: verbinden (3), lesen (2), schreiben (2), zurücklesen (2)
        assert_eq!(
            b.call(EscCall::StkConnect, &mut info, 0, 0, &mut buf),
            1,
            "Runde {round}: verbinden"
        );
        assert_eq!(
            b.call(EscCall::StkReadFlash, &mut info, 0x1000, 16, &mut buf),
            1,
            "Runde {round}: lesen"
        );
        assert_eq!(
            b.call(EscCall::StkWriteFlash, &mut info, 0x2000, 16, &mut data),
            1,
            "Runde {round}: schreiben"
        );
        assert_eq!(
            b.call(EscCall::StkReadFlash, &mut info, 0x2000, 16, &mut buf),
            1,
            "Runde {round}: zurücklesen"
        );
        assert_eq!(&buf[..16], &data[..16], "Runde {round}: zurückgelesen");
    }
    // 40 Runden à 9 Pakete = 360 Pakete, die Paketnummer ist übergelaufen.
    assert!(b.r.line.escs[0].requests.len() > 256);
    b.assert_same();
}

/// Ergebnis eines reinen Rust-Laufs: Flanken relativ zum Start, Dauer, `info`,
/// Puffer und die Ergebnisse von Verbinden und Lesen.
struct RustRun {
    log: Vec<(u64, LineOp)>,
    elapsed: u64,
    info: [u8; 4],
    buf: [u8; 256],
    connected: bool,
    read: bool,
}

/// Nur Rust: Verbinden und Lesen kurz vor dem Überlauf der Uhr. Die Flankenabstände
/// müssen dieselben sein wie bei Startzeit 1 s (C-FIX(F-093)).
fn rust_run(start: u64) -> RustRun {
    let mut bench = Bench::new(start, vec![SimEsc::new(SIMONK_A)], &[]);
    let mut buf = [0; 256];
    let mut simonk = Simonk::default();
    let (connected, read, info) = {
        let mut link = Link {
            line: &mut bench.line,
            esc: 0,
            info: [0; 4],
        };
        let connected = simonk.connect(&mut link);
        let read = simonk.read_flash(&mut link, [0x10, 0x00], 16, &mut buf);
        (connected, read, link.info)
    };
    let log = bench
        .line
        .log
        .iter()
        .map(|(t, op)| (t - start, *op))
        .collect();
    RustRun {
        log,
        elapsed: bench.line.now_us - start,
        info,
        buf,
        connected,
        read,
    }
}

#[test]
fn clock_wraps_keep_the_bit_timing() {
    let reference = rust_run(START);
    assert!(reference.connected, "Verbinden bei Startzeit 1 s");
    assert!(reference.read, "Lesen bei Startzeit 1 s");
    // Kurz vor dem Überlauf von micros (2^32 µs)
    for start in [(1u64 << 32) - 2_000, (1u64 << 32) - 60_000] {
        let run = rust_run(start);
        assert!(run.connected, "Verbinden bei Start {start}");
        assert!(run.read, "Lesen bei Start {start}");
        assert_eq!(run.log, reference.log, "Flanken bei Start {start}");
        assert_eq!(run.elapsed, reference.elapsed, "Dauer bei Start {start}");
        assert_eq!(run.info, reference.info, "info bei Start {start}");
        assert_eq!(run.buf, reference.buf, "Puffer bei Start {start}");
    }
}
