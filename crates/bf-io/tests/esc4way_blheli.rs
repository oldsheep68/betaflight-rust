// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die BLHeli-Bootloader-Ansprache mit dem C-Original
//! `serial_4way_avrootloader.c`: jeder Vorgang bei Silabs, Atmel, ARM und ohne Regler,
//! mit und ohne SimonK-Vorspann, alle Längen und Adressen, jede Störung an jeder
//! Anfrage eines Vorgangs, dazu 200 zufällige Abläufe. Nur Rust prüft die Startzeiten
//! kurz vor dem Überlauf von `micros` und `millis` (F-093).

use bf_io::esc4way::blheli;
use bf_io::esc4way::Link;
use bf_oracle::Rng;
use bf_oracle_fc::esc4way::{Bench, Bootloader, CEsc, EscCall, Fault, LineOp, SimEsc};

const SILABS: Bootloader = Bootloader::Blheli(0xE8B2);
const ATMEL: Bootloader = Bootloader::Blheli(0x930A);
const ARM: Bootloader = Bootloader::Blheli(0x1F06);
const MISSING: Bootloader = Bootloader::Missing;

/// Kennung und Betriebsart (C: `imSIL_BLB` 1, `imATM_BLB` 2, `imARM_BLB` 4)
const KINDS: [(Bootloader, u8); 3] = [(SILABS, 1), (ATMEL, 2), (ARM, 4)];

/// Startzeit der Vergleichsläufe; weit vom Überlauf der Uhr entfernt.
const START: u64 = 1_000_000;

/// Rust und C an je einem gleich eingerichteten Prüfstand, Regler am Motor 0.
struct Both {
    c: CEsc,
    r: Bench,
    with_simonk: bool,
}

impl Both {
    fn new(start: u64, kind: Bootloader, with_simonk: bool) -> Self {
        let escs = vec![SimEsc::new(kind)];
        Self {
            c: CEsc::new(Bench::new(start, escs.clone(), &[]), with_simonk),
            r: Bench::new(start, escs, &[]),
            with_simonk,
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
        let mut link = Link {
            line: &mut self.r.line,
            esc: 0,
            info: *info,
        };
        let result_r = match what {
            EscCall::Connect => u8::from(blheli::connect(&mut link, self.with_simonk)),
            EscCall::KeepAlive => u8::from(blheli::keep_alive(&mut link)),
            EscCall::Restart => {
                blheli::restart(&mut link);
                1
            }
            EscCall::ReadFlash(mode) => u8::from(blheli::read_flash(
                &mut link,
                mode,
                [hi, lo],
                len,
                &mut buf_r,
            )),
            EscCall::ReadEeprom => {
                u8::from(blheli::read_eeprom(&mut link, [hi, lo], len, &mut buf_r))
            }
            EscCall::PageErase => u8::from(blheli::page_erase(&mut link, [hi, lo])),
            EscCall::WriteFlash => u8::from(blheli::write_flash(&mut link, [hi, lo], len, &buf_r)),
            EscCall::WriteEeprom => {
                u8::from(blheli::write_eeprom(&mut link, [hi, lo], len, &buf_r))
            }
            EscCall::Verify => blheli::verify_flash(&mut link, [hi, lo], len, &buf_r),
            other => panic!("kein BLHeli-Vorgang: {other:?}"),
        };
        let info_r = link.info;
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
        let deque: std::collections::VecDeque<Fault> = faults.iter().copied().collect();
        self.r.line.escs[0].faults = deque.clone();
        self.c.bench.line.escs[0].faults = deque;
    }

    fn assert_same(&self) {
        self.r.assert_same(&self.c.bench);
    }
}

/// Alle Störungen der Aufgabenliste: `Late` mit 1900, 2100, 10 000 und 100 000 µs,
/// `Cut` nach 0 bis 9 Bytes, `Status` 0xC0, 0xC1, 0xC2, dazu `Silent` und `BadChecksum`.
fn faults() -> Vec<Fault> {
    let mut list = vec![
        Fault::Silent,
        Fault::Late(1900),
        Fault::Late(2100),
        Fault::Late(10_000),
        Fault::Late(100_000),
        Fault::BadChecksum,
        Fault::Status(0xC0),
        Fault::Status(0xC1),
        Fault::Status(0xC2),
    ];
    for n in 0..=9 {
        list.push(Fault::Cut(n));
    }
    list
}

/// Die Vorgänge mit Adresse und Länge für die Störungsmatrix.
fn operations(mode: u8) -> Vec<(EscCall, u16, u8)> {
    vec![
        (EscCall::Connect, 0, 0),
        (EscCall::KeepAlive, 0, 0),
        (EscCall::Restart, 0, 0),
        (EscCall::ReadFlash(mode), 0x1000, 16),
        (EscCall::ReadEeprom, 0x1000, 16),
        (EscCall::PageErase, 0x1000, 0),
        (EscCall::WriteFlash, 0x1000, 16),
        (EscCall::WriteEeprom, 0x1000, 16),
        (EscCall::Verify, 0x1000, 16),
    ]
}

/// Wie viele Anfragen der Vorgang an einem ungestörten, verbundenen Regler kaydiert.
fn request_count(kind: Bootloader, with_simonk: bool, what: EscCall, addr: u16, len: u8) -> usize {
    let mut b = Both::new(START, kind, with_simonk);
    let mut info = [0; 4];
    let mut buf = [0; 256];
    if what != EscCall::Connect {
        assert_eq!(b.call(EscCall::Connect, &mut info, 0, 0, &mut buf), 1);
    }
    let before = b.r.line.escs[0].requests.len();
    b.call(what, &mut info, addr, len, &mut buf);
    b.r.line.escs[0].requests.len() - before
}

#[test]
fn every_operation_at_every_bootloader() {
    for (kind, mode) in KINDS {
        for with_simonk in [false, true] {
            let mut b = Both::new(START, kind, with_simonk);
            let mut info = [0; 4];
            let mut buf = [0; 256];
            let mem = SimEsc::new(kind);
            let atmel = kind == ATMEL;

            assert_eq!(
                b.call(EscCall::Connect, &mut info, 0, 0, &mut buf),
                1,
                "{kind:?} simonk={with_simonk}: verbinden"
            );
            assert_eq!(info[2], b'c', "{kind:?}: viertes Zeichen nach info[2]");
            assert_eq!(
                b.call(EscCall::KeepAlive, &mut info, 0, 0, &mut buf),
                1,
                "{kind:?}: keep_alive"
            );

            assert_eq!(
                b.call(EscCall::ReadFlash(mode), &mut info, 0x1000, 16, &mut buf),
                1,
                "{kind:?}: flash lesen"
            );
            assert_eq!(
                &buf[..16],
                &mem.flash[0x1000..0x1010],
                "{kind:?}: Flashbild"
            );

            // EEPROM lesen kann nur Atmel; die anderen antworten mit 0xC1,
            // das als erstes Byte im Puffer stehen bleibt.
            let eeprom_ok = b.call(EscCall::ReadEeprom, &mut info, 0x2000, 16, &mut buf);
            assert_eq!(eeprom_ok, u8::from(atmel), "{kind:?}: eeprom lesen");
            if atmel {
                assert_eq!(&buf[..16], &mem.eeprom[0x2000..0x2010]);
            } else {
                assert_eq!(buf[0], 0xC1, "{kind:?}: Statusbyte bleibt im Puffer");
            }

            let mut data = [0u8; 256];
            for (i, d) in data.iter_mut().enumerate() {
                *d = (i as u8).wrapping_mul(7).wrapping_add(1);
            }
            assert_eq!(
                b.call(EscCall::WriteFlash, &mut info, 0x3000, 16, &mut data),
                1,
                "{kind:?}: flash schreiben"
            );
            assert_eq!(
                &b.r.line.escs[0].flash[0x3000..0x3010],
                &data[..16],
                "{kind:?}: Flash gespeichert"
            );
            assert_eq!(
                b.call(EscCall::ReadFlash(mode), &mut info, 0x3000, 16, &mut buf),
                1
            );
            assert_eq!(&buf[..16], &data[..16], "{kind:?}: zurückgelesen");

            // Vergleichen: ARM prüft den Puffer, Silabs antwortet 0xC1,
            // Atmel liest dabei ein EEPROM-Byte (C-Verhalten, siehe Bericht).
            let verify = b.call(EscCall::Verify, &mut info, 0x3000, 16, &mut data);
            let expected = if kind == ARM {
                0x30
            } else if atmel {
                mem.eeprom[0x3000]
            } else {
                0xC1
            };
            assert_eq!(verify, expected, "{kind:?}: verify");

            let eeprom_write = b.call(EscCall::WriteEeprom, &mut info, 0x4000, 16, &mut data);
            assert_eq!(eeprom_write, u8::from(atmel), "{kind:?}: eeprom schreiben");
            if atmel {
                assert_eq!(&b.r.line.escs[0].eeprom[0x4000..0x4010], &data[..16]);
                assert_eq!(
                    b.call(EscCall::ReadEeprom, &mut info, 0x4000, 16, &mut buf),
                    1
                );
                assert_eq!(&buf[..16], &data[..16]);
            }

            assert_eq!(
                b.call(EscCall::PageErase, &mut info, 0x5000, 0, &mut buf),
                1,
                "{kind:?}: Seite löschen"
            );
            let page = if kind == ARM { 1024 } else { 512 };
            assert!(
                b.r.line.escs[0].flash[0x5000..0x5000 + page]
                    .iter()
                    .all(|&b| b == 0xFF),
                "{kind:?}: Seite ist gelöscht"
            );

            b.call(EscCall::Restart, &mut info, 0, 0, &mut buf);
            assert_eq!(info[0], 1, "{kind:?}: restart setzt info[0]");
            b.assert_same();
        }
    }
}

#[test]
fn every_operation_without_an_esc() {
    for with_simonk in [false, true] {
        let mut b = Both::new(START, MISSING, with_simonk);
        let mut info = [0; 4];
        let mut buf = [0xA5; 256];
        assert_eq!(b.call(EscCall::Connect, &mut info, 0, 0, &mut buf), 0);
        assert_eq!(
            info, [0; 4],
            "misslingendes Verbinden lässt info unverändert"
        );
        assert_eq!(b.call(EscCall::KeepAlive, &mut info, 0, 0, &mut buf), 0);
        assert_eq!(
            b.call(EscCall::ReadFlash(1), &mut info, 0x1000, 16, &mut buf),
            0
        );
        assert_eq!(
            buf, [0xA5; 256],
            "ohne Regler bleibt der Puffer unverändert"
        );
        assert_eq!(
            b.call(EscCall::ReadEeprom, &mut info, 0x1000, 16, &mut buf),
            0
        );
        assert_eq!(
            b.call(EscCall::PageErase, &mut info, 0x1000, 0, &mut buf),
            0
        );
        assert_eq!(
            b.call(EscCall::WriteFlash, &mut info, 0x1000, 16, &mut buf),
            0
        );
        assert_eq!(
            b.call(EscCall::WriteEeprom, &mut info, 0x1000, 16, &mut buf),
            0
        );
        assert_eq!(b.call(EscCall::Verify, &mut info, 0x1000, 16, &mut buf), 0);
        b.call(EscCall::Restart, &mut info, 0, 0, &mut buf);
        assert_eq!(info[0], 1);
        b.assert_same();
    }
}

#[test]
fn lengths_and_addresses() {
    for (kind, mode) in KINDS {
        for len in [1u8, 2, 128, 255, 0] {
            for addr in [0u16, 0x1000, 0xFFFF] {
                let count = if len == 0 { 256 } else { usize::from(len) };
                // 0xFFFF wird nicht gesendet: der Regler arbeitet ab seiner
                // eigenen Adresse weiter, nach dem Verbinden ist das 0.
                let start = if addr == 0xFFFF { 0 } else { usize::from(addr) };
                let atmel = kind == ATMEL;
                let mem = SimEsc::new(kind);

                let mut b = Both::new(START, kind, false);
                let mut info = [0; 4];
                let mut buf = [0; 256];
                assert_eq!(b.call(EscCall::Connect, &mut info, 0, 0, &mut buf), 1);
                assert_eq!(
                    b.call(EscCall::ReadFlash(mode), &mut info, addr, len, &mut buf),
                    1,
                    "{kind:?} len={len} addr={addr:#06x}: flash lesen"
                );
                for (i, &byte) in buf.iter().take(count).enumerate() {
                    assert_eq!(
                        byte,
                        mem.flash[(start + i) & 0xFFFF],
                        "{kind:?} len={len} addr={addr:#06x}: Byte {i}"
                    );
                }
                b.assert_same();

                let mut b = Both::new(START, kind, false);
                let mut info = [0; 4];
                let mut data = [0u8; 256];
                for (i, d) in data.iter_mut().enumerate() {
                    *d = (i as u8) ^ 0x5A;
                }
                assert_eq!(b.call(EscCall::Connect, &mut info, 0, 0, &mut data), 1);
                assert_eq!(
                    b.call(EscCall::WriteFlash, &mut info, addr, len, &mut data),
                    1,
                    "{kind:?} len={len} addr={addr:#06x}: flash schreiben"
                );
                for (i, &byte) in data.iter().take(count).enumerate() {
                    assert_eq!(
                        b.r.line.escs[0].flash[(start + i) & 0xFFFF],
                        byte,
                        "{kind:?} len={len} addr={addr:#06x}: gespeichert Byte {i}"
                    );
                }
                b.assert_same();

                let mut b = Both::new(START, kind, false);
                let mut info = [0; 4];
                let mut buf = [0; 256];
                assert_eq!(b.call(EscCall::Connect, &mut info, 0, 0, &mut buf), 1);
                let ok = b.call(EscCall::ReadEeprom, &mut info, addr, len, &mut buf);
                assert_eq!(
                    ok,
                    u8::from(atmel),
                    "{kind:?} len={len} addr={addr:#06x}: eeprom lesen"
                );
                if atmel {
                    for (i, &byte) in buf.iter().take(count).enumerate() {
                        assert_eq!(byte, mem.eeprom[(start + i) & 0xFFFF]);
                    }
                }
                b.assert_same();

                let mut b = Both::new(START, kind, false);
                let mut info = [0; 4];
                let mut data = [0u8; 256];
                for (i, d) in data.iter_mut().enumerate() {
                    *d = (i as u8).wrapping_mul(3);
                }
                assert_eq!(b.call(EscCall::Connect, &mut info, 0, 0, &mut data), 1);
                let ok = b.call(EscCall::WriteEeprom, &mut info, addr, len, &mut data);
                assert_eq!(
                    ok,
                    u8::from(atmel),
                    "{kind:?} len={len} addr={addr:#06x}: eeprom schreiben"
                );
                if atmel {
                    for (i, &byte) in data.iter().take(count).enumerate() {
                        assert_eq!(b.r.line.escs[0].eeprom[(start + i) & 0xFFFF], byte);
                    }
                }
                b.assert_same();
            }
        }
    }
}

#[test]
fn verify_with_same_and_with_one_changed_byte() {
    let mut b = Both::new(START, ARM, false);
    let mut info = [0; 4];
    let mut buf = [0; 256];
    assert_eq!(b.call(EscCall::Connect, &mut info, 0, 0, &mut buf), 1);
    let mut data = [0u8; 256];
    for (i, d) in data.iter_mut().enumerate() {
        *d = (i as u8).wrapping_mul(7).wrapping_add(1);
    }
    assert_eq!(
        b.call(EscCall::WriteFlash, &mut info, 0x1000, 32, &mut data),
        1
    );
    assert_eq!(
        b.call(EscCall::Verify, &mut info, 0x1000, 32, &mut data),
        0x30,
        "gleiches Bild"
    );
    let mut changed = data;
    changed[7] ^= 0xFF;
    assert_eq!(
        b.call(EscCall::Verify, &mut info, 0x1000, 32, &mut changed),
        0xC0,
        "ein Byte geändert"
    );
    b.assert_same();
}

#[test]
fn every_fault_at_every_request() {
    for (kind, mode) in KINDS {
        for with_simonk in [false, true] {
            for (what, addr, len) in operations(mode) {
                let requests = request_count(kind, with_simonk, what, addr, len);
                for position in 0..requests {
                    for fault in faults() {
                        let mut b = Both::new(START, kind, with_simonk);
                        let mut info = [0; 4];
                        let mut buf = [0; 256];
                        if what != EscCall::Connect {
                            assert_eq!(b.call(EscCall::Connect, &mut info, 0, 0, &mut buf), 1);
                        }
                        let mut list = vec![Fault::None; position];
                        list.push(fault);
                        b.set_faults(&list);
                        b.call(what, &mut info, addr, len, &mut buf);
                        b.assert_same();
                    }
                }
            }
        }
    }
}

#[test]
fn connect_a_second_time_with_info_already_set() {
    for (kind, _mode) in KINDS {
        for with_simonk in [false, true] {
            let mut b = Both::new(START, kind, with_simonk);
            let mut info = [0; 4];
            let mut buf = [0; 256];
            assert_eq!(b.call(EscCall::Connect, &mut info, 0, 0, &mut buf), 1);
            let first = info;
            // Mit gesetztem info trägt der Vorspann eine Prüfsumme, die Antwort
            // des Bootloaders aber nicht: das Lesen der Prüfsumme misslingt.
            assert_eq!(
                b.call(EscCall::Connect, &mut info, 0, 0, &mut buf),
                0,
                "{kind:?} simonk={with_simonk}: zweites Verbinden"
            );
            assert_eq!(info, first, "{kind:?}: info bleibt unverändert");
            b.assert_same();
        }
    }
}

#[test]
fn random_sequences() {
    for seed in 1..=200u32 {
        let mut rng = Rng::new(seed);
        let (kind, mode) = match rng.next_u32() % 4 {
            0 => (SILABS, 1),
            1 => (ATMEL, 2),
            2 => (ARM, 4),
            _ => (MISSING, 1),
        };
        let with_simonk = rng.next_u32().is_multiple_of(2);
        let mut b = Both::new(START, kind, with_simonk);
        let mut info = [0; 4];
        let mut buf = [0; 256];
        for _ in 0..10 {
            let what = match rng.next_u32() % 9 {
                0 => EscCall::Connect,
                1 => EscCall::KeepAlive,
                2 => EscCall::Restart,
                3 => EscCall::ReadFlash(mode),
                4 => EscCall::ReadEeprom,
                5 => EscCall::PageErase,
                6 => EscCall::WriteFlash,
                7 => EscCall::WriteEeprom,
                _ => EscCall::Verify,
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
    let mut bench = Bench::new(start, vec![SimEsc::new(ARM)], &[]);
    let mut buf = [0; 256];
    let (connected, read, info) = {
        let mut link = Link {
            line: &mut bench.line,
            esc: 0,
            info: [0; 4],
        };
        let connected = blheli::connect(&mut link, false);
        let read = blheli::read_flash(&mut link, 4, [0x10, 0x00], 16, &mut buf);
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
    // Kurz vor dem Überlauf von micros (2^32 µs) und millis (2^32 ms)
    for start in [(1u64 << 32) - 2_000, ((1u64 << 32) * 1000) - 2_000] {
        let run = rust_run(start);
        assert!(run.connected, "Verbinden bei Start {start}");
        assert!(run.read, "Lesen bei Start {start}");
        assert_eq!(run.log, reference.log, "Flanken bei Start {start}");
        assert_eq!(run.elapsed, reference.elapsed, "Dauer bei Start {start}");
        assert_eq!(run.info, reference.info, "info bei Start {start}");
        assert_eq!(run.buf, reference.buf, "Puffer bei Start {start}");
    }
}
