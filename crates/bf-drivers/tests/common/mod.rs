// SPDX-License-Identifier: GPL-3.0-or-later
//! Lässt einen Rust-Treiber und sein C-Original gleich ablaufen und vergleicht jeden Busvorgang und jedes Ergebnis.
#![allow(dead_code)]

use bf_drivers::baro::BaroDriver;
use bf_drivers::mag::MagDriver;
use bf_hal_api::device::{BusKind, DeviceBus};
use bf_oracle::Rng;
use bf_oracle_fc::device::{CDevice, SimChip};

/// Was ein Vergleich ergab; der Test prüft damit, dass die gewollten Fälle vorkamen.
#[derive(Debug, Default)]
pub struct Seen {
    /// Baustein erkannt
    pub found: bool,
    /// Rückgabe von `init` (nur Kompass)
    pub init: bool,
    /// Messwerte aus `calculate`: Druck, Temperatur
    pub baro: Vec<(i32, i32)>,
    /// Messwerte aus `read`
    pub mag: Vec<[i16; 3]>,
    /// Busvorgänge der Suche (und Einrichtung beim Kompass), Grundlage für `chip.fail`
    pub setup_transfers: usize,
}

/// Gleicher Zufall für beide Seiten, von Schritt zu Schritt verschieden.
fn rng(n: usize) -> Rng {
    Rng::new((n as u32 + 1).wrapping_mul(0x9E37_79B1))
}

fn same_log(rust: &SimChip, c: &SimChip, what: &str) {
    let n = rust
        .log
        .iter()
        .zip(&c.log)
        .take_while(|(a, b)| a == b)
        .count();
    assert!(
        n == rust.log.len() && n == c.log.len(),
        "{what}: Busvorgang {n} weicht ab.\n  Rust: {:?}\n  C:    {:?}\n  davor: {:?}",
        &rust.log[n..rust.log.len().min(n + 3)],
        &c.log[n..c.log.len().min(n + 3)],
        &c.log[n.saturating_sub(3)..n]
    );
}

fn chips(kind: BusKind, setup: &impl Fn(&mut SimChip)) -> (SimChip, SimChip) {
    let mut chip = SimChip::new(kind);
    setup(&mut chip);
    (chip.clone(), chip)
}

/// Barometer: `detect`, danach `cycles` Messungen in der Reihenfolge von `baroUpdate`.
/// `each(chip, zyklus, rng)` legt vor jeder Messung neue Rohwerte in den Baustein, für beide Seiten mit gleichem Zufall.
/// Jeder dritte Zyklus wartet nicht auf den Bus, bevor er den nächsten Schritt aufruft.
pub fn compare_baro<D: BaroDriver>(
    name: &str,
    kind: BusKind,
    cycles: usize,
    setup: impl Fn(&mut SimChip),
    each: impl Fn(&mut SimChip, usize, &mut Rng),
) -> Seen {
    let c = CDevice::new(name, kind);
    let (mut rc, mut cc) = chips(kind, &setup);
    let mut seen = Seen::default();

    let mut rust = D::detect(&mut rc);
    let found = c.baro_detect(&mut cc);
    same_log(&rc, &cc, "detect");
    assert_eq!(rust.is_some(), found, "erkannt (Rust, C)");
    assert_eq!(rc.address(), cc.address(), "I2C-Adresse nach detect");
    seen.setup_transfers = rc.transfers();
    let Some(d) = rust.as_mut() else { return seen };
    seen.found = true;
    let info = c.baro_info();
    assert_eq!(
        (d.combined_read(), d.ut_delay(), d.up_delay()),
        info,
        "combined_read, ut_delay, up_delay"
    );

    let (mut r_out, mut c_out) = ((-1, -1), (-1, -1));
    for cycle in 0..cycles {
        each(&mut rc, cycle, &mut rng(cycle));
        each(&mut cc, cycle, &mut rng(cycle));
        for step in if info.0 { 3..6 } else { 0..6 } {
            for _ in 0..20 {
                if cycle % 3 != 2 {
                    while rc.busy(&mut false) {}
                    while c.busy(&mut cc) {}
                }
                let r = match step {
                    0 => d.start_ut(&mut rc),
                    1 => d.read_ut(&mut rc),
                    2 => d.get_ut(&mut rc),
                    3 => d.start_up(&mut rc),
                    4 => d.read_up(&mut rc),
                    _ => d.get_up(&mut rc),
                };
                let what = format!("Zyklus {cycle}, Schritt {step}");
                assert_eq!(r, c.baro_step(&mut cc, step), "{what}: Rückgabe (Rust, C)");
                same_log(&rc, &cc, &what);
                // baroUpdate wertet die Rückgabe der Startschritte nicht aus
                if r || step % 3 == 0 {
                    break;
                }
            }
        }
        d.calculate(&mut r_out.0, &mut r_out.1);
        c.baro_calculate(&mut c_out.0, &mut c_out.1);
        assert_eq!(
            r_out, c_out,
            "Zyklus {cycle}: (Druck, Temperatur) (Rust, C)"
        );
        seen.baro.push(r_out);
    }
    seen
}

/// Kompass: `detect`, `init`, danach `reads` Aufrufe von `read` wie in `compassUpdate`.
/// `each(chip, aufruf, rng)` ändert vor jedem Aufruf den Baustein, für beide Seiten mit gleichem Zufall.
pub fn compare_mag<D: MagDriver>(
    name: &str,
    kind: BusKind,
    reads: usize,
    setup: impl Fn(&mut SimChip),
    each: impl Fn(&mut SimChip, usize, &mut Rng),
) -> Seen {
    let c = CDevice::new(name, kind);
    let (mut rc, mut cc) = chips(kind, &setup);
    let mut seen = Seen::default();

    let mut rust = D::detect(&mut rc);
    let found = c.mag_detect(&mut cc);
    same_log(&rc, &cc, "detect");
    assert_eq!(rust.is_some(), found, "erkannt (Rust, C)");
    assert_eq!(rc.address(), cc.address(), "I2C-Adresse nach detect");
    seen.setup_transfers = rc.transfers();
    let Some(d) = rust.as_mut() else { return seen };
    seen.found = true;
    seen.init = d.init(&mut rc);
    let c_init = c.mag_init(&mut cc);
    same_log(&rc, &cc, "init");
    assert_eq!(seen.init, c_init, "init (Rust, C)");
    assert_eq!(d.odr_hz(), c.mag_odr_hz(), "odr_hz (Rust, C)");
    seen.setup_transfers = rc.transfers();

    let (mut r_data, mut c_data) = ([0i16; 3], [0i16; 3]);
    for n in 0..reads {
        each(&mut rc, n, &mut rng(n));
        each(&mut cc, n, &mut rng(n));
        while rc.busy(&mut false) {}
        while c.busy(&mut cc) {}
        let r = d.read(&mut rc, &mut r_data);
        assert_eq!(
            r,
            c.mag_read(&mut cc, &mut c_data),
            "Aufruf {n}: neuer Messwert (Rust, C)"
        );
        same_log(&rc, &cc, &format!("Aufruf {n}"));
        assert_eq!(r_data, c_data, "Aufruf {n}: Messwert (Rust, C)");
        if r {
            seen.mag.push(r_data);
        }
    }
    seen
}

/// Zufällige Bytes ab `reg`.
pub fn randomize(chip: &mut SimChip, reg: u8, len: usize, rng: &mut Rng) {
    let data: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
    chip.set(reg, &data);
}
