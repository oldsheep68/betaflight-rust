// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::baro::bmp5xx::Bmp5xx;
use bf_drivers::baro::BaroDriver;
use bf_hal_api::device::BusKind::{self, I2c, Spi};
use bf_hal_api::device::DeviceBus;
use bf_oracle_fc::device::{CDevice, SimChip};
use common::{compare_baro, randomize, Seen};

fn chip(c: &mut SimChip) {
    c.set(0x01, &[0x50]); // BMP580 chip ID
}

fn run(kind: BusKind, cycles: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_baro::<Bmp5xx>(
        "bmp5xx",
        kind,
        cycles,
        |c| {
            setup(c);
            // An SPI kommt vor den Daten ein bedeutungsloses Byte
            c.dummy = if kind == Spi { 1 } else { 0 };
        },
        |c, _, rng| {
            randomize(c, 0x1D, 6, rng);
        },
    )
}

#[test]
fn random_samples() {
    for kind in [I2c, Spi] {
        let seen = run(kind, 2000, chip);
        assert!(seen.found && seen.baro.iter().any(|b| b.0 > 0));
    }
}

#[test]
fn both_chip_ids() {
    for id in [0x50, 0x51] {
        for kind in [I2c, Spi] {
            let seen = run(kind, 10, |c| {
                chip(c);
                c.set(0x01, &[id]);
            });
            assert!(seen.found, "{id:#x}");
        }
    }
}

#[test]
fn negative_temperatures() {
    let seen = compare_baro::<Bmp5xx>(
        "bmp5xx",
        I2c,
        100,
        |c| {
            chip(c);
            c.dummy = 0;
        },
        |c, _, _| {
            // Negative Temperatur: 24-bit signed, z.B. 0x800000 = -8388608
            c.set(0x1D, &[0x00, 0x00, 0x80, 0x00, 0x00, 0x40]);
        },
    );
    assert!(seen.baro.iter().all(|b| b.1 < 0));
}

#[test]
fn every_chip_id() {
    for id in 0..=255 {
        for kind in [I2c, Spi] {
            let seen = run(kind, 0, |c| {
                chip(c);
                c.set(0x01, &[id]);
            });
            assert_eq!(seen.found, id == 0x50 || id == 0x51, "{id:#x}");
        }
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x47, 0, true),
        (0x46, 0, true),
        (0x45, 0, false),
        (0x46, 0x46, true),
        (0x46, 0x47, false),
        (0x47, 0x47, true),
        (0x47, 0x46, false),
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
            c.fail_late = vec![n];
        });
    }
}

#[test]
fn spi_bus_errors() {
    for n in 0..40 {
        run(Spi, 10, |c| {
            chip(c);
            c.fail = vec![n];
        });
    }
}

/// Die erste Kennung ist unbekannt, das Lesen unter der zweiten Adresse scheitert:
/// Die zuvor gelesene Kennung gilt weiter, der Baustein gilt als nicht gefunden.
#[test]
fn second_id_read_fails() {
    let seen = run(I2c, 5, |c| {
        chip(c);
        c.answer(0x01, &[0x99]); // erste Kennung unbekannt
        c.fail = vec![1]; // Lesen unter der zweiten Adresse scheitert
    });
    assert!(!seen.found);
}

/// `read_up` scheitert 20-mal in Folge (Retry-Budget des Harness erschöpft):
/// `get_up` wertet die zuvor gelesenen Bytes aus, wie in C.
#[test]
fn stale_data_after_read_failures() {
    for kind in [I2c, Spi] {
        let seen = compare_baro::<Bmp5xx>(
            "bmp5xx",
            kind,
            6,
            |c| {
                chip(c);
                c.dummy = if kind == Spi { 1 } else { 0 };
            },
            |c, cycle, rng| {
                if cycle < 3 {
                    randomize(c, 0x1D, 6, rng);
                } else {
                    // Die nächsten 25 Vorgänge scheitern: read_up bekommt in 20 Versuchen keine neuen Bytes.
                    let n = c.transfers();
                    c.fail = (n..n + 25).collect();
                }
            },
        );
        assert!(seen.found);
        assert!(seen.baro[3..].iter().all(|&v| v == seen.baro[2]));
    }
}

/// Rohwerte an den Grenzen: Vorzeichenbit, Abschneiden der Division gegen 0, Druckgrenzen.
#[test]
fn calculate_boundaries() {
    // (Rohtemperatur mit Vorzeichen, Rohdruck); Temperatur = trunc(ut * 100 / 65536), Druck = up / 64
    let cases: &[(i32, u32)] = &[
        (0, 0),
        (1, 63),
        (655, 64),
        (656, 65),
        (-655, 0x0F_FFFF),
        (-656, 0x10_0000),
        (0x7F_FFFF, 0xFF_FFFF),
        (-8_388_608, 0), // 0x800000, kleinste negative Temperatur
        (-1, 1),
        (12_345, 20_480),
        (-12_345, 0x01_2345),
    ];
    let expected: &[(i32, i32)] = &[
        (0, 0),
        (0, 0),
        (1, 0),
        (1, 1),
        (16383, 0),
        (16384, -1),
        (262143, 12799),
        (0, -12800),
        (0, 0),
        (320, 18),
        (1165, -18),
    ];
    for kind in [I2c, Spi] {
        let seen = compare_baro::<Bmp5xx>(
            "bmp5xx",
            kind,
            cases.len(),
            |c| {
                chip(c);
                c.dummy = if kind == Spi { 1 } else { 0 };
            },
            |c, cycle, _| {
                let (ut, up) = cases[cycle];
                let mut frame = [0u8; 6];
                frame[..3].copy_from_slice(&(ut as u32 & 0xFF_FFFF).to_le_bytes()[..3]);
                frame[3..].copy_from_slice(&up.to_le_bytes()[..3]);
                c.set(0x1D, &frame);
            },
        );
        assert!(seen.found);
        assert_eq!(seen.baro, expected);
    }
}

/// `calculate` vor der ersten Messung, zweimal aufgerufen: Die Startwerte entsprechen
/// den statisch genullten C-Variablen (`bmp5xx_up`, `bmp5xx_ut`).
#[test]
fn calculate_before_first_measurement() {
    for kind in [I2c, Spi] {
        let dev = CDevice::new("bmp5xx", kind);
        let mut rc = SimChip::new(kind);
        let mut cc = SimChip::new(kind);
        chip(&mut rc);
        chip(&mut cc);
        if kind == Spi {
            rc.dummy = 1;
            cc.dummy = 1;
        }
        let mut d = Bmp5xx::detect(&mut rc).expect("erkannt");
        assert!(dev.baro_detect(&mut cc));
        for _ in 0..2 {
            let (mut rp, mut rt) = (-1, -1);
            let (mut cp, mut ct) = (-1, -1);
            d.calculate(&mut rp, &mut rt);
            dev.baro_calculate(&mut cp, &mut ct);
            assert_eq!((rp, rt), (cp, ct));
            assert_eq!((rp, rt), (0, 0));
        }
    }
}

/// Zweiter `detect` auf derselben Instanz: C hält `bmp5xx_up`, `bmp5xx_ut` und den
/// Puffer als Modul-Globals über den Aufruf hinweg (barometer_bmp5xx.c:225-228), Rust legt
/// den Zustand je `detect` neu an (Vorgabe aus T-1020). In der Firmware kommt ein zweiter
/// Aufruf nicht vor (sensors/barometer.c:390). Siehe spec/evidence/review/T-1020.md.
#[test]
fn second_detect_starts_fresh() {
    let mut c = SimChip::new(I2c);
    chip(&mut c);
    let mut d = Bmp5xx::detect(&mut c).expect("erkannt");
    // Erste Messung: ut = 12345, up = 20480 -> (320, 18)
    c.set(0x1D, &[0x39, 0x30, 0x00, 0x00, 0x50, 0x00]);
    while c.busy(&mut false) {}
    d.start_up(&mut c);
    d.read_up(&mut c);
    d.get_up(&mut c);
    let (mut p, mut t) = (-1, -1);
    d.calculate(&mut p, &mut t);
    assert_eq!((p, t), (320, 18));
    // Zweiter Detect, dann scheitert das Lesen: Rust rechnet mit dem frischen Null-Zustand.
    let mut d = Bmp5xx::detect(&mut c).expect("erkannt");
    let n = c.transfers();
    c.fail = vec![n];
    assert!(!d.read_up(&mut c));
    d.get_up(&mut c);
    d.calculate(&mut p, &mut t);
    // C läge hier bei (320, 18) (stehen gebliebene Statics), siehe Bericht.
    assert_eq!((p, t), (0, 0));
}
