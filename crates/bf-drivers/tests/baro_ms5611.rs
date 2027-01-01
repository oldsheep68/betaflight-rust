// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::baro::ms5611::{crc_ok, Ms5611};
use bf_drivers::baro::BaroDriver;
use bf_hal_api::device::BusKind::{self, I2c, Spi};
use bf_oracle_fc::device::{CDevice, SimChip};
use common::{compare_baro, randomize, Seen};

const CMD_ADC_READ: u8 = 0x00;
const CMD_ADC_CONV: u8 = 0x40;
const CMD_ADC_D1: u8 = 0x00;
const CMD_ADC_D2: u8 = 0x10;
const CMD_ADC_4096: u8 = 0x08;
const CMD_PROM_RD: u8 = 0xA0;

/// D1-Wandlung (Druck) mit OSR 4096: CMD_ADC_CONV + CMD_ADC_D1 + CMD_ADC_4096
const CMD_D1: u8 = CMD_ADC_CONV + CMD_ADC_D1 + CMD_ADC_4096;
/// D2-Wandlung (Temperatur) mit OSR 4096: CMD_ADC_CONV + CMD_ADC_D2 + CMD_ADC_4096
const CMD_D2: u8 = CMD_ADC_CONV + CMD_ADC_D2 + CMD_ADC_4096;

/// Kalibrierung aus dem Datenblatt, Abschnitt 3.12, mit korrigierter PROM-Prüfsumme.
fn datasheet_prom() -> [u16; 8] {
    fix_crc([0, 40127, 36924, 23317, 23282, 33464, 28312, 0])
}

/// Setzt das Prüfsummen-Nibble von Wert 7 so, dass `crc_ok` gilt: alle 16 Möglichkeiten.
fn fix_crc(mut prom: [u16; 8]) -> [u16; 8] {
    prom[7] &= 0xFF00;
    for crc in 0..16u16 {
        prom[7] = (prom[7] & 0xFF00) | crc;
        if crc_ok(&prom) {
            return prom;
        }
    }
    prom
}

fn set_prom(c: &mut SimChip, prom: &[u16; 8]) {
    for (i, word) in prom.iter().enumerate() {
        c.set(CMD_PROM_RD + 2 * i as u8, &word.to_be_bytes());
    }
}

fn chip(c: &mut SimChip) {
    set_prom(c, &datasheet_prom());
}

/// Legt fest, welche ADC-Werte die D1- und D2-Wandlung liefern.
fn conversions(c: &mut SimChip, d1: u32, d2: u32) {
    c.on_write(CMD_D1, 1, CMD_ADC_READ, &d1.to_be_bytes()[1..]);
    c.on_write(CMD_D2, 1, CMD_ADC_READ, &d2.to_be_bytes()[1..]);
}

fn run(kind: BusKind, cycles: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_baro::<Ms5611>("ms5611", kind, cycles, setup, |c, _, rng| {
        randomize(c, CMD_ADC_READ, 3, rng)
    })
}

#[test]
fn datasheet_example() {
    let seen = compare_baro::<Ms5611>(
        "ms5611",
        I2c,
        1,
        |c| {
            chip(c);
            conversions(c, 9085466, 8569150);
        },
        |_, _, _| {},
    );
    assert_eq!(seen.baro, [(100009, 2007)]);
}

#[test]
fn random_samples() {
    for kind in [I2c, Spi] {
        let seen = run(kind, 2000, chip);
        assert!(seen.found, "{kind:?}: nicht erkannt");
        assert!(
            seen.baro.iter().any(|b| b.0 != 0 || b.1 != 0),
            "{kind:?}: keine Messwerte"
        );
    }
}

#[test]
fn random_calibration() {
    for seed in 0..300 {
        let mut rng = bf_oracle::Rng::new(seed);
        let mut prom = [0u16; 8];
        for word in prom.iter_mut().take(7) {
            *word = rng.next_u32() as u16;
        }
        prom[7] = (rng.next_u32() as u16) & 0xFF00;
        prom[0] &= 0x00FF; // Signaturbyte (hohes Byte von Wert 0) != 0xFF
        let prom = fix_crc(prom);
        assert!(crc_ok(&prom), "Seed {seed}: keine gültige Prüfsumme");
        run(I2c, 20, |c| set_prom(c, &prom));
    }
}

#[test]
fn temperature_below_20_deg() {
    // D2 = 8000000 ergibt -0,62 °C: unter 20 °C, aber über -15 °C.
    let seen = compare_baro::<Ms5611>(
        "ms5611",
        I2c,
        5,
        |c| {
            chip(c);
            conversions(c, 9085466, 8_000_000);
        },
        |_, _, _| {},
    );
    assert!(seen.found);
    assert!(
        seen.baro.iter().all(|&(_, t)| (-1500..2000).contains(&t)),
        "{:?}",
        seen.baro
    );
}

#[test]
fn temperature_below_minus_15_deg() {
    // D2 = 7000000 ergibt -44,31 °C: unter -15 °C.
    let seen = compare_baro::<Ms5611>(
        "ms5611",
        I2c,
        5,
        |c| {
            chip(c);
            conversions(c, 9085466, 7_000_000);
        },
        |_, _, _| {},
    );
    assert!(seen.found);
    assert!(seen.baro.iter().all(|&(_, t)| t < -1500), "{:?}", seen.baro);
}

#[test]
fn wrong_crc_not_detected() {
    let seen = run(I2c, 1, |c| {
        let mut prom = datasheet_prom();
        prom[7] ^= 0x01; // Prüfsummen-Nibble kippen
        set_prom(c, &prom);
    });
    assert!(!seen.found);
}

#[test]
fn empty_memory_not_detected() {
    let seen = compare_baro::<Ms5611>("ms5611", I2c, 1, |_| {}, |_, _, _| {});
    assert!(!seen.found);
}

#[test]
fn every_signature() {
    for sig in 0..=255u8 {
        for kind in [I2c, Spi] {
            let seen = run(kind, 0, |c| {
                let mut prom = datasheet_prom();
                prom[0] = (prom[0] & 0x00FF) | (u16::from(sig) << 8);
                set_prom(c, &fix_crc(prom));
            });
            assert_eq!(seen.found, sig != 0xFF, "{sig:#x} {kind:?}");
        }
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x77, 0, true),
        (0x77, 0x77, true),
        (0x70, 0, false),
        (0x77, 0x76, false),
        (0x70, 0x70, true),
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
        for polls in 0..4 {
            run(I2c, 10, |c| {
                chip(c);
                c.busy_polls = polls;
                c.fail_late = vec![n];
            });
        }
    }
}

/// Zweites `read_ut`/`read_up`, bevor `get_ut`/`get_up` die Bytes des ersten Lesens geholt hat.
/// C holt sie am Anfang von `ms5611ReadUT`/`ms5611ReadUP` mit `busBusy` nach `sensor_data`
/// und beginnt danach das neue Lesen. Fehlt das Nachholen, scheitert bei Rust das neue
/// `start_read` still: Busprotokoll und Rückgaben bleiben gleich, aber `get_ut`/`get_up`
/// liefern die alten statt der neuen Bytes.
#[test]
fn read_while_read_pending() {
    const A: u32 = 8_569_150; // D2 aus dem Datenblatt
    const B: u32 = 9_085_466; // D1 aus dem Datenblatt
    for kind in [I2c, Spi] {
        let c = CDevice::new("ms5611", kind);
        let mut rc = SimChip::new(kind);
        let mut cc = SimChip::new(kind);
        for ch in [&mut rc, &mut cc] {
            chip(ch);
            ch.busy_polls = 0;
        }
        let mut rust = Ms5611::detect(&mut rc);
        assert_eq!(rust.is_some(), c.baro_detect(&mut cc), "{kind:?}: erkannt");
        let d = rust.as_mut().unwrap();

        for ch in [&mut rc, &mut cc] {
            ch.set(CMD_ADC_READ, &A.to_be_bytes()[1..]);
        }
        assert_eq!(
            d.start_ut(&mut rc),
            c.baro_step(&mut cc, 0),
            "{kind:?}: start_ut"
        );
        assert_eq!(
            d.read_ut(&mut rc),
            c.baro_step(&mut cc, 1),
            "{kind:?}: read_ut 1"
        );
        for ch in [&mut rc, &mut cc] {
            ch.set(CMD_ADC_READ, &B.to_be_bytes()[1..]);
        }
        assert_eq!(
            d.read_ut(&mut rc),
            c.baro_step(&mut cc, 1),
            "{kind:?}: read_ut 2"
        );
        assert_eq!(
            d.get_ut(&mut rc),
            c.baro_step(&mut cc, 2),
            "{kind:?}: get_ut"
        );

        for ch in [&mut rc, &mut cc] {
            ch.set(CMD_ADC_READ, &A.to_be_bytes()[1..]);
        }
        assert_eq!(
            d.start_up(&mut rc),
            c.baro_step(&mut cc, 3),
            "{kind:?}: start_up"
        );
        assert_eq!(
            d.read_up(&mut rc),
            c.baro_step(&mut cc, 4),
            "{kind:?}: read_up 1"
        );
        for ch in [&mut rc, &mut cc] {
            ch.set(CMD_ADC_READ, &B.to_be_bytes()[1..]);
        }
        assert_eq!(
            d.read_up(&mut rc),
            c.baro_step(&mut cc, 4),
            "{kind:?}: read_up 2"
        );
        assert_eq!(
            d.get_up(&mut rc),
            c.baro_step(&mut cc, 5),
            "{kind:?}: get_up"
        );

        let (mut rp, mut rt) = (-1, -1);
        let (mut cp, mut ct) = (-1, -1);
        d.calculate(&mut rp, &mut rt);
        c.baro_calculate(&mut cp, &mut ct);
        assert_eq!(
            (rp, rt),
            (cp, ct),
            "{kind:?}: Messwerte nach doppeltem Lesen ohne dazwischen liegendes get"
        );
    }
}
