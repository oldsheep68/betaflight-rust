// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::baro::bmp388::Bmp388;
use bf_drivers::baro::BaroDriver;
use bf_hal_api::device::BusKind::{self, I2c, Spi};
use bf_hal_api::device::DeviceBus;
use bf_oracle::Rng;
use bf_oracle_fc::device::SimChip;
use common::{compare_baro, Seen};

/// Kalibrierung aus dem Unittest des Originals.
const CAL: [u8; 21] = [
    0x7C, 0x6C, // T1 = 27772
    0xCE, 0x48, // T2 = 18638
    0xF6, // T3 = -10
    0x6E, 0x03, // P1 = 878
    0x19, 0xF8, // P2 = -2023
    0x23, // P3 = 35
    0x00, // P4 = 0
    0x9C, 0x5F, // P5 = 24476
    0x25, 0x77, // P6 = 30501
    0xF3, // P7 = -13
    0xF6, // P8 = -10
    0xA1, 0x40, // P9 = 16545
    0x15, // P10 = 21
    0xC4, // P11 = -60
];

const T1: u32 = 27772;
/// 256 * T1: Unter diesem Rohwert liegt die Temperatur unter 0 °C (F-034).
const MIN_TEMP: u32 = 256 * T1; // 7109632

fn chip(c: &mut SimChip) {
    c.set(0x00, &[0x50]); // CHIP_ID = BMP388
    c.set(0x31, &CAL);
    if c.kind() == Spi {
        c.dummy = 1;
    }
}

/// Setzt zufällige Rohwerte; die Temperatur nie unter 256*T1.
fn random_data(c: &mut SimChip, rng: &mut Rng) {
    let mut data = [0u8; 6];
    for b in data.iter_mut() {
        *b = rng.next_u32() as u8;
    }
    let mut temp = data[3] as u32 | (data[4] as u32) << 8 | (data[5] as u32) << 16;
    if temp < MIN_TEMP {
        temp = MIN_TEMP + rng.next_u32() % (0x1000000 - MIN_TEMP);
        data[3] = temp as u8;
        data[4] = (temp >> 8) as u8;
        data[5] = (temp >> 16) as u8;
    }
    c.set(0x04, &data);
}

fn run(kind: BusKind, cycles: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_baro::<Bmp388>("bmp388", kind, cycles, setup, |c, _, rng| {
        random_data(c, rng)
    })
}

#[test]
fn datasheet_example() {
    let seen = compare_baro::<Bmp388>("bmp388", I2c, 1, chip, |c, _, _| {
        // Rohdruck 7323488 = 0x6FBF60, Rohtemperatur 9937920 = 0x97A400
        c.set(0x04, &[0x60, 0xBF, 0x6F, 0x00, 0xA4, 0x97]);
    });
    assert_eq!(seen.baro, [(101211, 4880)]);
}

#[test]
fn random_samples() {
    for kind in [I2c, Spi] {
        let seen = run(kind, 2000, chip);
        assert!(seen.found && seen.baro.iter().any(|b| b.0 > 0));
    }
}

#[test]
fn random_calibration() {
    for seed in 0..300 {
        let mut rng = Rng::new(seed);
        // T1 klein wählen, damit zufällige Temperaturen darüber liegen
        let cal: [u8; 21] = {
            let mut c = [0u8; 21];
            for b in c.iter_mut() {
                *b = rng.next_u32() as u8;
            }
            // T1 auf einen kleinen Wert setzen (Bytes 0-1)
            let t1 = rng.next_u32() % 1000 + 1;
            c[0] = t1 as u8;
            c[1] = (t1 >> 8) as u8;
            c
        };
        run(I2c, 20, |c| {
            chip(c);
            c.set(0x31, &cal);
        });
    }
}

#[test]
fn every_chip_id() {
    for id in 0..=255 {
        for kind in [I2c, Spi] {
            let seen = run(kind, 0, |c| {
                chip(c);
                c.set(0x00, &[id]);
            });
            assert_eq!(seen.found, id == 0x50 || id == 0x60, "{id:#x}");
        }
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x76, 0, true),
        (0x77, 0, false),
        (0x70, 0, false),
        (0x77, 0x77, true),
        (0x77, 0x76, false),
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
    // T1 = 0, damit auch ut = 0 (alter Pufferinhalt bei Busfehler) nicht unter 256*T1 liegt
    // und der C-Vergleich trotz C-FIX(F-034) gilt.
    let cal_t1_zero: [u8; 21] = {
        let mut c = CAL;
        c[0] = 0;
        c[1] = 0;
        c
    };
    let chip_t1_zero = |c: &mut SimChip| {
        c.set(0x00, &[0x50]);
        c.set(0x31, &cal_t1_zero);
    };
    for n in 0..40 {
        run(I2c, 10, |c| {
            chip_t1_zero(c);
            c.fail = vec![n];
        });
        run(I2c, 10, |c| {
            chip_t1_zero(c);
            c.busy_polls = n as u32 % 4;
            c.fail_late = vec![n, n + 1, n + 5];
        });
    }
}

/// Kalibrierung mit T1 = 0: Auch ut = 0 (alter Pufferinhalt bei Busfehler) liegt dann
/// nicht unter 256 * T1, und der C-Vergleich gilt trotz C-FIX(F-034).
fn cal_t1_zero() -> [u8; 21] {
    let mut c = CAL;
    c[0] = 0;
    c[1] = 0;
    c
}

/// busy_polls weit über dem in `bus_errors` geprüften Bereich 0..3, auch kombiniert mit
/// späten Lesefehlern. Retry-Budget und Busy-Polls bleiben auf beiden Seiten synchron.
#[test]
fn busy_polls_beyond_tested_range() {
    for polls in [4u32, 7, 20, 21, 25, 40, 45, 100] {
        for fail_late in [&[][..], &[5, 8, 11, 14][..]] {
            let seen = run(I2c, 12, |c| {
                c.set(0x00, &[0x50]);
                c.set(0x31, &cal_t1_zero());
                c.busy_polls = polls;
                c.fail_late = fail_late.to_vec();
            });
            assert!(seen.found, "busy_polls {polls}");
        }
    }
}

/// Busfehler am SPI (in `bus_errors` nur I2C); T1 = 0 wie dort.
#[test]
fn spi_bus_errors() {
    for n in 0..40 {
        run(Spi, 10, |c| {
            c.set(0x00, &[0x50]);
            c.set(0x31, &cal_t1_zero());
            c.dummy = 1;
            c.fail = vec![n];
        });
    }
}

/// Zweiter `detect`, dessen Chip-ID-Lesen fehlschlägt: Rust legt den Zustand je Aufruf
/// neu an und meldet den Baustein als nicht gefunden. C hält `bmp388_chip_id` als Globale,
/// prüft das Lese-Ergebnis nicht und meldet ihn weiterhin als erkannt (Fehler im
/// C-Original, siehe spec/evidence/review/T-1015.md); der C-Vergleich scheitert hier
/// absichtlich.
#[test]
fn second_detect_failed_chip_id_read() {
    let mut c = SimChip::new(I2c);
    chip(&mut c);
    assert!(Bmp388::detect(&mut c).is_some());
    let n = c.transfers();
    c.fail = vec![n]; // Chip-ID-Lesen des zweiten Detect
    assert!(Bmp388::detect(&mut c).is_none());
}

/// Wie darüber, aber das Kalibrierungs-Lesen des zweiten Detect scheitert. Rust rechnet
/// mit der frischen Null-Kalibrierung, C mit der stehen gebliebenen ersten (Fehler im
/// C-Original, siehe spec/evidence/review/T-1015.md).
#[test]
fn second_detect_failed_cal_read() {
    let mut c = SimChip::new(I2c);
    chip(&mut c);
    assert!(Bmp388::detect(&mut c).is_some());
    let n = c.transfers();
    c.fail = vec![n + 1]; // Kalibrierungs-Lesen des zweiten Detect
    let mut d = Bmp388::detect(&mut c).expect("erkannt");
    // Rohdruck 7323488, Rohtemperatur 9937920 wie in `datasheet_example`
    c.set(0x04, &[0x60, 0xBF, 0x6F, 0x00, 0xA4, 0x97]);
    while c.busy(&mut false) {}
    d.start_up(&mut c);
    while c.busy(&mut false) {}
    d.read_up(&mut c);
    while c.busy(&mut false) {}
    d.get_up(&mut c);
    let (mut p, mut t) = (-1, -1);
    d.calculate(&mut p, &mut t);
    // Null-Kalibrierung: Temperatur immer 0; mit der ersten Kalibrierung wäre es (101211, 4880).
    assert_eq!((p, t), (53342, 0));
}
/// F-034: Unter 0 °C rechnet C in uint32_t über. Hier direkt mit SimChip geprüft,
/// ohne C-Vergleich, da Rust den Überlauf korrigiert.
#[test]
fn f034_below_zero() {
    let mut c = SimChip::new(I2c);
    chip(&mut c);

    // Rohdruck 7323488 = 0x6FBF60
    let pressure_bytes = [0x60, 0xBF, 0x6F];

    let measure = |c: &mut SimChip, raw_temp: u32| -> (i32, i32) {
        c.set(
            0x04,
            &[
                pressure_bytes[0],
                pressure_bytes[1],
                pressure_bytes[2],
                raw_temp as u8,
                (raw_temp >> 8) as u8,
                (raw_temp >> 16) as u8,
            ],
        );
        let mut d = Bmp388::detect(c).expect("erkannt");
        // start_up, read_up, get_up
        while c.busy(&mut false) {}
        d.start_up(c);
        while c.busy(&mut false) {}
        d.read_up(c);
        while c.busy(&mut false) {}
        d.get_up(c);
        let (mut p, mut t) = (-1, -1);
        d.calculate(&mut p, &mut t);
        (p, t)
    };

    // Genau 0 °C: 256 * T1 = 7109632
    let (p0, t0) = measure(&mut c, MIN_TEMP);
    assert!(
        (p0 - 90025).abs() <= 2,
        "0 °C: {p0} Pa (erwartet 90025 ± 2)"
    );
    assert_eq!(t0, 0, "0 °C: Temperatur {t0}");

    // Darunter sinkt die Temperatur weiter unter 0
    for raw in [7100000u32, 7000000, 6500000] {
        let (p, t) = measure(&mut c, raw);
        assert!(t < 0, "Rohtemperatur {raw}: Temperatur {t} nicht unter 0");
        assert!(
            (p - p0).abs() < 3000,
            "Rohtemperatur {raw}: Druckänderung {} Pa zu gross",
            (p - p0).abs()
        );
    }
}
