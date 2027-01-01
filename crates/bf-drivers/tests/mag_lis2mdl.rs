// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::mag::lis2mdl::Lis2mdl;
use bf_hal_api::device::{BusKind, BusKind::I2c, DeviceBus};
use bf_oracle::Rng;
use bf_oracle_fc::device::SimChip;
use common::{compare_mag, randomize, Seen};

/// Baustein mit Kennung an WHO_AM_I
fn chip(c: &mut SimChip) {
    c.set(0x4F, &[0x40]); // WHO_AM_I: Bausteinkennung
}

/// Zufällige Messbytes ab OUTX_L (Registerfolge im Baustein: X, Y, Z, je unteres Byte zuerst)
fn each_random(c: &mut SimChip, _n: usize, rng: &mut Rng) {
    randomize(c, 0x68, 6, rng);
}

fn run(kind: BusKind, reads: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_mag::<Lis2mdl>("lis2mdl", kind, reads, setup, each_random)
}

#[test]
fn random_samples() {
    for kind in [I2c, BusKind::Spi] {
        let seen = run(kind, 2000, chip);
        assert!(seen.found && seen.init, "{kind:?}");
        assert_eq!(
            seen.mag.len(),
            1000,
            "{kind:?}: jeder zweite Aufruf liefert einen Messwert"
        );
    }
}

#[test]
fn edge_values() {
    // Gezielte Randwerte, die der Zufall in random_samples nur selten trifft: -32768 auf X
    // (C negiert in int und konvertiert implementierungsdefiniert nach int16_t zurück,
    // Rust wrapping_neg), Extremwerte und Bytereihenfolge. Vergleich gegen das C-Original
    // wie in random_samples; expected pinnt die Werte zusätzlich fest.
    let patterns: [[u8; 6]; 6] = [
        [0x00, 0x80, 0x00, 0x80, 0x00, 0x80], // je -32768, X: -(-32768)
        [0xFF, 0x7F, 0xFF, 0x7F, 0xFF, 0x7F], // je 32767
        [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], // je -1
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // je 0
        [0x01, 0x80, 0x02, 0x80, 0x03, 0x80], // -32767, -32766, -32765
        [0x34, 0x12, 0x78, 0x56, 0xBC, 0x9A], // 0x1234, 0x5678, 0x9ABC (Bytereihenfolge)
    ];
    let expected: [[i16; 3]; 6] = [
        [-32768, -32768, -32768],
        [-32767, 32767, 32767],
        [1, -1, -1],
        [0, 0, 0],
        [32767, -32766, -32765],
        [-4660, 22136, -25924],
    ];
    for kind in [I2c, BusKind::Spi] {
        // Ein Muster je Lesepaar: each setzt es vor dem Start, die Abholung im nächsten
        // Aufruf liest die beim Start eingefangenen Bytes.
        let seen = compare_mag::<Lis2mdl>("lis2mdl", kind, 2 * patterns.len(), chip, |c, n, _| {
            c.set(0x68, &patterns[(n / 2) % patterns.len()]);
        });
        assert!(seen.found && seen.init, "{kind:?}");
        assert_eq!(seen.mag.as_slice(), expected.as_slice(), "{kind:?}");
    }
}

#[test]
fn every_chip_id() {
    for id in 0..=255u8 {
        for kind in [I2c, BusKind::Spi] {
            let seen = run(kind, 0, |c| c.set(0x4F, &[id]));
            assert_eq!(seen.found, id == 0x40, "{id:#x} {kind:?}");
        }
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x1Eu8, 0u8, true), // Standardadresse
        (0x1E, 0x1E, true),  // voreingestellt auf die Standardadresse
        (0x0C, 0, false),    // falsche Adresse, keine Vorgabe
        (0x0C, 0x0C, true),  // voreingestellte Adresse bleibt erhalten
        (0x1E, 0x0C, false), // voreingestellte falsche Adresse: keine Suche an anderen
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
