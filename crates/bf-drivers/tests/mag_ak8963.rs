// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::mag::ak8963::Ak8963;
use bf_drivers::mag::MagDriver;
use bf_hal_api::device::{BusKind::I2c, BusKind::Spi, DeviceBus};
use bf_oracle::Rng;
use bf_oracle_fc::device::{BusOp, SimChip};
use common::{compare_mag, randomize, Seen};

/// Baustein mit Kennung, bereit und ohne Fehler
fn chip(c: &mut SimChip) {
    c.set(0x00, &[0x48]); // WIA: Bausteinkennung
    c.set(0x02, &[0x01]); // ST1: bereit
    c.set(0x09, &[0x00]); // ST2: kein Überlauf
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
    compare_mag::<Ak8963>("ak8963", I2c, reads, setup, each_random)
}

#[test]
fn random_samples() {
    let seen = run(2000, chip);
    assert!(seen.found && seen.init);
    assert!(!seen.mag.is_empty());
}

#[test]
fn status2_overflow_and_each_bit() {
    for (st2, meas) in [(0x00u8, true), (0x08, false)] {
        let seen = compare_mag::<Ak8963>(
            "ak8963",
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
    for bit in 0..8 {
        let st2 = 1u8 << bit;
        let seen = compare_mag::<Ak8963>(
            "ak8963",
            I2c,
            10,
            |c| {
                chip(c);
                c.set(0x09, &[st2]);
                c.set(0x03, &[1, 2, 3, 4, 5, 6]);
            },
            |_, _, _| {},
        );
        assert_eq!(
            !seen.mag.is_empty(),
            st2 & 0x08 == 0,
            "st2={st2:#x} (Bit {bit})"
        );
    }
}

#[test]
fn status1_ready_bit() {
    for (st1, meas) in [
        (0x00u8, false), // nicht bereit
        (0x01, true),    // bereit
        (0x02, false),   // Überlauf, aber nicht bereit
        (0x03, true),    // bereit und Überlauf: C prüft nur bereit
        (0xFF, true),
    ] {
        let seen = compare_mag::<Ak8963>(
            "ak8963",
            I2c,
            10,
            |c| {
                chip(c);
                c.set(0x02, &[st1]);
                c.set(0x03, &[1, 2, 3, 4, 5, 6]);
            },
            |_, _, _| {},
        );
        assert_eq!(!seen.mag.is_empty(), meas, "st1={st1:#x}");
    }
}

#[test]
fn asa_values_and_raw_values() {
    for asa in [0u8, 1, 127, 128, 255] {
        for raw in [-32768i16, -1, 0, 1, 32767] {
            let gain = i32::from(asa) + 128;
            let expected = (i32::from(raw) * gain / 256)
                .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            let bytes = raw.to_le_bytes();
            let seen = compare_mag::<Ak8963>(
                "ak8963",
                I2c,
                1,
                |c| {
                    chip(c);
                    c.set(0x10, &[asa, asa, asa]);
                    c.set(
                        0x03,
                        &[bytes[0], bytes[1], bytes[0], bytes[1], bytes[0], bytes[1]],
                    );
                },
                |_, _, _| {},
            );
            assert!(seen.found && seen.init, "asa={asa} raw={raw}");
            assert_eq!(seen.mag, vec![[expected; 3]], "asa={asa} raw={raw}");
        }
    }
}

#[test]
fn every_chip_id() {
    for id in 0..=255u8 {
        let seen = compare_mag::<Ak8963>("ak8963", I2c, 0, |c| c.set(0x00, &[id]), |_, _, _| {});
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
        // Der vierte Vorgang nach detect (das Lesen der Abgleichwerte) darf in
        // compare_mag nicht fehlschlagen: C rechnet dann mit uninitialisierten
        // Werten weiter (F-042), dieser Fall wird allein am SimChip geprüft.
        if n != 4 {
            run(60, |c| {
                chip(c);
                c.fail = vec![n];
            });
        }
        run(60, |c| {
            chip(c);
            c.fail_late = vec![n];
        });
    }
}

#[test]
fn init_fails_when_asa_read_fails() {
    // C-FIX(F-042): Allein am SimChip, denn C rechnet nach dem Fehler mit
    // uninitialisierten Abgleichwerten weiter.
    let mut c = SimChip::new(I2c);
    c.set(0x00, &[0x48]);
    c.fail = vec![4]; // vierter Vorgang nach detect: das Lesen der Abgleichwerte
    let mut d = Ak8963::detect(&mut c).expect("Baustein erkannt");
    assert!(!d.init(&mut c));
    assert_eq!(
        c.log.last(),
        Some(&BusOp::Read(0x0C, 0x10, 3)),
        "nach dem fehlgeschlagenen Lesen kommt kein weiterer Vorgang"
    );
    assert_eq!(c.transfers(), 5);
}

#[test]
fn spi_detect_sends_nothing() {
    let mut c = SimChip::new(Spi);
    c.set(0x00, &[0x48]);
    assert!(Ak8963::detect(&mut c).is_none());
    assert!(c.log.is_empty());
}
