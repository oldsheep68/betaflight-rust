// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::mag::ak9916::Ak9916;
use bf_drivers::mag::MagDriver;
use bf_hal_api::device::{BusKind, BusKind::I2c, DeviceBus};
use bf_oracle::Rng;
use bf_oracle_fc::device::{BusOp, SimChip};
use common::{compare_mag, randomize, Seen};

/// Baustein mit Kennung, bereit und ohne Überlauf
fn chip(c: &mut SimChip) {
    c.set(0x01, &[0x09]); // WIA2: Bausteinkennung
    c.set(0x10, &[0x01]); // ST1: bereit
    c.set(0x18, &[0x00]); // ST2: kein Überlauf
}

/// Nie bereit: ST1 ohne DRDY
fn never_ready(c: &mut SimChip) {
    chip(c);
    c.set(0x10, &[0x00]);
}

/// Zufällige Rohwerte, Status überwiegend bereit
fn each_random(c: &mut SimChip, _n: usize, rng: &mut Rng) {
    randomize(c, 0x11, 6, rng); // HXL..HZH
    randomize(c, 0x18, 1, rng); // ST2
    let mut st1 = [rng.next_u32() as u8];
    if !rng.next_u32().is_multiple_of(8) {
        st1[0] |= 0x01; // überwiegend bereit
    }
    c.set(0x10, &st1);
}

fn run(reads: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_mag::<Ak9916>("ak9916", I2c, reads, setup, each_random)
}

#[test]
fn random_samples() {
    let seen = run(2000, chip);
    assert!(seen.found && seen.init);
    assert!(seen.mag.len() > 500, "Messwerte: {}", seen.mag.len());
}

#[test]
fn never_ready_rearms_mode() {
    // Alle 25 Lesezugriffe ohne neue Daten setzt C die Betriebsart neu; compare_mag
    // vergleicht jeden Busvorgang, die Zählung prüft den Rhythmus zusätzlich direkt.
    let seen = compare_mag::<Ak9916>("ak9916", I2c, 100, never_ready, |_, _, _| {});
    assert!(seen.found && seen.init);
    assert!(seen.mag.is_empty());

    let mut c = SimChip::new(I2c);
    never_ready(&mut c);
    let mut d = Ak9916::detect(&mut c).expect("Baustein erkannt");
    assert!(d.init(&mut c));
    let mut data = [0i16; 3];
    for _ in 0..100 {
        assert!(!d.read(&mut c, &mut data));
    }
    let rearms = c
        .log
        .iter()
        .filter(|op| **op == BusOp::Write(0x0C, 0x31, 0x08))
        .count();
    assert_eq!(rearms, 1 + 100 / 25, "Neusetzen der Betriebsart");
}

#[test]
fn overflow_bit_discards() {
    for st2 in [0x08u8, 0x0C, 0xFF] {
        let seen = compare_mag::<Ak9916>(
            "ak9916",
            I2c,
            10,
            |c| {
                chip(c);
                c.set(0x18, &[st2]);
            },
            |_, _, _| {},
        );
        assert!(seen.found && seen.init, "st2={st2:#x}");
        assert!(seen.mag.is_empty(), "st2={st2:#x}");
    }
}

#[test]
fn measurement_scaling() {
    // raw * 3 / 2 ergibt Milligauss, auf int16 begrenzt; die Division rundet wie in C gegen null.
    let cases: [([u8; 6], [i16; 3]); 2] = [
        ([0xFF, 0xFF, 2, 0, 3, 0], [-1, 3, 4]),
        ([0xFF, 0x7F, 0x00, 0x80, 3, 0], [32767, -32768, 4]),
    ];
    for (bytes, expected) in cases {
        let seen = compare_mag::<Ak9916>(
            "ak9916",
            I2c,
            10,
            |c| {
                chip(c);
                c.set(0x11, &bytes);
            },
            |_, _, _| {},
        );
        assert_eq!(seen.mag.first(), Some(&expected), "{bytes:?}");
    }
}

#[test]
fn init_fails_on_wrong_mode_readback() {
    // Die Einrichtung liest die Betriebsart zurück (on_write): stimmt sie nicht, ist init false.
    for wrong in [0x00u8, 0x02, 0x09, 0x88] {
        let seen = compare_mag::<Ak9916>(
            "ak9916",
            I2c,
            10,
            |c| {
                chip(c);
                c.on_write(0x31, 0x08, 0x31, &[wrong]);
            },
            |_, _, _| {},
        );
        assert!(seen.found, "{wrong:#x}");
        assert_eq!(seen.init, (wrong & 0x1F) == 0x08, "{wrong:#x}");
    }
}

#[test]
fn every_chip_id() {
    for id in 0..=255u8 {
        let seen = compare_mag::<Ak9916>("ak9916", I2c, 0, |c| c.set(0x01, &[id]), |_, _, _| {});
        assert_eq!(seen.found, id == 0x09, "{id:#x}");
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
fn spi_detect_returns_none() {
    // An SPI gibt es den Baustein nicht: detect bricht ohne Busvorgang ab.
    let seen = compare_mag::<Ak9916>("ak9916", BusKind::Spi, 5, chip, |_, _, _| {});
    assert!(!seen.found);
}

#[test]
fn bus_errors() {
    for n in 0..40usize {
        for polls in 0..=3u32 {
            run(60, |c| {
                chip(c);
                c.busy_polls = polls;
                c.fail = vec![n];
            });
            run(60, |c| {
                chip(c);
                c.busy_polls = polls;
                c.fail_late = vec![n];
            });
        }
    }
}

/// Zähler über gemischte Folgen: Ein bereit gelesener Wert setzt den Zähler zurück, auch einer
/// mit Überlaufbit. Das Neusetzen der Betriebsart folgt erst nach 25 Folgewerten ohne Daten.
#[test]
fn no_data_count_carries_across_reads() {
    // 24x nicht bereit, 1x bereit, 24x nicht bereit, 1x bereit mit Überlauf, 25x nicht bereit.
    let script = |c: &mut SimChip, n: usize| {
        let (st1, st2) = match n {
            24 => (0x01, 0x00), // bereit: Zähler zurück, ein Messwert
            49 => (0x01, 0x08), // bereit mit Überlauf: verworfen, Zähler trotzdem zurück
            _ => (0x00, 0x00),
        };
        c.set(0x10, &[st1]);
        c.set(0x18, &[st2]);
    };

    let seen = compare_mag::<Ak9916>("ak9916", I2c, 75, chip, |c, n, _| script(c, n));
    assert!(seen.found && seen.init);
    assert_eq!(seen.mag.len(), 1, "nur Aufruf 24 liefert einen Messwert");

    // Gleiches Skript nur in Rust: Das Neusetzen kommt genau einmal, beim letzten Lesezugriff.
    let mut c = SimChip::new(I2c);
    chip(&mut c);
    let mut d = Ak9916::detect(&mut c).expect("Baustein erkannt");
    assert!(d.init(&mut c));
    let mut data = [0i16; 3];
    for n in 0..75 {
        script(&mut c, n);
        let _ = d.read(&mut c, &mut data);
    }
    let writes: Vec<usize> = c
        .log
        .iter()
        .enumerate()
        .filter(|(_, op)| **op == BusOp::Write(0x0C, 0x31, 0x08))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(writes.len(), 2, "Einrichtung und genau ein Neusetzen");
    let block_reads = c.log[..writes[1]]
        .iter()
        .filter(|op| **op == BusOp::Read(0x0C, 0x10, 9))
        .count();
    assert_eq!(
        block_reads, 75,
        "Neusetzen erst nach 25 Folgewerten ohne Daten"
    );
}

/// Das Neusetzen der Betriebsart mitten im Lesen verhält sich auch bei Busfehlern wie in C:
/// Schlägt das Schreiben fehl, bricht die Einrichtung ohne Rücklesen ab, der Zähler ist schon 0.
#[test]
fn rearm_under_bus_errors() {
    // Transfer 28 ist die Blocklesung, die den Zähler auf 25 bringt, 29/30 schreiben und lesen
    // die Betriebsart beim Neusetzen (0 WIA2, 1 CNTL3, 2/3 CNTL2 der Einrichtung, ab 4 je
    // Lesezugriff eine Blocklesung).
    for fail in [28usize, 29, 30] {
        let seen = compare_mag::<Ak9916>(
            "ak9916",
            I2c,
            60,
            |c| {
                never_ready(c);
                c.fail = vec![fail];
            },
            |_, _, _| {},
        );
        assert!(seen.found && seen.init, "fail={fail}");
        assert!(seen.mag.is_empty(), "fail={fail}");
    }

    // Nummerierung geprüft: Bei fail=29 stirbt das Neusetzen beim Schreiben, das Rücklesen
    // entfällt; über 60 Lesezugriffe bleiben Einrichtung und ein späteres Neusetzen übrig.
    let mut c = SimChip::new(I2c);
    never_ready(&mut c);
    c.fail = vec![29];
    let mut d = Ak9916::detect(&mut c).expect("Baustein erkannt");
    assert!(d.init(&mut c));
    let mut data = [0i16; 3];
    for _ in 0..60 {
        let _ = d.read(&mut c, &mut data);
    }
    let mode_writes = c
        .log
        .iter()
        .filter(|op| **op == BusOp::Write(0x0C, 0x31, 0x08))
        .count();
    let mode_reads = c
        .log
        .iter()
        .filter(|op| **op == BusOp::Read(0x0C, 0x31, 1))
        .count();
    assert_eq!((mode_writes, mode_reads), (3, 2), "Neusetzen bei fail=29");
}
