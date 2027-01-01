// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::baro::bmp280::Bmp280;
use bf_hal_api::device::BusKind::{self, I2c, Spi};
use bf_oracle_fc::device::SimChip;
use common::{compare_baro, randomize, Seen};

/// Kalibrierung aus dem Datenblatt, Abschnitt 3.12
const CAL: [i32; 12] = [
    27504, 26435, -1000, 36477, -10685, 3024, 2855, 140, -7, 15500, -14600, 6000,
];

fn chip(c: &mut SimChip) {
    c.set(0xD0, &[0x58]);
    for (i, v) in CAL.iter().enumerate() {
        c.set(0x88 + 2 * i as u8, &(*v as u16).to_le_bytes());
    }
}

fn run(kind: BusKind, cycles: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_baro::<Bmp280>("bmp280", kind, cycles, setup, |c, _, rng| {
        randomize(c, 0xF7, 6, rng)
    })
}

#[test]
fn datasheet_example() {
    let seen = compare_baro::<Bmp280>("bmp280", I2c, 1, chip, |c, _, _| {
        c.set(0xF7, &[0x65, 0x5A, 0xC0, 0x7E, 0xED, 0x00]);
    });
    assert_eq!(seen.baro, [(100_653, 2508)]);
}

#[test]
fn random_samples() {
    for kind in [I2c, Spi] {
        let seen = run(kind, 5000, chip);
        assert!(seen.found && seen.baro.iter().any(|b| b.0 > 0));
    }
}

#[test]
fn random_calibration() {
    for seed in 0..300 {
        let mut rng = bf_oracle::Rng::new(seed);
        let cal: Vec<u8> = (0..24).map(|_| rng.next_u32() as u8).collect();
        run(I2c, 20, |c| {
            chip(c);
            c.set(0x88, &cal);
        });
    }
}

#[test]
fn p1_zero_gives_no_pressure() {
    let seen = run(I2c, 3, |c| {
        chip(c);
        c.set(0x8E, &[0, 0]);
    });
    assert!(seen.baro.iter().all(|b| b.0 == 0));
}

#[test]
fn every_chip_id() {
    for id in 0..=255 {
        for kind in [I2c, Spi] {
            let seen = run(kind, 0, |c| {
                chip(c);
                c.set(0xD0, &[id]);
            });
            assert_eq!(seen.found, id == 0x58 || id == 0x60, "{id:#x}");
        }
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x76, 0, true),
        (0x77, 0, true),
        (0x70, 0, false),
        (0x77, 0x77, true),
        (0x77, 0x76, false),
    ] {
        let seen = run(I2c, 5, |c| {
            chip(c);
            c.only_address = Some(only);
            bf_hal_api::device::DeviceBus::set_address(c, preset);
        });
        assert_eq!(seen.found, found, "{only:#x} {preset:#x}");
    }
}

#[test]
fn bus_errors() {
    for n in 0..40 {
        run(I2c, 10, |c| {
            chip(c);
            c.fail = vec![n];
        });
        run(I2c, 10, |c| {
            chip(c);
            c.busy_polls = n as u32 % 4;
            c.fail_late = vec![n, n + 1, n + 5];
        });
    }
}
