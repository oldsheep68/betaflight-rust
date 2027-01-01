// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/rc.c

use bf_config::gen_pg::ControlRateProfiles;
use bf_config::pg::{find, Config};
use bf_flight::rates::{
    apply_actual_rates, apply_betaflight_rates, apply_kiss_rates, apply_quick_rates,
    apply_raceflight_rates, apply_rates, ThrottleCurve,
};
use bf_oracle_fc::{flight::test_config, Fc};

type RateFn = fn(&ControlRateProfiles, usize, f32, f32) -> f32;
type CRateFn = extern "C" fn(i32, f32, f32) -> f32;

struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self { state: seed | 1 }
    }
    fn next_u64(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.state
    }
    fn u8(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
    fn deflection(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1 << 24) as f32 * 2.0 - 1.0
    }
}

#[allow(clippy::too_many_arguments)]
fn load_profile(
    fc: &Fc,
    cfg: &mut Config,
    rates_type: u8,
    rc_rates: [u8; 3],
    rc_expo: [u8; 3],
    rates: [u8; 3],
    quick_rates_rc_expo: u8,
    thr_mid8: u8,
    thr_expo8: u8,
    thr_hover8: u8,
) -> ControlRateProfiles {
    let profile = cfg.get_at_mut::<ControlRateProfiles>(0);
    profile.rates_type = rates_type;
    profile.rcRates = rc_rates;
    profile.rcExpo = rc_expo;
    profile.rates = rates;
    profile.quickRatesRcExpo = quick_rates_rc_expo;
    profile.thrMid8 = thr_mid8;
    profile.thrExpo8 = thr_expo8;
    profile.thrHover8 = thr_hover8;
    let idx = find(12).expect("PGN 12 fehlt");
    let bytes = cfg.bytes(idx).to_vec();
    assert!(fc.set_pg(12, &bytes), "set_pg(12) fehlgeschlagen");
    *cfg.get_at::<ControlRateProfiles>(0)
}

fn check_random(rust_fn: RateFn, c_name: &str, is_quick: bool, seed: u64) {
    let fc = Fc::new();
    fc.boot(&test_config());
    let c_fn = unsafe { fc.func::<CRateFn>(c_name) };
    let mut cfg = test_config();
    let mut rng = Rng::new(seed);
    for _ in 0..20_000 {
        let rc_rates = [rng.u8(), rng.u8(), rng.u8()];
        let rc_expo = [rng.u8(), rng.u8(), rng.u8()];
        let rates = [rng.u8(), rng.u8(), rng.u8()];
        let quick = if rng.u8().is_multiple_of(2) { 0 } else { 1 };
        let profile = load_profile(&fc, &mut cfg, 0, rc_rates, rc_expo, rates, quick, 50, 0, 50);
        let axis = (rng.next_u64() % 3) as usize;
        let cmd = rng.deflection();
        let cmd_abs = cmd.abs();
        let rust = rust_fn(&profile, axis, cmd, cmd_abs);
        // C-FIX(F-017): QUICK mit rcRate 0 ergibt in C NaN; hier wird 0 erwartet.
        if is_quick && rc_rates.get(axis).copied().unwrap_or(0) == 0 {
            assert_eq!(rust, 0.0, "QUICK rcRate 0 muss 0 ergeben");
            continue;
        }
        let c = c_fn(axis as i32, cmd, cmd_abs);
        assert_eq!(
            rust.to_bits(),
            c.to_bits(),
            "{c_name}: rcRates {rc_rates:?} rcExpo {rc_expo:?} rates {rates:?} quick {quick}, Achse {axis}, cmd {cmd}, cmd_abs {cmd_abs}"
        );
    }
}

#[test]
fn betaflight_rates_match_c() {
    check_random(apply_betaflight_rates, "applyBetaflightRates", false, 1);
}

#[test]
fn raceflight_rates_match_c() {
    check_random(apply_raceflight_rates, "applyRaceFlightRates", false, 2);
}

#[test]
fn kiss_rates_match_c() {
    check_random(apply_kiss_rates, "applyKissRates", false, 3);
}

#[test]
fn actual_rates_match_c() {
    check_random(apply_actual_rates, "applyActualRates", false, 4);
}

#[test]
fn quick_rates_match_c() {
    check_random(apply_quick_rates, "applyQuickRates", true, 5);
}

#[test]
fn rates_edges_and_dispatch_match_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let mut cfg = test_config();
    let cases: &[(RateFn, &str, bool)] = &[
        (apply_betaflight_rates, "applyBetaflightRates", false),
        (apply_raceflight_rates, "applyRaceFlightRates", false),
        (apply_kiss_rates, "applyKissRates", false),
        (apply_actual_rates, "applyActualRates", false),
        (apply_quick_rates, "applyQuickRates", true),
    ];
    for (rust_fn, c_name, is_quick) in cases {
        let c_fn = unsafe { fc.func::<CRateFn>(c_name) };
        for rc_rate in [0u8, 255] {
            for rc_expo in [0u8, 255] {
                for rate in [0u8, 255] {
                    let profile = load_profile(
                        &fc,
                        &mut cfg,
                        0,
                        [rc_rate; 3],
                        [rc_expo; 3],
                        [rate; 3],
                        1,
                        50,
                        0,
                        50,
                    );
                    for axis in 0..3 {
                        for cmd in [-1.0f32, 0.0, 1.0] {
                            let rust = rust_fn(&profile, axis, cmd, cmd.abs());
                            if *is_quick && rc_rate == 0 {
                                assert_eq!(rust, 0.0);
                                continue;
                            }
                            let c = c_fn(axis as i32, cmd, cmd.abs());
                            assert_eq!(
                                rust.to_bits(),
                                c.to_bits(),
                                "{c_name} Edge {rc_rate}/{rc_expo}/{rate} Achse {axis} cmd {cmd}"
                            );
                        }
                    }
                }
            }
        }
    }
    // Unbekannter rates_type wird wie BETAFLIGHT behandelt.
    let profile = load_profile(&fc, &mut cfg, 255, [42; 3], [42; 3], [42; 3], 0, 50, 0, 50);
    let betaflight = unsafe { fc.func::<CRateFn>("applyBetaflightRates") };
    for axis in 0..3 {
        for cmd in [-1.0f32, 0.0, 1.0] {
            assert_eq!(
                apply_rates(&profile, axis, cmd, cmd.abs()).to_bits(),
                betaflight(axis as i32, cmd, cmd.abs()).to_bits()
            );
        }
    }
    // Achsen ausserhalb 0..2 ergeben 0.
    assert_eq!(apply_rates(&profile, 3, 1.0, 1.0), 0.0);
    assert_eq!(apply_rates(&profile, 99, 1.0, 1.0), 0.0);
}

#[test]
fn quick_rc_rate_zero_is_zero_not_nan() {
    // C-FIX(F-017): C liefert NaN, Rust 0.
    let fc = Fc::new();
    fc.boot(&test_config());
    let mut cfg = test_config();
    let c_fn = unsafe { fc.func::<CRateFn>("applyQuickRates") };
    for quick in [0u8, 1] {
        let profile = load_profile(
            &fc,
            &mut cfg,
            4,
            [0, 7, 7],
            [50; 3],
            [100; 3],
            quick,
            50,
            0,
            50,
        );
        for cmd in [-1.0f32, 0.0, 1.0] {
            assert_eq!(apply_quick_rates(&profile, 0, cmd, cmd.abs()), 0.0);
            assert_eq!(apply_rates(&profile, 0, cmd, cmd.abs()), 0.0);
            assert!(c_fn(0, cmd, cmd.abs()).is_nan(), "C muss hier NaN liefern");
        }
    }
}

fn assert_close(a: f32, b: f32, what: &str) {
    let diff = (a - b).abs();
    let scale = a.abs().max(b.abs()).max(1e-6);
    assert!(
        diff <= 1e-5 * scale,
        "{what}: Rust {a} vs C {b} (Diff {diff})"
    );
}

#[test]
fn throttle_curve_table_matches_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let mut cfg = test_config();
    let init = unsafe { fc.func::<extern "C" fn()>("initRcProcessing") };
    for thr_mid8 in [0u8, 1, 50, 99, 100] {
        for thr_expo8 in [0u8, 50, 100] {
            for thr_hover8 in [0u8, 50, 100] {
                let profile = load_profile(
                    &fc, &mut cfg, 3, [7; 3], [0; 3], [67; 3], 0, thr_mid8, thr_expo8, thr_hover8,
                );
                init();
                let c_table: [f32; 12] = fc.read("lookupThrottleRC");
                let rust = ThrottleCurve::new(&profile);
                for i in 0..12 {
                    assert_close(
                        rust.table.get(i).copied().unwrap_or(0.0),
                        c_table.get(i).copied().unwrap_or(0.0),
                        &format!("Tabelle {thr_mid8}/{thr_expo8}/{thr_hover8} Index {i}"),
                    );
                }
            }
        }
    }
}

#[test]
fn throttle_curve_lookup_matches_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let mut cfg = test_config();
    let init = unsafe { fc.func::<extern "C" fn()>("initRcProcessing") };
    let lookup = unsafe { fc.func::<extern "C" fn(f32) -> f32>("rcLookupThrottle") };
    for thr_mid8 in [0u8, 1, 50, 99, 100] {
        for thr_expo8 in [0u8, 50, 100] {
            for thr_hover8 in [0u8, 50, 100] {
                let profile = load_profile(
                    &fc, &mut cfg, 3, [7; 3], [0; 3], [67; 3], 0, thr_mid8, thr_expo8, thr_hover8,
                );
                init();
                let curve = ThrottleCurve::new(&profile);
                let mut t = -0.1f32;
                while t <= 1.1 {
                    assert_close(
                        curve.lookup(t),
                        lookup(t),
                        &format!("Lookup {thr_mid8}/{thr_expo8}/{thr_hover8} t {t}"),
                    );
                    t += 0.05;
                }
            }
        }
    }
}

impl Rng {
    fn range(&mut self, lo: f32, span: f32) -> f32 {
        (self.next_u64() >> 40) as f32 / (1 << 24) as f32 * span + lo
    }
}

#[test]
fn apply_rates_dispatch_known_types_match_c() {
    // Deckt die Match-Arme von apply_rates für rates_type 0..=4 ab; bisher wurde
    // apply_rates nur mit unbekanntem Typ und QUICK bei rcRate 0 aufgerufen.
    let fc = Fc::new();
    fc.boot(&test_config());
    let mut cfg = test_config();
    let cases: &[(u8, &str, bool)] = &[
        (0, "applyBetaflightRates", false),
        (1, "applyRaceFlightRates", false),
        (2, "applyKissRates", false),
        (3, "applyActualRates", false),
        (4, "applyQuickRates", true),
    ];
    let mut rng = Rng::new(6);
    for (rates_type, c_name, is_quick) in cases {
        let c_fn = unsafe { fc.func::<CRateFn>(c_name) };
        for _ in 0..2000 {
            let rc_rates = [rng.u8(), rng.u8(), rng.u8()];
            let rc_expo = [rng.u8(), rng.u8(), rng.u8()];
            let rates = [rng.u8(), rng.u8(), rng.u8()];
            let quick = rng.u8();
            let profile = load_profile(
                &fc,
                &mut cfg,
                *rates_type,
                rc_rates,
                rc_expo,
                rates,
                quick,
                50,
                0,
                50,
            );
            let axis = (rng.next_u64() % 3) as usize;
            let cmd = rng.deflection();
            let cmd_abs = cmd.abs();
            let rust = apply_rates(&profile, axis, cmd, cmd_abs);
            // C-FIX(F-017): QUICK mit rcRate 0 ergibt in C NaN; hier wird 0 erwartet.
            if *is_quick && rc_rates.get(axis).copied().unwrap_or(0) == 0 {
                assert_eq!(rust, 0.0, "QUICK rcRate 0 muss 0 ergeben");
                continue;
            }
            let c = c_fn(axis as i32, cmd, cmd_abs);
            assert_eq!(
                rust.to_bits(),
                c.to_bits(),
                "Dispatch Typ {rates_type} ({c_name}): rcRates {rc_rates:?} rcExpo {rc_expo:?} rates {rates:?} quick {quick}, Achse {axis}, cmd {cmd}"
            );
        }
    }
}

#[test]
fn rates_cmd_abs_independent_match_c() {
    // cmd und cmd_abs unabhängig voneinander (der C-Aufrufer reicht fabsf, die
    // Formeln benutzen beide Parameter an getrennten Stellen), auch Ausschlag
    // ausserhalb [-1, 1].
    let fc = Fc::new();
    fc.boot(&test_config());
    let mut cfg = test_config();
    let cases: &[(RateFn, &str, bool)] = &[
        (apply_betaflight_rates, "applyBetaflightRates", false),
        (apply_raceflight_rates, "applyRaceFlightRates", false),
        (apply_kiss_rates, "applyKissRates", false),
        (apply_actual_rates, "applyActualRates", false),
        (apply_quick_rates, "applyQuickRates", true),
    ];
    let mut rng = Rng::new(7);
    for (rust_fn, c_name, is_quick) in cases {
        let c_fn = unsafe { fc.func::<CRateFn>(c_name) };
        for _ in 0..2000 {
            let rc_rates = [rng.u8(), rng.u8(), rng.u8()];
            let rc_expo = [rng.u8(), rng.u8(), rng.u8()];
            let rates = [rng.u8(), rng.u8(), rng.u8()];
            let profile = load_profile(
                &fc,
                &mut cfg,
                0,
                rc_rates,
                rc_expo,
                rates,
                rng.u8(),
                50,
                0,
                50,
            );
            let axis = (rng.next_u64() % 3) as usize;
            let cmd = rng.range(-2.0, 4.0);
            let cmd_abs = rng.range(0.0, 2.0);
            let rust = rust_fn(&profile, axis, cmd, cmd_abs);
            // C-FIX(F-017): QUICK mit rcRate 0 ergibt in C NaN; hier wird 0 erwartet.
            if *is_quick && rc_rates.get(axis).copied().unwrap_or(0) == 0 {
                assert_eq!(rust, 0.0, "QUICK rcRate 0 muss 0 ergeben");
                continue;
            }
            let c = c_fn(axis as i32, cmd, cmd_abs);
            assert_eq!(
                rust.to_bits(),
                c.to_bits(),
                "{c_name}: rcRates {rc_rates:?} rcExpo {rc_expo:?} rates {rates:?}, Achse {axis}, cmd {cmd}, cmd_abs {cmd_abs}"
            );
        }
    }
}

#[test]
fn throttle_curve_valid_range_random_matches_c() {
    // thrMid8/thrExpo8/thrHover8 zufällig über den zulässigen Bereich 0..=100
    // (CLI/MSP begrenzen auf CONTROL_RATE_CONFIG_*_MAX = 100); bisher nur 45
    // feste Kombinationen.
    let fc = Fc::new();
    fc.boot(&test_config());
    let init = unsafe { fc.func::<extern "C" fn()>("initRcProcessing") };
    let lookup = unsafe { fc.func::<extern "C" fn(f32) -> f32>("rcLookupThrottle") };
    let mut cfg = test_config();
    let mut rng = Rng::new(8);
    for _ in 0..300 {
        let thr_mid8 = rng.u8() % 101;
        let thr_expo8 = rng.u8() % 101;
        let thr_hover8 = rng.u8() % 101;
        let profile = load_profile(
            &fc, &mut cfg, 3, [7; 3], [0; 3], [67; 3], 0, thr_mid8, thr_expo8, thr_hover8,
        );
        init();
        let c_table: [f32; 12] = fc.read("lookupThrottleRC");
        let rust = ThrottleCurve::new(&profile);
        for i in 0..12 {
            assert_close(
                rust.table.get(i).copied().unwrap_or(0.0),
                c_table.get(i).copied().unwrap_or(0.0),
                &format!("Tabelle {thr_mid8}/{thr_expo8}/{thr_hover8} Index {i}"),
            );
        }
        let mut t = -0.1f32;
        while t <= 1.1 {
            assert_close(
                rust.lookup(t),
                lookup(t),
                &format!("Lookup {thr_mid8}/{thr_expo8}/{thr_hover8} t {t}"),
            );
            t += 0.03;
        }
    }
}
