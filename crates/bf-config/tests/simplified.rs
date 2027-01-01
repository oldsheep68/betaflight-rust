// SPDX-License-Identifier: GPL-3.0-or-later
//! Vereinfachte Einstellung (`simplified_tuning`) gegen C: 2000 zufaellige
//! Schieberegler-Einstellungen je Funktion mit einer `Fc`, keine `boot`
//! (die Funktionen beruehren nur ihre Argumente). Dazu `apply_all` und
//! Rust-Einzelfaelle (Modus ueber 2, Filter-Schutz 0, Standardwerte).

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{GyroConfig, PidProfiles};
use bf_config::pg::Config;
use bf_config::simplified::{apply, apply_all, apply_dterm, apply_gyro, apply_pids, disable};
use bf_oracle_fc::Fc;

/// Kleiner Zufallsgenerator (xorshift32), immer gleiche Folge je Startwert.
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: u32) -> u32 {
        self.next() % bound
    }

    fn byte(&mut self) -> u8 {
        self.next() as u8
    }

    fn u16(&mut self) -> u16 {
        self.next() as u16
    }
}

/// Schieberegler bevorzugt auf den Grenzen 0, 100 und 255.
fn slider(rng: &mut Rng) -> u8 {
    match rng.below(8) {
        0 => 0,
        1 => 100,
        2 => 255,
        3 => 50,
        4 => 150,
        5 => 1,
        _ => rng.byte(),
    }
}

/// Filterwerte bevorzugt auf 0 und den Standardwerten.
fn biased_hz(rng: &mut Rng) -> u16 {
    match rng.below(8) {
        0 => 0,
        1 => 1,
        2 => 75,
        3 => 150,
        4 => 250,
        5 => 500,
        6 => 1000,
        _ => rng.u16(),
    }
}

fn random_pid_profile(rng: &mut Rng, base: PidProfiles) -> PidProfiles {
    let mut p = base;
    p.simplified_pids_mode = rng.below(3) as u8; // 0..=2, fuer C wohldefiniert
    p.simplified_master_multiplier = slider(rng);
    p.simplified_roll_pitch_ratio = slider(rng);
    p.simplified_i_gain = slider(rng);
    p.simplified_d_gain = slider(rng);
    p.simplified_pi_gain = slider(rng);
    p.simplified_d_max_gain = slider(rng);
    p.simplified_feedforward_gain = slider(rng);
    p.simplified_pitch_pi_gain = slider(rng);
    p.simplified_dterm_filter = rng.below(2) as u8;
    p.simplified_dterm_filter_multiplier = slider(rng);
    p.dterm_lpf1_dyn_min_hz = biased_hz(rng);
    p.dterm_lpf1_dyn_max_hz = biased_hz(rng);
    p.dterm_lpf1_static_hz = biased_hz(rng);
    p.dterm_lpf2_static_hz = biased_hz(rng);
    p.pid_0_P = rng.byte();
    p.pid_0_I = rng.byte();
    p.pid_0_D = rng.byte();
    p.pid_0_F = rng.u16();
    p.pid_1_P = rng.byte();
    p.pid_1_I = rng.byte();
    p.pid_1_D = rng.byte();
    p.pid_1_F = rng.u16();
    p.pid_2_P = rng.byte();
    p.pid_2_I = rng.byte();
    p.pid_2_D = rng.byte();
    p.pid_2_F = rng.u16();
    p.d_max = [rng.byte(), rng.byte(), rng.byte()];
    p
}

fn random_gyro(rng: &mut Rng, base: GyroConfig) -> GyroConfig {
    let mut g = base;
    g.simplified_gyro_filter = rng.below(2) as u8;
    g.simplified_gyro_filter_multiplier = slider(rng);
    g.gyro_lpf1_dyn_min_hz = biased_hz(rng);
    g.gyro_lpf1_dyn_max_hz = biased_hz(rng);
    g.gyro_lpf1_static_hz = biased_hz(rng);
    g.gyro_lpf2_static_hz = biased_hz(rng);
    g
}

fn assert_pid_matches(rust: &PidProfiles, c: &PidProfiles, ctx: &str) {
    assert_eq!(rust.pid_0_P, c.pid_0_P, "pid_0_P {ctx}");
    assert_eq!(rust.pid_0_I, c.pid_0_I, "pid_0_I {ctx}");
    assert_eq!(rust.pid_0_D, c.pid_0_D, "pid_0_D {ctx}");
    assert_eq!(rust.pid_0_F, c.pid_0_F, "pid_0_F {ctx}");
    assert_eq!(rust.pid_1_P, c.pid_1_P, "pid_1_P {ctx}");
    assert_eq!(rust.pid_1_I, c.pid_1_I, "pid_1_I {ctx}");
    assert_eq!(rust.pid_1_D, c.pid_1_D, "pid_1_D {ctx}");
    assert_eq!(rust.pid_1_F, c.pid_1_F, "pid_1_F {ctx}");
    assert_eq!(rust.pid_2_P, c.pid_2_P, "pid_2_P {ctx}");
    assert_eq!(rust.pid_2_I, c.pid_2_I, "pid_2_I {ctx}");
    assert_eq!(rust.pid_2_D, c.pid_2_D, "pid_2_D {ctx}");
    assert_eq!(rust.pid_2_F, c.pid_2_F, "pid_2_F {ctx}");
    assert_eq!(rust.d_max, c.d_max, "d_max {ctx}");
    assert_eq!(
        rust.dterm_lpf1_static_hz, c.dterm_lpf1_static_hz,
        "dterm_lpf1_static_hz {ctx}"
    );
    assert_eq!(
        rust.dterm_lpf2_static_hz, c.dterm_lpf2_static_hz,
        "dterm_lpf2_static_hz {ctx}"
    );
    assert_eq!(
        rust.dterm_lpf1_dyn_min_hz, c.dterm_lpf1_dyn_min_hz,
        "dterm_lpf1_dyn_min_hz {ctx}"
    );
    assert_eq!(
        rust.dterm_lpf1_dyn_max_hz, c.dterm_lpf1_dyn_max_hz,
        "dterm_lpf1_dyn_max_hz {ctx}"
    );
}

fn assert_gyro_matches(rust: &GyroConfig, c: &GyroConfig, ctx: &str) {
    assert_eq!(
        rust.gyro_lpf1_static_hz, c.gyro_lpf1_static_hz,
        "gyro_lpf1_static_hz {ctx}"
    );
    assert_eq!(
        rust.gyro_lpf2_static_hz, c.gyro_lpf2_static_hz,
        "gyro_lpf2_static_hz {ctx}"
    );
    assert_eq!(
        rust.gyro_lpf1_dyn_min_hz, c.gyro_lpf1_dyn_min_hz,
        "gyro_lpf1_dyn_min_hz {ctx}"
    );
    assert_eq!(
        rust.gyro_lpf1_dyn_max_hz, c.gyro_lpf1_dyn_max_hz,
        "gyro_lpf1_dyn_max_hz {ctx}"
    );
}

fn c_apply(fc: &Fc, profile: &mut PidProfiles, gyro: &mut GyroConfig) {
    // SAFETY: Signatur wie in `simplified_tuning.h`; die Strukturen
    // haben denselben Aufbau (`gen_pg`).
    unsafe {
        fc.func::<extern "C" fn(*mut PidProfiles, *mut GyroConfig)>("applySimplifiedTuning")(
            profile as *mut PidProfiles,
            gyro as *mut GyroConfig,
        )
    }
}

fn c_apply_pids(fc: &Fc, profile: &mut PidProfiles) {
    // SAFETY: wie bei `c_apply`.
    unsafe {
        fc.func::<extern "C" fn(*mut PidProfiles)>("applySimplifiedTuningPids")(
            profile as *mut PidProfiles,
        )
    }
}

fn c_apply_dterm(fc: &Fc, profile: &mut PidProfiles) {
    // SAFETY: wie bei `c_apply`.
    unsafe {
        fc.func::<extern "C" fn(*mut PidProfiles)>("applySimplifiedTuningDtermFilters")(
            profile as *mut PidProfiles,
        )
    }
}

fn c_apply_gyro(fc: &Fc, gyro: &mut GyroConfig) {
    // SAFETY: wie bei `c_apply`.
    unsafe {
        fc.func::<extern "C" fn(*mut GyroConfig)>("applySimplifiedTuningGyroFilters")(
            gyro as *mut GyroConfig,
        )
    }
}

fn c_disable(fc: &Fc, profile: &mut PidProfiles, gyro: &mut GyroConfig) {
    // SAFETY: wie bei `c_apply`.
    unsafe {
        fc.func::<extern "C" fn(*mut PidProfiles, *mut GyroConfig)>("disableSimplifiedTuning")(
            profile as *mut PidProfiles,
            gyro as *mut GyroConfig,
        )
    }
}

#[test]
fn simplified_matches_c_on_2000_random_settings() {
    let base_cfg = Config::with_board(&JHEF405PRO);
    let base_pid = *base_cfg.get_at::<PidProfiles>(0);
    let base_gyro = *base_cfg.get::<GyroConfig>();
    let fc = Fc::new();
    let mut rng = Rng::new(1);

    for iter in 0..2000 {
        let ctx = format!("[{iter}]");
        let input_pid = random_pid_profile(&mut rng, base_pid);
        let input_gyro = random_gyro(&mut rng, base_gyro);

        // Gesamte Anwendung.
        let mut rust_pid = input_pid;
        let mut rust_gyro = input_gyro;
        let mut c_pid = input_pid;
        let mut c_gyro = input_gyro;
        c_apply(&fc, &mut c_pid, &mut c_gyro);
        apply(&mut rust_pid, &mut rust_gyro);
        assert_pid_matches(&rust_pid, &c_pid, &ctx);
        assert_gyro_matches(&rust_gyro, &c_gyro, &ctx);

        // Einzelne Teilfunktionen.
        let mut rust_pid = input_pid;
        let mut c_pid = input_pid;
        c_apply_pids(&fc, &mut c_pid);
        apply_pids(&mut rust_pid);
        assert_pid_matches(&rust_pid, &c_pid, &ctx);

        let mut rust_pid = input_pid;
        let mut c_pid = input_pid;
        c_apply_dterm(&fc, &mut c_pid);
        apply_dterm(&mut rust_pid);
        assert_pid_matches(&rust_pid, &c_pid, &ctx);

        let mut rust_gyro = input_gyro;
        let mut c_gyro = input_gyro;
        c_apply_gyro(&fc, &mut c_gyro);
        apply_gyro(&mut rust_gyro);
        assert_gyro_matches(&rust_gyro, &c_gyro, &ctx);

        // Ausschalten.
        let mut rust_pid = input_pid;
        let mut rust_gyro = input_gyro;
        let mut c_pid = input_pid;
        let mut c_gyro = input_gyro;
        c_disable(&fc, &mut c_pid, &mut c_gyro);
        disable(&mut rust_pid, &mut rust_gyro);
        assert_eq!(
            rust_pid.simplified_pids_mode, c_pid.simplified_pids_mode,
            "disable simplified_pids_mode {ctx}"
        );
        assert_eq!(
            rust_pid.simplified_dterm_filter, c_pid.simplified_dterm_filter,
            "disable simplified_dterm_filter {ctx}"
        );
        assert_eq!(
            rust_gyro.simplified_gyro_filter, c_gyro.simplified_gyro_filter,
            "disable simplified_gyro_filter {ctx}"
        );
        assert_pid_matches(&rust_pid, &c_pid, &ctx);
        assert_gyro_matches(&rust_gyro, &c_gyro, &ctx);
    }
}

#[test]
fn apply_all_matches_c_apply_per_profile() {
    let fc = Fc::new();
    let mut rng = Rng::new(2);

    for iter in 0..100 {
        let ctx = format!("[{iter}]");
        let base_cfg = Config::with_board(&JHEF405PRO);
        let base_pid = *base_cfg.get_at::<PidProfiles>(0);
        let base_gyro = *base_cfg.get::<GyroConfig>();
        let mut cfg = base_cfg;
        for i in 0..cfg.count::<PidProfiles>() {
            *cfg.get_at_mut::<PidProfiles>(i) = random_pid_profile(&mut rng, base_pid);
        }
        *cfg.get_mut::<GyroConfig>() = random_gyro(&mut rng, base_gyro);

        let inputs: Vec<PidProfiles> = (0..cfg.count::<PidProfiles>())
            .map(|i| *cfg.get_at::<PidProfiles>(i))
            .collect();
        let input_gyro = *cfg.get::<GyroConfig>();
        let mut expected = inputs.clone();
        let mut expected_gyro = input_gyro;
        for profile in expected.iter_mut() {
            c_apply(&fc, profile, &mut expected_gyro);
        }

        apply_all(&mut cfg);
        for (i, want) in expected.iter().enumerate() {
            assert_pid_matches(cfg.get_at::<PidProfiles>(i), want, &ctx);
        }
        assert_gyro_matches(cfg.get::<GyroConfig>(), &expected_gyro, &ctx);
    }
}

#[test]
fn apply_pids_defaults_with_all_sliders_100() {
    let cfg = Config::with_board(&JHEF405PRO);
    let mut p = *cfg.get_at::<PidProfiles>(0);
    p.pid_2_P = 111;
    p.pid_2_I = 222;
    p.pid_2_D = 33;
    p.pid_2_F = 999;
    p.d_max = [111, 222, 33];
    p.simplified_pids_mode = 1;
    p.simplified_master_multiplier = 100;
    p.simplified_roll_pitch_ratio = 100;
    p.simplified_i_gain = 100;
    p.simplified_d_gain = 100;
    p.simplified_pi_gain = 100;
    p.simplified_d_max_gain = 100;
    p.simplified_feedforward_gain = 100;
    p.simplified_pitch_pi_gain = 100;
    apply_pids(&mut p);
    assert_eq!(
        (p.pid_0_P, p.pid_0_I, p.pid_0_D, p.pid_0_F),
        (45, 80, 30, 120)
    );
    assert_eq!(
        (p.pid_1_P, p.pid_1_I, p.pid_1_D, p.pid_1_F),
        (47, 84, 34, 125)
    );
    // Modus 1: Yaw bleibt unveraendert.
    assert_eq!(
        (p.pid_2_P, p.pid_2_I, p.pid_2_D, p.pid_2_F),
        (111, 222, 33, 999)
    );
    assert_eq!(p.d_max, [40, 46, 33]);
}

#[test]
fn apply_pids_mode_above_2_is_treated_as_2() {
    let cfg = Config::with_board(&JHEF405PRO);
    let mut mode2 = *cfg.get_at::<PidProfiles>(0);
    let mut mode3 = mode2;
    mode2.simplified_pids_mode = 2;
    mode3.simplified_pids_mode = 255;
    mode2.simplified_master_multiplier = 130;
    mode3.simplified_master_multiplier = 130;
    mode2.simplified_pi_gain = 120;
    mode3.simplified_pi_gain = 120;
    mode2.simplified_pitch_pi_gain = 90;
    mode3.simplified_pitch_pi_gain = 90;
    apply_pids(&mut mode2);
    apply_pids(&mut mode3);
    assert_pid_matches(&mode3, &mode2, "mode 255 wie mode 2");
}

#[test]
fn apply_pids_off_changes_nothing() {
    let cfg = Config::with_board(&JHEF405PRO);
    let mut p = *cfg.get_at::<PidProfiles>(0);
    p.simplified_pids_mode = 0;
    p.simplified_master_multiplier = 255;
    let before = p;
    apply_pids(&mut p);
    assert_pid_matches(&p, &before, "mode 0");
}

#[test]
fn filters_with_zero_guard_stay_unchanged() {
    let cfg = Config::with_board(&JHEF405PRO);
    let mut p = *cfg.get_at::<PidProfiles>(0);
    p.simplified_dterm_filter = 1;
    p.simplified_dterm_filter_multiplier = 100;
    p.dterm_lpf1_dyn_min_hz = 0;
    p.dterm_lpf1_dyn_max_hz = 999;
    p.dterm_lpf1_static_hz = 0;
    p.dterm_lpf2_static_hz = 0;
    apply_dterm(&mut p);
    assert_eq!(p.dterm_lpf1_dyn_min_hz, 0);
    assert_eq!(p.dterm_lpf1_dyn_max_hz, 999);
    assert_eq!(p.dterm_lpf1_static_hz, 0);
    assert_eq!(p.dterm_lpf2_static_hz, 0);

    let mut g = *cfg.get::<GyroConfig>();
    g.simplified_gyro_filter = 1;
    g.simplified_gyro_filter_multiplier = 100;
    g.gyro_lpf1_dyn_min_hz = 0;
    g.gyro_lpf1_dyn_max_hz = 999;
    g.gyro_lpf1_static_hz = 0;
    g.gyro_lpf2_static_hz = 0;
    apply_gyro(&mut g);
    assert_eq!(g.gyro_lpf1_dyn_min_hz, 0);
    assert_eq!(g.gyro_lpf1_dyn_max_hz, 999);
    assert_eq!(g.gyro_lpf1_static_hz, 0);
    assert_eq!(g.gyro_lpf2_static_hz, 0);
}

#[test]
fn filters_with_guard_use_defaults_and_multiplier() {
    let cfg = Config::with_board(&JHEF405PRO);
    let mut p = *cfg.get_at::<PidProfiles>(0);
    p.simplified_dterm_filter = 1;
    p.simplified_dterm_filter_multiplier = 200;
    p.dterm_lpf1_dyn_min_hz = 1;
    p.dterm_lpf1_static_hz = 1;
    p.dterm_lpf2_static_hz = 1;
    apply_dterm(&mut p);
    assert_eq!(p.dterm_lpf1_dyn_min_hz, 150); // 75 * 200 / 100
    assert_eq!(p.dterm_lpf1_dyn_max_hz, 300); // 150 * 200 / 100
    assert_eq!(p.dterm_lpf1_static_hz, 150);
    assert_eq!(p.dterm_lpf2_static_hz, 300);

    let mut g = *cfg.get::<GyroConfig>();
    g.simplified_gyro_filter = 1;
    g.simplified_gyro_filter_multiplier = 200;
    g.gyro_lpf1_dyn_min_hz = 1;
    g.gyro_lpf1_static_hz = 1;
    g.gyro_lpf2_static_hz = 1;
    apply_gyro(&mut g);
    assert_eq!(g.gyro_lpf1_dyn_min_hz, 500); // 250 * 200 / 100
    assert_eq!(g.gyro_lpf1_dyn_max_hz, 1000); // 500 * 200 / 100
    assert_eq!(g.gyro_lpf1_static_hz, 500);
    assert_eq!(g.gyro_lpf2_static_hz, 1000);
}

#[test]
fn disable_turns_all_sliders_off() {
    let cfg = Config::with_board(&JHEF405PRO);
    let mut p = *cfg.get_at::<PidProfiles>(0);
    let mut g = *cfg.get::<GyroConfig>();
    p.simplified_pids_mode = 2;
    p.simplified_dterm_filter = 1;
    g.simplified_gyro_filter = 1;
    disable(&mut p, &mut g);
    assert_eq!(p.simplified_pids_mode, 0);
    assert_eq!(p.simplified_dterm_filter, 0);
    assert_eq!(g.simplified_gyro_filter, 0);
}
