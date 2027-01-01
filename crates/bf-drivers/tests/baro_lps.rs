// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::baro::lps::Lps;
use bf_drivers::baro::BaroDriver;
use bf_hal_api::device::BusKind::{self, I2c, Spi};
use bf_hal_api::device::DeviceBus;
use bf_oracle::Rng;
use bf_oracle_fc::device::SimChip;
use common::{compare_baro, Seen};

/// Baustein mit Kennung, Datenbereitschaft und Rohdaten eingerichtet.
/// Die Temperatur bleibt positiv (C-FIX F-036), damit der C-Vergleich stimmt.
fn chip(c: &mut SimChip) {
    c.set(0x0F, &[0xB1]); // WHO_AM_I: LPS22
    c.set(0x27, &[0x01]); // STATUS: Bit 0 gesetzt (Daten bereit)
    c.set(0x28, &[0x01, 0x00, 0x00, 0x00, 0x01]); // rawP = 1, rawT = 256
}

/// Zufällige Rohwerte vor jeder Messung. Status mal mit, mal ohne Bits 0 und 1.
/// Temperatur-Hochbyte auf positive Werte begrenzt (C-FIX F-036).
fn random_each(c: &mut SimChip, _cycle: usize, rng: &mut Rng) {
    let status = rng.next_u32() as u8;
    c.set(0x27, &[status]);
    let mut data = [0u8; 5];
    rng.bytes(&mut data);
    data[4] &= 0x7F;
    c.set(0x28, &data);
}

fn run(kind: BusKind, cycles: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_baro::<Lps>("lps", kind, cycles, setup, random_each)
}

#[test]
fn random_samples() {
    let seen = run(Spi, 2000, chip);
    assert!(
        seen.found && seen.baro.iter().any(|b| b.0 != 0 || b.1 != 0),
        "Baustein erkannt und Messwerte kamen"
    );
}

#[test]
fn never_ready() {
    // Baustein liefert nie Daten: STATUS bleibt 0, Bits 0 und 1 gelöscht.
    // Nach 500 ms ist die Suche nicht erfolgreich.
    let seen = compare_baro::<Lps>(
        "lps",
        Spi,
        0,
        |c| {
            c.set(0x0F, &[0xB1]); // WHO_AM_I gültig
                                  // Write-Verify funktioniert, SimChip speichert geschriebene Werte.
        },
        |_, _, _| {},
    );
    assert!(!seen.found, "nach 500 ms nicht erkannt");
}

#[test]
fn write_verify_fails() {
    // Rücklesen eines Registers falsch: nach Schreiben von 0x00 auf CTRL2
    // wird 0xFF gelesen, die Schreibprüfung schlägt fehl.
    let seen = compare_baro::<Lps>(
        "lps",
        Spi,
        0,
        |c| {
            c.set(0x0F, &[0xB1]); // WHO_AM_I gültig
            c.on_write(0x21, 0x00, 0x21, &[0xFF]);
        },
        |_, _, _| {},
    );
    assert!(!seen.found, "Schreibprüfung fehlgeschlagen");
}

#[test]
fn every_chip_id() {
    for id in 0..=255 {
        let seen = run(Spi, 0, |c| {
            chip(c);
            c.set(0x0F, &[id]);
        });
        assert_eq!(seen.found, id == 0xB1 || id == 0xBD, "{id:#x}");
    }
}

#[test]
fn addresses() {
    // LPS ist nur an SPI; an I2C liefert detect sofort None.
    for (only, preset) in [(0x76, 0), (0x77, 0), (0x70, 0), (0x77, 0x77), (0x77, 0x76)] {
        let seen = run(I2c, 0, |c| {
            chip(c);
            c.only_address = Some(only);
            c.set_address(preset);
        });
        assert!(!seen.found, "{only:#x} {preset:#x}");
    }
}

#[test]
fn negative_temperature() {
    // C-FIX(F-036): `rawT` als i16 deuten. C rechnet mit uint16_t und weicht hier
    // absichtlich ab, darum nur Rust gegen den erwarteten Wert, nicht gegen C.
    // Rohwert -480 (0xFE20) ergibt (-480 * 10) / 48 + 4250 = 4150.
    let mut sim = SimChip::new(Spi);
    chip(&mut sim);
    let mut d = Lps::detect(&mut sim).expect("Baustein erkannt");
    sim.set(0x28, &[0x00, 0x10, 0x00, 0x20, 0xFE]); // rawP = 4096, rawT = -480
    assert!(d.get_up(&mut sim));
    let (mut p, mut t) = (0, 0);
    d.calculate(&mut p, &mut t);
    assert_eq!((p, t), (100, 4150));
}

#[test]
fn detect_exits_on_either_raw_value() {
    // Die Suche endet, sobald Druck oder Temperatur ungleich 0 ist
    // (C: `while (rawT == 0 && rawP == 0)`). Je einer der beiden Rohwerte allein genügt.
    for data in [
        [0x00, 0x00, 0x00, 0x01, 0x00], // rawP = 0, rawT = 1
        [0x01, 0x00, 0x00, 0x00, 0x00], // rawP = 1, rawT = 0
    ] {
        let seen = compare_baro::<Lps>(
            "lps",
            Spi,
            2,
            |c| {
                c.set(0x0F, &[0xB1]);
                c.set(0x27, &[0x01]);
                c.set(0x28, &data);
            },
            |_, _, _| {},
        );
        assert!(seen.found, "{data:?}");
    }
}

#[test]
fn bus_errors() {
    // C-Fund F-054: Bei fehlgeschlagenem Datenlesen nutzt C uninitialisierten
    // Stack-Speicher (`uint8_t temp[5]` in lpsRead). Der Datenlesen-Vorgang
    // während detect ist Nummer 11 (Clock inkrementiert count nicht);
    // dort weichen Rust und C ab. Alle anderen Nummern sind deterministisch.
    for n in 0..40 {
        if n == 11 {
            continue; // C-Fund F-054: uninitialisierter Puffer bei fehlgeschlagenem Datenlesen
        }
        // SPI: fail wirkt auf Busvorgänge während detect und Messung.
        // Während der Messung bleibt STATUS 0, damit keine Daten gelesen werden
        // (C-Fund F-054 betrifft nur fehlgeschlagene Datenlesen).
        compare_baro::<Lps>(
            "lps",
            Spi,
            10,
            |c| {
                chip(c);
                c.fail = vec![n];
            },
            |c, _, _| c.set(0x27, &[0x00]),
        );
        // I2C: detect bricht sofort ab; fail/fail_late/busy_polls sind irrelevant
        for busy_polls in 0..4 {
            run(I2c, 10, |c| {
                chip(c);
                c.fail = vec![n];
                c.busy_polls = busy_polls;
                c.fail_late = vec![n, n + 1, n + 5];
            });
        }
    }
}
