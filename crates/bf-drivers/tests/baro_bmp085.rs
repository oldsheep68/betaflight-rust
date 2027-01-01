// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::baro::bmp085::Bmp085;
use bf_drivers::baro::BaroDriver;
use bf_hal_api::device::BusKind::I2c;
use bf_hal_api::device::DeviceBus;
use bf_oracle_fc::device::{CDevice, SimChip};
use common::{compare_baro, randomize, Seen};

/// Kalibrierung aus dem Datenblatt, Beispielrechnung (AC1 bis MD).
const CAL: [i32; 11] = [
    408, -72, -14383, 32741, 32757, 23153, 6190, 4, -32768, -8711, 2868,
];

fn chip(c: &mut SimChip) {
    c.set(0xD0, &[0x55]);
    for (i, v) in CAL.iter().enumerate() {
        c.set(0xAA + 2 * i as u8, &(*v as u16).to_be_bytes());
    }
}

fn run(cycles: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_baro::<Bmp085>("bmp085", I2c, cycles, setup, |c, _, rng| {
        randomize(c, 0xF6, 3, rng)
    })
}

#[test]
fn datasheet_example() {
    // UT = 27898 und UP = 23843 aus der Beispielrechnung des Datenblatts; der Messwert
    // steht je nach Kommando in den Registern 0xF6..0xF8 (OSS ist fest 3).
    let seen = compare_baro::<Bmp085>(
        "bmp085",
        I2c,
        1,
        |c| {
            chip(c);
            c.on_write(0xF4, 0x2E, 0xF6, &[0x6C, 0xFA]); // Temperaturmessung
            c.on_write(0xF4, 0xF4, 0xF6, &[0x0B, 0xA4, 0x60]); // Druckmessung: 23843 << 5
        },
        |_, _, _| {},
    );
    assert!(seen.found);
    assert_eq!(seen.baro, [(7831, 1500)]);
}

#[test]
fn random_samples() {
    // Minimum der Vorgabe: Ab Zyklus 3981 liegt ut = 20285 an, wofür in C
    // bmp085GetTemperature durch (x1 + md == 0) teilt und der Oracle mit SIGFPE abstürzt.
    let seen = run(2000, chip);
    assert!(seen.found && seen.baro.iter().any(|b| b.0 != 0 || b.1 != 0));
}

#[test]
fn random_calibration() {
    for seed in 0..300 {
        let mut rng = bf_oracle::Rng::new(seed);
        let cal: Vec<u8> = (0..22).map(|_| rng.next_u32() as u8).collect();
        run(20, |c| {
            chip(c);
            c.set(0xAA, &cal);
        });
    }
}

#[test]
fn every_chip_id() {
    for id in 0..=255 {
        let seen = run(0, |c| {
            chip(c);
            c.set(0xD0, &[id]);
        });
        assert_eq!(seen.found, id == 0x55, "{id:#x}");
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x77, 0, true),
        (0x77, 0x77, true),
        (0x77, 0x76, false),
        (0x70, 0, false),
    ] {
        let seen = run(5, |c| {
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
        // n = 2 trifft das Kalibrierungs-Lesen in detect: C ignoriert dessen Rückgabe
        // und rechnet mit uninitialisiertem Stack weiter (C-Fund), der Oracle stürzt ab.
        if n != 2 {
            run(10, |c| {
                chip(c);
                c.fail = vec![n];
            });
        }
        run(10, |c| {
            chip(c);
            c.busy_polls = n as u32 % 4;
            c.fail_late = vec![n];
        });
    }
}

#[test]
fn calculate_before_first_measurement() {
    // Vor der ersten Messung rechnet C mit den statisch genullten bmp085_ut, bmp085_up
    // und param_b5. Zweimal rechnen, damit auch der gespeicherte Zustand Vergleich folgt.
    let c = CDevice::new("bmp085", I2c);
    let (mut rc, mut cc) = (SimChip::new(I2c), SimChip::new(I2c));
    chip(&mut rc);
    chip(&mut cc);
    let mut rust = Bmp085::detect(&mut rc);
    let found = c.baro_detect(&mut cc);
    assert_eq!(rust.is_some(), found, "erkannt (Rust, C)");
    assert_eq!(rc.log, cc.log, "Busvorgänge der Suche");
    assert_eq!(rc.address(), cc.address(), "I2C-Adresse nach detect");
    let d = rust.as_mut().expect("erkannt");
    for aufruf in 0..2 {
        let (mut rp, mut rt, mut cp, mut ct) = (-1, -1, -1, -1);
        d.calculate(&mut rp, &mut rt);
        c.baro_calculate(&mut cp, &mut ct);
        assert_eq!(
            (rp, rt),
            (cp, ct),
            "calculate {aufruf} vor der ersten Messung (Rust, C)"
        );
    }
}

#[test]
fn busy_polls_beyond_tested_range() {
    // Ausserhalb der geprüften 0..3: Das Retry-Budget des Harness (20 Versuche je Schritt)
    // und die Auslieferung ausstehender Lese-Bytes müssen auf beiden Seiten gleich bleiben.
    // Feste Rohwerte aus dem Datenblatt-Beispiel, damit keine Division durch 0 im C-Oracle
    // abbricht (dort stürzt er mit SIGFPE ab, siehe random_samples).
    for polls in [4u32, 7, 20, 25, 100] {
        let seen = compare_baro::<Bmp085>(
            "bmp085",
            I2c,
            6,
            |c| {
                chip(c);
                c.busy_polls = polls;
                c.on_write(0xF4, 0x2E, 0xF6, &[0x6C, 0xFA]);
                c.on_write(0xF4, 0xF4, 0xF6, &[0x0B, 0xA4, 0x60]);
            },
            |_, _, _| {},
        );
        assert!(seen.found, "busy_polls {polls}");
        assert_eq!(seen.baro.len(), 6, "busy_polls {polls}");
    }
}
