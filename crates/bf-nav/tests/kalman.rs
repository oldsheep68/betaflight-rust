// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des Kalman-Filters je Achse mit `position_filter.c`: Zustand und Kovarianz
//! müssen nach jedem Schritt bitgleich sein.
mod common;

use bf_nav::kalman::Kalman;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{assert_bits, pick};

/// Alle 13 Zahlen des Filters: `x`, `P` zeilenweise, `q_jerk`.
fn state13(k: &Kalman) -> [f32; 13] {
    let mut out = [0.0f32; 13];
    out[0..3].copy_from_slice(&k.x);
    for (row, slot) in out[3..12].chunks_mut(3).enumerate() {
        slot.copy_from_slice(&k.p[row]);
    }
    out[12] = k.q_jerk;
    out
}

fn assert_state(c: &Kalman, rust: &Kalman, what: &str) {
    assert_bits(&state13(c), &state13(rust), what);
}

/// Die C-Funktionen aus `position_filter.c`. `Fc::full()` ohne `boot` genügt, der
/// Filter rechnet nur auf dem übergebenen Zustand.
struct CApi {
    f_init: unsafe extern "C" fn(*mut Kalman, f32, f32, f32, f32, f32, f32, f32),
    f_predict: unsafe extern "C" fn(*mut Kalman, f32),
    f_shift: unsafe extern "C" fn(*mut Kalman, f32),
    f_update_position: unsafe extern "C" fn(*mut Kalman, f32, f32),
    f_update_velocity_to_position: unsafe extern "C" fn(*mut Kalman, f32, f32),
    f_update_position_to_velocity: unsafe extern "C" fn(*mut Kalman, f32, f32),
    f_update_acceleration: unsafe extern "C" fn(*mut Kalman, f32, f32),
}

impl CApi {
    fn new(fc: &Fc) -> Self {
        // SAFETY: Signaturen aus position_filter.h.
        unsafe {
            Self {
                f_init: fc.func("kalmanInit"),
                f_predict: fc.func("kalmanPredict"),
                f_shift: fc.func("kalmanShiftPosition"),
                f_update_position: fc.func("kalmanUpdatePosition"),
                f_update_velocity_to_position: fc.func("kalmanUpdateVelocityToPosition"),
                f_update_position_to_velocity: fc.func("kalmanUpdatePositionToVelocity"),
                f_update_acceleration: fc.func("kalmanUpdateAcceleration"),
            }
        }
    }

    /// `kalmanInit`
    fn init(&self, k: &mut Kalman, x: [f32; 3], var: [f32; 3], q_jerk: f32) {
        // SAFETY: `k` hat den Aufbau von `positionKalman_t` (#[repr(C)], gleiche Felder).
        unsafe { (self.f_init)(k, x[0], x[1], x[2], var[0], var[1], var[2], q_jerk) }
    }

    /// `kalmanPredict`
    fn predict(&self, k: &mut Kalman, dt: f32) {
        // SAFETY: wie bei `init`.
        unsafe { (self.f_predict)(k, dt) }
    }

    /// `kalmanShiftPosition`
    fn shift_position(&self, k: &mut Kalman, delta: f32) {
        // SAFETY: wie bei `init`.
        unsafe { (self.f_shift)(k, delta) }
    }

    /// `kalmanUpdatePosition`
    fn update_position(&self, k: &mut Kalman, measured: f32, r: f32) {
        // SAFETY: wie bei `init`.
        unsafe { (self.f_update_position)(k, measured, r) }
    }

    /// `kalmanUpdateVelocityToPosition`
    fn update_velocity_to_position(&self, k: &mut Kalman, measured: f32, r: f32) {
        // SAFETY: wie bei `init`.
        unsafe { (self.f_update_velocity_to_position)(k, measured, r) }
    }

    /// `kalmanUpdatePositionToVelocity`
    fn update_position_to_velocity(&self, k: &mut Kalman, measured: f32, r: f32) {
        // SAFETY: wie bei `init`.
        unsafe { (self.f_update_position_to_velocity)(k, measured, r) }
    }

    /// `kalmanUpdateAcceleration`
    fn update_acceleration(&self, k: &mut Kalman, measured: f32, r: f32) {
        // SAFETY: wie bei `init`.
        unsafe { (self.f_update_acceleration)(k, measured, r) }
    }
}

/// Messwert bis ±10 000, R von 0,1 bis 5000.
fn measurement(rng: &mut Rng) -> (f32, f32) {
    (
        rng.f32_range(-10_000.0, 10_000.0),
        rng.f32_range(0.1, 5000.0),
    )
}

/// 200 Folgen zu 1000 Schritten: zufällige Wahl aus allen sechs Funktionen, nach
/// jedem Schritt alle 13 Zahlen bitgleich mit C.
#[test]
fn matches_c() {
    let fc = Fc::full();
    let c = CApi::new(&fc);
    let mut rng = Rng::new(1540);
    for seq in 0..200 {
        let x = [
            rng.f32_range(-10_000.0, 10_000.0),
            rng.f32_range(-10_000.0, 10_000.0),
            rng.f32_range(-10_000.0, 10_000.0),
        ];
        let var = [
            rng.f32_range(0.1, 5000.0),
            rng.f32_range(0.1, 5000.0),
            rng.f32_range(0.1, 5000.0),
        ];
        let q_jerk = rng.f32_range(0.0, 100.0);
        let mut c_kf = Kalman::default();
        let mut rust = Kalman::new(x, var, q_jerk);
        c.init(&mut c_kf, x, var, q_jerk);
        assert_state(&c_kf, &rust, &format!("Folge {seq}: Initialisierung"));
        for step in 0..1000 {
            let what = format!("Folge {seq}, Schritt {step}");
            match pick(&mut rng, 0, 5) {
                0 => {
                    let dt = rng.f32_range(0.0025, 0.04);
                    c.predict(&mut c_kf, dt);
                    rust.predict(dt);
                }
                1 => {
                    let delta = rng.f32_range(-10_000.0, 10_000.0);
                    c.shift_position(&mut c_kf, delta);
                    rust.shift_position(delta);
                }
                2 => {
                    let (m, r) = measurement(&mut rng);
                    c.update_position(&mut c_kf, m, r);
                    rust.update_position(m, r);
                }
                3 => {
                    let (m, r) = measurement(&mut rng);
                    c.update_velocity_to_position(&mut c_kf, m, r);
                    rust.update_velocity_to_position(m, r);
                }
                4 => {
                    let (m, r) = measurement(&mut rng);
                    c.update_position_to_velocity(&mut c_kf, m, r);
                    rust.update_position_to_velocity(m, r);
                }
                _ => {
                    let (m, r) = measurement(&mut rng);
                    c.update_acceleration(&mut c_kf, m, r);
                    rust.update_acceleration(m, r);
                }
            }
            assert_state(&c_kf, &rust, &what);
        }
    }
}

/// `S < 1e-9` lässt den Filter unverändert, für jede der vier Messungen: P = 0 und
/// R = 0, dazu R knapp darunter und darüber.
#[test]
fn small_s_leaves_filter_unchanged() {
    let fc = Fc::full();
    let c = CApi::new(&fc);
    let edge = 1e-9f32;
    let below = f32::from_bits(edge.to_bits() - 1);
    let above = f32::from_bits(edge.to_bits() + 1);
    let x = [1.0f32, 2.0, 3.0];
    let var = [0.0f32; 3];
    let q_jerk = 0.5f32;
    let initial = Kalman::new(x, var, q_jerk);

    type CUpdate = fn(&CApi, &mut Kalman, f32, f32);
    type RustUpdate = fn(&mut Kalman, f32, f32);

    let updates: [(&str, CUpdate, RustUpdate); 4] = [
        (
            "update_position",
            CApi::update_position,
            Kalman::update_position,
        ),
        (
            "update_velocity_to_position",
            CApi::update_velocity_to_position,
            Kalman::update_velocity_to_position,
        ),
        (
            "update_position_to_velocity",
            CApi::update_position_to_velocity,
            Kalman::update_position_to_velocity,
        ),
        (
            "update_acceleration",
            CApi::update_acceleration,
            Kalman::update_acceleration,
        ),
    ];

    for (name, c_update, rust_update) in updates {
        for r in [0.0f32, below, above] {
            let what = format!("{name}, R = {r:e}");
            let mut c_kf = Kalman::default();
            let mut rust = initial;
            c.init(&mut c_kf, x, var, q_jerk);
            c_update(&c, &mut c_kf, 100.0, r);
            rust_update(&mut rust, 100.0, r);
            assert_state(&c_kf, &rust, &what);
            if r < edge {
                assert_state(&initial, &rust, &format!("{what}: Filter verändert"));
            }
        }
    }
}

/// `predict` mit dt = 0.
#[test]
fn predict_with_zero_dt() {
    let fc = Fc::full();
    let c = CApi::new(&fc);
    let mut rng = Rng::new(1541);
    for i in 0..1000 {
        let x = [
            rng.f32_range(-10_000.0, 10_000.0),
            rng.f32_range(-10_000.0, 10_000.0),
            rng.f32_range(-10_000.0, 10_000.0),
        ];
        let var = [
            rng.f32_range(0.1, 5000.0),
            rng.f32_range(0.1, 5000.0),
            rng.f32_range(0.1, 5000.0),
        ];
        let q_jerk = rng.f32_range(0.0, 100.0);
        let mut c_kf = Kalman::default();
        let mut rust = Kalman::new(x, var, q_jerk);
        c.init(&mut c_kf, x, var, q_jerk);
        c.predict(&mut c_kf, 0.0);
        rust.predict(0.0);
        assert_state(&c_kf, &rust, &format!("Schritt {i}"));
    }
}
