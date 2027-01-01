// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::baro::smpb_02b::Smpb02b;
use bf_drivers::baro::BaroDriver;
use bf_hal_api::device::BusKind::{self, I2c, Spi};
use bf_hal_api::device::DeviceBus;
use bf_oracle::Rng;
use bf_oracle_fc::device::{CDevice, SimChip};
use common::{compare_baro, randomize, Seen};

/// Baustein mit Kennung und typischer Kalibrierung eingerichtet.
/// Register sind big-endian wie in `readSignedRegister`.
/// REG_COE_PR21 (bp) steht auf 0: Im C-Vergleich sind nur 0 und ±32767 erlaubt (C-FIX F-039).
fn chip(c: &mut SimChip) {
    c.set(0xD1, &[0x5C]); // REG_CHIP_ID
    c.set(0xA0, &[0x0F, 0x42, 0x40]); // REG_COE_PR11: cp = 1000000
    c.set(0xA3, &[0x00, 0x00]); // REG_COE_PR21: bp = 30
    c.set(0xA5, &[0x10, 0x00]); // REG_COE_PR31: ap raw = 4096
    c.set(0xA7, &[0x00, 0x00]); // REG_COE_TEMP11: ct raw = 0
    c.set(0xA9, &[0x00, 0x00]); // REG_COE_TEMP21: bt raw = 0
    c.set(0xAB, &[0x04, 0x00]); // REG_COE_TEMP31: at raw = 1024
    c.set(0xAD, &[0x0F, 0x42, 0x40]); // REG_COE_PTAT11: ca = 1000000
    c.set(0xB1, &[0x00, 0x00]); // REG_COE_PTAT21: ba raw = 0
    c.set(0xB3, &[0x20, 0x00]); // REG_COE_PTAT31: aa raw = 8192
}

fn run(kind: BusKind, cycles: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_baro::<Smpb02b>("2smpb_02b", kind, cycles, setup, |c, _, rng| {
        randomize(c, 0xF7, 6, rng)
    })
}

#[test]
fn example_values() {
    let seen = compare_baro::<Smpb02b>("2smpb_02b", I2c, 1, chip, |c, _, _| {
        c.set(0xF7, &[0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC]);
    });
    assert!(seen.found);
    assert_eq!(seen.baro, [(-289_405, 3647)]);
}

#[test]
fn random_samples() {
    for kind in [I2c, Spi] {
        let seen = run(kind, 2000, chip);
        assert!(
            seen.found && seen.baro.iter().any(|b| b.0 != 0 || b.1 != 0),
            "{kind:?}: Baustein erkannt und Messwerte kamen"
        );
    }
}

/// Register-Rohwerte eines zufälligen Kalibrierungs-Datensatzes.
struct CalRaw {
    apt31: i16,
    bpt21: i16,
    apt11: i32,
    pr31: i16,
    pr21: i16,
    pr11: i32,
    temp31: i16,
    temp21: i16,
    temp11: i16,
}

/// Legt Kennung und Kalibrierung in die Register (big-endian).
fn set_cal(c: &mut SimChip, raw: &CalRaw) {
    let be24 = |v: i32| {
        let b = (v as u32 & 0x00FF_FFFF).to_be_bytes();
        [b[1], b[2], b[3]]
    };
    c.set(0xD1, &[0x5C]); // REG_CHIP_ID
    c.set(0xA0, &be24(raw.pr11)); // REG_COE_PR11
    c.set(0xA3, &raw.pr21.to_be_bytes()); // REG_COE_PR21
    c.set(0xA5, &raw.pr31.to_be_bytes()); // REG_COE_PR31
    c.set(0xA7, &raw.temp11.to_be_bytes()); // REG_COE_TEMP11
    c.set(0xA9, &raw.temp21.to_be_bytes()); // REG_COE_TEMP21
    c.set(0xAB, &raw.temp31.to_be_bytes()); // REG_COE_TEMP31
    c.set(0xAD, &be24(raw.apt11)); // REG_COE_PTAT11
    c.set(0xB1, &raw.bpt21.to_be_bytes()); // REG_COE_PTAT21
    c.set(0xB3, &raw.apt31.to_be_bytes()); // REG_COE_PTAT31
}

/// Koeffizienten und Messwerte wie im Treiber gerechnet (f32, gleiche Reihenfolge).
/// Dient nur dazu, Kalibrierungen mit nicht endlichem oder über 10^9 grossem
/// Ergebnis vorher auszusortieren.
fn expected(raw: &CalRaw, dtp_p: i32, dtp_t: i32) -> (f32, f32) {
    let aa = (4.2e-4 * f32::from(raw.apt31)) / 32767.0;
    let ba = (8.0 * f32::from(raw.bpt21)) / 32767.0 - 1.6e2;
    let ca = raw.apt11;
    let ap = (3.0e-5 * f32::from(raw.pr31)) / 32767.0;
    let bp = (10.0 * f32::from(raw.pr21)) / 32767.0 + 3.0e1;
    let cp = raw.pr11;
    let at = (8.0e-11 * f32::from(raw.temp31)) / 32767.0;
    let bt = (1.6e-6 * f32::from(raw.temp21)) / 32767.0 - 6.6e-6;
    let ct = (8.5e-3 * f32::from(raw.temp11)) / 32767.0 + 4.0e-2;

    let tmp = ba * ba;
    let tr = (-ba - libm::sqrtf(tmp - 4.0 * aa * (ca - dtp_t) as f32)) / (2.0 * aa);
    let temperature = tr / 256.0;

    let tmp = bp * bp;
    let pl = (libm::sqrtf(tmp - 4.0 * ap * (cp - dtp_p) as f32) - bp) / (2.0 * ap);

    let tmp = tr * tr;
    let pressure = pl / (at * tmp + bt * tr + ct + 1.0);
    (pressure, temperature * 100.0)
}

/// Zufällige Rohwerte: dtp in [-2^20, 2^20]; weiter ausserhalb kann der
/// Wurzel-Ausdruck des Drucks negativ werden (NaN, in C undefiniert beim Casting).
fn random_data(c: &mut SimChip, _cycle: usize, rng: &mut Rng) {
    let mut data = [0u8; 6];
    for chunk in data.chunks_exact_mut(3) {
        let dtp = (rng.next_u32() % (2 << 20)) as i32 - (1 << 20);
        let v = (dtp + (1 << 23)) as u32;
        let b = v.to_be_bytes();
        chunk.copy_from_slice(&b[1..]);
    }
    c.set(0xF7, &data);
}

#[test]
fn random_calibration() {
    let grid = [-1 << 20, -(1 << 19), -1, 0, 1, 1 << 19, (1 << 20) - 1];
    let mut found = 0;
    for seed in 0..1000u32 {
        let mut rng = Rng::new(seed);
        let between = |rng: &mut Rng, m: u32| (rng.next_u32() % (2 * m)) as i32 - m as i32;
        let raw = CalRaw {
            apt31: between(&mut rng, 32767) as i16,
            bpt21: between(&mut rng, 32767) as i16,
            apt11: between(&mut rng, 1 << 22),
            pr31: between(&mut rng, 32767) as i16,
            pr21: 0, // C-FIX(F-039): im C-Vergleich nur 0 und ±32767 erlaubt
            pr11: between(&mut rng, 1 << 22),
            temp31: between(&mut rng, 32767) as i16,
            temp21: between(&mut rng, 32767) as i16,
            temp11: between(&mut rng, 32767) as i16,
        };
        // Fälle mit nicht endlichem oder über 10^9 grossem Ergebnis vorher aussortieren.
        let safe = grid.iter().all(|&dtp_p| {
            grid.iter().all(|&dtp_t| {
                let (p, t) = expected(&raw, dtp_p, dtp_t);
                p.is_finite() && t.is_finite() && p.abs() < 1e9 && t.abs() < 1e9
            })
        });
        if !safe {
            continue;
        }
        for kind in [I2c, Spi] {
            compare_baro::<Smpb02b>("2smpb_02b", kind, 20, |c| set_cal(c, &raw), random_data);
        }
        found += 1;
        if found == 50 {
            break;
        }
    }
    assert_eq!(found, 50, "50 Kalibrierungen geprüft");
}

#[test]
fn second_attempt() {
    let seen = compare_baro::<Smpb02b>(
        "2smpb_02b",
        I2c,
        5,
        |c| {
            chip(c);
            // Kennung erscheint erst beim zweiten Versuch.
            c.answer(0xD1, &[0x00]);
            c.answer(0xD1, &[0x5C]);
        },
        |c, _, rng| randomize(c, 0xF7, 6, rng),
    );
    assert!(seen.found, "Kennung erst beim zweiten Versuch: erkannt");
    assert_eq!(
        seen.setup_transfers, 12,
        "2 Kennungs-Lesen, 9 Kalibrierungs-Lesen, 1 IIR-Schreiben"
    );
}

#[test]
fn every_chip_id() {
    for id in 0..=255 {
        for kind in [I2c, Spi] {
            let seen = run(kind, 0, |c| {
                chip(c);
                c.set(0xD1, &[id]);
            });
            assert_eq!(seen.found, id == 0x5C, "{id:#x} {kind:?}");
        }
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x70, 0, true),     // Standardadresse wird gesetzt
        (0x70, 0x70, true),  // voreingestellte Standardadresse
        (0x70, 0x76, false), // falsche voreingestellte Adresse
        (0x76, 0, false),    // Chip antwortet nur unter anderer Adresse
        (0x76, 0x76, true),  // voreingestellt, korrekt
        (0x71, 0, false),    // Nachbaradresse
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
        // n = 1..=9 trifft das Kalibrierungs-Lesen in detect: C liest in einen
        // nicht vorbelegten Puffer und rechnet mit Stack-Inhalt weiter (C-Fund),
        // daher nicht mit C vergleichen.
        if !(1..=9).contains(&n) {
            run(I2c, 10, |c| {
                chip(c);
                c.fail = vec![n];
            });
        }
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
        seen.baro.iter().any(|b| b.0 != 0 || b.1 != 0),
        "Messwerte sind nicht alle null"
    );
}

/// bp-Skalierung gegen C an den einzigen Registerwerten, an denen C (Ganzzahldivision,
/// C-FIX F-039) und Rust (f32) übereinstimmen: ±32767. Die übrigen Tests vergleichen
/// nur den Wert 0, darum war Skalierung und Offset von bp bisher nicht gegen C abgesichert.
#[test]
fn bp_scaling_matches_c() {
    for pr21 in [32767i16, -32767] {
        for kind in [I2c, Spi] {
            let seen = compare_baro::<Smpb02b>(
                "2smpb_02b",
                kind,
                50,
                |c| {
                    chip(c);
                    c.set(0xA3, &pr21.to_be_bytes()); // REG_COE_PR21
                },
                |c, _, rng| randomize(c, 0xF7, 6, rng),
            );
            assert!(seen.found, "{pr21} {kind:?}");
            assert!(
                seen.baro.iter().any(|b| b.0 != 0 || b.1 != 0),
                "{pr21} {kind:?}"
            );
        }
    }
}

/// Busfehler am SPI (in `bus_errors` nur I2C). `fail_late` wirkt laut SimChip nur an I2C,
/// darum hier nur `fail`. Wie dort bleiben die Kalibrierungs-Lesen (n = 1..=9) wegen des
/// in C unbelegten Puffers (F-052) aus dem Vergleich aus.
#[test]
fn bus_errors_spi() {
    for n in 0..40 {
        if !(1..=9).contains(&n) {
            run(Spi, 10, |c| {
                chip(c);
                c.fail = vec![n];
            });
        }
    }
}

/// Wie `read_while_read_pending` in baro_ms5611.rs: C holt am Anfang von `b2smpbReadUP`
/// mit `busBusy` die Bytes eines noch laufenden Lesezugriffs nach baroDataBuf und beginnt
/// danach das neue Lesen. Fehlt das Nachholen in `read_up`, scheitert bei Rust das neue
/// `start_read` still (SimChip verweigert begin bei offenem Lesen): Rückgabe und Messwerte
/// weichen ab, das Busprotokoll bleibt gleich.
#[test]
fn read_up_while_read_pending() {
    const B: [u8; 6] = [0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC]; // wie example_values
    for kind in [I2c, Spi] {
        let c = CDevice::new("2smpb_02b", kind);
        let mut rc = SimChip::new(kind);
        let mut cc = SimChip::new(kind);
        for ch in [&mut rc, &mut cc] {
            chip(ch);
            ch.busy_polls = 0;
        }
        let mut rust = Smpb02b::detect(&mut rc);
        assert_eq!(rust.is_some(), c.baro_detect(&mut cc), "{kind:?}: erkannt");
        let d = rust.as_mut().unwrap();
        for ch in [&mut rc, &mut cc] {
            ch.set(0xF7, &[0; 6]); // erste Lesung: Nullbytes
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
            ch.set(0xF7, &B); // zweite Lesung, bevor die erste abgeholt wurde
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
        assert_eq!((rp, rt), (cp, ct), "{kind:?}: Messwerte (Rust, C)");
        assert_eq!(
            (rp, rt),
            (-289_405, 3647),
            "{kind:?}: Messwerte stammen aus der zweiten Lesung"
        );
    }
}

/// Obere Grenze des Vergleichs: Bis busy_polls 19 (Retry-Budget des Harness: 20 Versuche je
/// Schritt) ist der Vergleich exakt, auch in Zyklen ohne Warte-Schleife (cycle % 3 == 2).
/// Ab 20 weicht der Vergleich an start_up ab, weil der C-Shim ausstehende Lese-Bytes schon in
/// den Warte-Schleifen des Harness nachholt (bf_busy → busBusy → finishRead, shim-dev/bus.c),
/// die Rust-Seite dort aber nur SimChip::busy abfragt. Das liegt in tests/common und
/// bf-oracle-fc (ausserhalb des Umfangs), kein Treiber erreicht diesen Punkt; Details und
/// Beweis in spec/evidence/review/T-1050.md. busy_polls wirkt nur an I2C.
#[test]
fn busy_polls_up_to_retry_budget() {
    run(I2c, 6, |c| {
        chip(c);
        c.busy_polls = 19;
    });
}

#[test]
fn bp_computed_in_float() {
    // C-FIX(F-039): C rechnet (10 * wert) / 32767 ganzzahlig, der Treiber in f32.
    // Zwischenwerte des Registers 0xA3 sind deshalb nicht mit C vergleichbar;
    // hier nur mit SimChip: Der Druck liegt zwischen den Werten für 0 und 32767
    // und unterscheidet sich von beiden.
    fn pressure(pr21: i16) -> i32 {
        let mut c = SimChip::new(I2c);
        c.busy_polls = 0;
        chip(&mut c);
        c.set(0xA3, &pr21.to_be_bytes()); // REG_COE_PR21
        c.set(0xF7, &[0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC]);
        let mut d = Smpb02b::detect(&mut c).expect("erkannt");
        assert!(d.start_up(&mut c));
        assert!(d.read_up(&mut c));
        assert!(d.get_up(&mut c));
        let (mut p, mut t) = (0, 0);
        d.calculate(&mut p, &mut t);
        p
    }
    let p0 = pressure(0);
    let p_mid = pressure(16384);
    let p_max = pressure(32767);
    assert!(
        (p0 < p_mid && p_mid < p_max) || (p_max < p_mid && p_mid < p0),
        "{p0} {p_mid} {p_max}"
    );
    assert!(p_mid != p0 && p_mid != p_max, "{p0} {p_mid} {p_max}");
}
