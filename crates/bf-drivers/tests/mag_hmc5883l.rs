// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::mag::hmc5883l::Hmc5883l;
use bf_hal_api::device::{BusKind, BusKind::I2c, DeviceBus};
use bf_oracle::Rng;
use bf_oracle_fc::device::SimChip;
use common::{compare_mag, randomize, Seen};

/// Baustein mit Kennung an IDA
fn chip(c: &mut SimChip) {
    c.set(0x0A, &[0x48]); // IDA: Bausteinkennung
}

/// Zufällige Messbytes ab DATA (Registerfolge im Baustein: X, Z, Y)
fn each_random(c: &mut SimChip, _n: usize, rng: &mut Rng) {
    randomize(c, 0x03, 6, rng);
}

fn run(kind: BusKind, reads: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_mag::<Hmc5883l>("hmc5883l", kind, reads, setup, each_random)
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
fn every_chip_id() {
    for id in 0..=255u8 {
        for kind in [I2c, BusKind::Spi] {
            let seen = run(kind, 0, |c| c.set(0x0A, &[id]));
            assert_eq!(seen.found, id == 0x48, "{id:#x} {kind:?}");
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
