// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::mag::mmc560x::Mmc560x;
use bf_hal_api::device::{BusKind, BusKind::I2c, DeviceBus};
use bf_oracle::Rng;
use bf_oracle_fc::device::SimChip;
use common::{compare_mag, randomize, Seen};

/// Baustein mit Kennung an PRODUCT_ID
fn chip(c: &mut SimChip) {
    c.set(0x39, &[0x10]); // PRODUCT_ID: Bausteinkennung
}

/// Zufällige Messbytes ab XOUT0 (9 Bytes: X[17:10], X[9:2], Y[17:10], Y[9:2],
/// Z[17:10], Z[9:2], X[1:0], Y[1:0], Z[1:0])
fn each_random(c: &mut SimChip, _n: usize, rng: &mut Rng) {
    randomize(c, 0x00, 9, rng);
}

fn run(kind: BusKind, reads: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_mag::<Mmc560x>("mmc560x", kind, reads, setup, each_random)
}

#[test]
fn random_samples() {
    for kind in [I2c, BusKind::Spi] {
        let seen = run(kind, 2000, chip);
        assert!(seen.found && seen.init, "{kind:?}");
        assert_eq!(
            seen.mag.len(),
            2000,
            "{kind:?}: jeder Aufruf liefert einen Messwert"
        );
    }
}

#[test]
fn every_chip_id() {
    for id in 0..=255u8 {
        for kind in [I2c, BusKind::Spi] {
            let seen = run(kind, 0, |c| c.set(0x39, &[id]));
            assert_eq!(seen.found, id == 0x10, "{id:#x} {kind:?}");
        }
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x30u8, 0u8, true), // Standardadresse
        (0x30, 0x30, true),  // voreingestellt auf die Standardadresse
        (0x0C, 0, false),    // falsche Adresse, keine Vorgabe
        (0x0C, 0x0C, true),  // voreingestellte Adresse bleibt erhalten
        (0x30, 0x0C, false), // voreingestellte falsche Adresse: keine Suche an anderen
    ] {
        let seen = run(I2c, 5, |c| {
            chip(c);
            c.only_address = Some(only);
            c.set_address(preset);
        });
        assert_eq!(seen.found, found, "only={only:#x} preset={preset:#x}");
    }
}

#[test]
fn bus_errors() {
    for n in 0..40usize {
        for polls in 0..=3u32 {
            run(I2c, 60, |c| {
                chip(c);
                c.busy_polls = polls;
                c.fail = vec![n];
            });
            run(I2c, 60, |c| {
                chip(c);
                c.busy_polls = polls;
                c.fail_late = vec![n];
            });
        }
    }
}

#[test]
fn bus_errors_spi() {
    // fail_late und busy_polls gelten nur an I2C; an SPI bleibt der Fehler beim Start.
    for n in 0..40usize {
        run(BusKind::Spi, 60, |c| {
            chip(c);
            c.fail = vec![n];
        });
    }
}

#[test]
fn edge_values() {
    // Gezielte Randwerte, die der Zufall in random_samples praktisch nie trifft:
    // Bereichsgrenzen -32768/32767, genaues Nullfeld, ein Schritt darunter
    // (arithmetisches Schieben negativer Werte wie in C/GCC, nicht teilend runden)
    // und Bytereihenfolge. OUT2 trägt in C nur zu den Bits 1:0 von raw bei, die das
    // abschliessende >> 2 verwirft; die Muster mit 0x00 und 0xFF an OUT2 pinnen das.
    // Vergleich gegen das C-Original wie in random_samples; expected pinnt zusätzlich fest.
    let patterns: [[u8; 9]; 6] = [
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // je -32768
        [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], // je 32767
        [0x80, 0x00, 0x80, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00], // je 0 (Nullfeld)
        [0x80, 0x00, 0x80, 0x00, 0x80, 0x00, 0xFF, 0xFF, 0xFF], // je 0, OUT2 wirkungslos
        [0x7F, 0xFF, 0x7F, 0xFF, 0x7F, 0xFF, 0xC0, 0xC0, 0xC0], // je -1 (Schieben)
        [0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0x40, 0x80, 0xC0], // -28108, -10632, 6844
    ];
    let expected: [[i16; 3]; 6] = [
        [-32768, -32768, -32768],
        [32767, 32767, 32767],
        [0, 0, 0],
        [0, 0, 0],
        [-1, -1, -1],
        [-28108, -10632, 6844],
    ];
    for kind in [I2c, BusKind::Spi] {
        let seen = compare_mag::<Mmc560x>("mmc560x", kind, patterns.len(), chip, |c, n, _| {
            c.set(0x00, &patterns[n % patterns.len()]);
        });
        assert!(seen.found && seen.init, "{kind:?}");
        assert_eq!(seen.mag.as_slice(), expected.as_slice(), "{kind:?}");
    }
}
