// SPDX-License-Identifier: GPL-3.0-or-later

use bf_config::gen_pg::{
    ControlRateProfiles, Flight3DConfig, ImuConfig, RcControlsConfig, RxConfig,
    ThrottleCorrectionConfig,
};
use bf_config::pg::{find, Config};
use bf_flight::imu::Imu;
use bf_flight::rates::ThrottleCurve;
use bf_flight::rc::{reset_yaw_axis, update_rc_commands, RcParams};
use bf_flight::shared::{feature, mode, BoxMask, Shared};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

const STEPS: usize = 20_000;
const BOX3D: u8 = 25; // C: BOX3D, BOXARM = 0

type MahonyFn = extern "C" fn(f32, f32, f32, f32, bool, f32, f32, f32, f32, f32, f32);

fn assert_bits(actual: f32, expected: f32, what: &str, step: usize) {
    assert_eq!(
        actual.to_bits(),
        expected.to_bits(),
        "{what} an Schritt {step}: {actual:?} != {expected:?}"
    );
}

fn push_pg(fc: &Fc, cfg: &Config, pgn: u16) {
    let idx = find(pgn).expect("PGN fehlt");
    assert!(
        fc.set_pg(pgn, cfg.bytes(idx)),
        "set_pg({pgn}) fehlgeschlagen"
    );
}

fn set_failsafe(fc: &Fc, active: bool) {
    // `failsafeState`: events (i16), monitoring (bool), active (bool), dann u32-Felder.
    fc.write::<[u8; 4]>("failsafeState", [0, 0, 0, u8::from(active)]);
}

fn set_low_voltage_cutoff(fc: &Fc, enabled: bool, percentage: u8) {
    // `lowVoltageCutoff`: enabled (bool), percentage (u8), Padding, startTime (u32).
    let start: u32 = 0;
    fc.write::<[u8; 8]>(
        "lowVoltageCutoff",
        [
            u8::from(enabled),
            percentage,
            0,
            0,
            start as u8,
            (start >> 8) as u8,
            (start >> 16) as u8,
            (start >> 24) as u8,
        ],
    );
}

#[test]
fn update_rc_commands_match_c() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);

    // IMU-Zustand für Headfree wie in imu.rs aufbauen.
    let mut rust_imu = Imu::new(
        cfg.get::<ImuConfig>(),
        cfg.get::<ThrottleCorrectionConfig>(),
    );
    let mahony = unsafe { fc.func::<MahonyFn>("imuMahonyAHRSupdate") };
    let euler = unsafe { fc.func::<extern "C" fn()>("imuUpdateEulerAngles") };
    let offset_set =
        unsafe { fc.func::<extern "C" fn() -> bool>("imuQuaternionHeadfreeOffsetSet") };
    for _ in 0..10 {
        mahony(0.01, 3.0, 0.0, 0.0, false, 0.0, 0.0, 0.0, 0.0, 0.0, 0.25);
        rust_imu.mahony(0.01, [3.0, 0.0, 0.0], false, [0.0; 3], 0.0, 0.25);
        euler();
        rust_imu.update_euler(&mut Shared::new());
    }
    assert_eq!(
        rust_imu.headfree_offset_set(&Shared::new()),
        offset_set(),
        "headfree_offset_set unter 45 Grad"
    );

    let update = unsafe { fc.func::<extern "C" fn()>("updateRcCommands") };
    let init = unsafe { fc.func::<extern "C" fn()>("initRcProcessing") };
    let failsafe_is_active = unsafe { fc.func::<extern "C" fn() -> bool>("failsafeIsActive") };

    // Layout von `failsafeState` prüfen: Byte 3 ist `active`.
    set_failsafe(&fc, true);
    assert!(
        failsafe_is_active(),
        "failsafeState Byte 3 muss `active` sein"
    );
    set_failsafe(&fc, false);
    assert!(
        !failsafe_is_active(),
        "failsafeState Byte 3 muss `active` sein"
    );

    let mut sh = Shared::new();
    let mut rng = Rng::new(12345);
    let mut counters = [0u32; 16];

    for step in 0..STEPS {
        // Konfiguration deterministisch durchlaufen.
        let deadband = [0u8, 10, 32][step % 3];
        let yaw_deadband = [0u8, 10, 32][(step / 3) % 3];
        let yaw_reversed = (step / 9) % 2 == 1;
        let f3d = (step / 18) % 2 == 1;
        let switched = (step / 36) % 2 == 1;
        let box3d = (step / 72) % 2 == 1;
        let headfree = (step / 144) % 2 == 1;
        let suppress = (step / 288) % 2 == 1;
        let failsafe = (step / 576) % 2 == 1;
        let lv_enabled = (step / 1152) % 2 == 1;
        let midrc = [1500u16, 1480, 1520][(step / 2304) % 3];
        let mincheck = [1000u16, 1050, 1100][(step / 6912) % 3];
        let lv_pct = [50u8, 80, 100][step % 3];
        let thr_mid = [0u8, 50, 99][step % 3];
        let thr_expo = [0u8, 50, 100][(step / 3) % 3];
        let thr_hover = [0u8, 50, 100][(step / 9) % 3];

        cfg.get_mut::<RxConfig>().midrc = midrc;
        cfg.get_mut::<RxConfig>().mincheck = mincheck;
        cfg.get_mut::<RcControlsConfig>().deadband = deadband;
        cfg.get_mut::<RcControlsConfig>().yaw_deadband = yaw_deadband;
        cfg.get_mut::<RcControlsConfig>().yaw_control_reversed = u8::from(yaw_reversed);
        cfg.get_mut::<Flight3DConfig>().switched_mode3d = u8::from(switched);
        let profile = cfg.get_at_mut::<ControlRateProfiles>(0);
        profile.thrMid8 = thr_mid;
        profile.thrExpo8 = thr_expo;
        profile.thrHover8 = thr_hover;

        push_pg(&fc, &cfg, 24); // rxConfig
        push_pg(&fc, &cfg, 25); // rcControlsConfig
        push_pg(&fc, &cfg, 26); // flight3DConfig
        push_pg(&fc, &cfg, 12); // controlRateProfiles
        init();

        let curve = ThrottleCurve::new(cfg.get_at::<ControlRateProfiles>(0));
        let params = RcParams {
            rx: cfg.get::<RxConfig>(),
            controls: cfg.get::<RcControlsConfig>(),
            flight3d: cfg.get::<Flight3DConfig>(),
            curve: &curve,
        };

        let rc_data: [f32; 18] = std::array::from_fn(|_| rng.f32_range(-1.2, 1.2));
        let flight_mode = if headfree {
            mode::HEADFREE | if suppress { mode::ANGLE } else { 0 }
        } else {
            0
        };
        let initial_reversed = step % 2 == 1;

        // C-Zustand.
        fc.write::<[f32; 18]>("rcData", rc_data);
        fc.write::<u32>("runtimeFeatureMask", if f3d { feature::F3D } else { 0 });
        fc.write::<u16>("flightModeFlags", flight_mode);
        fc.write::<u64>("rcModeActivationMask", if box3d { 1 << BOX3D } else { 0 });
        fc.write::<bool>("reverseMotors", initial_reversed);
        set_failsafe(&fc, failsafe);
        set_low_voltage_cutoff(&fc, lv_enabled, lv_pct);

        // Rust-Zustand.
        sh.rc_data = rc_data;
        sh.features = if f3d { feature::F3D } else { 0 };
        sh.flight_mode = flight_mode;
        sh.boxes = BoxMask(0);
        sh.boxes.set(BOX3D, box3d);
        sh.motors_reversed = initial_reversed;
        sh.failsafe_active = failsafe;
        sh.low_voltage_cutoff = if lv_enabled { Some(lv_pct) } else { None };

        // Zweige zählen.
        counters[0] += u32::from(deadband == 0);
        counters[1] += u32::from(deadband == 10);
        counters[2] += u32::from(deadband == 32);
        counters[3] += u32::from(yaw_reversed);
        counters[4] += u32::from(f3d);
        counters[5] += u32::from(switched && box3d);
        counters[6] += u32::from(switched && !box3d);
        counters[7] += u32::from(!switched && box3d);
        counters[8] += u32::from(headfree && !suppress);
        counters[9] += u32::from(headfree && suppress);
        counters[10] += u32::from(lv_enabled);
        counters[11] += u32::from(failsafe);
        counters[12] += u32::from(f3d && !failsafe);
        counters[13] += u32::from(!f3d);
        counters[14] += u32::from(midrc != 1500);
        counters[15] += u32::from(mincheck != 1000);

        update();
        update_rc_commands(&mut sh, &mut rust_imu, &params);

        let c_command: [f32; 4] = fc.read("rcCommand");
        for (i, c) in c_command.iter().enumerate() {
            assert_bits(sh.rc_command[i], *c, &format!("rcCommand[{i}]"), step);
        }
        assert_eq!(
            sh.motors_reversed,
            fc.read::<bool>("reverseMotors"),
            "reverseMotors an Schritt {step}"
        );
    }

    for (i, count) in counters.iter().enumerate() {
        assert!(*count > 0, "Zweige {i} wurde nie erreicht");
    }
}

#[test]
fn reset_yaw_axis_match_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let reset = unsafe { fc.func::<extern "C" fn()>("resetYawAxis") };

    let mut sh = Shared::new();
    let mut rng = Rng::new(999);
    for step in 0..1000 {
        let rc_command: [f32; 4] = std::array::from_fn(|_| rng.f32_range(-1.2, 1.2));
        let setpoint: [f32; 3] = std::array::from_fn(|_| rng.f32_range(-1.2, 1.2));
        fc.write::<[f32; 4]>("rcCommand", rc_command);
        fc.write::<[f32; 3]>("setpointRate", setpoint);
        sh.rc_command = rc_command;
        sh.setpoint = setpoint;

        reset();
        reset_yaw_axis(&mut sh);

        let c_command: [f32; 4] = fc.read("rcCommand");
        let c_setpoint: [f32; 3] = fc.read("setpointRate");
        for (i, c) in c_command.iter().enumerate() {
            assert_bits(sh.rc_command[i], *c, &format!("rcCommand[{i}]"), step);
        }
        for (i, c) in c_setpoint.iter().enumerate() {
            assert_bits(sh.setpoint[i], *c, &format!("setpoint[{i}]"), step);
        }
        assert_eq!(sh.rc_command[2], 0.0);
        assert_eq!(sh.setpoint[2], 0.0);
    }
}
