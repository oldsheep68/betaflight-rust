// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::mag::ak8975::Ak8975;
use bf_drivers::mag::MagDriver;
use bf_hal_api::device::{BusKind::I2c, DeviceBus};
use bf_oracle::Rng;
use bf_oracle_fc::device::{BusOp, SimChip};
use common::{compare_mag, randomize, Seen};

/// Baustein mit Kennung, bereit und ohne Fehler
fn chip(c: &mut SimChip) {
    c.set(0x00, &[0x48]); // WIA: Bausteinkennung
    c.set(0x02, &[0x01]); // ST1: bereit
    c.set(0x09, &[0x00]); // ST2: kein Fehler, kein Überlauf
}

/// Zufällige Messbytes, Status überwiegend bereit
fn each_random(c: &mut SimChip, _n: usize, rng: &mut Rng) {
    randomize(c, 0x03, 6, rng); // HXL..HZH
    randomize(c, 0x09, 1, rng); // ST2
    let mut st1 = [rng.next_u32() as u8];
    if !rng.next_u32().is_multiple_of(8) {
        st1[0] |= 0x01; // überwiegend bereit
    }
    c.set(0x02, &st1);
}

fn run(reads: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_mag::<Ak8975>("ak8975", I2c, reads, setup, each_random)
}

#[test]
fn random_samples() {
    let seen = run(2000, chip);
    assert!(seen.found && seen.init);
    assert!(!seen.mag.is_empty());
}

#[test]
fn status2_error_and_overflow() {
    for (st2, meas) in [(0x00u8, true), (0x04, false), (0x08, false), (0x0C, false)] {
        let seen = compare_mag::<Ak8975>(
            "ak8975",
            I2c,
            100,
            |c| {
                chip(c);
                c.set(0x09, &[st2]);
                c.set(0x03, &[1, 2, 3, 4, 5, 6]);
            },
            |_, _, _| {},
        );
        assert_eq!(!seen.mag.is_empty(), meas, "st2={st2:#x}");
    }
}

#[test]
fn asa_values() {
    for asa in [0u8, 128, 255] {
        let seen = compare_mag::<Ak8975>(
            "ak8975",
            I2c,
            500,
            |c| {
                chip(c);
                c.set(0x10, &[asa, asa, asa]);
            },
            |c, _, rng| randomize(c, 0x03, 6, rng),
        );
        assert!(seen.found && seen.init && !seen.mag.is_empty(), "asa={asa}");
    }
}

#[test]
fn every_chip_id() {
    for id in 0..=255u8 {
        let seen = compare_mag::<Ak8975>("ak8975", I2c, 0, |c| c.set(0x00, &[id]), |_, _, _| {});
        assert_eq!(seen.found, id == 0x48, "{id:#x}");
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x0Cu8, 0u8, true), // Standardadresse
        (0x0C, 0x0C, true),  // voreingestellt auf die Standardadresse
        (0x0E, 0, false),    // falsche Adresse
        (0x0E, 0x0E, true),  // voreingestellte Adresse bleibt erhalten
    ] {
        let seen = run(5, |c| {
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
            // Der dritte Vorgang nach detect (das Lesen der Abgleichwerte) darf in
            // compare_mag nicht fehlschlagen: C rechnet dann mit uninitialisierten
            // Werten weiter (F-042), dieser Fall wird allein am SimChip geprüft.
            if n != 3 {
                run(60, |c| {
                    chip(c);
                    c.busy_polls = polls;
                    c.fail = vec![n];
                });
            }
            run(60, |c| {
                chip(c);
                c.busy_polls = polls;
                c.fail_late = vec![n];
            });
        }
    }
}

/// Grenzen von `parseMag`: Begrenzung auf int16, Vorzeichenwechsel bei -32768
/// (C: implementation-defined, auf GCC Überlauf), Division gegen null.
/// Je Achse eigene Abgleich- und Rohwerte; erwartet = `-parseMag` wie in C.
#[test]
fn parse_mag_boundaries() {
    let cases: [[(u8, [u8; 2], i16); 3]; 3] = [
        // Begrenzung unten mit Überlauf beim Vorzeichenwechsel, oben, Division gegen null
        [
            (255, [0x00, 0x80], -32768),
            (255, [0xFF, 0x7F], -32767),
            (0, [0xFF, 0xFF], 0),
        ],
        // Division gegen null bei negativem Produkt, genau an der Grenze von int16
        [
            (0, [0x01, 0xFF], 127),
            (128, [0x00, 0x80], -32768),
            (128, [0xFF, 0x7F], -32767),
        ],
        // Erste Rohwerte, die die Begrenzung auslösen (Verstärkung 383)
        [
            (255, [0x8F, 0x55], -32767),
            (255, [0x71, 0xAA], -32768),
            (255, [0x72, 0xAA], 32767),
        ],
    ];
    for axes in cases {
        let seen = compare_mag::<Ak8975>(
            "ak8975",
            I2c,
            10,
            |c| {
                chip(c);
                for (i, (asa, raw, _)) in axes.iter().enumerate() {
                    c.set(0x10 + i as u8, &[*asa]);
                    c.set(0x03 + 2 * i as u8, raw);
                }
            },
            |_, _, _| {},
        );
        let expected = axes.map(|(_, _, v)| v);
        assert_eq!(seen.mag.last(), Some(&expected), "{axes:?}");
    }
}

/// Jeder Abgleichwert 0 bis 255: Die Verstärkung ist `asa + 128`, also 128 bis 383.
/// Bisherige Tests decken nur 0, 128 und 255 ab.
#[test]
fn every_asa_value() {
    for asa in 0..=255u8 {
        let seen = compare_mag::<Ak8975>(
            "ak8975",
            I2c,
            5,
            |c| {
                chip(c);
                c.set(0x10, &[asa, asa, asa]);
                c.set(0x03, &[0x34, 0x12, 0x78, 0x56, 0xBC, 0x9A]);
            },
            |_, _, _| {},
        );
        assert!(seen.found && seen.init && !seen.mag.is_empty(), "asa={asa}");
    }
}

#[test]
fn init_fails_when_asa_read_fails() {
    // C-FIX(F-042): Allein am SimChip, denn C rechnet nach dem Fehler mit
    // uninitialisierten Abgleichwerten weiter.
    let mut c = SimChip::new(I2c);
    c.set(0x00, &[0x48]);
    c.fail = vec![3]; // dritter Vorgang nach detect: das Lesen der Abgleichwerte
    let mut d = Ak8975::detect(&mut c).expect("Baustein erkannt");
    assert!(!d.init(&mut c));
    assert_eq!(
        c.log.last(),
        Some(&BusOp::Read(0x0C, 0x10, 3)),
        "nach dem fehlgeschlagenen Lesen kommt kein weiterer Vorgang"
    );
    assert_eq!(c.transfers(), 4);
}
