// SPDX-License-Identifier: GPL-3.0-or-later
//! `tryArm()`/`disarm()` gegen den C-Code: 3000 Zufallsstartlagen, die
//! Übergänge von `armingFlags`, `armingDisableFlags`, `launchControlState`
//! und `crashFlipModeActive` müssen identisch sein. Dazu die Grenzwerte
//! des Durchgehschutzes (PID-Summe, Gyro-Rate, Aktivierungszeit,
//! Deaktivierungsfrist) und die Startkontrolle.

use bf_config::gen_pg::{
    ArmingConfig, FailsafeConfig, Flight3DConfig, MixerConfig, ModeActivationConditions,
    MotorConfig, PidConfig, PidProfiles, RxConfig, SystemConfig,
};
use bf_core::arm::{ArmControl, ArmEvent, ArmInputs, LaunchState, TryingToArm};
use bf_core::arming::{ArmingInputs, ArmingStatus};
use bf_core::rc_modes::Conditions;
use bf_flight::shared::{arming, disable, feature, BoxId, DisarmReason, Shared};
use bf_oracle_fc::{flight::test_config, Fc};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 32
    }
    fn bit(&mut self) -> bool {
        self.next() & 1 == 1
    }
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() as u32 % (hi - lo + 1))
    }
    fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (self.next() as f32 / 4294967296.0) * (hi - lo)
    }
}

fn mac(mode: u8) -> ModeActivationConditions {
    ModeActivationConditions {
        modeId: mode,
        auxChannelIndex: 1,
        range_startStep: 0,
        range_endStep: 1,
        modeLogic: 0,
        linkedTo: 0,
    }
}

fn encode_conditions(c: &Conditions) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(120);
    for mac in c {
        bytes.extend_from_slice(&[
            mac.modeId,
            mac.auxChannelIndex,
            mac.range_startStep,
            mac.range_endStep,
            mac.modeLogic,
            mac.linkedTo,
        ]);
    }
    bytes
}

fn launch_code(s: LaunchState) -> u8 {
    match s {
        LaunchState::Disabled => 0,
        LaunchState::Active => 1,
        LaunchState::Triggered => 2,
    }
}

fn trying_code(t: TryingToArm) -> u8 {
    match t {
        TryingToArm::Disarmed => 0,
        TryingToArm::Normal => 1,
        TryingToArm::Crashflip => 2,
        TryingToArm::LaunchControl => 3,
    }
}

fn trying_from_code(c: u8) -> TryingToArm {
    match c {
        0 => TryingToArm::Disarmed,
        1 => TryingToArm::Normal,
        2 => TryingToArm::Crashflip,
        3 => TryingToArm::LaunchControl,
        _ => panic!("tryingToArm {c}"),
    }
}

fn launch_from_code(c: u8) -> LaunchState {
    match c {
        0 => LaunchState::Disabled,
        1 => LaunchState::Active,
        2 => LaunchState::Triggered,
        _ => panic!("launchControlState {c}"),
    }
}

#[test]
fn try_arm_matches_c() {
    let mut rng = Rng(0x920123);
    let fc = Fc::new();
    let mut cfg = test_config();
    fc.boot(&cfg);

    let arming_idx = bf_config::pg::find(16).unwrap();
    let motor_idx = bf_config::pg::find(6).unwrap();
    let mixer_idx = bf_config::pg::find(20).unwrap();
    let system_idx = bf_config::pg::find(18).unwrap();

    let arming_cfg = *cfg.get::<ArmingConfig>();
    let motor_cfg = *cfg.get::<MotorConfig>();
    let mixer_cfg = *cfg.get::<MixerConfig>();
    let rx_cfg = *cfg.get::<RxConfig>();
    let f3d_cfg = *cfg.get::<Flight3DConfig>();
    let failsafe_cfg = *cfg.get::<FailsafeConfig>();
    let system_cfg = *cfg.get::<SystemConfig>();
    let pid_profile = *cfg.get_at::<PidProfiles>(0);

    let dshot = unsafe { fc.func::<extern "C" fn() -> bool>("isMotorProtocolDshot")() };
    let motor_protocol_ok =
        unsafe { fc.func::<extern "C" fn() -> bool>("isMotorProtocolEnabled")() };

    let mut status = ArmingStatus::default();
    let mut seen_warn = 0u32;

    for _case in 0..3000 {
        // PG-Werte für diese Lage.
        let mut arming = arming_cfg;
        // Erste Haelfte: keine Erstkalibrierung, sonst bleibt die
        // Gyro-Kalibrierung im Oracle permanent aktiv und sperrt alles.
        arming.gyro_cal_on_first_arm = if _case < 1500 { 0 } else { rng.bit() as u8 };
        arming.auto_disarm_delay = rng.range(0, 10) as u8;
        arming.prearm_allow_rearm = rng.bit() as u8;
        cfg.get_mut::<ArmingConfig>().clone_from(&arming);
        assert!(fc.set_pg(16, cfg.bytes(arming_idx)), "armingConfig");

        let mut motor = motor_cfg;
        motor.dev_useDshotTelemetry = rng.bit() as u8;
        motor.dev_useDshotEdt = rng.bit() as u8;
        cfg.get_mut::<MotorConfig>().clone_from(&motor);
        assert!(fc.set_pg(6, cfg.bytes(motor_idx)), "motorConfig");

        let mut mixer = mixer_cfg;
        mixer.crashflip_auto_rearm = rng.bit() as u8;
        cfg.get_mut::<MixerConfig>().clone_from(&mixer);
        assert!(fc.set_pg(20, cfg.bytes(mixer_idx)), "mixerConfig");
        let crashflip_auto_rearm = mixer.crashflip_auto_rearm != 0;

        let mut system = system_cfg;
        system.powerOnArmingGraceTime = rng.range(0, 10) as u8;
        cfg.get_mut::<SystemConfig>().clone_from(&system);
        assert!(fc.set_pg(18, cfg.bytes(system_idx)), "systemConfig");
        let grace_s = system.powerOnArmingGraceTime;

        let mut conditions: Conditions = [ModeActivationConditions {
            modeId: 0,
            auxChannelIndex: 0,
            range_startStep: 0,
            range_endStep: 0,
            modeLogic: 0,
            linkedTo: 0,
        }; 20];
        let mut slot = 0;
        for id in [
            BoxId::Angle,
            BoxId::Horizon,
            BoxId::AltHold,
            BoxId::PosHold,
            BoxId::CamStab,
            BoxId::Calib,
            BoxId::AcroTrainer,
            BoxId::LaunchControl,
            BoxId::Prearm,
            BoxId::Arm,
        ] {
            if rng.bit() {
                conditions[slot] = mac(id as u8);
                slot += 1;
            }
        }
        assert!(fc.set_pg(41, &encode_conditions(&conditions)), "conditions");

        let boxes: u64 = {
            let mut m = 0u64;
            for id in [
                BoxId::Arm,
                BoxId::Failsafe,
                BoxId::AltHold,
                BoxId::PosHold,
                BoxId::Prearm,
                BoxId::Paralyze,
                BoxId::CrashFlip,
                BoxId::Box3d,
                BoxId::LaunchControl,
                BoxId::Airmode,
            ] {
                if rng.bit() {
                    m |= 1u64 << (id as u8);
                }
            }
            m
        };
        let rc_data: [f32; 18] = std::array::from_fn(|i| {
            if i == 3 {
                rng.f32_range(-1.2, 1.2)
            } else {
                rng.f32_range(-1.0, 1.0)
            }
        });
        let rx = rng.bit();
        let sensors = rng.range(0, 7) & 0b111;
        let features = (if rng.bit() { feature::F3D } else { 0 })
            | (if rng.bit() { feature::MOTOR_STOP } else { 0 })
            | (if rng.bit() { feature::ESC_SENSOR } else { 0 })
            | (if rng.bit() { feature::OSD } else { 0 });
        let arming_flags = (rng.range(0, 7) & 0b111) as u8;
        let mut initial_disabled = 0u32;
        for bit in [5, 6, 7, 8, 9, 10, 12, 17, 20] {
            if rng.bit() {
                initial_disabled |= 1u32 << bit;
            }
        }
        let crash_flip = rng.bit();
        let now_ms = rng.range(0, 20000);
        let now_us = now_ms * 1000;
        let attitude_established = rng.bit();
        let cos_tilt = rng.f32_range(-1.0, 1.0);
        let use_dshot_telemetry = rng.bit();
        let beacon_offset = if rng.bit() {
            rng.range(0, 1_200_000)
        } else {
            rng.range(1_300_000, 4_000_000)
        };
        let last_beacon_us = now_us.wrapping_sub(beacon_offset);
        let trying = trying_from_code(rng.range(0, 3) as u8);
        let launch = launch_from_code(rng.range(0, 2) as u8);
        let last_disabled_reason = rng.range(0, 32) as i32;
        let disarm_at_us = rng.range(0, 20_000_000);
        let last_disarm_us = rng.range(0, 20_000_000);
        let runaway_deactivate_us = rng.range(0, 200_000);
        let runaway_accumulated_us = rng.range(0, 200_000);
        let runaway_trigger_us = rng.range(0, 200_000);
        let runaway_check_disabled = rng.bit();
        let runaway_temporarily_disabled = rng.bit();

        fc.set_time(u64::from(now_us));
        fc.write("rcModeActivationMask", boxes);
        fc.write("rcData", rc_data);
        fc.write::<bool>("rxSignalReceived", rx);
        fc.write("enabledSensors", sensors);
        fc.write("runtimeFeatureMask", features);
        fc.write::<u8>("armingFlags", arming_flags);
        fc.write::<u32>("armingDisableFlags", initial_disabled);
        fc.write::<bool>("core.c:crashFlipModeActive", crash_flip);
        fc.write::<bool>("attitudeIsEstablished", attitude_established);
        let mut r_mat = [[0.0f32; 3]; 3];
        r_mat[2][2] = cos_tilt;
        fc.write("rMat", r_mat);
        fc.write::<bool>("useDshotTelemetry", use_dshot_telemetry);
        fc.write::<u32>("beeper.c:lastDshotBeaconCommandTimeUs", last_beacon_us);
        fc.write::<u8>("core.c:tryingToArm", trying_code(trying));
        fc.write::<u8>("core.c:launchControlState", launch_code(launch));
        fc.write::<i32>("core.c:lastArmingDisabledReason", last_disabled_reason);
        fc.write::<u32>("core.c:disarmAt", disarm_at_us);
        fc.write::<u32>("core.c:lastDisarmTimeUs", last_disarm_us);
        fc.write::<u32>("core.c:runawayTakeoffDeactivateUs", runaway_deactivate_us);
        fc.write::<u32>("core.c:runawayTakeoffAccumulatedUs", runaway_accumulated_us);
        fc.write::<u32>("core.c:runawayTakeoffTriggerUs", runaway_trigger_us);
        fc.write::<bool>("core.c:runawayTakeoffCheckDisabled", runaway_check_disabled);
        fc.write::<bool>(
            "core.c:runawayTakeoffTemporarilyDisabled",
            runaway_temporarily_disabled,
        );

        // Eingaben aus C-Funktionen ableiten.
        let dshot_ready =
            unsafe { fc.func::<extern "C" fn() -> bool>("dshotStreamingCommandsAreEnabled")() };
        let mut gyro_calibrating =
            !unsafe { fc.func::<extern "C" fn() -> bool>("gyroIsCalibrationComplete")() };
        let acc_calibrating =
            !unsafe { fc.func::<extern "C" fn() -> bool>("accIsCalibrationComplete")() };
        let acc_calibrated =
            unsafe { fc.func::<extern "C" fn() -> bool>("accHasBeenCalibrated")() };
        let dshot_telemetry_missing = use_dshot_telemetry
            && !unsafe { fc.func::<extern "C" fn() -> bool>("isDshotTelemetryActive")() };
        let upright = unsafe { fc.func::<extern "C" fn() -> bool>("isUpright")() };
        let using_sticks =
            unsafe { fc.func::<extern "C" fn() -> bool>("isUsingSticksForArming")() };
        let user_disarm_requested =
            unsafe { fc.func::<extern "C" fn() -> bool>("wasLastDisarmUserRequested")() };
        let mut first_arm_cal_running =
            unsafe { fc.func::<extern "C" fn() -> bool>("isFirstArmingGyroCalibrationRunning")() };
        // C: tryArm ruft gyroStartCalibration(true) vor updateArmingStatus auf.
        if arming.gyro_cal_on_first_arm != 0 {
            unsafe { fc.func::<extern "C" fn(bool)>("gyroStartCalibration")(true) };
            gyro_calibrating =
                !unsafe { fc.func::<extern "C" fn() -> bool>("gyroIsCalibrationComplete")() };
            first_arm_cal_running = unsafe {
                fc.func::<extern "C" fn() -> bool>("isFirstArmingGyroCalibrationRunning")()
            };
        }
        let prearm_present = conditions.iter().any(|c| c.modeId == BoxId::Prearm as u8);

        let mut sh = Shared::new();
        sh.features = features;
        sh.sensors = sensors;
        sh.arming_flags = arming_flags;
        sh.arming_disabled = initial_disabled;
        sh.boxes.0 = boxes;
        sh.rc_data = rc_data;
        sh.rx_receiving = rx;
        sh.crash_flip = crash_flip;

        let inp = ArmingInputs {
            conditions: &conditions,
            arming: &arming,
            rx: &rx_cfg,
            flight3d: &f3d_cfg,
            now_ms,
            grace_s,
            dshot,
            dshot_ready,
            dshot_telemetry_missing,
            bitbang_error: false, // USE_DSHOT_BITBANG ist im Testziel aus
            motor_protocol_ok,
            upright,
            gyro_calibrating,
            acc_calibrating,
            acc_calibrated,
            launch_angle_limit: pid_profile.launchControlAngleLimit,
            osd_needs_acc: false,
            failsafe_gps_rescue: failsafe_cfg.failsafe_procedure == 2, // FAILSAFE_PROCEDURE_GPS_RESCUE
            using_sticks,
            user_disarm_requested,
        };
        let mut ctrl = ArmControl {
            launch,
            disarm_at_us,
            last_disarm_us,
            trying,
            last_disabled_reason,
            runaway_deactivate_us,
            runaway_accumulated_us,
            runaway_trigger_us,
            runaway_check_disabled,
            runaway_temporarily_disabled,
        };
        status.update(&mut sh, &inp, crashflip_auto_rearm);
        // C: disarm() wirkt sofort; Rust führt das über after_disarm.
        let mut discarded: Vec<ArmEvent> = Vec::new();
        ctrl.after_disarm(&mut sh, now_us, dshot, &mut |e| discarded.push(e));
        let arm_inp = ArmInputs {
            now_us,
            dshot,
            dshot_telemetry: use_dshot_telemetry,
            edt: motor.dev_useDshotEdt != 0,
            last_beacon_us,
            gyro_cal_on_first_arm: arming.gyro_cal_on_first_arm != 0,
            auto_disarm_delay_s: arming.auto_disarm_delay,
            using_sticks,
            prearm_present,
            first_arm_cal_running,
        };
        let was_armed = sh.armed();
        let mut events: Vec<ArmEvent> = Vec::new();
        ctrl.try_arm(&mut sh, &arm_inp, &mut |e| events.push(e));

        if events
            .iter()
            .any(|e| matches!(e, ArmEvent::WarningBeeps(_)))
        {
            seen_warn += 1;
        }

        // C: tryArm ruft updateArmingStatus selbst auf.
        fc.call("tryArm");

        assert_eq!(
            fc.arming_disable_flags(),
            sh.arming_disabled,
            "case {_case}: armingDisableFlags"
        );
        assert_eq!(
            fc.read::<u8>("armingFlags"),
            sh.arming_flags,
            "case {_case}: armingFlags"
        );
        assert_eq!(
            fc.read::<bool>("core.c:crashFlipModeActive"),
            sh.crash_flip,
            "case {_case}: crashFlipModeActive"
        );
        assert_eq!(
            fc.read::<u8>("core.c:launchControlState"),
            launch_code(ctrl.launch),
            "case {_case}: launchControlState"
        );
        if sh.armed() && !was_armed {
            assert_eq!(
                unsafe { fc.func::<extern "C" fn() -> bool>("isLaunchControlActive")() },
                sh.launch_control,
                "case {_case}: isLaunchControlActive"
            );
        }
        assert_eq!(
            fc.read::<u8>("core.c:tryingToArm"),
            trying_code(ctrl.trying),
            "case {_case}: tryingToArm"
        );
        assert_eq!(
            fc.read::<i32>("core.c:lastArmingDisabledReason"),
            ctrl.last_disabled_reason,
            "case {_case}: lastArmingDisabledReason"
        );
        assert_eq!(
            fc.read::<u32>("core.c:disarmAt"),
            ctrl.disarm_at_us,
            "case {_case}: disarmAt"
        );
        assert_eq!(
            fc.read::<u32>("core.c:lastDisarmTimeUs"),
            ctrl.last_disarm_us,
            "case {_case}: lastDisarmTimeUs"
        );
        assert_eq!(
            fc.read::<u32>("core.c:runawayTakeoffDeactivateUs"),
            ctrl.runaway_deactivate_us,
            "case {_case}: runawayTakeoffDeactivateUs"
        );
        assert_eq!(
            fc.read::<u32>("core.c:runawayTakeoffAccumulatedUs"),
            ctrl.runaway_accumulated_us,
            "case {_case}: runawayTakeoffAccumulatedUs"
        );
        assert_eq!(
            fc.read::<u32>("core.c:runawayTakeoffTriggerUs"),
            ctrl.runaway_trigger_us,
            "case {_case}: runawayTakeoffTriggerUs"
        );
        assert_eq!(
            fc.read::<bool>("core.c:runawayTakeoffCheckDisabled"),
            ctrl.runaway_check_disabled,
            "case {_case}: runawayTakeoffCheckDisabled"
        );
        assert_eq!(
            fc.read::<bool>("core.c:runawayTakeoffTemporarilyDisabled"),
            ctrl.runaway_temporarily_disabled,
            "case {_case}: runawayTakeoffTemporarilyDisabled"
        );
    }

    // Der Oracle startet die Boot-Kalibrierung (init.c:875) und laeuft
    // ohne Gyro-Task nie zu Ende: CALIBRATING bleibt gesetzt, also
    // erreicht tryArm im Oracle nie den Scharfschalt-Zweig. Der
    // Scharfschalt-Zweig (inkl. Beacon-Guard, Launch, CrashFlip, EDT)
    // wird in try_arm_arms_events Rust-seitig geprueft.
    assert!(seen_warn > 0, "keine Warnfolge gesehen");
}

#[test]
fn disarm_matches_c() {
    let mut rng = Rng(0x920456);
    let fc = Fc::new();
    let cfg = test_config();
    fc.boot(&cfg);
    let dshot = unsafe { fc.func::<extern "C" fn() -> bool>("isMotorProtocolDshot")() };

    let mut seen_beep = 0u32;
    let mut seen_spin = 0u32;
    let mut seen_suppressed = 0u32;

    for case in 0..300 {
        let features = if rng.bit() { feature::F3D } else { 0 };
        let armed = rng.bit();
        let arming_flags = if armed { arming::ARMED } else { 0 };
        let arming_disabled =
            (rng.next() as u32 & 0x3FFFFFFF) & !(disable::DSHOT_BITBANG | disable::AUTOPILOT);
        let crash_flip = rng.bit();
        let now_us = rng.range(0, 20_000_000);
        let last_disarm_us = rng.range(0, 20_000_000);

        fc.set_time(u64::from(now_us));
        fc.write("runtimeFeatureMask", features);
        fc.write::<u8>("armingFlags", arming_flags);
        fc.write::<u32>("armingDisableFlags", arming_disabled);
        fc.write::<bool>("core.c:crashFlipModeActive", crash_flip);
        fc.write::<u32>("core.c:lastDisarmTimeUs", last_disarm_us);

        let mut sh = Shared::new();
        sh.features = features;
        sh.arming_flags = arming_flags;
        sh.arming_disabled = arming_disabled;
        sh.crash_flip = crash_flip;
        let mut ctrl = ArmControl::new();
        ctrl.last_disarm_us = last_disarm_us;

        sh.disarm(DisarmReason::Switch);
        let mut events: Vec<ArmEvent> = Vec::new();
        ctrl.after_disarm(&mut sh, now_us, dshot, &mut |e| events.push(e));

        let expect_spin = armed && dshot && !sh.has_feature(feature::F3D);
        let expect_beep =
            armed && arming_disabled & (disable::RUNAWAY_TAKEOFF | disable::CRASH_DETECTED) == 0;
        if expect_spin {
            seen_spin += 1;
        }
        if expect_beep {
            seen_beep += 1;
        }
        if armed && !expect_beep {
            seen_suppressed += 1;
        }
        if expect_spin {
            assert_eq!(
                events,
                vec![
                    ArmEvent::SpinDirection { reversed: false },
                    ArmEvent::Beep(4)
                ]
                .into_iter()
                .filter(|e| {
                    match e {
                        ArmEvent::SpinDirection { .. } => true,
                        ArmEvent::Beep(_) => expect_beep,
                        _ => false,
                    }
                })
                .collect::<Vec<_>>(),
                "case {case}: Folgen"
            );
        } else if expect_beep {
            assert_eq!(events, vec![ArmEvent::Beep(4)], "case {case}: Folgen");
        } else {
            assert!(events.is_empty(), "case {case}: Folgen");
        }
        assert_eq!(
            sh.disarm_event, None,
            "case {case}: disarm_event verbraucht"
        );

        unsafe { fc.func::<extern "C" fn(u8)>("disarm")(DisarmReason::Switch as u8) };

        assert_eq!(
            fc.read::<u8>("armingFlags"),
            sh.arming_flags,
            "case {case}: armingFlags"
        );
        assert_eq!(
            fc.read::<bool>("core.c:crashFlipModeActive"),
            sh.crash_flip,
            "case {case}: crashFlipModeActive"
        );
        assert_eq!(
            fc.read::<u32>("core.c:lastDisarmTimeUs"),
            ctrl.last_disarm_us,
            "case {case}: lastDisarmTimeUs"
        );
    }
    assert!(seen_beep > 0, "kein Disarm-Ton gesehen");
    if dshot {
        assert!(seen_spin > 0, "keine Drehrichtung gesehen");
    }
    assert!(seen_suppressed > 0, "keine unterdrückte Tonfolge gesehen");
}

fn pid_cfg() -> PidConfig {
    PidConfig {
        pid_process_denom: 0,
        runaway_takeoff_prevention: 1,
        runaway_takeoff_deactivate_delay: 100,
        runaway_takeoff_deactivate_throttle: 20,
        _pad5: [0],
    }
}

fn armed_sh(pid_sum: f32, gyro: [f32; 3]) -> Shared {
    let mut sh = Shared::new();
    sh.arming_flags = arming::ARMED;
    sh.pid = std::array::from_fn(|_| bf_flight::shared::PidAxis {
        p: 0.0,
        i: 0.0,
        d: 0.0,
        f: 0.0,
        s: 0.0,
        sum: pid_sum,
    });
    sh.gyro = gyro;
    sh
}

#[test]
fn try_arm_arms_events() {
    let inp = ArmInputs {
        now_us: 2_000_000,
        dshot: false,
        dshot_telemetry: false,
        edt: false,
        last_beacon_us: 0,
        gyro_cal_on_first_arm: false,
        auto_disarm_delay_s: 2,
        using_sticks: false,
        prearm_present: false,
        first_arm_cal_running: false,
    };

    // Klares Scharfschalten: Folgen in C-Reihenfolge.
    let mut ctrl = ArmControl::new();
    let mut sh = Shared::new();
    let mut events: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp, &mut |e| events.push(e));
    assert_eq!(
        events,
        vec![
            ArmEvent::ResetRpmLimiter,
            ArmEvent::HeadfreeOffset,
            ArmEvent::Beep(5)
        ]
    );
    assert!(sh.armed());
    assert_eq!(ctrl.disarm_at_us, 4_000_000);
    assert!(!ctrl.trying_to_arm());

    // Bereits scharf: keine Folgen.
    let mut events2: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp, &mut |e| events2.push(e));
    assert!(events2.is_empty());

    // DShot + Telemetry + EDT + CrashFlip: Bereinigung, EDT, Drehrichtung.
    let mut ctrl = ArmControl::new();
    let mut sh = Shared::new();
    sh.boxes.set(BoxId::CrashFlip as u8, true);
    let mut inp_dshot = inp;
    inp_dshot.dshot = true;
    inp_dshot.dshot_telemetry = true;
    inp_dshot.edt = true;
    let mut events: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp_dshot, &mut |e| events.push(e));
    assert_eq!(
        events,
        vec![
            ArmEvent::CleanTelemetry,
            ArmEvent::EnableEdt,
            ArmEvent::SpinDirection { reversed: true },
            ArmEvent::ResetRpmLimiter,
            ArmEvent::HeadfreeOffset,
            ArmEvent::Beep(5),
        ]
    );
    assert!(sh.crash_flip);
    assert_eq!(ctrl.launch, LaunchState::Disabled);

    // DShot mit F3D: keine Drehrichtung.
    let mut ctrl = ArmControl::new();
    let mut sh = Shared::new();
    sh.features |= feature::F3D;
    let mut events: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp_dshot, &mut |e| events.push(e));
    assert!(!events
        .iter()
        .any(|e| matches!(e, ArmEvent::SpinDirection { .. })));

    // Startkontrolle: Box aktiv, keine Flugmodi.
    let mut ctrl = ArmControl::new();
    let mut sh = Shared::new();
    sh.boxes.set(BoxId::LaunchControl as u8, true);
    let mut events: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp, &mut |e| events.push(e));
    assert_eq!(ctrl.launch, LaunchState::Active);
    assert!(sh.armed());

    // Beacon-Guard: innerhalb 1.2 s keine Folgen, nur "versuch".
    let mut ctrl = ArmControl::new();
    let mut sh = Shared::new();
    let mut inp_beacon = inp;
    inp_beacon.last_beacon_us = 2_000_000;
    let mut events: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp_beacon, &mut |e| events.push(e));
    assert!(events.is_empty());
    assert!(!sh.armed());
    assert_eq!(ctrl.trying, TryingToArm::Normal);
    // Nach Ablauf der Guard: Scharfschalten.
    let mut inp_late = inp;
    inp_late.now_us = 4_000_000;
    inp_late.last_beacon_us = 2_000_000;
    let mut events: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp_late, &mut |e| events.push(e));
    assert!(sh.armed());
    assert_eq!(ctrl.trying, TryingToArm::Disarmed);

    // Prearm: WAS_ARMED_WITH_PREARM.
    let mut ctrl = ArmControl::new();
    let mut sh = Shared::new();
    let mut inp_prearm = inp;
    inp_prearm.prearm_present = true;
    let mut events: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp_prearm, &mut |e| events.push(e));
    assert_eq!(
        sh.arming_flags & arming::WAS_ARMED_WITH_PREARM,
        arming::WAS_ARMED_WITH_PREARM
    );

    // Gesperrt: Warnfolge nur bei geaenderter niedrigster Sperre.
    let mut ctrl = ArmControl::new();
    let mut sh = Shared::new();
    sh.arming_disabled = 1 << 4;
    let mut events: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp, &mut |e| events.push(e));
    assert_eq!(events, vec![ArmEvent::WarningBeeps(5)]);
    let mut events: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp, &mut |e| events.push(e));
    assert!(events.is_empty());
    sh.arming_disabled = 1 << 2;
    let mut events: Vec<ArmEvent> = Vec::new();
    ctrl.try_arm(&mut sh, &inp, &mut |e| events.push(e));
    assert_eq!(events, vec![ArmEvent::WarningBeeps(3)]);
    assert!(!ctrl.trying_to_arm());
}

#[test]
fn runaway_check_thresholds() {
    let cfg = pid_cfg();

    // PID-Summe 599.9: keine Auslösung.
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(599.9, [20.0, 0.0, 0.0]);
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, false));
    assert_eq!(ctrl.runaway_trigger_us, 0);

    // Gyro 15.0 °/s: Grenze ist strikt.
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(600.0, [15.0, 0.0, 0.0]);
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, false));
    assert_eq!(ctrl.runaway_trigger_us, 0);

    // Gyro 15.1 °/s: Auslöser läuft, erst nach 75 ms Entschärfung.
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(600.0, [15.1, 0.0, 0.0]);
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, false));
    assert_eq!(ctrl.runaway_trigger_us, 1_075_000);
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_075_000, false));
    assert!(ctrl.runaway_check(&mut sh, &cfg, 1_075_001, false));
    assert!(sh.arming_disabled & disable::RUNAWAY_TAKEOFF != 0);
    assert!(!sh.armed());
    assert_eq!(sh.disarm_event, Some(DisarmReason::RunawayTakeoff));

    // Yaw-Grenze 50 °/s.
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(600.0, [0.0, 0.0, 50.0]);
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, false));
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(600.0, [0.0, 0.0, 50.1]);
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, false));
    assert_eq!(ctrl.runaway_trigger_us, 1_075_000);

    // Negative PID-Summe zählt über fabsf.
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(-600.0, [20.0, 0.0, 0.0]);
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, false));
    assert_eq!(ctrl.runaway_trigger_us, 1_075_000);

    // Kein Auslöser, wenn Motoren nicht laufen (MOTOR_STOP, Gas tief).
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(600.0, [20.0, 0.0, 0.0]);
    sh.features = feature::MOTOR_STOP;
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, true));
    assert_eq!(ctrl.runaway_trigger_us, 0);
    sh.airmode = true;
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, true));
    assert_eq!(ctrl.runaway_trigger_us, 1_075_000);

    // GPS Rescue und CrashFlip blockieren.
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(600.0, [20.0, 0.0, 0.0]);
    sh.flight_mode = bf_flight::shared::mode::GPS_RESCUE;
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, false));
    assert_eq!(ctrl.runaway_trigger_us, 0);

    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(600.0, [20.0, 0.0, 0.0]);
    sh.crash_flip = true;
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, false));
    assert_eq!(ctrl.runaway_trigger_us, 0);

    // Temporär deaktiviert.
    let mut ctrl = ArmControl::new();
    ctrl.set_runaway_disabled(true);
    let mut sh = armed_sh(600.0, [20.0, 0.0, 0.0]);
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, false));
    assert_eq!(ctrl.runaway_trigger_us, 0);
    ctrl.set_runaway_disabled(false);
    assert!(!ctrl.runaway_check(&mut sh, &cfg, 1_000_000, false));
    assert_eq!(ctrl.runaway_trigger_us, 1_075_000);

    // Prävention aus.
    let mut cfg_off = pid_cfg();
    cfg_off.runaway_takeoff_prevention = 0;
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(600.0, [20.0, 0.0, 0.0]);
    assert!(!ctrl.runaway_check(&mut sh, &cfg_off, 1_000_000, false));
}

#[test]
fn runaway_deactivate_thresholds() {
    let cfg = pid_cfg();

    fn stable(sh: &mut Shared) {
        sh.rc_deflection_abs = [0.20, 0.0, 0.0];
    }

    // Frist 100 ms: bei genau 100 ms noch nicht, bei 100.001 ms freigegeben.
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(0.0, [0.0; 3]);
    stable(&mut sh);
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_000_000, 20, false));
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_100_000, 20, false));
    assert!(ctrl.runaway_deactivate(&sh, &cfg, 1_100_001, 20, false));

    // Bei 75 % Gas halbe Frist.
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(0.0, [0.0; 3]);
    stable(&mut sh);
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_000_000, 75, false));
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_050_000, 75, false));
    assert!(ctrl.runaway_deactivate(&sh, &cfg, 1_050_001, 75, false));

    // Knüppel unter 15 % bei Gas 20 %: kein stabiler Flug.
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(0.0, [0.0; 3]);
    sh.rc_deflection_abs = [0.149, 0.0, 0.0];
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_000_000, 20, false));
    assert_eq!(ctrl.runaway_deactivate_us, 0);
    // 15 % Knüppel: stabil.
    sh.rc_deflection_abs = [0.15, 0.0, 0.0];
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_000_000, 20, false));
    assert_eq!(ctrl.runaway_deactivate_us, 1_000_000);

    // Gas 40 % (Mitte) ohne Knüppel: stabil.
    let mut ctrl = ArmControl::new();
    let sh = armed_sh(0.0, [0.0; 3]);
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_000_000, 40, false));
    assert_eq!(ctrl.runaway_deactivate_us, 1_000_000);

    // PID-Summe 100.0: nicht stabil (Grenze strikt unter 100).
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(100.0, [0.0; 3]);
    stable(&mut sh);
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_000_000, 20, false));
    assert_eq!(ctrl.runaway_deactivate_us, 0);
    let mut sh99 = armed_sh(99.9, [0.0; 3]);
    stable(&mut sh99);
    assert!(!ctrl.runaway_deactivate(&sh99, &cfg, 1_000_000, 20, false));
    assert_eq!(ctrl.runaway_deactivate_us, 1_000_000);

    // Unterbrechung akkumuliert: 40 ms stabil, Pause, dann 60 ms.
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(0.0, [0.0; 3]);
    stable(&mut sh);
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_000_000, 20, false));
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_040_000, 0, false));
    assert_eq!(ctrl.runaway_accumulated_us, 40_000);
    assert_eq!(ctrl.runaway_deactivate_us, 0);
    stable(&mut sh);
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_040_000, 20, false));
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_100_000, 20, false));
    assert!(ctrl.runaway_deactivate(&sh, &cfg, 1_100_001, 20, false));

    // Temporär deaktiviert und Prävention aus blockieren.
    let mut ctrl = ArmControl::new();
    ctrl.set_runaway_disabled(true);
    let mut sh = armed_sh(0.0, [0.0; 3]);
    stable(&mut sh);
    assert!(!ctrl.runaway_deactivate(&sh, &cfg, 1_000_000, 20, false));
    assert_eq!(ctrl.runaway_deactivate_us, 0);

    let mut cfg_off = pid_cfg();
    cfg_off.runaway_takeoff_prevention = 0;
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(0.0, [0.0; 3]);
    stable(&mut sh);
    assert!(!ctrl.runaway_deactivate(&sh, &cfg_off, 1_000_000, 20, false));
}

#[test]
fn launch_update_states() {
    let mut ctrl = ArmControl::new();
    let mut sh = armed_sh(0.0, [0.0; 3]);

    // Aktiv und Gas über der Auslösegrenze: ausgelöst.
    ctrl.launch = LaunchState::Active;
    ctrl.launch_update(&mut sh, 51, 50, false);
    assert_eq!(ctrl.launch, LaunchState::Triggered);
    assert!(!sh.launch_control);

    // Gas genau an der Grenze: bleibt aktiv.
    ctrl.launch = LaunchState::Active;
    ctrl.launch_update(&mut sh, 50, 50, false);
    assert_eq!(ctrl.launch, LaunchState::Active);
    assert!(sh.launch_control);

    // Entschärft: Aktiv wird deaktiviert.
    sh.arming_flags = 0;
    ctrl.launch = LaunchState::Active;
    ctrl.launch_update(&mut sh, 0, 50, false);
    assert_eq!(ctrl.launch, LaunchState::Disabled);
    assert!(!sh.launch_control);

    // Entschärft, ausgelöst, Schalter aus, Reset erlaubt: deaktiviert.
    sh.boxes.0 = 0;
    ctrl.launch = LaunchState::Triggered;
    ctrl.launch_update(&mut sh, 0, 50, true);
    assert_eq!(ctrl.launch, LaunchState::Disabled);
    assert!(!sh.launch_control);

    // Schalter an: bleibt ausgelöst.
    sh.boxes.set(BoxId::LaunchControl as u8, true);
    ctrl.launch = LaunchState::Triggered;
    ctrl.launch_update(&mut sh, 0, 50, true);
    assert_eq!(ctrl.launch, LaunchState::Triggered);
    assert!(!sh.launch_control);

    // Reset nicht erlaubt: bleibt ausgelöst.
    sh.boxes.set(BoxId::LaunchControl as u8, false);
    ctrl.launch = LaunchState::Triggered;
    ctrl.launch_update(&mut sh, 0, 50, false);
    assert_eq!(ctrl.launch, LaunchState::Triggered);
    assert!(!sh.launch_control);

    // Deaktiviert bleibt deaktiviert.
    ctrl.launch = LaunchState::Disabled;
    sh.arming_flags = arming::ARMED;
    ctrl.launch_update(&mut sh, 99, 50, false);
    assert_eq!(ctrl.launch, LaunchState::Disabled);
    assert!(!sh.launch_control);
}
