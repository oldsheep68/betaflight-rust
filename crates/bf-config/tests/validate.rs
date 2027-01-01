// SPDX-License-Identifier: GPL-3.0-or-later
//! `validate_*` gegen C: 300 zufaellige Konfigurationen, neue `Fc` je
//! Konfiguration, `fc.boot(&cfg)` und Vergleich der behandelten Felder
//! ueber `fc.pg(...)`. Dazu Idempotenz auf zufaellig gefuellten Gruppen.

use std::mem::offset_of;

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::{
    BatteryConfig, BatteryProfiles, ControlRateProfiles, MixerConfig, PidProfiles, PG_META,
};
use bf_config::pg::Config;
use bf_config::validate::{
    validate_battery_profiles, validate_mixer, validate_pid_profiles, validate_rates,
};
use bf_oracle_fc::{flight::test_config, Fc};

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

    fn bytes(&mut self, buf: &mut [u8]) {
        let mut word = 0u32;
        let mut remaining = 0u32;
        for byte in buf.iter_mut() {
            if remaining == 0 {
                word = self.next();
                remaining = 4;
            }
            *byte = (word & 0xFF) as u8;
            word >>= 8;
            remaining -= 1;
        }
    }
}

/// Filterwerte an den Grenzen von `LPF_MAX_HZ` (1000) bevorzugen.
fn biased_u16(rng: &mut Rng) -> u16 {
    match rng.below(8) {
        0 => 0,
        1 => 1,
        2 => 999,
        3 => 1000,
        4 => 1001,
        5 => u16::MAX,
        _ => rng.u16(),
    }
}

/// Zellen-Spannungen an den Standardwerten und daneben bevorzugen.
fn cell_voltage(rng: &mut Rng) -> u16 {
    match rng.below(9) {
        0 => 330,
        1 => 430,
        2 => 350,
        3 => 410,
        4 => 329,
        5 => 431,
        6 => 0,
        7 => rng.u16(),
        _ => 300 + rng.below(200) as u16,
    }
}

// Mischer-Modi 0..=27 ohne 16 (`HELI_90_DEG`) und 19 (`PPM_TO_SERVO`):
// deren C-Verhalten haengt an den ausgelassenen `servoMixers`, und Modi
// ueber 27 sind beschadigte Daten.
const MIXER_MODES: [u8; 26] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 17, 18, 20, 21, 22, 23, 24, 25, 26, 27,
];

fn random_config(rng: &mut Rng) -> Config {
    let mut cfg = test_config();
    cfg.get_mut::<MixerConfig>().mixerMode = MIXER_MODES[rng.below(26) as usize];
    cfg.get_mut::<BatteryConfig>().voltageMeterSource = rng.below(4) as u8;

    for i in 0..cfg.count::<PidProfiles>() {
        let profile = cfg.get_at_mut::<PidProfiles>(i);
        profile.dterm_lpf1_static_hz = biased_u16(rng);
        profile.dterm_lpf2_static_hz = biased_u16(rng);
        profile.dterm_notch_hz = biased_u16(rng);
        profile.dterm_notch_cutoff = biased_u16(rng);
        profile.dterm_lpf1_dyn_min_hz = biased_u16(rng);
        profile.dterm_lpf1_dyn_max_hz = biased_u16(rng);
        profile.pid_0_D = rng.byte();
        profile.pid_1_D = rng.byte();
        profile.pid_2_D = rng.byte();
        profile.d_max = [rng.byte(), rng.byte(), rng.byte()];
        profile.motor_output_limit = rng.byte();
        profile.auto_profile_cell_count = rng.next() as i8;
        profile.vbat_sag_compensation = rng.byte();
    }

    for i in 0..cfg.count::<ControlRateProfiles>() {
        let profile = cfg.get_at_mut::<ControlRateProfiles>(i);
        profile.rates_type = rng.below(5) as u8;
        profile.rcRates = [rng.byte(), rng.byte(), rng.byte()];
        profile.rates = [rng.byte(), rng.byte(), rng.byte()];
        profile.rcExpo = [rng.byte(), rng.byte(), rng.byte()];
    }

    for i in 0..cfg.count::<BatteryProfiles>() {
        let profile = cfg.get_at_mut::<BatteryProfiles>(i);
        profile.vbatmaxcellvoltage = cell_voltage(rng);
        profile.vbatmincellvoltage = cell_voltage(rng);
        profile.vbatwarningcellvoltage = cell_voltage(rng);
        profile.vbatfullcellvoltage = cell_voltage(rng);
        profile.forceBatteryCellCount = rng.byte();
        profile.consumptionWarningPercentage = rng.byte();
    }
    cfg
}

/// Kopiert die Bytes aller Gruppen von `src` in eine neue Konfiguration.
fn copy_config(src: &Config) -> Config {
    let mut dst = test_config();
    for idx in 0..PG_META.len() {
        dst.bytes_mut(idx).copy_from_slice(src.bytes(idx));
    }
    dst
}

fn read_u8(bytes: &[u8], offset: usize) -> u8 {
    *bytes.get(offset).expect("Offset ausserhalb der Gruppe")
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    let pair = bytes
        .get(offset..offset + 2)
        .expect("Offset ausserhalb der Gruppe");
    u16::from_le_bytes([pair[0], pair[1]])
}

fn read_u8_array(bytes: &[u8], offset: usize) -> [u8; 3] {
    [
        read_u8(bytes, offset),
        read_u8(bytes, offset + 1),
        read_u8(bytes, offset + 2),
    ]
}

fn assert_mixer_matches(rust: &Config, c: &[u8]) {
    assert_eq!(
        rust.get::<MixerConfig>().mixerMode,
        read_u8(c, offset_of!(MixerConfig, mixerMode)),
        "mixerMode"
    );
}

fn assert_pid_matches(rust: &Config, c: &[u8]) {
    let elem = core::mem::size_of::<PidProfiles>();
    for i in 0..rust.count::<PidProfiles>() {
        let base = i * elem;
        let profile = rust.get_at::<PidProfiles>(i);
        assert_eq!(
            profile.dterm_lpf1_static_hz,
            read_u16(c, base + offset_of!(PidProfiles, dterm_lpf1_static_hz)),
            "dterm_lpf1_static_hz[{i}]"
        );
        assert_eq!(
            profile.dterm_lpf2_static_hz,
            read_u16(c, base + offset_of!(PidProfiles, dterm_lpf2_static_hz)),
            "dterm_lpf2_static_hz[{i}]"
        );
        assert_eq!(
            profile.dterm_notch_hz,
            read_u16(c, base + offset_of!(PidProfiles, dterm_notch_hz)),
            "dterm_notch_hz[{i}]"
        );
        assert_eq!(
            profile.dterm_notch_cutoff,
            read_u16(c, base + offset_of!(PidProfiles, dterm_notch_cutoff)),
            "dterm_notch_cutoff[{i}]"
        );
        assert_eq!(
            profile.dterm_lpf1_dyn_min_hz,
            read_u16(c, base + offset_of!(PidProfiles, dterm_lpf1_dyn_min_hz)),
            "dterm_lpf1_dyn_min_hz[{i}]"
        );
        assert_eq!(
            profile.dterm_lpf1_dyn_max_hz,
            read_u16(c, base + offset_of!(PidProfiles, dterm_lpf1_dyn_max_hz)),
            "dterm_lpf1_dyn_max_hz[{i}]"
        );
        assert_eq!(
            profile.motor_output_limit,
            read_u8(c, base + offset_of!(PidProfiles, motor_output_limit)),
            "motor_output_limit[{i}]"
        );
        assert_eq!(
            profile.auto_profile_cell_count,
            read_u8(c, base + offset_of!(PidProfiles, auto_profile_cell_count)) as i8,
            "auto_profile_cell_count[{i}]"
        );
        assert_eq!(
            profile.d_max,
            read_u8_array(c, base + offset_of!(PidProfiles, d_max)),
            "d_max[{i}]"
        );
        assert_eq!(
            profile.vbat_sag_compensation,
            read_u8(c, base + offset_of!(PidProfiles, vbat_sag_compensation)),
            "vbat_sag_compensation[{i}]"
        );
    }
}

fn assert_rates_matches(rust: &Config, c: &[u8]) -> usize {
    let elem = core::mem::size_of::<ControlRateProfiles>();
    let mut rc_zero_cases = 0;
    for i in 0..rust.count::<ControlRateProfiles>() {
        let base = i * elem;
        let profile = rust.get_at::<ControlRateProfiles>(i);
        assert_eq!(
            profile.rates_type,
            read_u8(c, base + offset_of!(ControlRateProfiles, rates_type)),
            "rates_type[{i}]"
        );
        // C-FIX(F-017): C laesst `rcRates` 0, Rust setzt 1.
        for axis in 0..3 {
            let rust_value = profile.rcRates.get(axis).copied().unwrap_or(0);
            let c_value = read_u8(c, base + offset_of!(ControlRateProfiles, rcRates) + axis);
            if rust_value == 1 && c_value == 0 {
                rc_zero_cases += 1;
            } else {
                assert_eq!(rust_value, c_value, "rcRates[{i}][{axis}]");
            }
        }
        assert_eq!(
            profile.rates,
            read_u8_array(c, base + offset_of!(ControlRateProfiles, rates)),
            "rates[{i}]"
        );
        assert_eq!(
            profile.rcExpo,
            read_u8_array(c, base + offset_of!(ControlRateProfiles, rcExpo)),
            "rcExpo[{i}]"
        );
    }
    rc_zero_cases
}

fn assert_battery_matches(rust: &Config, c: &[u8]) {
    let elem = core::mem::size_of::<BatteryProfiles>();
    for i in 0..rust.count::<BatteryProfiles>() {
        let base = i * elem;
        let profile = rust.get_at::<BatteryProfiles>(i);
        assert_eq!(
            profile.vbatmaxcellvoltage,
            read_u16(c, base + offset_of!(BatteryProfiles, vbatmaxcellvoltage)),
            "vbatmaxcellvoltage[{i}]"
        );
        assert_eq!(
            profile.vbatmincellvoltage,
            read_u16(c, base + offset_of!(BatteryProfiles, vbatmincellvoltage)),
            "vbatmincellvoltage[{i}]"
        );
        assert_eq!(
            profile.vbatwarningcellvoltage,
            read_u16(
                c,
                base + offset_of!(BatteryProfiles, vbatwarningcellvoltage)
            ),
            "vbatwarningcellvoltage[{i}]"
        );
        assert_eq!(
            profile.vbatfullcellvoltage,
            read_u16(c, base + offset_of!(BatteryProfiles, vbatfullcellvoltage)),
            "vbatfullcellvoltage[{i}]"
        );
        assert_eq!(
            profile.forceBatteryCellCount,
            read_u8(c, base + offset_of!(BatteryProfiles, forceBatteryCellCount)),
            "forceBatteryCellCount[{i}]"
        );
        assert_eq!(
            profile.consumptionWarningPercentage,
            read_u8(
                c,
                base + offset_of!(BatteryProfiles, consumptionWarningPercentage)
            ),
            "consumptionWarningPercentage[{i}]"
        );
    }
}

fn validate_all(cfg: &mut Config) {
    validate_mixer(cfg);
    validate_pid_profiles(cfg);
    validate_rates(cfg);
    validate_battery_profiles(cfg);
}

#[test]
fn validate_matches_c_on_300_random_configs() {
    let mut rng = Rng::new(1);
    let mut mixer_changed = 0;
    let mut pid_filter_reset = 0;
    let mut rates_changed = 0;
    let mut battery_reset = 0;
    let mut rc_zero_cases = 0;

    for _ in 0..300 {
        let input = random_config(&mut rng);
        let mut rust = copy_config(&input);
        validate_all(&mut rust);

        if input.get::<MixerConfig>().mixerMode == 21 && rust.get::<MixerConfig>().mixerMode == 23 {
            mixer_changed += 1;
        }
        for i in 0..input.count::<PidProfiles>() {
            let before = input.get_at::<PidProfiles>(i);
            let after = rust.get_at::<PidProfiles>(i);
            if before.dterm_lpf1_static_hz > 1000 && after.dterm_lpf1_static_hz == 1000 {
                pid_filter_reset += 1;
            }
        }
        for i in 0..input.count::<ControlRateProfiles>() {
            let before = input.get_at::<ControlRateProfiles>(i);
            let after = rust.get_at::<ControlRateProfiles>(i);
            if before.rcRates != after.rcRates
                || before.rates != after.rates
                || before.rcExpo != after.rcExpo
            {
                rates_changed += 1;
            }
        }
        for i in 0..input.count::<BatteryProfiles>() {
            let before = input.get_at::<BatteryProfiles>(i);
            let after = rust.get_at::<BatteryProfiles>(i);
            let invalid = before.vbatmincellvoltage >= before.vbatmaxcellvoltage
                || before.vbatwarningcellvoltage < before.vbatmincellvoltage
                || before.vbatwarningcellvoltage > before.vbatmaxcellvoltage
                || before.vbatfullcellvoltage < before.vbatwarningcellvoltage
                || before.vbatfullcellvoltage > before.vbatmaxcellvoltage;
            if invalid
                && after.vbatmincellvoltage == 330
                && after.vbatmaxcellvoltage == 430
                && after.vbatwarningcellvoltage == 350
                && after.vbatfullcellvoltage == 410
            {
                battery_reset += 1;
            }
        }

        let fc = Fc::new();
        fc.set_defaults(&Config::with_board(&JHEF405PRO));
        fc.boot(&input);
        let mixer = fc.pg(20).expect("MixerConfig fehlt in C");
        let pid = fc.pg(14).expect("PidProfiles fehlt in C");
        let rates = fc.pg(12).expect("ControlRateProfiles fehlt in C");
        let battery = fc.pg(561).expect("BatteryProfiles fehlt in C");

        assert_mixer_matches(&rust, &mixer);
        assert_pid_matches(&rust, &pid);
        rc_zero_cases += assert_rates_matches(&rust, &rates);
        assert_battery_matches(&rust, &battery);
    }

    assert!(mixer_changed > 0, "Mischer 21 -> CUSTOM nicht getroffen");
    assert!(pid_filter_reset > 0, "Filter-Reset nicht getroffen");
    assert!(rates_changed > 0, "Raten-Clamp nicht getroffen");
    assert!(battery_reset > 0, "Akku-Reset nicht getroffen");
    assert!(rc_zero_cases > 0, "rcRates 0 -> 1 (F-017) nicht getroffen");
}

#[test]
fn validate_is_idempotent_on_random_bytes() {
    let mut rng = Rng::new(2);
    for _ in 0..2000 {
        let mut cfg = Config::with_board(&JHEF405PRO);
        for idx in 0..PG_META.len() {
            rng.bytes(cfg.bytes_mut(idx));
        }
        validate_all(&mut cfg);
        let snapshot: Vec<Vec<u8>> = (0..PG_META.len())
            .map(|idx| cfg.bytes(idx).to_vec())
            .collect();
        validate_all(&mut cfg);
        for (idx, before) in snapshot.iter().enumerate() {
            assert_eq!(cfg.bytes(idx), *before, "zweiter Lauf aendert Gruppe {idx}");
        }
    }
}

#[test]
fn validate_mixer_corrupt_index_and_custom_modes() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    cfg.get_mut::<MixerConfig>().mixerMode = 255;
    validate_mixer(&mut cfg);
    assert_eq!(cfg.get::<MixerConfig>().mixerMode, 3, "Index > 27 -> QUADX");

    for mode in [21, 24, 25] {
        cfg.get_mut::<MixerConfig>().mixerMode = mode;
        validate_mixer(&mut cfg);
        let expected = if mode == 21 { 23 } else { mode };
        assert_eq!(cfg.get::<MixerConfig>().mixerMode, expected, "Modus {mode}");
    }

    // Servo-Modi 16 und 19: der `servoMixers`-Teil ist ausgelassen,
    // daher bleibt der Modus unveraendert.
    for mode in [16, 19] {
        cfg.get_mut::<MixerConfig>().mixerMode = mode;
        validate_mixer(&mut cfg);
        assert_eq!(
            cfg.get::<MixerConfig>().mixerMode,
            mode,
            "Servo-Modus {mode}"
        );
    }
}

#[test]
fn validate_rates_type_out_of_range_and_rc_rate_zero() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    let profile = cfg.get_mut::<ControlRateProfiles>();
    profile.rates_type = 5;
    profile.rcRates = [255, 0, 42];
    profile.rates = [255, 0, 42];
    profile.rcExpo = [255, 0, 42];
    validate_rates(&mut cfg);
    let profile = cfg.get::<ControlRateProfiles>();
    assert_eq!(profile.rates_type, 3, "rates_type > 4 -> ACTUAL");
    // ACTUAL-Limits (200, 200, 100), rcRates-Mindestwert 1 (C-FIX(F-017)).
    assert_eq!(profile.rcRates, [200, 1, 42]);
    assert_eq!(profile.rates, [200, 0, 42]);
    assert_eq!(profile.rcExpo, [100, 0, 42]);
}

#[test]
fn validate_pid_and_battery_boundaries() {
    let mut cfg = Config::with_board(&JHEF405PRO);
    let profile = cfg.get_mut::<PidProfiles>();
    profile.dterm_lpf1_static_hz = 1001;
    profile.dterm_notch_hz = 1001;
    profile.dterm_notch_cutoff = 1001;
    profile.dterm_lpf1_dyn_min_hz = 10;
    profile.dterm_lpf1_dyn_max_hz = 5;
    profile.motor_output_limit = 0;
    profile.auto_profile_cell_count = -2;
    profile.pid_0_D = 5;
    profile.d_max = [4, 0, 0];
    profile.vbat_sag_compensation = 7;
    cfg.get_mut::<BatteryConfig>().voltageMeterSource = 0;
    validate_pid_profiles(&mut cfg);
    let profile = cfg.get::<PidProfiles>();
    assert_eq!(profile.dterm_lpf1_static_hz, 1000);
    assert_eq!(profile.dterm_notch_hz, 1000);
    assert_eq!(profile.dterm_notch_cutoff, 0);
    assert_eq!(profile.dterm_lpf1_dyn_min_hz, 0);
    assert_eq!(profile.motor_output_limit, 100);
    assert_eq!(profile.auto_profile_cell_count, 0);
    assert_eq!(profile.d_max[0], 0);
    assert_eq!(profile.vbat_sag_compensation, 0);

    let profile = cfg.get_mut::<BatteryProfiles>();
    profile.vbatmaxcellvoltage = 430;
    profile.vbatmincellvoltage = 430;
    profile.vbatwarningcellvoltage = 350;
    profile.vbatfullcellvoltage = 410;
    profile.forceBatteryCellCount = 25;
    profile.consumptionWarningPercentage = 101;
    validate_battery_profiles(&mut cfg);
    let profile = cfg.get::<BatteryProfiles>();
    assert_eq!(profile.vbatmincellvoltage, 330);
    assert_eq!(profile.vbatmaxcellvoltage, 430);
    assert_eq!(profile.vbatwarningcellvoltage, 350);
    assert_eq!(profile.vbatfullcellvoltage, 410);
    assert_eq!(profile.forceBatteryCellCount, 0);
    assert_eq!(profile.consumptionWarningPercentage, 10);
}
