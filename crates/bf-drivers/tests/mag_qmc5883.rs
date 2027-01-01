// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::mag::qmc5883::{Qmc5883l, Qmc5883p};
use bf_drivers::mag::MagDriver;
use bf_hal_api::device::{BusKind, BusKind::I2c, DeviceBus};
use bf_oracle::Rng;
use bf_oracle_fc::device::{BusOp, SimChip};
use common::{compare_mag, randomize, Seen};

/// QMC5883L mit Kennung an REG_ID; das unbeschriebene CONF1 liest 0 (Standby).
fn chip_l(c: &mut SimChip) {
    c.set(0x0D, &[0xFF]); // REG_ID: Bausteinkennung
}

/// QMC5883P mit Kennung an REG_ID
fn chip_p(c: &mut SimChip) {
    c.set(0x00, &[0x80]); // REG_ID: Bausteinkennung
}

/// Zufällige Messbytes ab DATA_OUTPUT_X und Statusbyte (L: Daten ab 0x00, Status 0x06)
fn each_random_l(c: &mut SimChip, _n: usize, rng: &mut Rng) {
    randomize(c, 0x00, 6, rng);
    randomize(c, 0x06, 1, rng);
}

/// Zufällige Messbytes ab DATA_OUTPUT_X und Statusbyte (P: Daten ab 0x01, Status 0x09)
fn each_random_p(c: &mut SimChip, _n: usize, rng: &mut Rng) {
    randomize(c, 0x01, 6, rng);
    randomize(c, 0x09, 1, rng);
}

fn run_l(kind: BusKind, reads: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_mag::<Qmc5883l>("qmc5883l", kind, reads, setup, each_random_l)
}

fn run_p(kind: BusKind, reads: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_mag::<Qmc5883p>("qmc5883p", kind, reads, setup, each_random_p)
}

#[test]
fn random_samples() {
    for kind in [I2c, BusKind::Spi] {
        let seen = run_l(kind, 2000, chip_l);
        assert!(seen.found && seen.init, "L {kind:?}");
        assert!(
            seen.mag.len() > 100,
            "L {kind:?}: Messwerte kamen ({})",
            seen.mag.len()
        );
        let seen = run_p(kind, 2000, chip_p);
        assert!(seen.found && seen.init, "P {kind:?}");
        assert!(
            seen.mag.len() > 100,
            "P {kind:?}: Messwerte kamen ({})",
            seen.mag.len()
        );
    }
}

#[test]
fn overflow_without_ready_l() {
    // Status nur mit Überlaufbit (DOR), nie bereit: der Treiber liest zur Freigabe
    // 1 Byte nach buf[5] und meldet nie einen Messwert.
    for kind in [I2c, BusKind::Spi] {
        let seen = compare_mag::<Qmc5883l>(
            "qmc5883l",
            kind,
            60,
            |c| {
                chip_l(c);
                c.set(0x06, &[0x04]); // STATUS: DOR, kein DRDY
            },
            |_, _, _| {},
        );
        assert!(seen.found && seen.init, "{kind:?}");
        assert!(
            seen.mag.is_empty(),
            "{kind:?}: kein Messwert ohne Bereitschaft"
        );
    }
}

/// P mit dauerhaft bereitem Status und stehenden Messwerten (1, 2, 3)
fn chip_p_stuck(c: &mut SimChip) {
    chip_p(c);
    c.set(0x09, &[0x01]); // STATUS: DRDY
    c.set(0x01, &[1, 0, 2, 0, 3, 0]); // X=1, Y=2, Z=3, je LSB zuerst
}

#[test]
fn p_stuck_values() {
    // Gleichbleibende Werte über viele Messungen: beim elften gleichen Wert wird
    // einmal nichts gemeldet, lastX/Y/Z bleiben unverändert und der Zähler beginnt neu.
    let seen = compare_mag::<Qmc5883p>("qmc5883p", I2c, 200, chip_p_stuck, |_, _, _| {});
    assert!(seen.found && seen.init);
    assert!(
        seen.mag.len() > 40,
        "über 40 Messungen ({})",
        seen.mag.len()
    );
    assert!(
        seen.mag.iter().all(|&m| m == [1, 2, 3]),
        "nur die stehenden Werte"
    );
    assert_eq!(seen.mag.len(), 62, "jeder elfte gleiche Wert entfällt");

    // Direkt nachgezählt: Jede begonnene Datenlesung wird ausgewertet; weniger
    // Meldungen als Auswertungen bedeutet, dass gleiche Werte verworfen wurden.
    let mut c = SimChip::new(I2c);
    chip_p_stuck(&mut c);
    let mut d = Qmc5883p::detect(&mut c).expect("Baustein erkannt");
    assert!(d.init(&mut c));
    let mut data = [0i16; 3];
    let mut reports = 0;
    for _ in 0..200 {
        while c.busy(&mut false) {}
        if d.read(&mut c, &mut data) {
            reports += 1;
        }
    }
    let evals = c
        .log
        .iter()
        .filter(|op| matches!(**op, BusOp::StartRead(_, 0x01, 6)))
        .count();
    assert_eq!(reports, seen.mag.len(), "gleicher Lauf wie im Vergleich");
    assert!(
        reports < evals,
        "gleicher Wert verworfen ({reports} Meldungen von {evals} Auswertungen)"
    );
}

#[test]
fn p_all_zero() {
    let seen = compare_mag::<Qmc5883p>(
        "qmc5883p",
        I2c,
        100,
        |c| {
            chip_p(c);
            c.set(0x09, &[0x01]); // STATUS: DRDY
            c.set(0x01, &[0; 6]); // alle Messwerte 0
        },
        |_, _, _| {},
    );
    assert!(seen.found && seen.init);
    assert!(seen.mag.is_empty(), "Nullwerte werden verworfen");
}

#[test]
fn p_all_minus_one() {
    let seen = compare_mag::<Qmc5883p>(
        "qmc5883p",
        I2c,
        100,
        |c| {
            chip_p(c);
            c.set(0x09, &[0x01]); // STATUS: DRDY
            c.set(0x01, &[0xFF; 6]); // alle Messwerte -1
        },
        |_, _, _| {},
    );
    assert!(seen.found && seen.init);
    assert!(seen.mag.is_empty(), "-1-Werte werden verworfen");
}

#[test]
fn l_mode_after_reset_not_standby() {
    // Betriebsart nach dem Rücksetzen nicht Standby: nicht erkannt. Nur die
    // Bits 1:0 zählen; 0x04 (ODR-Bits) ist weiterhin Standby.
    for (mode, found) in [
        (0x00u8, true),
        (0x01, false),
        (0x02, false),
        (0x03, false),
        (0x04, true),
    ] {
        let seen = compare_mag::<Qmc5883l>(
            "qmc5883l",
            I2c,
            0,
            |c| {
                chip_l(c);
                c.set(0x09, &[mode]); // CONF1: Betriebsart
            },
            |_, _, _| {},
        );
        assert_eq!(seen.found, found, "mode={mode:#x}");
    }
}

#[test]
fn every_chip_id() {
    for id in 0..=255u8 {
        for kind in [I2c, BusKind::Spi] {
            let seen =
                compare_mag::<Qmc5883l>("qmc5883l", kind, 0, |c| c.set(0x0D, &[id]), |_, _, _| {});
            assert_eq!(seen.found, id == 0xFF, "L {id:#x} {kind:?}");
            let seen =
                compare_mag::<Qmc5883p>("qmc5883p", kind, 0, |c| c.set(0x00, &[id]), |_, _, _| {});
            assert_eq!(seen.found, id == 0x80, "P {id:#x} {kind:?}");
        }
    }
}

#[test]
fn addresses_l() {
    for (only, preset, found) in [
        (0x0Du8, 0u8, true), // Standardadresse
        (0x0D, 0x0D, true),  // voreingestellt auf die Standardadresse
        (0x0C, 0, false),    // falsche Adresse, keine Vorgabe
        (0x0C, 0x0C, true),  // voreingestellte Adresse bleibt erhalten
        (0x0D, 0x0C, false), // voreingestellte falsche Adresse: keine Suche an anderen
    ] {
        let seen = run_l(I2c, 5, |c| {
            chip_l(c);
            c.only_address = Some(only);
            c.set_address(preset);
        });
        assert_eq!(seen.found, found, "only={only:#x} preset={preset:#x}");
    }
}

#[test]
fn addresses_p() {
    for (only, preset, found) in [
        (0x2Cu8, 0u8, true), // Standardadresse
        (0x2C, 0x2C, true),  // voreingestellt auf die Standardadresse
        (0x0C, 0, false),    // falsche Adresse, keine Vorgabe
        (0x0C, 0x0C, true),  // voreingestellte Adresse bleibt erhalten
        (0x2C, 0x0C, false), // voreingestellte falsche Adresse: keine Suche an anderen
    ] {
        let seen = run_p(I2c, 5, |c| {
            chip_p(c);
            c.only_address = Some(only);
            c.set_address(preset);
        });
        assert_eq!(seen.found, found, "only={only:#x} preset={preset:#x}");
    }
}

#[test]
fn bus_errors_l() {
    for n in 0..40usize {
        for polls in 0..=3u32 {
            // n = 2: C-FIX(F-055), geprüft in `missing_mode_answer_is_not_detected`
            if n != 2 {
                run_l(I2c, 60, |c| {
                    chip_l(c);
                    c.busy_polls = polls;
                    c.fail = vec![n];
                });
            }
            run_l(I2c, 60, |c| {
                chip_l(c);
                c.busy_polls = polls;
                c.fail_late = vec![n];
            });
        }
    }
}

#[test]
fn bus_errors_p() {
    for n in 0..40usize {
        for polls in 0..=3u32 {
            run_p(I2c, 60, |c| {
                chip_p(c);
                c.busy_polls = polls;
                c.fail = vec![n];
            });
            run_p(I2c, 60, |c| {
                chip_p(c);
                c.busy_polls = polls;
                c.fail_late = vec![n];
            });
        }
    }
}

#[test]
fn missing_mode_answer_is_not_detected() {
    // C-FIX(F-055): nur am SimChip, C erkennt den Baustein hier
    for kind in [I2c, BusKind::Spi] {
        for (fail, found) in [(2, false), (99, true)] {
            let mut c = SimChip::new(kind);
            chip_l(&mut c);
            c.fail = vec![fail];
            assert_eq!(Qmc5883l::detect(&mut c).is_some(), found, "{fail}");
        }
    }
}

#[test]
fn bus_errors_spi() {
    // fail_late und busy_polls gelten nur an I2C; an SPI bleibt der Fehler beim Start.
    for n in 0..40usize {
        if n != 2 {
            run_l(BusKind::Spi, 60, |c| {
                chip_l(c);
                c.fail = vec![n];
            });
        }
        run_p(BusKind::Spi, 60, |c| {
            chip_p(c);
            c.fail = vec![n];
        });
    }
}

#[test]
fn l_reports_zero_and_minus_one() {
    // Die Verwerfung von Null- und -1-Werten gilt in C nur für die P-Variante;
    // die L-Variante meldet sie. Bisher kam das in keinem Test vor.
    for kind in [I2c, BusKind::Spi] {
        for (bytes, want) in [([0u8; 6], [0, 0, 0]), ([0xFF; 6], [-1, -1, -1])] {
            let seen = compare_mag::<Qmc5883l>(
                "qmc5883l",
                kind,
                20,
                |c| {
                    chip_l(c);
                    c.set(0x06, &[0x01]); // STATUS: DRDY
                    c.set(0x00, &bytes);
                },
                |_, _, _| {},
            );
            assert!(seen.found && seen.init, "{kind:?} {bytes:?}");
            assert!(!seen.mag.is_empty(), "{kind:?} {bytes:?}: keine Messwerte");
            assert!(
                seen.mag.iter().all(|&m| m == want),
                "{kind:?} {bytes:?}: L meldet {want:?}"
            );
        }
    }
}

#[test]
fn l_unlock_byte_survives_late_data_failure() {
    // Die Freigabe nach Überlauf liest 1 Byte ab Register 0x05 nach buf[5]; das
    // Ziel ist im Busprotokoll nicht sichtbar. Scheitert der folgende Lesevorgang
    // der Messwerte spät, meldet C den alten Puffer mit diesem Byte als Z-MSB.
    // Statusfolge: erst nur Überlauf (Freigabe), dann bereit.
    let script = |c: &mut SimChip, n: usize, _: &mut Rng| {
        c.set(0x06, &[if n == 0 { 0x04 } else { 0x01 }]);
    };
    let setup = |c: &mut SimChip| {
        chip_l(c);
        c.set(0x05, &[0xAB]); // DATA_UNLOCK: landet bei der Freigabe in buf[5]
        c.set(0x00, &[1, 0, 2, 0, 3]); // Messwerte ab 0x00, Z-MSB liegt in 0x05
    };

    // Ohne Fehler meldet der erste Messwert die frisch gelesenen Bytes.
    let seen = compare_mag::<Qmc5883l>("qmc5883l", I2c, 12, setup, script);
    assert_eq!(seen.mag.first(), Some(&[1, 2, -21757]));

    // Schlägt der Lesevorgang der Messwerte spät fehl, meldet C wie Rust den
    // alten Puffer: X=0, Y=0, Z mit dem Freigabe-Byte 0xAB als MSB.
    let mut saw_old_buf = false;
    for late in 5..12usize {
        let seen = compare_mag::<Qmc5883l>(
            "qmc5883l",
            I2c,
            12,
            |c| {
                setup(c);
                c.fail_late = vec![late];
            },
            script,
        );
        if seen.mag.first() == Some(&[0, 0, -21760]) {
            saw_old_buf = true;
        }
    }
    assert!(saw_old_buf, "alter Puffer mit Freigabe-Byte nie gemeldet");
}

#[test]
fn p_stuck_with_bus_errors() {
    // Stehende Werte zusammen mit Busfehlern: Bisher liefen stehende Werte nur
    // ohne Fehler und Busfehler nur mit Zufallswerten. Ein spät scheiternder
    // Lesevorgang wertet den alten Puffer noch einmal aus, ein misslungener
    // Start wird wiederholt; beides muss wie in C den Zähler weiterführen.
    let mut reports = 0;
    let mut initialized = false;
    for n in 0..40usize {
        for polls in 0..=3u32 {
            for late in [false, true] {
                let seen = compare_mag::<Qmc5883p>(
                    "qmc5883p",
                    I2c,
                    80,
                    |c| {
                        chip_p_stuck(c);
                        c.busy_polls = polls;
                        if late {
                            c.fail_late = vec![n];
                        } else {
                            c.fail = vec![n];
                        }
                    },
                    |_, _, _| {},
                );
                reports += seen.mag.len();
                initialized |= seen.found && seen.init;
            }
        }
    }
    assert!(initialized, "kein Lauf mit Erkennung und Einrichtung");
    assert!(reports > 0, "kein Lauf mit Messwerten");
}
