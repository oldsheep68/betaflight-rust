// SPDX-License-Identifier: GPL-3.0-or-later

use bf_config::gen_pg::{Flight3DConfig, MotorConfig};
use bf_config::pg::{find, Config};
use bf_flight::motor_range::{
    dshot_from_external, dshot_to_external, endpoints, estimate_max_rpm, is_dshot, MotorEndpoints,
};
use bf_flight::shared::feature;
use bf_oracle_fc::{flight::test_config, Fc};

const PG_MOTOR_CONFIG: u16 = 6; // C: PG_MOTOR_CONFIG
const PG_FLIGHT3D_CONFIG: u16 = 26; // C: PG_MOTOR_3D_CONFIG

fn motor_config(
    protocol: u8,
    motor_idle: u16,
    maxthrottle: u16,
    mincommand: u16,
    kv: u16,
) -> MotorConfig {
    MotorConfig {
        dev_motorPwmRate: 0,
        dev_motorProtocol: protocol,
        dev_motorInversion: 0,
        dev_useContinuousUpdate: 0,
        dev_useBurstDshot: 0,
        dev_useDshotTelemetry: 0,
        dev_useDshotEdt: 0,
        dev_ioTags: [0; 8],
        dev_motorTransportProtocol: 0,
        dev_useDshotBitbang: 0,
        dev_useDshotBitbangedTimer: 0,
        dev_motorOutputReordering: [0; 8],
        _pad27: [0],
        motorIdle: motor_idle,
        maxthrottle,
        mincommand,
        kv,
        motorPoleCount: 0,
        _pad37: [0],
    }
}

fn flight3d_config(
    deadband_low: u16,
    deadband_high: u16,
    neutral: u16,
    limit_low: u16,
    limit_high: u16,
) -> Flight3DConfig {
    Flight3DConfig {
        deadband3d_low: deadband_low,
        deadband3d_high: deadband_high,
        neutral3d: neutral,
        deadband3d_throttle: 0,
        limit3d_low: limit_low,
        limit3d_high: limit_high,
        switched_mode3d: 0,
        _pad13: [0],
    }
}

fn push_pg(fc: &Fc, cfg: &Config, pgn: u16) {
    let idx = find(pgn).expect("PGN fehlt");
    assert!(
        fc.set_pg(pgn, cfg.bytes(idx)),
        "set_pg({pgn}) fehlgeschlagen"
    );
}

fn set_f3d(fc: &Fc, f3d: bool) {
    fc.write::<u32>("runtimeFeatureMask", if f3d { feature::F3D } else { 0 });
}

type EndpointsFn =
    extern "C" fn(*const MotorConfig, f32, *mut f32, *mut f32, *mut f32, *mut f32, *mut f32);

fn c_endpoints(fc: &Fc, name: &str, motor: &MotorConfig, limit: f32) -> [f32; 5] {
    let f = unsafe { fc.func::<EndpointsFn>(name) };
    let (mut low, mut high, mut disarm, mut deadband_high, mut deadband_low) =
        (0.0, 0.0, 0.0, 0.0, 0.0);
    f(
        motor,
        limit,
        &mut low,
        &mut high,
        &mut disarm,
        &mut deadband_high,
        &mut deadband_low,
    );
    [low, high, disarm, deadband_high, deadband_low]
}

fn assert_bits(actual: f32, expected: f32, what: &str) {
    assert_eq!(
        actual.to_bits(),
        expected.to_bits(),
        "{what}: {actual:?} != {expected:?}"
    );
}

#[test]
fn is_dshot_matches_protocols() {
    for protocol in 5..=8 {
        assert!(is_dshot(protocol), "Protokoll {protocol} muss DShot sein");
    }
    for protocol in [0, 1, 2, 3, 4, 9, 10, 11, 255] {
        assert!(
            !is_dshot(protocol),
            "Protokoll {protocol} darf kein DShot sein"
        );
    }
}

#[test]
fn endpoints_match_c_for_all_enabled_protocols() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let mut cfg = test_config();
    for f3d in [false, true] {
        set_f3d(&fc, f3d);
        if f3d {
            *cfg.get_mut::<Flight3DConfig>() = flight3d_config(1000, 2000, 1500, 900, 2100);
            push_pg(&fc, &cfg, PG_FLIGHT3D_CONFIG);
        }
        let f3d_cfg = if f3d {
            Some(&flight3d_config(1000, 2000, 1500, 900, 2100))
        } else {
            None
        };
        for protocol in 0..=8 {
            for (motor_idle, maxthrottle, mincommand) in [
                (0, 2000, 1000),
                (10, 2000, 1000),
                (25, 2200, 1100),
                (50, 1850, 1000),
                (100, 2000, 500),
                (200, 2100, 1000),
            ] {
                for limit in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let motor = motor_config(protocol, motor_idle, maxthrottle, mincommand, 2800);
                    let rust = endpoints(&motor, f3d_cfg, limit);
                    let c_name = if is_dshot(protocol) {
                        "dshotInitEndpoints"
                    } else {
                        "analogInitEndpoints"
                    };
                    let c = c_endpoints(&fc, c_name, &motor, limit);
                    assert_bits(
                        rust.low,
                        c[0],
                        &format!(
                            "{c_name} low, Protokoll {protocol}, idle {motor_idle}, limit {limit}"
                        ),
                    );
                    assert_bits(
                        rust.high,
                        c[1],
                        &format!(
                            "{c_name} high, Protokoll {protocol}, idle {motor_idle}, limit {limit}"
                        ),
                    );
                    assert_bits(rust.disarm, c[2], &format!("{c_name} disarm, Protokoll {protocol}, idle {motor_idle}, limit {limit}"));
                    assert_bits(rust.deadband3d_high, c[3], &format!("{c_name} deadband3d_high, Protokoll {protocol}, idle {motor_idle}, limit {limit}"));
                    assert_bits(rust.deadband3d_low, c[4], &format!("{c_name} deadband3d_low, Protokoll {protocol}, idle {motor_idle}, limit {limit}"));
                }
            }
        }
    }
}

#[test]
fn endpoints_disabled_and_unknown_are_zero() {
    let fc = Fc::new();
    fc.boot(&test_config());
    for protocol in [9, 10, 11, 255] {
        let motor = motor_config(protocol, 25, 2000, 1000, 2800);
        for f3d in [None, Some(&flight3d_config(1000, 2000, 1500, 900, 2100))] {
            let rust = endpoints(&motor, f3d, 0.5);
            assert_eq!(
                rust,
                MotorEndpoints {
                    low: 0.0,
                    high: 0.0,
                    disarm: 0.0,
                    deadband3d_high: 0.0,
                    deadband3d_low: 0.0,
                },
                "Protokoll {protocol} muss Null ergeben"
            );
            // In C lässt `motorInitEndpoints` die Ausgaben unverändert.
            let f = unsafe { fc.func::<EndpointsFn>("motorInitEndpoints") };
            let (mut low, mut high, mut disarm, mut deadband_high, mut deadband_low) =
                (12345.0, 12345.0, 12345.0, 12345.0, 12345.0);
            f(
                &motor,
                0.5,
                &mut low,
                &mut high,
                &mut disarm,
                &mut deadband_high,
                &mut deadband_low,
            );
            assert_eq!(
                [low, high, disarm, deadband_high, deadband_low],
                [12345.0; 5],
                "motorInitEndpoints darf Protokoll {protocol} nicht anfassen"
            );
        }
    }
}

#[test]
fn dshot_from_external_matches_c_for_all_inputs() {
    let fc = Fc::new();
    fc.boot(&test_config());
    for f3d in [false, true] {
        set_f3d(&fc, f3d);
        let c_fn = unsafe { fc.func::<extern "C" fn(u16) -> f32>("dshotConvertFromExternal") };
        for us in 0..=u16::MAX {
            let rust = dshot_from_external(us, f3d);
            let c = c_fn(us);
            assert_bits(
                rust,
                c,
                &format!("dshotConvertFromExternal({us}), f3d {f3d}"),
            );
            // DShot-Werte 1..47 sind Kommandos und dürfen nie als Gas herauskommen.
            // C liefert bei 2000 µs 2047.0001 (Skalierungs-Rundung), daher Epsilon.
            assert!(
                rust == 0.0 || (48.0..=2047.0 + 0.001).contains(&rust),
                "dshot_from_external({us}, {f3d}) = {rust} ist kein 0 und kein 48..=2047"
            );
        }
    }
}

#[test]
fn dshot_to_external_matches_c_for_all_inputs() {
    let fc = Fc::new();
    fc.boot(&test_config());
    for f3d in [false, true] {
        set_f3d(&fc, f3d);
        let c_fn = unsafe { fc.func::<extern "C" fn(f32) -> u16>("dshotConvertToExternal") };
        for value in 0..=u16::MAX {
            let rust = dshot_to_external(f32::from(value), f3d);
            let c = c_fn(f32::from(value));
            assert_eq!(
                rust, c,
                "dshotConvertToExternal({value}), f3d {f3d}: {rust} != {c}"
            );
        }
        for value in [
            -1.0, -0.5, 0.0, 47.5, 47.999, 48.0, 48.5, 1047.0, 1047.5, 1048.0, 1048.5, 2047.0,
            2047.5, 2048.0, 10000.0,
        ] {
            let rust = dshot_to_external(value, f3d);
            let c = c_fn(value);
            assert_eq!(
                rust, c,
                "dshotConvertToExternal({value}), f3d {f3d}: {rust} != {c}"
            );
        }
    }
}

#[test]
fn estimate_max_rpm_matches_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let c_fn = unsafe { fc.func::<extern "C" fn() -> f32>("motorEstimateMaxRpm") };
    for kv in [0, 100, 1000, 2800, 5000, 65535] {
        for battery_voltage in [0, 100, 370, 420, 840, 1200, 65535] {
            let mut cfg = test_config();
            cfg.get_mut::<MotorConfig>().kv = kv;
            push_pg(&fc, &cfg, PG_MOTOR_CONFIG);
            fc.write::<u16>("voltageMeter", battery_voltage);
            let rust = estimate_max_rpm(kv, battery_voltage);
            let c = c_fn();
            assert_bits(
                rust,
                c,
                &format!("motorEstimateMaxRpm, kv {kv}, Spannung {battery_voltage}"),
            );
        }
    }
}
