// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/mixer_init.c
//! Vergleich von `mixerInit` / `mixerInitProfile` / `mixerLoadMix`
//! mit dem C-Original: alle 28 Mischer, Profilvarianten und CLI-`mixer load`.

use bf_config::gen_pg::{
    BatteryProfiles, CustomMotorMixer, Flight3DConfig, MixerConfig, MotorConfig, PidProfiles,
};
use bf_config::pg::{find, Config};
use bf_flight::mixer_init::{load_mix, MixerRuntime, MixerSetup};
use bf_flight::shared::feature;
use bf_oracle_fc::{flight::test_config, Fc};

const PG_PID_PROFILES: u16 = 14; // C: `pidProfiles`
const PG_CUSTOM_MOTOR_MIXER: u16 = 4; // C: `customMotorMixer`
const PG_MIXER_CONFIG: u16 = 20; // C: `mixerConfig`
const PG_BATTERY_PROFILES: u16 = 561; // C: `batteryProfiles`

fn push_pg(fc: &Fc, cfg: &Config, pgn: u16) {
    let idx = find(pgn).expect("PGN fehlt");
    assert!(
        fc.set_pg(pgn, cfg.bytes(idx)),
        "set_pg({pgn}) fehlgeschlagen"
    );
}

/// Basis-Konfiguration: QUADX, DSHOT600 mit Telemetrie, Dyn-Idle und
/// EZ-Landing-Werte, damit alle Profilformeln greifbar sind.
fn baseline_config() -> Config {
    let mut cfg = test_config();
    let m = cfg.get_mut::<MotorConfig>();
    m.dev_motorProtocol = 6; // MOTOR_PROTOCOL_DSHOT600
    m.dev_useDshotTelemetry = 1;
    m.motorIdle = 10;
    m.maxthrottle = 2000;
    m.mincommand = 1000;
    m.kv = 2800;

    let mc = cfg.get_mut::<MixerConfig>();
    mc.mixerMode = 3; // MIXER_QUADX
    mc.rpm_limit = 0;
    mc.rpm_limit_p = 25;
    mc.rpm_limit_i = 10;
    mc.rpm_limit_d = 5;
    mc.rpm_limit_value = 3000;

    let p = cfg.get_mut::<PidProfiles>();
    p.motor_output_limit = 100;
    p.dyn_idle_min_rpm = 20;
    p.dyn_idle_p_gain = 10;
    p.dyn_idle_i_gain = 5;
    p.dyn_idle_d_gain = 3;
    p.dyn_idle_max_increase = 50;
    p.vbat_sag_compensation = 20;
    p.ez_landing_threshold = 10;
    p.ez_landing_limit = 20;
    p.ez_landing_speed = 30;

    let f3d = cfg.get_mut::<Flight3DConfig>();
    f3d.deadband3d_low = 1000;
    f3d.deadband3d_high = 2000;
    f3d.neutral3d = 1500;
    f3d.limit3d_low = 900;
    f3d.limit3d_high = 2100;

    let b = cfg.get_at_mut::<BatteryProfiles>(0);
    b.vbatwarningcellvoltage = 350; // 0,01 V, wie `battery.h`

    // Custom-Zeilen: drei Motoren, vierte Zeile terminiert (throttle == 0).
    let rows = [
        CustomMotorMixer {
            throttle: 1.0,
            roll: -1.0,
            pitch: 1.0,
            yaw: -1.0,
        },
        CustomMotorMixer {
            throttle: 1.0,
            roll: -1.0,
            pitch: -1.0,
            yaw: 1.0,
        },
        CustomMotorMixer {
            throttle: 1.0,
            roll: 1.0,
            pitch: 1.0,
            yaw: 1.0,
        },
        CustomMotorMixer {
            throttle: 0.0,
            roll: 0.0,
            pitch: 0.0,
            yaw: 0.0,
        },
    ];
    for (i, row) in rows.iter().enumerate() {
        *cfg.get_at_mut::<CustomMotorMixer>(i) = *row;
    }
    cfg
}

/// Warnspannung pro Zelle (0,01 V) wie im C nach `boot` / nach `push_pg` steht:
/// `boot` ersetzt ungültige Werte durch Standardwerte, daher nicht aus `cfg` lesen.
fn readback_vbat_warning(fc: &Fc) -> u16 {
    let bytes = fc
        .pg(PG_BATTERY_PROFILES)
        .expect("BatteryProfiles PG fehlt");
    u16::from_le_bytes([
        *bytes.get(4).expect("offset 4 fehlt"),
        *bytes.get(5).expect("offset 5 fehlt"),
    ])
}

/// Frischer `mixerRuntime` auf der C-Seite: nur `vbatFull` und
/// `vbatRangeToCompensate` bleiben bei Bedingungsausfall persistent
/// (`mixerInitProfile` setzt sie nur im Sag-Zweig); die frische Rust-Seite
/// startet bei 0, daher hier explizit zurücksetzen.
fn reset_c_vbat(fc: &Fc) {
    fc.set_field("mixerRuntime.vbatFull", 0.0);
    fc.set_field("mixerRuntime.vbatRangeToCompensate", 0.0);
}

/// Frische Tabellen auf der C-Seite: `mixerConfigureOutput` schreibt nur
/// die ersten `motorCount` Zeilen; der Rest bleibt vom vorherigen
/// `mixerInit` bestehen. Die frische Rust-Seite startet bei 0.
fn reset_c_mixer_arrays(fc: &Fc) {
    for i in 0..8 {
        for name in ["throttle", "roll", "pitch", "yaw"] {
            fc.set_field(&format!("mixerRuntime.currentMixer[{i}].{name}"), 0.0);
            fc.set_field(&format!("mixerRuntime.launchControlMixer[{i}].{name}"), 0.0);
        }
    }
}

fn setup<'a>(
    cfg: &'a Config,
    features: u32,
    battery_voltage: u16,
    vbat_warning: u16,
    pid_dt: f32,
) -> MixerSetup<'a> {
    MixerSetup {
        mixer: cfg.get::<MixerConfig>(),
        motor: cfg.get::<MotorConfig>(),
        flight3d: cfg.get::<Flight3DConfig>(),
        profile: cfg.get::<PidProfiles>(),
        custom: {
            let mut rows = [CustomMotorMixer {
                throttle: 0.0,
                roll: 0.0,
                pitch: 0.0,
                yaw: 0.0,
            }; 8];
            for (i, row) in rows.iter_mut().enumerate() {
                *row = *cfg.get_at::<CustomMotorMixer>(i);
            }
            Box::leak(Box::new(rows))
        },
        features,
        pid_dt,
        vbat_warning,
        battery_voltage,
    }
}

fn assert_f(actual: f32, c: f64, what: &str) {
    assert_eq!(
        actual.to_bits(),
        (c as f32).to_bits(),
        "{what}: {actual:?} != {c:?}"
    );
}

fn compare_runtime(fc: &Fc, rust: &MixerRuntime, what: &str) {
    assert_eq!(
        rust.motor_count,
        fc.field("mixerRuntime.motorCount") as usize,
        "{what}: motorCount"
    );
    assert_eq!(
        rust.feature3d_enabled,
        fc.field("mixerRuntime.feature3dEnabled") != 0.0,
        "{what}: feature3dEnabled"
    );
    assert_f(
        rust.ends.low,
        fc.field("mixerRuntime.motorOutputLow"),
        "{what}: motorOutputLow",
    );
    assert_f(
        rust.ends.high,
        fc.field("mixerRuntime.motorOutputHigh"),
        "{what}: motorOutputHigh",
    );
    assert_f(
        rust.ends.disarm,
        fc.field("mixerRuntime.disarmMotorOutput"),
        "{what}: disarmMotorOutput",
    );
    assert_f(
        rust.ends.deadband3d_high,
        fc.field("mixerRuntime.deadbandMotor3dHigh"),
        "{what}: deadbandMotor3dHigh",
    );
    assert_f(
        rust.ends.deadband3d_low,
        fc.field("mixerRuntime.deadbandMotor3dLow"),
        "{what}: deadbandMotor3dLow",
    );
    assert_f(
        rust.dyn_idle_max_increase,
        fc.field("mixerRuntime.dynIdleMaxIncrease"),
        "{what}: dynIdleMaxIncrease",
    );
    assert_f(
        rust.dyn_idle_start_increase,
        fc.field("mixerRuntime.dynIdleStartIncrease"),
        "{what}: dynIdleStartIncrease",
    );
    assert_f(
        rust.dyn_idle_min_rps,
        fc.field("mixerRuntime.dynIdleMinRps"),
        "{what}: dynIdleMinRps",
    );
    assert_f(
        rust.dyn_idle_p_gain,
        fc.field("mixerRuntime.dynIdlePGain"),
        "{what}: dynIdlePGain",
    );
    assert_f(
        rust.prev_min_rps,
        fc.field("mixerRuntime.prevMinRps"),
        "{what}: prevMinRps",
    );
    assert_f(
        rust.dyn_idle_i_gain,
        fc.field("mixerRuntime.dynIdleIGain"),
        "{what}: dynIdleIGain",
    );
    assert_f(
        rust.dyn_idle_d_gain,
        fc.field("mixerRuntime.dynIdleDGain"),
        "{what}: dynIdleDGain",
    );
    assert_f(
        rust.dyn_idle_i,
        fc.field("mixerRuntime.dynIdleI"),
        "{what}: dynIdleI",
    );
    assert_f(
        rust.min_rps_delay_k,
        fc.field("mixerRuntime.minRpsDelayK"),
        "{what}: minRpsDelayK",
    );
    assert_f(
        rust.vbat_sag_compensation_factor,
        fc.field("mixerRuntime.vbatSagCompensationFactor"),
        "{what}: vbatSagCompensationFactor",
    );
    assert_f(
        rust.vbat_full,
        fc.field("mixerRuntime.vbatFull"),
        "{what}: vbatFull",
    );
    assert_f(
        rust.vbat_range_to_compensate,
        fc.field("mixerRuntime.vbatRangeToCompensate"),
        "{what}: vbatRangeToCompensate",
    );
    assert_f(
        rust.rpm_limiter_rpm_limit,
        fc.field("mixerRuntime.rpmLimiterRpmLimit"),
        "{what}: rpmLimiterRpmLimit",
    );
    assert_f(
        rust.rpm_limiter_throttle_scale,
        fc.field("mixerRuntime.rpmLimiterThrottleScale"),
        "{what}: rpmLimiterThrottleScale",
    );
    assert_f(
        rust.rpm_limiter_initial_throttle_scale,
        fc.field("mixerRuntime.rpmLimiterInitialThrottleScale"),
        "{what}: rpmLimiterInitialThrottleScale",
    );
    assert_f(
        rust.rpm_limiter_p_gain,
        fc.field("mixerRuntime.rpmLimiterPGain"),
        "{what}: rpmLimiterPGain",
    );
    assert_f(
        rust.rpm_limiter_i_gain,
        fc.field("mixerRuntime.rpmLimiterIGain"),
        "{what}: rpmLimiterIGain",
    );
    assert_f(
        rust.rpm_limiter_d_gain,
        fc.field("mixerRuntime.rpmLimiterDGain"),
        "{what}: rpmLimiterDGain",
    );
    assert_f(
        rust.rpm_limiter_i,
        fc.field("mixerRuntime.rpmLimiterI"),
        "{what}: rpmLimiterI",
    );
    assert_f(
        rust.rpm_limiter_average_rpm_filter.k,
        fc.field("mixerRuntime.rpmLimiterAverageRpmFilter.k"),
        "{what}: rpmLimiterAverageRpmFilter.k",
    );
    assert_f(
        rust.rpm_limiter_throttle_scale_offset_filter.k,
        fc.field("mixerRuntime.rpmLimiterThrottleScaleOffsetFilter.k"),
        "{what}: rpmLimiterThrottleScaleOffsetFilter.k",
    );
    assert_f(
        rust.ez_landing_threshold,
        fc.field("mixerRuntime.ezLandingThreshold"),
        "{what}: ezLandingThreshold",
    );
    assert_f(
        rust.ez_landing_limit,
        fc.field("mixerRuntime.ezLandingLimit"),
        "{what}: ezLandingLimit",
    );
    assert_f(
        rust.ez_landing_speed,
        fc.field("mixerRuntime.ezLandingSpeed"),
        "{what}: ezLandingSpeed",
    );
    for i in 0..8 {
        for (name, rust_v) in [
            ("throttle", rust.current[i].throttle),
            ("roll", rust.current[i].roll),
            ("pitch", rust.current[i].pitch),
            ("yaw", rust.current[i].yaw),
        ] {
            assert_f(
                rust_v,
                fc.field(&format!("mixerRuntime.currentMixer[{i}].{name}")),
                "{what}: currentMixer[{i}].{name}",
            );
        }
        for (name, rust_v) in [
            ("throttle", rust.launch[i].throttle),
            ("roll", rust.launch[i].roll),
            ("pitch", rust.launch[i].pitch),
            ("yaw", rust.launch[i].yaw),
        ] {
            assert_f(
                rust_v,
                fc.field(&format!("mixerRuntime.launchControlMixer[{i}].{name}")),
                "{what}: launchControlMixer[{i}].{name}",
            );
        }
    }
}

#[test]
fn all_mixer_modes_match_c() {
    let fc = Fc::new();
    let mut cfg = baseline_config();
    fc.boot(&cfg);
    let pid_dt = fc.field("pidRuntime.dT") as f32;
    let battery_voltage = fc.read::<u16>("voltageMeter");
    let vbat_warning = readback_vbat_warning(&fc);

    for mode in 0..=27u8 {
        cfg.get_mut::<MixerConfig>().mixerMode = mode;
        push_pg(&fc, &cfg, PG_MIXER_CONFIG);
        push_pg(&fc, &cfg, PG_CUSTOM_MOTOR_MIXER);
        reset_c_mixer_arrays(&fc);
        // SAFETY: `mixerInit(mixerMode_e)` und `mixerInitProfile(void)` aus mixer_init.c.
        unsafe {
            fc.func::<extern "C" fn(u8)>("mixerInit")(mode);
        }
        fc.call("mixerInitProfile");
        let setup = setup(&cfg, 0, battery_voltage, vbat_warning, pid_dt);
        let rust = MixerRuntime::new(&setup);
        compare_runtime(&fc, &rust, &format!("mode {mode}"));
    }
}

#[test]
fn profile_variants_match_c() {
    let fc = Fc::new();
    let mut cfg = baseline_config();
    fc.boot(&cfg);
    let pid_dt = fc.field("pidRuntime.dT") as f32;

    // Profil: Limit 50 %, RPM-Limiter aktiv, EZ-Landing anders, Sag aus.
    let p = cfg.get_mut::<PidProfiles>();
    p.motor_output_limit = 50;
    p.dyn_idle_min_rpm = 30;
    p.dyn_idle_p_gain = 20;
    p.dyn_idle_i_gain = 8;
    p.dyn_idle_d_gain = 4;
    p.dyn_idle_max_increase = 80;
    p.vbat_sag_compensation = 0;
    p.ez_landing_threshold = 5;
    p.ez_landing_limit = 10;
    p.ez_landing_speed = 15;
    let mc = cfg.get_mut::<MixerConfig>();
    mc.rpm_limit = 1;
    mc.rpm_limit_p = 40;
    mc.rpm_limit_i = 20;
    mc.rpm_limit_d = 8;
    mc.rpm_limit_value = 2500;
    cfg.get_at_mut::<BatteryProfiles>(0).vbatwarningcellvoltage = 340; // 0,01 V
    push_pg(&fc, &cfg, PG_PID_PROFILES);
    push_pg(&fc, &cfg, PG_MIXER_CONFIG);
    push_pg(&fc, &cfg, PG_BATTERY_PROFILES);
    fc.write::<u16>("voltageMeter", 1200);
    reset_c_vbat(&fc);
    fc.call("initEscEndpoints");
    fc.call("mixerInitProfile");

    let setup_profile = setup(&cfg, 0, 1200, readback_vbat_warning(&fc), pid_dt);
    let mut rust = MixerRuntime::new(&setup_profile);
    // `new` entspricht Boot-Reihenfolge; `set_profile` die Profilwechsel.
    rust.set_profile(&setup_profile);
    compare_runtime(&fc, &rust, "profile variant");

    // 3D an: Endpunkte und Dyn-Idle-Override fallen weg.
    fc.write::<u32>("runtimeFeatureMask", feature::F3D);
    reset_c_vbat(&fc);
    // SAFETY: `mixerInit(mixerMode_e)` aus mixer_init.c.
    unsafe {
        fc.func::<extern "C" fn(u8)>("mixerInit")(3);
    }
    fc.call("mixerInitProfile");
    let setup3d = setup(&cfg, feature::F3D, 1200, readback_vbat_warning(&fc), pid_dt);
    let rust3d = MixerRuntime::new(&setup3d);
    compare_runtime(&fc, &rust3d, "3D");
}

#[test]
fn no_telemetry_no_dyn_idle() {
    let fc = Fc::new();
    let mut cfg = baseline_config();
    let m = cfg.get_mut::<MotorConfig>();
    m.dev_motorProtocol = 0; // MOTOR_PROTOCOL_PWM
    m.dev_useDshotTelemetry = 0;
    fc.boot(&cfg);
    let pid_dt = fc.field("pidRuntime.dT") as f32;
    let battery_voltage = fc.read::<u16>("voltageMeter");
    let vbat_warning = readback_vbat_warning(&fc);
    let setup = setup(&cfg, 0, battery_voltage, vbat_warning, pid_dt);
    let rust = MixerRuntime::new(&setup);
    compare_runtime(&fc, &rust, "PWM ohne Telemetrie");
    assert_eq!(rust.dyn_idle_min_rps, 0.0);
}

#[test]
fn load_mix_matches_c_for_all_names() {
    let fc = Fc::new();
    let cfg = baseline_config();
    fc.boot(&cfg);

    for mode_index in 0..=26 {
        // Vorbefuellt: nur `throttle` darf geloescht werden.
        let mut rust_rows = [CustomMotorMixer {
            throttle: 9.9,
            roll: 1.1,
            pitch: 2.2,
            yaw: 3.3,
        }; 8];
        load_mix(mode_index, &mut rust_rows);

        let mut c_rows = [CustomMotorMixer {
            throttle: 9.9,
            roll: 1.1,
            pitch: 2.2,
            yaw: 3.3,
        }; 8];
        // SAFETY: `mixerLoadMix(int, motorMixer_t*)` aus mixer_init.c.
        unsafe {
            fc.func::<extern "C" fn(i32, *mut CustomMotorMixer)>("mixerLoadMix")(
                mode_index as i32,
                c_rows.as_mut_ptr(),
            );
        }
        for i in 0..8 {
            for (name, r, c) in [
                ("throttle", rust_rows[i].throttle, c_rows[i].throttle),
                ("roll", rust_rows[i].roll, c_rows[i].roll),
                ("pitch", rust_rows[i].pitch, c_rows[i].pitch),
                ("yaw", rust_rows[i].yaw, c_rows[i].yaw),
            ] {
                assert_eq!(
                    r.to_bits(),
                    c.to_bits(),
                    "load_mix({mode_index}) [{i}].{name}: {r:?} != {c:?}"
                );
            }
        }
    }
}

/// Gegenprüfung T-4825: Protokoll `DISABLED` (9). C lässt in
/// `motorInitEndpoints` die Endpunkte unverändert und die globale
/// `useDshotTelemetry` bleibt falsch (dshotInit läuft nie), obwohl
/// `dev_useDshotTelemetry` steht. Rust darf die Endpunkte nicht
/// überschreiben und `dyn_idle_min_rpm` nicht wirken lassen.
#[test]
fn disabled_protocol_keeps_endpoints_unchanged() {
    let fc = Fc::new();
    let mut cfg = baseline_config();
    let m = cfg.get_mut::<MotorConfig>();
    m.dev_motorProtocol = 9; // MOTOR_PROTOCOL_DISABLED
    m.dev_useDshotTelemetry = 1; // wirkt ohne DShot-Protokoll nicht
    fc.boot(&cfg);
    let pid_dt = fc.field("pidRuntime.dT") as f32;
    let battery_voltage = fc.read::<u16>("voltageMeter");
    let vbat_warning = readback_vbat_warning(&fc);
    reset_c_mixer_arrays(&fc);
    // SAFETY: `mixerInit(mixerMode_e)` und `mixerInitProfile(void)` aus mixer_init.c.
    unsafe {
        fc.func::<extern "C" fn(u8)>("mixerInit")(3);
    }
    fc.call("mixerInitProfile");
    let setup = setup(&cfg, 0, battery_voltage, vbat_warning, pid_dt);
    let rust = MixerRuntime::new(&setup);
    compare_runtime(&fc, &rust, "Protokoll deaktiviert");
    assert_eq!(rust.dyn_idle_min_rps, 0.0);
    assert_eq!(rust.ends.low, 0.0);
    assert_eq!(rust.ends.high, 0.0);
}

/// Gegenprüfung T-4825: Warnspannung über `CELL_VOLTAGE_FULL_CV` (420).
/// C setzt `vbatFull` und `vbatRangeToCompensate` (negativ), der Faktor
/// bleibt 0, weil die Bereichsprüfung `> 0` scheitert.
#[test]
fn sag_compensation_range_negative() {
    let fc = Fc::new();
    let mut cfg = baseline_config();
    fc.boot(&cfg);
    let pid_dt = fc.field("pidRuntime.dT") as f32;
    let battery_voltage = fc.read::<u16>("voltageMeter");
    cfg.get_at_mut::<BatteryProfiles>(0).vbatwarningcellvoltage = 450; // 0,01 V
    push_pg(&fc, &cfg, PG_BATTERY_PROFILES);
    reset_c_vbat(&fc);
    reset_c_mixer_arrays(&fc);
    // SAFETY: `mixerInit(mixerMode_e)` und `mixerInitProfile(void)` aus mixer_init.c.
    unsafe {
        fc.func::<extern "C" fn(u8)>("mixerInit")(3);
    }
    fc.call("mixerInitProfile");
    let setup = setup(&cfg, 0, battery_voltage, readback_vbat_warning(&fc), pid_dt);
    let rust = MixerRuntime::new(&setup);
    compare_runtime(&fc, &rust, "Sag mit Warnspannung 450");
    assert_eq!(rust.vbat_full, 420.0);
    assert_eq!(rust.vbat_range_to_compensate, -30.0);
    assert_eq!(rust.vbat_sag_compensation_factor, 0.0);
}

/// Gegenprüfung T-4825: Eigener Mischer mit allen acht Zeilen, ohne
/// terminierende Zeile (`throttle == 0`). C zählt bis `MAX_SUPPORTED_MOTORS`.
#[test]
fn custom_mixer_eight_rows_no_terminator() {
    let fc = Fc::new();
    let mut cfg = baseline_config();
    fc.boot(&cfg);
    let pid_dt = fc.field("pidRuntime.dT") as f32;
    let battery_voltage = fc.read::<u16>("voltageMeter");
    let vbat_warning = readback_vbat_warning(&fc);
    cfg.get_mut::<MixerConfig>().mixerMode = 23; // MIXER_CUSTOM
    for i in 0..8 {
        *cfg.get_at_mut::<CustomMotorMixer>(i) = CustomMotorMixer {
            throttle: 1.0,
            roll: 0.25 * i as f32 - 0.5,
            pitch: 1.0 - 0.25 * i as f32,
            yaw: -1.0,
        };
    }
    push_pg(&fc, &cfg, PG_MIXER_CONFIG);
    push_pg(&fc, &cfg, PG_CUSTOM_MOTOR_MIXER);
    reset_c_mixer_arrays(&fc);
    // SAFETY: `mixerInit(mixerMode_e)` und `mixerInitProfile(void)` aus mixer_init.c.
    unsafe {
        fc.func::<extern "C" fn(u8)>("mixerInit")(23);
    }
    fc.call("mixerInitProfile");
    let setup = setup(&cfg, 0, battery_voltage, vbat_warning, pid_dt);
    let rust = MixerRuntime::new(&setup);
    compare_runtime(&fc, &rust, "Custom mit acht Zeilen");
    assert_eq!(rust.motor_count, 8);
}

/// Gegenprüfung T-4825: `dyn_idle_min_rpm = 0` bei DShot mit Telemetrie.
/// C überspringt die 48er-Überschreibung von `motorOutputLow`, weil
/// `dynIdleMinRps == 0` ist; der Endpunkt aus `initEscEndpoints` bleibt.
#[test]
fn dyn_idle_min_rpm_zero_keeps_endpoint_low() {
    let fc = Fc::new();
    let mut cfg = baseline_config();
    fc.boot(&cfg);
    let pid_dt = fc.field("pidRuntime.dT") as f32;
    let battery_voltage = fc.read::<u16>("voltageMeter");
    let vbat_warning = readback_vbat_warning(&fc);
    cfg.get_mut::<PidProfiles>().dyn_idle_min_rpm = 0;
    push_pg(&fc, &cfg, PG_PID_PROFILES);
    reset_c_mixer_arrays(&fc);
    // SAFETY: `mixerInit(mixerMode_e)` und `mixerInitProfile(void)` aus mixer_init.c.
    unsafe {
        fc.func::<extern "C" fn(u8)>("mixerInit")(3);
    }
    fc.call("mixerInitProfile");
    let setup = setup(&cfg, 0, battery_voltage, vbat_warning, pid_dt);
    let rust = MixerRuntime::new(&setup);
    compare_runtime(&fc, &rust, "dyn_idle_min_rpm 0");
    assert_eq!(rust.dyn_idle_min_rps, 0.0);
    assert_ne!(rust.ends.low, 48.0);
}
