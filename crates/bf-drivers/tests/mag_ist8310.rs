// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::mag::ist8310::Ist8310;
use bf_hal_api::device::{BusKind::I2c, DeviceBus};
use bf_oracle_fc::device::SimChip;
use common::{compare_mag, randomize, Seen};

fn chip(c: &mut SimChip) {
    c.set(0x00, &[0x10]);
}

/// Status zufällig, jeder zweite bereit
fn run(reads: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_mag::<Ist8310>("ist8310", I2c, reads, setup, |c, _, rng| {
        randomize(c, 0x02, 7, rng);
    })
}

#[test]
fn random_samples() {
    let seen = run(20_000, chip);
    assert!(seen.init && seen.mag.len() > 1000);
}

#[test]
fn never_ready_triggers_again() {
    let seen = compare_mag::<Ist8310>("ist8310", I2c, 100, chip, |_, _, _| {});
    // Wie in C: Der Neustart nach 15 Abfragen meldet einen Messwert, obwohl keiner gelesen wurde.
    assert_eq!(seen.mag.len(), 100 / 17);
}

#[test]
fn every_chip_id() {
    for id in 0..=255 {
        let seen = run(0, |c| c.set(0x00, &[id]));
        assert_eq!(seen.found, id == 0x10, "{id:#x}");
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [(0x0E, 0, true), (0x0C, 0, false), (0x0C, 0x0C, true)] {
        let seen = run(5, |c| {
            chip(c);
            c.only_address = Some(only);
            c.set_address(preset);
        });
        assert_eq!(seen.found, found);
    }
}

#[test]
fn bus_errors() {
    for n in 0..40 {
        run(60, |c| {
            chip(c);
            c.fail = vec![n, n + 3];
            c.fail_late = vec![n + 1, n + 7];
        });
    }
}
