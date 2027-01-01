// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht den Abstandsfilter in Rust (`range::filter`) mit dem C-Original
//! (sensors/rangefinder.c): Median über fünf Messwerte, Güte aus der Streuung,
//! Neigungsausgleich und Ausfall nach 500 ms.

mod common;

use bf_io::range::filter::Rangefinder;
use bf_io::range::{hardware, Now, HARDWARE_FAILURE, NO_NEW_DATA, OUT_OF_RANGE};
use bf_oracle::Rng;
use common::range::CSensor;

/// Startet C mit dem PB04 und Rust daneben. Die Startzeit von `last_valid_ms`
/// steht in C fest, seitdem der Boot die Uhr gestellt hat; Rust übernimmt sie
/// von dort (wie `range_pb04.rs` es mit `pb04PortOpenedMs` macht).
fn boot_both() -> (CSensor, Rangefinder) {
    let c = CSensor::new(hardware::PB04, 0, |_| {});
    let start_ms = c.range_state().last_valid_ms;
    let rust = Rangefinder::new(&c.range_info(), start_ms);
    (c, rust)
}

/// Vergleicht alle Felder mit dem C-Zustand; Fliesskomma als Bitmuster.
fn assert_state_eq(rust: &Rangefinder, c: &CSensor, what: &str) {
    let s = c.range_state();
    assert_eq!(
        rust.max_tilt_cos.to_bits(),
        s.max_tilt_cos.to_bits(),
        "{what}: max_tilt_cos"
    );
    assert_eq!(rust.raw_cm, s.raw_cm, "{what}: raw_cm");
    assert_eq!(rust.altitude_cm, s.altitude_cm, "{what}: altitude_cm");
    assert_eq!(rust.last_valid_ms, s.last_valid_ms, "{what}: last_valid_ms");
    assert_eq!(
        rust.sample_time_us, s.sample_time_us,
        "{what}: sample_time_us"
    );
    assert_eq!(rust.interval_us, s.interval_us, "{what}: interval_us");
    assert_eq!(rust.snr_reached, s.snr_reached, "{what}: snr_reached");
    assert_eq!(rust.threshold_cm, s.threshold_cm, "{what}: threshold_cm");
    assert_eq!(rust.snr, s.snr, "{what}: snr");
}

/// Ein Schritt auf beiden Seiten zur gleichen Zeit mit demselben Wert: Uhr
/// stellen, verarbeiten, Rückgabewert, alle Felder und Gesundheit vergleichen.
fn step(
    c: &CSensor,
    rust: &mut Rangefinder,
    us: u64,
    distance: i32,
    cos_tilt: f32,
    what: &str,
) -> Now {
    let now = c.feed(us, &[]);
    let c_ok = c.process_range(distance, cos_tilt);
    let r_ok = rust.process(distance, now, cos_tilt);
    assert_eq!(r_ok, c_ok, "{what}: Rückgabewert");
    assert_state_eq(rust, c, what);
    assert_eq!(rust.is_healthy(now.ms), c.range_healthy(), "{what}: gesund");
    now
}

/// `max_tilt_cos` und alle Startwerte für jeden Sensor aus `range::hardware`
/// (HC-SR04 ist nicht in der Liste); die Öffnungswinkel kommen aus `range_info`.
#[test]
fn max_tilt_cos_all_sensors() {
    let all = [
        hardware::TFMINI,
        hardware::TF02,
        hardware::MTF01,
        hardware::MTF02,
        hardware::MTF01P,
        hardware::MTF02P,
        hardware::TFNOVA,
        hardware::NOOPLOOP_F2,
        hardware::NOOPLOOP_F2P,
        hardware::NOOPLOOP_F2PH,
        hardware::NOOPLOOP_F,
        hardware::NOOPLOOP_FP,
        hardware::NOOPLOOP_F2MINI,
        hardware::UPT1,
        hardware::PB04,
    ];
    for hw in all {
        let c = CSensor::new(hw, 0, |_| {});
        let start_ms = c.range_state().last_valid_ms;
        let rust = Rangefinder::new(&c.range_info(), start_ms);
        assert_state_eq(&rust, &c, &format!("Sensor {hw}"));
    }
}

/// Abläufe mit allen Sonderwerten, gleicher Zeit zweimal, Uhr über
/// `u32::MAX` µs hinweg und Neigung an den Grenzen.
#[test]
fn process_matches_c() {
    let (c, mut rust) = boot_both();
    let max_tilt = rust.max_tilt_cos;
    let t0 = c.fc.time();
    let cases: &[(u64, i32, f32)] = &[
        (10_000, 100, 1.0),
        (20_000, 105, 0.9),
        (20_000, 110, 0.9),         // gleiche Zeit zweimal
        (30_000, NO_NEW_DATA, 0.9), // nichts ändert sich, auch die Zeit nicht
        (40_000, OUT_OF_RANGE, 0.9),
        (50_000, HARDWARE_FAILURE, 0.9),
        (60_000, 0, 0.9),
        (70_000, 1, max_tilt),          // genau max_tilt_cos
        (80_000, 200, max_tilt - 0.01), // Neigung zu gross
        (90_000, 250, -1.0),            // negative Neigung
    ];
    for (i, &(dt, distance, cos_tilt)) in cases.iter().enumerate() {
        step(
            &c,
            &mut rust,
            t0 + dt,
            distance,
            cos_tilt,
            &format!("Fall {i}"),
        );
    }
    // Uhr über u32::MAX µs hinweg (2^32 = 4_294_967_296); der Sprung von der
    // Boot-Zeit herüber ergibt ein negatives Intervall und ändert nichts.
    let wrap_cases: &[(u64, i32)] = &[
        (4_294_900_000, 300),
        (4_294_967_000, 310),
        (4_294_969_000, 320), // µs laufen über, die Uhr steht bei 1704
        (4_294_969_000, 330), // gleiche Zeit zweimal über dem Überlauf
        (4_294_971_000, 340),
    ];
    for (i, &(us, distance)) in wrap_cases.iter().enumerate() {
        step(&c, &mut rust, us, distance, 0.99, &format!("Überlauf {i}"));
    }
}

/// Erster Messwert bei µs 0 der Uhr: `lastDataTimeUs` bleibt 0, darum
/// aktualisiert auch der nächste Wert das Intervall noch nicht.
#[test]
fn first_sample_at_us_zero() {
    let (c, mut rust) = boot_both();
    step(&c, &mut rust, 0, 100, 1.0, "µs 0");
    assert_eq!(rust.sample_time_us, 0, "sample_time_us bei µs 0");
    step(&c, &mut rust, 1_000, 101, 1.0, "µs 1000");
    assert_eq!(rust.interval_us, 0, "Intervall bei lastDataTimeUs 0");
    step(&c, &mut rust, 2_000, 102, 1.0, "µs 2000");
    assert_eq!(rust.interval_us, 1_000, "Intervall ab dem dritten Wert");
    step(&c, &mut rust, 2_000, 103, 1.0, "gleiche Zeit zweimal");
    assert_eq!(rust.interval_us, 1_000, "Intervall bei gleicher Zeit");
}

/// Nächste Permutation in lexikographischer Ordnung; nach der letzten beginnt
/// sie wieder von vorne (wie `std::next_permutation`). Die Indizes bleiben
/// innerhalb der eigenen Grenzen.
fn next_permutation(p: &mut [usize; 5]) {
    let mut i = p.len() - 1;
    while i > 0 && p[i - 1] >= p[i] {
        i -= 1;
    }
    if i == 0 {
        p.reverse();
        return;
    }
    let mut j = p.len() - 1;
    while p[j] <= p[i - 1] {
        j -= 1;
    }
    p.swap(i - 1, j);
    p[i..].reverse();
}

/// Jede Reihenfolge von fünf verschiedenen Messwerten (120 Fälle): nach fünf
/// Werten im Filter ist der Median der mittlere Wert, hier immer 30.
#[test]
fn median_all_permutations() {
    let (c, mut rust) = boot_both();
    let values = [10, 20, 30, 40, 50];
    let mut perm = [0usize; 5];
    for (i, p) in perm.iter_mut().enumerate() {
        *p = i;
    }
    let mut us = c.fc.time();
    for case in 0..120 {
        for &p in perm.iter() {
            us += 10_000;
            step(
                &c,
                &mut rust,
                us,
                values[p],
                1.0,
                &format!("Permutation {case}"),
            );
        }
        assert_eq!(rust.raw_cm, 30, "Permutation {case}: Median");
        next_permutation(&mut perm);
    }
}

/// Ausfall: nach dem letzten gültigen Wert ist der Sensor bei 499 ms noch
/// gesund, bei 500 und 501 ms nicht mehr. Ein Hardwarefehler frischt die
/// Zeit nicht auf.
#[test]
fn timeout_after_last_valid_value() {
    let (c, mut rust) = boot_both();
    let valid_us = c.fc.time() + 100_000;
    let now = step(&c, &mut rust, valid_us, 200, 1.0, "gültiger Wert");
    assert!(rust.is_healthy(now.ms), "frisch gültig");
    step(
        &c,
        &mut rust,
        valid_us + 100_000,
        HARDWARE_FAILURE,
        1.0,
        "Hardwarefehler",
    );
    for (delta_ms, expected) in [(499u64, true), (500, false), (501, false)] {
        let now = c.feed(valid_us + delta_ms * 1000, &[]);
        let what = format!("+{delta_ms} ms");
        assert_eq!(rust.is_healthy(now.ms), expected, "{what}: erwartet");
        assert_eq!(rust.is_healthy(now.ms), c.range_healthy(), "{what}: C");
        assert_state_eq(&rust, &c, &what);
    }
}

/// 1000 zufällige Abläufe zu 100 Schritten: Werte −3, −2, −1, 0, 1 und bis
/// 3300, meist stetig (±5 cm), manchmal Sprünge; Neigung −1 bis 1 und genau
/// `max_tilt_cos`; Schrittweite 0 bis 600 ms. Gezählt wird, in wie vielen
/// Abläufen `snr_reached` eintritt.
#[test]
fn random_runs() {
    let mut rng = Rng::new(1616);
    let mut reached = 0u32;
    let mut not_reached = 0u32;
    for run in 0..1000 {
        let (c, mut rust) = boot_both();
        let max_tilt = rust.max_tilt_cos;
        let mut us = c.fc.time();
        // Kleine Startwerte: der erste Vergleich in C steht gegen
        // `RANGEFINDER_OUT_OF_RANGE`, ein grosser erster Wert triebe die Güte
        // sofort über die Schwelle.
        let mut current: i32 = (rng.next_u32() % 61) as i32;
        for i in 0..100 {
            // Schrittweite 0 bis 600 ms
            us += u64::from(rng.next_u32() % 601) * 1000;
            let distance = match rng.next_u32() % 1000 {
                0..=9 => match rng.next_u32() % 5 {
                    0 => NO_NEW_DATA,
                    1 => HARDWARE_FAILURE,
                    2 => OUT_OF_RANGE,
                    3 => 0,
                    _ => 1,
                },
                10..=14 => {
                    // Sprung
                    current = (rng.next_u32() % 3301) as i32;
                    current
                }
                _ => {
                    // meist stetig: ±5 cm
                    let d = (rng.next_u32() % 11) as i32 - 5;
                    current = (current + d).clamp(0, 3300);
                    current
                }
            };
            // Neigung −1 bis 1, manchmal genau max_tilt_cos
            let cos_tilt = if rng.next_u32().is_multiple_of(4) {
                max_tilt
            } else {
                rng.f32_range(-1.0, 1.0)
            };
            step(
                &c,
                &mut rust,
                us,
                distance,
                cos_tilt,
                &format!("Ablauf {run}, Schritt {i}"),
            );
        }
        if rust.snr_reached {
            reached += 1;
        } else {
            not_reached += 1;
        }
    }
    println!("snr_reached in {reached} Abläufen, nicht in {not_reached}");
    assert!(reached >= 200, "snr_reached nur in {reached} Abläufen");
    assert!(
        not_reached >= 200,
        "snr_reached fehlt in nur {not_reached} Abläufen"
    );
}
