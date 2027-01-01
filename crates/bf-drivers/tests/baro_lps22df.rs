// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::baro::lps22df::Lps22df;
use bf_drivers::baro::BaroDriver;
use bf_hal_api::device::BusKind::{self, I2c, Spi};
use bf_hal_api::device::DeviceBus;
use bf_oracle::Rng;
use bf_oracle_fc::device::SimChip;
use common::{compare_baro, Seen};

/// Baustein mit Kennung eingerichtet. Beim Schreiben von SWRESET wird das Bit
/// sofort gelöscht, damit `detect` nicht in das Timeout läuft.
fn chip(c: &mut SimChip) {
    c.set(0x0F, &[0xB4]); // WHO_AM_I: LPS22DF
    c.on_write(0x11, 0x04, 0x11, &[0x00]);
}

/// Zufällige Rohwerte vor jeder Messung. Temperatur-Hochbyte auf positive Werte
/// begrenzt (C-FIX F-035): Der C-Treiber liest ohne Vorzeichen.
fn random_each(c: &mut SimChip, _cycle: usize, rng: &mut Rng) {
    let mut data = [0u8; 5];
    rng.bytes(&mut data);
    data[4] &= 0x7F;
    c.set(0x28, &data);
}

fn run(kind: BusKind, cycles: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_baro::<Lps22df>("lps22df", kind, cycles, setup, random_each)
}

#[test]
fn random_samples() {
    for kind in [I2c, Spi] {
        let seen = run(kind, 2000, chip);
        assert!(
            seen.found && seen.baro.iter().any(|b| b.0 > 0 || b.1 != 0),
            "Baustein erkannt und Messwerte kamen"
        );
    }
}

#[test]
fn reset_stuck() {
    // Rücksetzbit bleibt gesetzt: nicht erkannt (Timeout wie in C).
    let seen = compare_baro::<Lps22df>(
        "lps22df",
        I2c,
        0,
        |c| {
            c.set(0x0F, &[0xB4]);
            // Kein on_write: SWRESET-Bit bleibt nach dem Schreiben gesetzt.
        },
        |_, _, _| {},
    );
    assert!(!seen.found, "Rücksetzbit bleibt gesetzt: nicht erkannt");
}

#[test]
fn reset_cleared_after_queries() {
    // Rücksetzbit fällt erst nach einigen Abfragen.
    let seen = compare_baro::<Lps22df>(
        "lps22df",
        I2c,
        5,
        |c| {
            c.set(0x0F, &[0xB4]);
            c.answer(0x11, &[0x04]);
            c.answer(0x11, &[0x04]);
            c.answer(0x11, &[0x00]);
        },
        |_, _, _| {},
    );
    assert!(
        seen.found,
        "Rücksetzbit fiel nach einigen Abfragen: erkannt"
    );
}

#[test]
fn every_chip_id() {
    for id in 0..=255 {
        for kind in [I2c, Spi] {
            let seen = run(kind, 0, |c| {
                chip(c);
                c.set(0x0F, &[id]);
            });
            assert_eq!(seen.found, id == 0xB4, "{id:#x}");
        }
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x5D, 0, true),     // Standardadresse wird gesetzt
        (0x5D, 0x5D, true),  // voreingestellte Standardadresse
        (0x5D, 0x76, false), // falsche voreingestellte Adresse
        (0x76, 0, false),    // andere Adresse: Standard wird gesetzt, aber nicht geantwortet
        (0x5E, 0, false),    // Nachbaradresse
    ] {
        let seen = run(I2c, 5, |c| {
            chip(c);
            c.only_address = Some(only);
            DeviceBus::set_address(c, preset);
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
        for busy_polls in 0..4 {
            run(I2c, 10, |c| {
                chip(c);
                c.busy_polls = busy_polls;
                c.fail_late = vec![n];
            });
        }
    }
}

#[test]
fn recognized_and_measurements() {
    let seen = run(I2c, 100, chip);
    assert!(seen.found, "Baustein wurde erkannt");
    assert!(!seen.baro.is_empty(), "Messwerte kamen");
    assert!(
        seen.baro.iter().any(|b| b.0 > 0 || b.1 != 0),
        "Messwerte sind nicht alle null"
    );
}

#[test]
fn reset_stuck_spi() {
    // Wie reset_stuck, aber an SPI: Timeout ohne CS-Freigabe (wie in C).
    let seen = compare_baro::<Lps22df>(
        "lps22df",
        Spi,
        0,
        |c| {
            c.set(0x0F, &[0xB4]);
            // Kein on_write: SWRESET-Bit bleibt nach dem Schreiben gesetzt.
        },
        |_, _, _| {},
    );
    assert!(!seen.found, "Rücksetzbit bleibt gesetzt: nicht erkannt");
}

#[test]
fn reset_poll_read_error() {
    // C hält den letzten Wert des Rücksetzbits, wenn eine Abfrage fehlschlägt
    // (barometer_lps22df.c:289: die Variable liegt vor der Schleife).
    // Erste Abfrage: Bit gesetzt, zweite schlägt fehl, dritte: Bit gelöscht.
    let seen = compare_baro::<Lps22df>(
        "lps22df",
        I2c,
        3,
        |c| {
            c.set(0x0F, &[0xB4]);
            c.answer(0x11, &[0x04]);
            c.answer(0x11, &[0x00]);
            c.fail = vec![3]; // zweite Reset-Abfrage schlägt fehl
        },
        |_, _, _| {},
    );
    assert!(seen.found, "trotz Lesefehler in der Reset-Abfrage erkannt");

    // Schlagen alle weiteren Abfragen fehl, läuft C in das Timeout und lehnt ab.
    let seen = compare_baro::<Lps22df>(
        "lps22df",
        I2c,
        0,
        |c| {
            c.set(0x0F, &[0xB4]);
            c.answer(0x11, &[0x04]);
            c.fail = (3..200).collect();
        },
        |_, _, _| {},
    );
    assert!(!seen.found, "Timeout nach Lesefehlern: nicht erkannt");
}

#[test]
fn negative_temperature() {
    // C-FIX(F-035): Negative Rohtemperaturen werden als i16 interpretiert.
    // Der C-Treiber liest ohne Vorzeichen (0xFFF0 → 65520), daher kein C-Vergleich.
    let mut chip = SimChip::new(I2c);
    chip.set(0x0F, &[0xB4]);
    chip.on_write(0x11, 0x04, 0x11, &[0x00]);
    chip.set(0x28, &[0x00, 0x00, 0x00, 0xF0, 0xFF]); // rawT = 0xFFF0 = -16

    let mut d = Lps22df::detect(&mut chip).expect("erkannt");

    assert!(d.read_up(&mut chip));
    while chip.busy(&mut false) {}
    assert!(d.get_up(&mut chip));

    let (mut p, mut t) = (0, 0);
    d.calculate(&mut p, &mut t);
    assert_eq!(t, -16, "0xFFF0 ergibt -16 (C-FIX F-035)");
}
