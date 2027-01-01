// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_drivers::baro::qmp6988::Qmp6988;
use bf_drivers::baro::BaroDriver;
use bf_hal_api::device::BusKind::{self, I2c, Spi};
use bf_hal_api::device::DeviceBus;
use bf_oracle::Rng;
use bf_oracle_fc::device::SimChip;
use common::{compare_baro, randomize, Seen};

/// Hüllstruktur, die das C-Verhalten nachbildet: C gibt die Temperatur als
/// `(int32_t)tr / 256` aus (ganze Grad, F-038), der Treiber korrigiert das zu
/// 0,01 °C. Für den Vergleich mit C wird das C-Verhalten nachgebildet.
struct LikeC(Qmp6988);

impl BaroDriver for LikeC {
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self> {
        Qmp6988::detect(bus).map(LikeC)
    }
    fn combined_read(&self) -> bool {
        self.0.combined_read()
    }
    fn ut_delay(&self) -> u32 {
        self.0.ut_delay()
    }
    fn up_delay(&self) -> u32 {
        self.0.up_delay()
    }
    fn start_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        self.0.start_ut(bus)
    }
    fn read_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        self.0.read_ut(bus)
    }
    fn get_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        self.0.get_ut(bus)
    }
    fn start_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        self.0.start_up(bus)
    }
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        self.0.read_up(bus)
    }
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool {
        self.0.get_up(bus)
    }
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32) {
        self.0.calculate(pressure, temperature);
        let tr = self.0.tr();
        if tr != 0.0 {
            // C-Verhalten (F-038): (int32_t)tr / 256
            *temperature = (tr as i32) / 256;
        }
    }
}

/// Setzt Chip-ID und eine Kalibrierung mit positiven 16-Bit-Werten.
fn chip(c: &mut SimChip) {
    c.set(0xD1, &[0x5c]);
    let mut otp = [0u8; 25];
    // 16-Bit-Werte auf 0x4000 (positiv), 20-Bit-Werte auf 0
    for i in [2, 4, 6, 8, 10, 12, 14, 16, 20, 22] {
        otp[i] = 0x40;
    }
    c.set(0xA0, &otp);
}

fn run(kind: BusKind, cycles: usize, setup: impl Fn(&mut SimChip)) -> Seen {
    compare_baro::<LikeC>("qmp6988", kind, cycles, setup, |c, _, rng| {
        randomize(c, 0xF7, 6, rng)
    })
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
        let mut otp = [0u8; 25];
        // 16-Bit-Werte zufällig bis 0x7FFF (positiv, F-037 im C-Vergleich irrelevant)
        for i in [2, 4, 6, 8, 10, 12, 14, 16, 20, 22] {
            let v = (rng.next_u32() % 0x8000) as u16;
            otp[i] = (v >> 8) as u8;
            otp[i + 1] = v as u8;
        }
        // 20-Bit-Werte zufällig (dürfen negativ sein)
        otp[0] = rng.next_u32() as u8;
        otp[1] = rng.next_u32() as u8;
        otp[18] = rng.next_u32() as u8;
        otp[19] = rng.next_u32() as u8;
        otp[24] = rng.next_u32() as u8;

        run(I2c, 20, |c| {
            chip(c);
            c.set(0xA0, &otp);
        });
    }
}

#[test]
fn negative_calibration() {
    // F-037: Negative Kalibrierwerte allein mit SimChip (ohne C-Vergleich).
    // a1 = -1 und a1 = 0 müssen fast gleiche Temperatur liefern.
    fn temp_with_a1(a1: i16) -> i32 {
        let mut chip = SimChip::new(I2c);
        chip.busy_polls = 0;
        chip.set(0xD1, &[0x5c]);
        let mut otp = [0u8; 25];
        let a1u = a1 as u16;
        otp[20] = (a1u >> 8) as u8;
        otp[21] = a1u as u8;
        chip.set(0xA0, &otp);

        let mut dev = Qmp6988::detect(&mut chip).unwrap();

        chip.set(0xF7, &[0x80, 0x00, 0x00, 0x80, 0x00, 0x00]);

        dev.start_up(&mut chip);
        dev.read_up(&mut chip);
        dev.get_up(&mut chip);

        let (mut p, mut t) = (0, 0);
        dev.calculate(&mut p, &mut t);
        t
    }

    let t_neg = temp_with_a1(-1);
    let t_zero = temp_with_a1(0);
    let diff = (t_neg - t_zero).abs();
    assert!(
        diff <= 100,
        "a1=-1: {}, a1=0: {}, Diff: {}",
        t_neg,
        t_zero,
        diff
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
            assert_eq!(seen.found, id == 0x5c, "{id:#x}");
        }
    }
}

#[test]
fn addresses() {
    for (only, preset, found) in [
        (0x70, 0, true),
        (0x70, 0x70, true),
        (0x71, 0, false),
        (0x70, 0x71, false),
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
        run(I2c, 10, |c| {
            chip(c);
            c.busy_polls = n as u32 % 4;
            c.fail_late = vec![n, n + 1, n + 5];
        });
    }
}

/// Wie `negative_calibration`, aber mit `ut` ungleich 0x800000. Dort ist
/// `var1 = ut - 8388608 = 0` und damit `tr = 0`; `calculate` schreibt die
/// Temperatur dann gar nicht und der Vergleich prüft nichts (unten bewiesen).
/// Hier wirkt der a1-Term in `tr` wirklich.
#[test]
fn negative_calibration_var1() {
    fn temp_with_a1(a1: i16, ut: [u8; 3]) -> (i32, f32) {
        let mut chip = SimChip::new(I2c);
        chip.busy_polls = 0;
        chip.set(0xD1, &[0x5c]);
        let mut otp = [0u8; 25];
        let a1u = a1 as u16;
        otp[20] = (a1u >> 8) as u8;
        otp[21] = a1u as u8;
        chip.set(0xA0, &otp);

        let mut dev = Qmp6988::detect(&mut chip).unwrap();

        chip.set(0xF7, &[0x80, 0x00, 0x00, ut[0], ut[1], ut[2]]);

        dev.start_up(&mut chip);
        dev.read_up(&mut chip);
        dev.get_up(&mut chip);

        let tr = dev.tr();
        let (mut p, mut t) = (0, -1);
        dev.calculate(&mut p, &mut t);
        (t, tr)
    }

    // Eingang wie in negative_calibration: var1 = 0, tr = +/-0; calculate
    // lässt die Temperatur unverändert (Sentinel -1 bleibt stehen).
    let (t, tr) = temp_with_a1(-1, [0x80, 0x00, 0x00]);
    assert_eq!(tr.to_bits() & 0x7fff_ffff, 0, "tr ist nicht 0");
    assert_eq!(t, -1, "calculate schrieb trotz tr == 0 die Temperatur");

    // ut = 0: var1 = -8388608, der a1-Term wirkt auf tr und die Temperatur.
    let (t_neg, _) = temp_with_a1(-1, [0x00, 0x00, 0x00]);
    let (t_zero, _) = temp_with_a1(0, [0x00, 0x00, 0x00]);
    assert_ne!(t_neg, -1, "Temperatur wurde nicht geschrieben");
    assert_ne!(t_zero, -1, "Temperatur wurde nicht geschrieben");
    let diff = (t_neg - t_zero).abs();
    assert!(
        diff <= 100,
        "a1=-1: {}, a1=0: {}, Diff: {}",
        t_neg,
        t_zero,
        diff
    );
}
