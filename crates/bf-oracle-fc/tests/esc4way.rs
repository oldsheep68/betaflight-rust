// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüfstand der ESC-Durchleitung mit dem C-Code allein; zeigt auch die Fehler F-091 bis F-093.

use bf_oracle_fc::esc4way::{frame, Bench, Bootloader, CEsc, EscCall, Fault, SimEsc};

const SILABS: Bootloader = Bootloader::Blheli(0xE8B2);
const ATMEL: Bootloader = Bootloader::Blheli(0x930A);
const ARM: Bootloader = Bootloader::Blheli(0x1F06);
const SIMONK: Bootloader = Bootloader::Simonk(0x930B - 1);

fn run(escs: Vec<SimEsc>, frames: &[Vec<u8>], simonk: bool) -> CEsc {
    let mut c = CEsc::new(Bench::new(1_000_000, escs, &frames.concat()), simonk);
    c.run();
    c
}

#[test]
fn every_bootloader_reads_and_writes() {
    for (kind, mode, info) in [
        (SILABS, 1, [0xB2, 0xE8, b'c', 1]),
        (ATMEL, 2, [0x0A, 0x93, b'c', 2]),
        (ARM, 4, [0x06, 0x1F, b'c', 4]),
        (SIMONK, 3, [0x0A, 0x93, 0, 3]),
    ] {
        let data: Vec<u8> = (0..=255).rev().collect();
        let c = run(
            vec![SimEsc::new(Bootloader::Missing), SimEsc::new(kind)],
            &[
                frame(0x31, 0, &[0]),
                frame(0x37, 0, &[1]),
                frame(0x30, 0, &[0]),
                frame(0x3A, 0x1000, &[0]),
                frame(0x3B, 0x2000, &data),
                frame(0x3A, 0x2000, &[16]),
                frame(0x35, 0, &[1]),
                frame(0x37, 0, &[0]),
            ],
            true,
        );
        let a = c.bench.host.answers();
        assert_eq!(a[0].data, [108]);
        assert_eq!((a[1].ack, &a[1].data[..]), (0, &info[..]), "{kind:?}");
        assert_eq!(a[2].ack, 0, "{kind:?}: lebt noch");
        let flash = SimEsc::new(kind).flash;
        assert_eq!((a[3].ack, &a[3].data[..]), (0, &flash[0x1000..0x1100]));
        assert_eq!(a[4].ack, 0);
        assert_eq!((a[5].ack, &a[5].data[..]), (0, &data[..16]));
        assert_eq!(a[6].ack, 0);
        assert_eq!(a[7].ack, 0x0F, "kein Regler am Motor 0");
        assert_eq!((a[8].cmd, a.len()), (0x34, 9));
        assert_eq!(c.bench.line.escs[1].flash[0x2000..0x2100], data);
        assert_eq!(info[3], mode);
    }
}

/// F-091: Schreiben ohne verbundenen Regler meldet Erfolg.
#[test]
fn writing_without_a_connection_reports_success() {
    let c = run(
        vec![SimEsc::new(ARM)],
        &[frame(0x3B, 0x1000, &[1, 2, 3])],
        true,
    );
    assert_eq!(c.bench.host.answers()[0].ack, 0);
    assert!(c.bench.line.escs[0].requests.is_empty());
}

/// F-092: Eine zu lange Antwort des SimonK-Bootloaders schreibt über den Puffer hinaus.
#[test]
fn long_simonk_answers_overrun_the_buffer() {
    let mut esc = SimEsc::new(SIMONK);
    esc.faults = [Fault::None, Fault::Extra(1)].into();
    let mut c = CEsc::new(Bench::new(1_000_000, vec![esc], &[]), true);
    let mut buf = [0; 256];
    let ok = c.call(EscCall::StkReadFlash, 0, &mut [1, 0, 0, 0], 0, 0, &mut buf);
    assert_eq!((ok, c.overrun), (1, true));
}

/// F-093: Beim Überlauf der Mikrosekunden (alle 71,6 Minuten) sind gesendete Bits zu kurz.
#[test]
fn bits_shrink_when_the_clock_wraps() {
    let connect = |start: u64| {
        let bench = Bench::new(start, vec![SimEsc::new(ARM)], &[]);
        let mut c = CEsc::new(bench, false);
        c.call(EscCall::Connect, 0, &mut [0; 4], 0, 0, &mut [0; 256])
    };
    assert_eq!(connect(1_000_000), 1);
    assert_eq!(connect((1 << 32) - 3_000), 0);
}
