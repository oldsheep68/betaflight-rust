// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::baro::dps310::Dps310;
use bf_drivers::baro::BaroDriver;
use bf_hal_api::device::BusKind::{self, I2c, Spi};
use bf_hal_api::device::DeviceBus;
use bf_oracle::Rng;
use bf_oracle_fc::device::SimChip;
use common::{compare_baro, randomize, Seen};

const DPS310_ID: u8 = 0x10;
const SPL07_003_ID: u8 = 0x11;

/// Kalibrierung, feldweise wie `calibrationCoefficients_t`.
struct Cal {
    c0: i32,
    c1: i32,
    c00: i32,
    c10: i32,
    c01: i32,
    c11: i32,
    c20: i32,
    c21: i32,
    c30: i32,
    c31: i32,
    c40: i32,
}

/// Moderate Werte; Druck und Temperatur bleiben weit unter 10^9.
const CAL: Cal = Cal {
    c0: 100,
    c1: 50,
    c00: 100_000,
    c10: 1000,
    c01: 100,
    c11: 10,
    c20: 5,
    c21: 2,
    c30: 1,
    c31: 1,
    c40: 1,
};

/// Kodiert die Kalibrierung in die Register 0x10..0x25 (invers zur Dekodierung im Treiber).
fn cal_image(cal: &Cal) -> [u8; 22] {
    let mut b = [0u8; 22];
    // 0x10 c0 [11:4], 0x11 c0 [3:0] + c1 [11:8], 0x12 c1 [7:0]
    let c0 = (cal.c0 & 0x0FFF) as u32;
    b[0] = (c0 >> 4) as u8;
    b[1] = ((c0 & 0x0F) << 4) as u8;
    let c1 = (cal.c1 & 0x0FFF) as u32;
    b[1] |= ((c1 >> 8) & 0x0F) as u8;
    b[2] = c1 as u8;
    // 0x13 c00 [19:12], 0x14 c00 [11:4], 0x15 c00 [3:0] + c10 [19:16]
    let c00 = (cal.c00 & 0xFFFFF) as u32;
    b[3] = (c00 >> 12) as u8;
    b[4] = (c00 >> 4) as u8;
    b[5] = ((c00 & 0x0F) << 4) as u8;
    // 0x15 c10 [19:16], 0x16 c10 [15:8], 0x17 c10 [7:0]
    let c10 = (cal.c10 & 0xFFFFF) as u32;
    b[5] |= ((c10 >> 16) & 0x0F) as u8;
    b[6] = (c10 >> 8) as u8;
    b[7] = c10 as u8;
    // 16-bit Koeffizienten c01 bis c30
    for (i, v) in [
        (8usize, cal.c01),
        (10, cal.c11),
        (12, cal.c20),
        (14, cal.c21),
        (16, cal.c30),
    ] {
        let v = (v & 0xFFFF) as u32;
        b[i] = (v >> 8) as u8;
        b[i + 1] = v as u8;
    }
    // 0x22 c31 [11:4], 0x23 c31 [3:0] + c40 [11:8], 0x24 c40 [7:0]
    let c31 = (cal.c31 & 0x0FFF) as u32;
    b[18] = (c31 >> 4) as u8;
    b[19] = ((c31 & 0x0F) << 4) as u8;
    let c40 = (cal.c40 & 0x0FFF) as u32;
    b[19] |= ((c40 >> 8) & 0x0F) as u8;
    b[20] = c40 as u8;
    b
}

/// Baustein mit Kennung, Bereitschaftsbits und Kalibrierung eingerichtet.
fn chip(c: &mut SimChip, id: u8, cal: &Cal) {
    c.set(0x0D, &[id]);
    c.set(0x08, &[0xC0]); // MEAS_CFG: COEF_RDY | SENSOR_RDY
    c.set(0x10, &cal_image(cal));
}

/// Voreingestellte Adresse. Der F-040-Fix setzt nur treiberseitig gesetzte
/// Adressen zurück; mit Voreinstellung vergleichen Rust und C auch dann,
/// wenn die Einrichtung fehlschlägt.
fn preset(c: &mut SimChip) {
    c.set_address(0x76);
}

fn run(kind: BusKind, cycles: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_baro::<Dps310>("dps310", kind, cycles, setup, |c, _, rng| {
        randomize(c, 0x00, 6, rng)
    })
}

#[test]
fn example_values() {
    // Praw = 253952, also Praw_sc = 1.0 genau; Traw = 0.
    for (id, pressure) in [(DPS310_ID, 101_006), (SPL07_003_ID, 101_007)] {
        let seen = compare_baro::<Dps310>(
            "dps310",
            I2c,
            1,
            |c| chip(c, id, &CAL),
            |c, _, _| c.set(0x00, &[0x03, 0xE0, 0x00, 0, 0, 0]),
        );
        assert_eq!(seen.baro, [(pressure, 5_000)], "{id:#x}");
    }
}

#[test]
fn random_samples() {
    for kind in [I2c, Spi] {
        for id in [DPS310_ID, SPL07_003_ID] {
            let seen = run(kind, 2000, |c| {
                chip(c, id, &CAL);
                if id == DPS310_ID {
                    // COEF_SRCE-Bit gesetzt: Temperatur-Koeffizientenquelle geht in TMP_CFG ein
                    c.set(0x28, &[0x80]);
                }
            });
            assert!(
                seen.found && seen.baro.iter().any(|b| b.0 != 0 || b.1 != 0),
                "{kind:?} {id:#x}"
            );
        }
    }
}

#[test]
fn random_calibration() {
    for seed in 0..300 {
        let mut rng = Rng::new(seed);
        let between = |rng: &mut Rng, m: u32| (rng.next_u32() % (2 * m)) as i32 - m as i32;
        let cal = Cal {
            c0: between(&mut rng, 2048),
            c1: between(&mut rng, 2048),
            c00: between(&mut rng, 524_288),
            c10: between(&mut rng, 524_288),
            c01: between(&mut rng, 32_768),
            c11: between(&mut rng, 32_768),
            c20: between(&mut rng, 32_768),
            c21: between(&mut rng, 32_768),
            c30: between(&mut rng, 32_768),
            c31: between(&mut rng, 2048),
            c40: between(&mut rng, 2048),
        };
        for id in [DPS310_ID, SPL07_003_ID] {
            compare_baro::<Dps310>(
                "dps310",
                I2c,
                20,
                |c| chip(c, id, &cal),
                |c, _, rng| {
                    // Rohwerte klein halten: C wandelt float nach int32_t um und
                    // ist bei Überlauf undefiniert; Druck und Temperatur bleiben
                    // so weit unter 10^9.
                    let data: Vec<u8> = (0..6).map(|_| (rng.next_u32() & 0x03) as u8).collect();
                    c.set(0x00, &data);
                },
            );
        }
    }
}

#[test]
fn readiness_bits_missing() {
    for (name, meas_cfg) in [
        ("COEF_RDY fehlt", 0x40),
        ("SENSOR_RDY fehlt", 0x80),
        ("beide fehlen", 0x00),
    ] {
        let seen = compare_baro::<Dps310>(
            "dps310",
            I2c,
            0,
            |c| {
                chip(c, DPS310_ID, &CAL);
                c.set(0x08, &[meas_cfg]);
                preset(c);
            },
            |_, _, _| {},
        );
        assert!(!seen.found, "{name}");
    }
}

#[test]
fn every_chip_id() {
    for id in 0..=255 {
        for kind in [I2c, Spi] {
            let seen = run(kind, 0, |c| chip(c, id, &CAL));
            assert_eq!(seen.found, id == DPS310_ID || id == SPL07_003_ID, "{id:#x}");
        }
    }
}

#[test]
fn addresses() {
    for (only, preset_addr, found) in [
        (0x76, 0, true),  // Standardadresse
        (0x77, 0, false), // Chip nur unter anderer Adresse
        (0x70, 0, false),
        (0x77, 0x77, true),  // voreingestellt, korrekt
        (0x77, 0x76, false), // voreingestellt, falsch
    ] {
        let seen = run(I2c, 5, |c| {
            chip(c, DPS310_ID, &CAL);
            c.only_address = Some(only);
            c.set_address(preset_addr);
        });
        assert_eq!(seen.found, found, "{only:#x} {preset_addr:#x}");
    }
}

#[test]
fn bus_errors() {
    for n in 0..40 {
        // I2C und SPI mit vielen Zyklen und Standard-busy_polls
        run(I2c, 10, |c| {
            chip(c, DPS310_ID, &CAL);
            preset(c);
            c.fail = vec![n];
        });
        run(Spi, 10, |c| {
            chip(c, DPS310_ID, &CAL);
            c.fail = vec![n];
        });
        // I2C mit busy_polls 0 bis 3. Wenige Zyklen, weil C in Zyklen ohne
        // Buswartezeit (cycle % 3 == 2) mit veralteten Bytes rechnet und der
        // Treiber das bei busy_polls = 0 nicht von frischen Bytes unterscheiden
        // kann (siehe Bericht zu T-1025).
        for busy_polls in 0..4 {
            run(I2c, 2, |c| {
                chip(c, DPS310_ID, &CAL);
                preset(c);
                c.busy_polls = busy_polls;
                c.fail = vec![n];
            });
            run(I2c, 2, |c| {
                chip(c, DPS310_ID, &CAL);
                preset(c);
                c.busy_polls = busy_polls;
                c.fail_late = vec![n];
            });
        }
    }
}

/// busy_polls 2 und 3 mit Zyklen ohne Buswartezeit (cycle % 3 == 2), bisher
/// nur mit 2 Zyklen geprüft. busy_polls = 0 ist hier absichtlich nicht dabei:
/// In Zyklen ohne Wartezeit liefert C die Bytes des Start-Lesens nur über
/// `busBusy` aus, Rust zieht sie in `get_up` über `finish_read`; bei 0 Polls
/// ist das nicht unterscheidbar (Sonde `probe_bp0_nowait` scheitert nachweislich
/// in Zyklus 2, siehe spec/evidence/review/T-1025.md). Ab 1 Poll blockiert
/// `finish_read` in `get_up` wie C und beide Seiten rechnen mit denselben Bytes.
#[test]
fn busy_polls_nowait_cycles() {
    for busy_polls in [2, 3] {
        run(I2c, 6, |c| {
            chip(c, DPS310_ID, &CAL);
            preset(c);
            c.busy_polls = busy_polls;
        });
    }
}

/// fail_late mit Zyklen ohne Buswartezeit und mehr als 2 Zyklen, busy_polls 1
/// bis 3 (bisher nur 2 Zyklen in `bus_errors`). busy_polls = 0 aus demselben
/// Grund wie in `busy_polls_nowait_cycles` ausgenommen.
#[test]
fn fail_late_nowait_cycles() {
    for busy_polls in [1, 2, 3] {
        for n in 0..40 {
            run(I2c, 6, |c| {
                chip(c, DPS310_ID, &CAL);
                preset(c);
                c.busy_polls = busy_polls;
                c.fail_late = vec![n];
            });
        }
    }
}

/// `registerSetBits` schreibt nur, wenn Bits fehlen: Alle Konfigurationsregister
/// sind schon richtig belegt, beide Seiten dürfen bei der Einrichtung nur lesen.
#[test]
fn preset_config_registers() {
    for id in [DPS310_ID, SPL07_003_ID] {
        run(I2c, 3, |c| {
            c.set(0x0D, &[id]);
            c.set(0x0C, &[0x09]); // RESET: SOFT_RST schon gesetzt
            c.set(0x08, &[0xC7]); // MEAS_CFG: COEF_RDY | SENSOR_RDY | MEAS_CTRL_CONT
            c.set(0x06, &[0x54]); // PRS_CFG: 32 Hz | 16 fach
            c.set(0x07, &[0x54]); // TMP_CFG: 32 Hz | 16 fach
            c.set(0x09, &[0x0C]); // CFG_REG: T_SHIFT | P_SHIFT
            c.set(0x28, &[0x00]); // COEF_SRCE: interne Temperaturquelle
            c.set(0x10, &cal_image(&CAL));
        });
    }
}

/// `is_spl07_003` bildet die C-Abfrage `chipId[0] == SPL07_003_CHIP_ID`
/// (barometer_dps310.c:432) ab; der Shim reicht diese Abfrage nicht durch.
#[test]
fn spl07_003_flag() {
    for (id, expected) in [(DPS310_ID, false), (SPL07_003_ID, true)] {
        let mut c = SimChip::new(I2c);
        chip(&mut c, id, &CAL);
        let detected = Dps310::detect(&mut c);
        assert_eq!(
            detected.map(|d| d.is_spl07_003()),
            Some(expected),
            "{id:#x}"
        );
    }
}

/// C-FIX(F-040): Schlägt die Einrichtung fehl und stammt die Adresse vom
/// Treiber, wird sie auf 0 gesetzt; C behält sie. Nur mit SimChip geprüft,
/// nicht mit compare_baro, weil C die Adresse dort behält.
#[test]
fn f040_configure_failure_resets_driver_address() {
    let mut chip = SimChip::new(I2c);
    chip.set(0x0D, &[DPS310_ID]);
    chip.set(0x08, &[0x40]); // SENSOR_RDY, aber COEF_RDY fehlt
    assert!(Dps310::detect(&mut chip).is_none());
    assert_eq!(chip.address(), 0, "treiberseitige Adresse zurückgesetzt");

    // Voreingestellte Adresse bleibt auch bei Fehlschlag stehen (wie in C).
    let mut chip = SimChip::new(I2c);
    chip.set(0x0D, &[DPS310_ID]);
    chip.set(0x08, &[0x40]);
    chip.set_address(0x76);
    assert!(Dps310::detect(&mut chip).is_none());
    assert_eq!(chip.address(), 0x76);
}
