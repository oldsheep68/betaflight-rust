// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::mag::bmm350::Bmm350;
use bf_drivers::mag::MagDriver;
use bf_hal_api::device::{BusKind, BusKind::I2c, DeviceBus};
use bf_oracle::Rng;
use bf_oracle_fc::device::{BusOp, CDevice, SimChip};
use common::{compare_mag, randomize, Seen};

/// Baustein mit Kennung, bereitem OTP (Nullworte) und kooperativer PMU.
/// PMU_CMD_STATUS_0 meldet nach jedem Befehl an PMU_CMD diesen als erledigt (Busy-Bit 0).
fn chip(c: &mut SimChip) {
    c.dummy = 2; // zwei bedeutungslose Bytes vor jeder Antwort
    c.set(0x00, &[0x33]); // CHIP_ID
    c.set(0x07, &[0x08]); // PMU_CMD_STATUS_0: läuft noch im Normalbetrieb
    c.set(0x55, &[0x01]); // OTP_STATUS: Befehl erledigt, kein Fehler
    for cmd in [0x00u8, 0x01, 0x02, 0x05, 0x07] {
        c.on_write(0x06, cmd, 0x07, &[cmd << 5]);
    }
}

/// Wie `chip`, aber das OTP wird nie fertig: kurze Einrichtung, damit die
/// Busfehler-Nummern 0..40 auch die Messphase mit ihren Start-Lesevorgängen erreichen.
fn chip_short_init(c: &mut SimChip) {
    chip(c);
    c.set(0x55, &[0x00]);
}

/// Zufällige Rohwerte ab MAG_X_XLSB (12 Bytes: X, Y, Z, Temperatur)
fn each_random(c: &mut SimChip, _n: usize, rng: &mut Rng) {
    randomize(c, 0x31, 12, rng);
}

fn run(reads: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_mag::<Bmm350>("bmm350", I2c, reads, setup, each_random)
}

#[test]
fn random_samples() {
    let seen = run(2000, chip);
    assert!(seen.found && seen.init);
    assert_eq!(
        seen.mag.len(),
        1000,
        "jeder zweite Aufruf liefert einen Messwert"
    );
}

#[test]
fn otp_random() {
    for trial in 0..30u32 {
        let mut rng = Rng::new(trial + 1);
        let words: Vec<u16> = (0..32).map(|_| rng.next_u32() as u16).collect();
        let seen = compare_mag::<Bmm350>(
            "bmm350",
            I2c,
            50,
            |c| {
                chip(c);
                for (index, word) in words.iter().enumerate() {
                    // OTP-Daten bereitstellen, sobald das Befehlsregister den Index anfordert
                    c.on_write(0x50, 0x20u8 | index as u8, 0x52, &word.to_be_bytes());
                }
            },
            each_random,
        );
        assert!(seen.found && seen.init, "Durchlauf {trial}");
        assert_eq!(seen.mag.len(), 25, "Durchlauf {trial}");
    }
}

#[test]
fn chip_ignores_commands() {
    // Keine Regel für PMU_CMD: PMU_CMD_STATUS_0 bleibt 0, kein Befehl wird als erledigt gemeldet.
    let setup = |c: &mut SimChip| {
        c.dummy = 2;
        c.set(0x00, &[0x33]);
        c.set(0x55, &[0x01]); // OTP läuft, damit die Einrichtung bis zu den PMU-Warten kommt
    };
    let seen = compare_mag::<Bmm350>("bmm350", I2c, 20, setup, each_random);
    assert!(seen.found);
    assert!(!seen.init);
    assert_eq!(seen.mag.len(), 10);

    // Gleiche Zahl von Abfragen wie in C (compare_mag vergleicht jeden Busvorgang):
    // 1 Statuslesen im mag_reset + 19 (BR) + 20 (UPD_OAE) + 1 (SUSPEND) + 38 (NORMAL)
    let mut c = SimChip::new(I2c);
    setup(&mut c);
    let mut d = Bmm350::detect(&mut c).expect("Baustein erkannt");
    assert!(!d.init(&mut c));
    let status_reads = c
        .log
        .iter()
        .filter(|op| matches!(**op, BusOp::Read(_, 0x07, 3)))
        .count();
    assert_eq!(status_reads, 79, "Abfragen von PMU_CMD_STATUS_0");
}

#[test]
fn otp_never_finished() {
    let seen = run(20, |c| {
        chip(c);
        c.set(0x55, &[0x00]); // OTP_STATUS: nie erledigt, kein Fehler
    });
    assert!(seen.found && seen.init);
    assert_eq!(seen.mag.len(), 10);
}

#[test]
fn otp_reports_error() {
    let seen = run(20, |c| {
        chip(c);
        c.set(0x55, &[0x20]); // OTP_STATUS: Fehlerbit gesetzt
    });
    assert!(seen.found && seen.init);
    assert_eq!(seen.mag.len(), 10);
}

#[test]
fn every_chip_id() {
    for id in 0..=255u8 {
        let seen = run(0, |c| {
            chip(c);
            c.set(0x00, &[id]);
        });
        assert_eq!(seen.found, id == 0x33, "{id:#x}");
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x14u8, 0u8, true), // Standardadresse ADSEL_GND
        (0x15, 0, true),     // Standardadresse ADSEL_VDDIO
        (0x14, 0x14, true),  // voreingestellt auf die Standardadresse
        (0x15, 0x15, true),  // voreingestellt auf die andere Standardadresse
        (0x0C, 0, false),    // falsche Adresse, keine Vorgabe
        (0x0C, 0x0C, true),  // voreingestellte Adresse bleibt erhalten
        (0x14, 0x15, false), // voreingestellte falsche Adresse: keine Suche an anderen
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
fn spi_detect_returns_none_after_3_ms() {
    let seen = compare_mag::<Bmm350>("bmm350", BusKind::Spi, 5, chip, |_, _, _| {});
    assert!(!seen.found);

    let mut c = SimChip::new(BusKind::Spi);
    chip(&mut c);
    assert!(Bmm350::detect(&mut c).is_none());
    assert_eq!(c.log, vec![BusOp::DelayUs(3000)]);
}

#[test]
fn bus_errors() {
    for n in 0..40usize {
        for polls in 0..=3u32 {
            run(60, |c| {
                chip_short_init(c);
                c.busy_polls = polls;
                c.fail = vec![n];
            });
            run(60, |c| {
                chip_short_init(c);
                c.busy_polls = polls;
                c.fail_late = vec![n];
            });
        }
    }
}

/// OTP-Worte für den Eckfall, in dem der Nenner in `compensate` exakt 0 wird:
/// Wort 0x12 = 0x8000 (tcs_x = -128/16384 = -2^-7, tco_x = 0),
/// Wort 0x18 = 0x8327 (t0 = -31961/512 + 23 = -39.423828125), übrige Worte 0.
/// raw_temp = 116242 ergibt temp = 88.576171875, also temp - t0 = 128.0 exakt und
/// 1.0 + tcs_x * (temp - t0) = +0.0. `compensate` teilt dann durch +0.0.
fn zero_denominator_words() -> [u16; 32] {
    let mut words = [0u16; 32];
    words[0x12] = 0x8000;
    words[0x18] = 0x8327;
    words
}

/// Drei Registerbytes für einen 21-Bit-Rohwert, XLSB zuerst (Umkehrung von `assemble21`).
fn enc21(v: i32) -> [u8; 3] {
    let raw = (v as u32) << 8;
    [(raw >> 8) as u8, (raw >> 16) as u8, (raw >> 24) as u8]
}

/// Setzt vor jedem Leseaufruf feste Rohwerte ab MAG_X_XLSB: X = `x`, Y = Z = 0, Temperatur `temp`.
fn fixed_sample(x: i32, temp: i32) -> impl Fn(&mut SimChip, usize, &mut Rng) {
    move |c, _, _| {
        let mut data = [0u8; 12];
        data[0..3].copy_from_slice(&enc21(x));
        data[9..12].copy_from_slice(&enc21(temp));
        c.set(0x31, &data);
    }
}

/// Eckfall Nenner = 0 in `compensate` (compass_bmm350.c:383-385): Das OTP wird so gesetzt,
/// dass 1.0 + tcs_x * (temp - t0) exakt +0.0 wird (Wort 0x12 = 0x8000: tcs_x = -2^-7,
/// Wort 0x18 = 0x8327: t0 = -39.423828125; raw_temp = 116242 ergibt temp = 88.576171875,
/// also temp - t0 = 128.0 exakt). `compensate` teilt dann durch +0.0: magx wird +inf
/// (raw_x > 0), -inf (raw_x < 0) oder NaN (raw_x = 0); über die Kreuzterme (0 * inf)
/// werden auch cr_y und cr_z NaN. C übergibt das an `lrintf` (c:389-391), was nach der
/// ungesicherten Division in C undefiniert ist; glibc auf dem Vergleichs-PC liefert
/// dafür 0, `constrain` lässt 0. Rust folgt der vorgegebenen Abbildung
/// `libm::rintf(x) as i32` (sättigend, wie bei F-008): ±32767 bei ±inf, 0 bei NaN.
/// Der Unterschied ist kein Übersetzungsfehler, sondern ein C-Fund, siehe
/// spec/evidence/review/T-1070.md. Busprotokoll und Rückgabewerte bleiben gleich.
#[test]
fn zero_denominator_corner() {
    let words = zero_denominator_words();
    for (x, rust_data) in [
        (1000, [32767, 0, 0]),   // magx = +inf
        (0, [0, 0, 0]),          // magx = NaN (0.0 / +0.0)
        (-1000, [-32768, 0, 0]), // magx = -inf
    ] {
        let c = CDevice::new("bmm350", I2c);
        let mut rc = SimChip::new(I2c);
        let mut cc = SimChip::new(I2c);
        let setup = |chip_ref: &mut SimChip| {
            chip(chip_ref);
            for (index, word) in words.iter().enumerate() {
                chip_ref.on_write(0x50, 0x20u8 | index as u8, 0x52, &word.to_be_bytes());
            }
        };
        setup(&mut rc);
        setup(&mut cc);
        let mut d = Bmm350::detect(&mut rc).expect("Baustein erkannt");
        assert!(c.mag_detect(&mut cc));
        assert!(d.init(&mut rc));
        assert!(c.mag_init(&mut cc));

        let (mut r_data, mut c_data) = ([0i16; 3], [0i16; 3]);
        for n in 0..2u32 {
            fixed_sample(x, 116242)(&mut rc, n as usize, &mut Rng::new(n + 1));
            fixed_sample(x, 116242)(&mut cc, n as usize, &mut Rng::new(n + 1));
            while rc.busy(&mut false) {}
            while c.busy(&mut cc) {}
            let r = d.read(&mut rc, &mut r_data);
            assert_eq!(r, c.mag_read(&mut cc, &mut c_data), "Aufruf {n}: Rückgabe");
        }
        assert_eq!(rc.log, cc.log, "Busprotokoll bei raw_x={x}");
        assert_eq!(r_data, rust_data, "Rust bei raw_x={x}");
        assert_eq!(
            c_data,
            [0, 0, 0],
            "C bei raw_x={x} (lrintf undefiniert, glibc liefert 0)"
        );
    }
}
