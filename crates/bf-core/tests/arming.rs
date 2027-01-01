// SPDX-License-Identifier: GPL-3.0-or-later
//! `updateArmingStatus` gegen den C-Code: 2000 Zufallsfolgen mit je
//! 30 Schritten. Die Eingaben, die der Oracle nicht wechseln kann
//! (Kalibrierung, Telemetry), werden zusätzlich tabellarisch geprüft.

use bf_config::gen_pg::{
    ArmingConfig, FailsafeConfig, Flight3DConfig, MixerConfig, ModeActivationConditions,
    PidProfiles, RxConfig, SystemConfig,
};
use bf_core::arming::{ArmingInputs, ArmingStatus, CrashFlipRevert};
use bf_core::rc_modes::Conditions;
use bf_flight::shared::{arming, disable, feature, sensor, BoxId, Shared};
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

fn conditions_with(ids: &[u8]) -> Conditions {
    let mut c: Conditions = [ModeActivationConditions {
        modeId: 0,
        auxChannelIndex: 0,
        range_startStep: 0,
        range_endStep: 0,
        modeLogic: 0,
        linkedTo: 0,
    }; 20];
    for (slot, id) in ids.iter().enumerate() {
        c[slot] = mac(*id);
    }
    c
}

fn base_shared() -> Shared {
    Shared::new()
}

fn base_inputs<'a>(
    conditions: &'a Conditions,
    arming: &'a ArmingConfig,
    rx: &'a RxConfig,
    flight3d: &'a Flight3DConfig,
) -> ArmingInputs<'a> {
    ArmingInputs {
        conditions,
        arming,
        rx,
        flight3d,
        now_ms: 0,
        grace_s: 0,
        dshot: false,
        dshot_ready: true,
        dshot_telemetry_missing: false,
        bitbang_error: false,
        motor_protocol_ok: true,
        upright: true,
        gyro_calibrating: false,
        acc_calibrating: false,
        acc_calibrated: true,
        launch_angle_limit: 0,
        osd_needs_acc: false,
        failsafe_gps_rescue: false,
        using_sticks: false,
        user_disarm_requested: false,
    }
}

/// Tabellarische Prüfung der Bedingungen, die der Oracle nicht
/// wechseln kann. Jede Bedingung einmal wahr, einmal falsch.
#[test]
fn conditions_table() {
    let arming = ArmingConfig {
        gyro_cal_on_first_arm: 0,
        auto_disarm_delay: 0,
        prearm_allow_rearm: 0,
    };
    let mut rx = *test_config().get::<RxConfig>();
    rx.mincheck = 1000;
    rx.maxcheck = 2100;
    rx.midrc = 1500;
    let f3d = *test_config().get::<Flight3DConfig>();
    let cond = conditions_with(&[]);

    // THROTTLE: Gas hoch / Gas niedrig.
    let mut sh = base_shared();
    sh.rc_data[3] = 0.5;
    let mut st = ArmingStatus::default();
    let inp = base_inputs(&cond, &arming, &rx, &f3d);
    st.update(&mut sh, &inp, false);
    assert!(sh.arming_disabled & disable::THROTTLE != 0, "Gas hoch");
    sh.rc_data[3] = -1.1;
    st.update(&mut sh, &inp, false);
    assert!(sh.arming_disabled & disable::THROTTLE == 0, "Gas niedrig");

    // ANGLE: nicht aufrecht / aufrecht, Crashflip-Ausnahme.
    let mut sh = base_shared();
    let mut st = ArmingStatus::default();
    let mut inp = base_inputs(&cond, &arming, &rx, &f3d);
    inp.upright = false;
    st.update(&mut sh, &inp, false);
    assert!(sh.arming_disabled & disable::ANGLE != 0, "nicht aufrecht");
    inp.upright = true;
    st.update(&mut sh, &inp, false);
    assert!(sh.arming_disabled & disable::ANGLE == 0, "aufrecht");
    inp.upright = false;
    sh.boxes.set(BoxId::CrashFlip as u8, true);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ANGLE == 0,
        "Crashflip-Ausnahme"
    );

    // CALIBRATING: Gyro / Acc kalibriert, Sensor fehlt.
    let mut sh = base_shared();
    sh.sensors = sensor::GYRO;
    let mut st = ArmingStatus::default();
    let mut inp = base_inputs(&cond, &arming, &rx, &f3d);
    inp.gyro_calibrating = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::CALIBRATING != 0,
        "Gyro kalibriert"
    );
    inp.gyro_calibrating = false;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::CALIBRATING == 0,
        "Gyro fertig"
    );
    sh.sensors = sensor::ACC;
    inp.acc_calibrating = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::CALIBRATING != 0,
        "Acc kalibriert"
    );
    inp.acc_calibrating = false;
    st.update(&mut sh, &inp, false);
    assert!(sh.arming_disabled & disable::CALIBRATING == 0, "Acc fertig");

    // ACC_CALIBRATION: Bedingung vorhanden, kalibriert, Launch-Limit,
    // OSD, GPS Rescue.
    let mut sh = base_shared();
    sh.sensors = sensor::ACC;
    let mut st = ArmingStatus::default();
    let cond_angle = conditions_with(&[BoxId::Angle as u8]);
    let mut inp = base_inputs(&cond_angle, &arming, &rx, &f3d);
    inp.acc_calibrated = false;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ACC_CALIBRATION != 0,
        "Angle-Bedingung"
    );
    inp.acc_calibrated = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ACC_CALIBRATION == 0,
        "kalibriert"
    );

    let cond_launch = conditions_with(&[BoxId::LaunchControl as u8]);
    let mut inp = base_inputs(&cond_launch, &arming, &rx, &f3d);
    inp.acc_calibrated = false;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ACC_CALIBRATION == 0,
        "Launch ohne Limit"
    );
    inp.launch_angle_limit = 30;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ACC_CALIBRATION != 0,
        "Launch mit Limit"
    );
    inp.launch_angle_limit = 0;
    inp.osd_needs_acc = true;
    sh.features = feature::OSD;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ACC_CALIBRATION != 0,
        "OSD braucht Acc"
    );
    inp.osd_needs_acc = false;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ACC_CALIBRATION == 0,
        "OSD braucht Acc nicht"
    );
    inp.failsafe_gps_rescue = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ACC_CALIBRATION != 0,
        "GPS Rescue"
    );
    inp.failsafe_gps_rescue = false;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ACC_CALIBRATION == 0,
        "kein GPS Rescue"
    );

    // DSHOT_TELEM / DSHOT_BITBANG / MOTOR_PROTOCOL.
    let mut sh = base_shared();
    let mut st = ArmingStatus::default();
    let mut inp = base_inputs(&cond, &arming, &rx, &f3d);
    inp.dshot_telemetry_missing = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::DSHOT_TELEM != 0,
        "Telemetry fehlt"
    );
    inp.dshot_telemetry_missing = false;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::DSHOT_TELEM == 0,
        "Telemetry da"
    );
    inp.bitbang_error = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::DSHOT_BITBANG != 0,
        "Bitbang-Fehler"
    );
    inp.bitbang_error = false;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::DSHOT_BITBANG == 0,
        "Bitbang ok"
    );
    inp.motor_protocol_ok = false;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::MOTOR_PROTOCOL != 0,
        "Motor-Protokoll fehlt"
    );
    inp.motor_protocol_ok = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::MOTOR_PROTOCOL != 0,
        "MOTOR_PROTOCOL wird nie gelöscht"
    );

    // PARALYZE: gesetzt, nie gelöscht.
    let mut sh = base_shared();
    let mut st = ArmingStatus::default();
    let inp = base_inputs(&cond, &arming, &rx, &f3d);
    sh.boxes.set(BoxId::Paralyze as u8, true);
    st.update(&mut sh, &inp, false);
    assert!(sh.arming_disabled & disable::PARALYZE != 0, "Paralyze an");
    sh.boxes.set(BoxId::Paralyze as u8, false);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::PARALYZE != 0,
        "PARALYZE wird nie gelöscht"
    );

    // NOPREARM.
    let cond_pre = conditions_with(&[BoxId::Prearm as u8]);
    let mut sh = base_shared();
    let mut st = ArmingStatus::default();
    let inp = base_inputs(&cond_pre, &arming, &rx, &f3d);
    sh.boxes.set(BoxId::Prearm as u8, true);
    st.update(&mut sh, &inp, false);
    assert!(sh.arming_disabled & disable::NOPREARM == 0, "Prearm an");
    sh.boxes.set(BoxId::Prearm as u8, false);
    st.update(&mut sh, &inp, false);
    assert!(sh.arming_disabled & disable::NOPREARM != 0, "Prearm aus");
    sh.boxes.set(BoxId::Prearm as u8, true);
    sh.arming_flags |= arming::WAS_ARMED_WITH_PREARM;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::NOPREARM != 0,
        "Prearm ohne Rearm nach Prearm-Arm"
    );
    let arming_rearm = ArmingConfig {
        gyro_cal_on_first_arm: 0,
        auto_disarm_delay: 0,
        prearm_allow_rearm: 1,
    };
    let inp = base_inputs(&cond_pre, &arming_rearm, &rx, &f3d);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::NOPREARM == 0,
        "Prearm Rearm erlaubt"
    );

    // BOOT_GRACE_TIME: Zeit abgelaufen / nicht abgelaufen, DShot.
    let mut sh = base_shared();
    sh.arming_disabled = disable::BOOT_GRACE_TIME;
    let mut st = ArmingStatus::default();
    let mut inp = base_inputs(&cond, &arming, &rx, &f3d);
    inp.grace_s = 5;
    inp.now_ms = 4999;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::BOOT_GRACE_TIME != 0,
        "Grace läuft noch"
    );
    inp.now_ms = 5000;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::BOOT_GRACE_TIME == 0,
        "Grace abgelaufen"
    );
    sh.arming_disabled = disable::BOOT_GRACE_TIME;
    inp.dshot = true;
    inp.dshot_ready = false;
    inp.now_ms = 9000;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::BOOT_GRACE_TIME != 0,
        "DShot nicht bereit"
    );
    inp.dshot_ready = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::BOOT_GRACE_TIME == 0,
        "DShot bereit"
    );

    // NOT_DISARMED: Rx zurück, Schalter an / aus, Sticks.
    let mut sh = base_shared();
    let mut st = ArmingStatus::default();
    let mut inp = base_inputs(&cond, &arming, &rx, &f3d);
    sh.rx_receiving = true;
    sh.boxes.set(BoxId::Arm as u8, true);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::NOT_DISARMED != 0,
        "Rx zurück mit Schalter an"
    );
    sh.boxes.set(BoxId::Arm as u8, false);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::NOT_DISARMED == 0,
        "Schalter aus"
    );
    sh.rx_receiving = false;
    st.update(&mut sh, &inp, false);
    sh.rx_receiving = true;
    sh.boxes.set(BoxId::Arm as u8, true);
    inp.using_sticks = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::NOT_DISARMED == 0,
        "Sticks: unberührt"
    );

    // CRASHFLIP-Freigabe durch manuelles Disarm.
    let mut sh = base_shared();
    sh.arming_disabled = disable::CRASHFLIP;
    let mut st = ArmingStatus::default();
    let mut inp = base_inputs(&cond, &arming, &rx, &f3d);
    inp.user_disarm_requested = false;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::CRASHFLIP != 0,
        "kein manuelles Disarm"
    );
    inp.user_disarm_requested = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::CRASHFLIP == 0,
        "manuelles Disarm"
    );

    // ARM_SWITCH: Sperre + Schalter an, Schalter aus, Persistenz.
    let mut sh = base_shared();
    sh.rc_data[3] = 0.5;
    let mut st = ArmingStatus::default();
    let inp = base_inputs(&cond, &arming, &rx, &f3d);
    sh.boxes.set(BoxId::Arm as u8, true);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ARM_SWITCH != 0,
        "Sperre + Schalter an"
    );
    sh.rc_data[3] = -1.1;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ARM_SWITCH != 0,
        "ARM_SWITCH bleibt, solange der Schalter an ist"
    );
    sh.boxes.set(BoxId::Arm as u8, false);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ARM_SWITCH == 0,
        "Schalter aus"
    );

    // RUNAWAY_TAKEOFF / CRASH_DETECTED: nur Schalter aus löscht.
    let mut sh = base_shared();
    sh.arming_disabled = disable::RUNAWAY_TAKEOFF | disable::CRASH_DETECTED;
    let mut st = ArmingStatus::default();
    let inp = base_inputs(&cond, &arming, &rx, &f3d);
    sh.boxes.set(BoxId::Arm as u8, true);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & (disable::RUNAWAY_TAKEOFF | disable::CRASH_DETECTED) != 0,
        "Schalter an: bleibt"
    );
    sh.boxes.set(BoxId::Arm as u8, false);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & (disable::RUNAWAY_TAKEOFF | disable::CRASH_DETECTED) == 0,
        "Schalter aus: gelöscht"
    );

    // ignoreGyro: nur CALIBRATING, Gyro-Kalibrierung beim ersten Arm.
    let arming_gyro = ArmingConfig {
        gyro_cal_on_first_arm: 1,
        auto_disarm_delay: 0,
        prearm_allow_rearm: 0,
    };
    let mut sh = base_shared();
    sh.sensors = sensor::GYRO;
    sh.rc_data[3] = -1.1;
    sh.boxes.set(BoxId::Arm as u8, true);
    let mut st = ArmingStatus::default();
    let mut inp = base_inputs(&cond, &arming_gyro, &rx, &f3d);
    inp.gyro_calibrating = true;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ARM_SWITCH == 0,
        "ignoreGyro: ARM_SWITCH nicht gesetzt"
    );
    sh.rc_data[3] = 0.5;
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ARM_SWITCH != 0,
        "ignoreGyro entfällt bei anderer Sperre"
    );

    // ignoreThrottle: 3D, Box3d aus, switched_mode3d == 0.
    let mut sh = base_shared();
    sh.features = feature::F3D;
    sh.boxes.set(BoxId::Arm as u8, true);
    sh.rc_data[3] = 0.5;
    let mut st = ArmingStatus::default();
    let inp = base_inputs(&cond, &arming, &rx, &f3d);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ARM_SWITCH == 0,
        "ignoreThrottle: ARM_SWITCH nicht gesetzt"
    );
    let mut f3d_switched = *test_config().get::<Flight3DConfig>();
    f3d_switched.deadband3d_throttle = 0;
    f3d_switched.switched_mode3d = 1;
    let inp = base_inputs(&cond, &arming, &rx, &f3d_switched);
    st.update(&mut sh, &inp, false);
    assert!(
        sh.arming_disabled & disable::ARM_SWITCH != 0,
        "ignoreThrottle entfällt bei switched_mode3d"
    );

    // Schalter-Bedingungen: ALTHOLD, POSHOLD, AUTOPILOT, BOXFAILSAFE.
    let mut sh = base_shared();
    let mut st = ArmingStatus::default();
    let inp = base_inputs(&cond, &arming, &rx, &f3d);
    for (bx, flag) in [
        (BoxId::AltHold, disable::ALTHOLD),
        (BoxId::PosHold, disable::POSHOLD),
        (BoxId::Autopilot, disable::AUTOPILOT),
        (BoxId::Failsafe, disable::BOXFAILSAFE),
    ] {
        sh.boxes.set(bx as u8, true);
        st.update(&mut sh, &inp, false);
        assert!(sh.arming_disabled & flag != 0, "Schalter {bx:?} an");
        sh.boxes.set(bx as u8, false);
        st.update(&mut sh, &inp, false);
        assert!(sh.arming_disabled & flag == 0, "Schalter {bx:?} aus");
    }

    // Crashflip im scharfen Zustand.
    let mut sh = base_shared();
    sh.arming_flags = arming::ARMED;
    sh.crash_flip = true;
    let mut st = ArmingStatus::default();
    let inp = base_inputs(&cond, &arming, &rx, &f3d);
    let actions = st.update(&mut sh, &inp, false);
    assert_eq!(
        actions.crash_flip_reverted,
        CrashFlipRevert::Disarmed,
        "manueller Crashflip-Rückweg"
    );
    assert!(actions.clear_user_disarm, "clearWasLastDisarmUserRequested");
    assert!(
        sh.arming_disabled & disable::CRASHFLIP != 0,
        "CRASHFLIP gesetzt"
    );
    assert_eq!(sh.arming_flags, 0, "entschärft");
    assert!(!sh.crash_flip, "crash_flip gelöscht");

    let mut sh = base_shared();
    sh.arming_flags = arming::ARMED;
    sh.crash_flip = true;
    let mut st = ArmingStatus::default();
    let actions = st.update(&mut sh, &inp, true);
    assert_eq!(
        actions.crash_flip_reverted,
        CrashFlipRevert::SpinNormal,
        "Auto-Rearm: Drehrichtung normal"
    );
    assert!(sh.armed(), "bleibt scharf");
    assert!(!sh.crash_flip, "crash_flip gelöscht");
    assert_eq!(sh.arming_disabled, 0, "keine Sperre");

    // Warn-LED.
    let mut sh = base_shared();
    sh.rc_data[3] = 0.5;
    let mut st = ArmingStatus::default();
    let inp = base_inputs(&cond, &arming, &rx, &f3d);
    let actions = st.update(&mut sh, &inp, false);
    assert!(actions.warn_led, "Sperre: Warn-LED");
    sh.rc_data[3] = -1.1;
    let actions = st.update(&mut sh, &inp, false);
    assert!(!actions.warn_led, "keine Sperre: keine Warn-LED");
}

/// Zufallsfolgen gegen den C-Code.
#[test]
fn update_matches_c() {
    let mut rng = Rng(0x915123);
    let fc = Fc::new();
    let mut cfg = test_config();
    fc.boot(&cfg);

    // Konfigurationen, die je Folge über PG gesetzt werden.
    let arming_idx = bf_config::pg::find(16).unwrap();
    let mixer_idx = bf_config::pg::find(20).unwrap();
    let system_idx = bf_config::pg::find(18).unwrap();
    let f3d_idx = bf_config::pg::find(26).unwrap();

    let arming_cfg = *cfg.get::<ArmingConfig>();
    let rx_cfg = *cfg.get::<RxConfig>();
    let f3d_cfg = *cfg.get::<Flight3DConfig>();
    let failsafe_cfg = *cfg.get::<FailsafeConfig>();
    let pid_profile = *cfg.get_at::<PidProfiles>(0);

    let mut seen_set = [0u32; 32];
    let mut seen_unset = [0u32; 32];
    let mut seen_armed_disarm = 0u32;
    let mut seen_armed_spin = 0u32;
    let mut seen_warn = 0u32;

    for seq in 0..2000 {
        // PG-Werte für diese Folge.
        let mut arming = arming_cfg;
        arming.gyro_cal_on_first_arm = rng.bit() as u8;
        arming.prearm_allow_rearm = rng.bit() as u8;
        cfg.get_mut::<ArmingConfig>().clone_from(&arming);
        assert!(fc.set_pg(16, cfg.bytes(arming_idx)), "armingConfig");

        let mut mixer = *cfg.get::<MixerConfig>();
        mixer.crashflip_auto_rearm = rng.bit() as u8;
        cfg.get_mut::<MixerConfig>().clone_from(&mixer);
        assert!(fc.set_pg(20, cfg.bytes(mixer_idx)), "mixerConfig");
        let crashflip_auto_rearm = mixer.crashflip_auto_rearm != 0;

        let mut system = *cfg.get::<SystemConfig>();
        system.powerOnArmingGraceTime = rng.range(0, 10) as u8;
        cfg.get_mut::<SystemConfig>().clone_from(&system);
        assert!(fc.set_pg(18, cfg.bytes(system_idx)), "systemConfig");
        let grace_s = system.powerOnArmingGraceTime;

        let mut f3d = f3d_cfg;
        f3d.switched_mode3d = rng.bit() as u8;
        cfg.get_mut::<Flight3DConfig>().clone_from(&f3d);
        assert!(fc.set_pg(26, cfg.bytes(f3d_idx)), "flight3DConfig");

        // Zufällige Bedingungsliste (ohne BOXGPSRESCUE: sonst würde
        // der C-Code den GPS-Block aktivieren).
        let mut seq_conditions: Conditions = [ModeActivationConditions {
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
                seq_conditions[slot] = mac(id as u8);
                slot += 1;
            }
        }
        assert!(
            fc.set_pg(41, &encode_conditions(&seq_conditions)),
            "modeActivationConditions"
        );

        // hadRx zurücksetzen: ein Aufruf mit Rx aus und entschärft
        // (sonst nimmt der C-Code den frühen armed-return und
        // aktualisiert hadRx nicht).
        fc.write::<u8>("armingFlags", 0);
        fc.write::<bool>("core.c:crashFlipModeActive", false);
        fc.write::<bool>("rxSignalReceived", false);
        fc.call("updateArmingStatus");

        let mut status = ArmingStatus::default();
        for step in 0..30 {
            let boxes: u64 = {
                let mut m = 0u64;
                for id in [
                    BoxId::Arm,
                    BoxId::Failsafe,
                    BoxId::AltHold,
                    BoxId::PosHold,
                    // BoxId::Autopilot: `ENABLE_FLIGHT_PLAN` ist im
                    // Testziel aus, der C-Code lässt AUTOPILOT an.
                    BoxId::Prearm,
                    BoxId::Paralyze,
                    BoxId::CrashFlip,
                    BoxId::Box3d,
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
            let features =
                if rng.bit() { feature::F3D } else { 0 } | if rng.bit() { feature::OSD } else { 0 };
            let arming_flags = (rng.range(0, 7) & 0b111) as u8;
            // DSHOT_BITBANG: im Initialzustand aus, damit der C-Code
            // (falls kompiliert) das Setzen zeigen muss.
            let initial_disabled =
                (rng.next() as u32 & 0x3FFFFFFF) & !(disable::DSHOT_BITBANG | disable::AUTOPILOT);
            let crash_flip = rng.bit();
            let now_ms = rng.range(0, 20000);
            let attitude_established = rng.bit();
            let cos_tilt = rng.f32_range(-1.0, 1.0);
            let use_dshot_telemetry = rng.bit();

            fc.set_time(u64::from(now_ms) * 1000);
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

            // Eingaben aus C-Funktionen ableiten.
            let gyro_calibrating =
                !unsafe { fc.func::<extern "C" fn() -> bool>("gyroIsCalibrationComplete")() };
            let acc_calibrating =
                !unsafe { fc.func::<extern "C" fn() -> bool>("accIsCalibrationComplete")() };
            let acc_calibrated =
                unsafe { fc.func::<extern "C" fn() -> bool>("accHasBeenCalibrated")() };
            let dshot = unsafe { fc.func::<extern "C" fn() -> bool>("isMotorProtocolDshot")() };
            let dshot_ready =
                unsafe { fc.func::<extern "C" fn() -> bool>("dshotStreamingCommandsAreEnabled")() };
            let motor_protocol_ok =
                unsafe { fc.func::<extern "C" fn() -> bool>("isMotorProtocolEnabled")() };
            let dshot_telemetry_missing = use_dshot_telemetry
                && !unsafe { fc.func::<extern "C" fn() -> bool>("isDshotTelemetryActive")() };
            let upright = unsafe { fc.func::<extern "C" fn() -> bool>("isUpright")() };
            let using_sticks =
                unsafe { fc.func::<extern "C" fn() -> bool>("isUsingSticksForArming")() };
            let user_disarm_requested =
                unsafe { fc.func::<extern "C" fn() -> bool>("wasLastDisarmUserRequested")() };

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
                conditions: &seq_conditions,
                arming: &arming,
                rx: &rx_cfg,
                flight3d: &f3d,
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
                osd_needs_acc: false, // USE_OSD ist im Testziel aus
                failsafe_gps_rescue: failsafe_cfg.failsafe_procedure == 2, // FAILSAFE_PROCEDURE_GPS_RESCUE
                using_sticks,
                user_disarm_requested,
            };

            fc.call("updateArmingStatus");
            let actions = status.update(&mut sh, &inp, crashflip_auto_rearm);

            assert_eq!(
                fc.arming_disable_flags(),
                sh.arming_disabled,
                "Seq {seq}, Schritt {step}: armingDisableFlags"
            );
            assert_eq!(
                fc.read::<u8>("armingFlags"),
                sh.arming_flags,
                "Seq {seq}, Schritt {step}: armingFlags"
            );
            assert_eq!(
                fc.read::<bool>("core.c:crashFlipModeActive"),
                sh.crash_flip,
                "Seq {seq}, Schritt {step}: crashFlipModeActive"
            );
            if actions.warn_led {
                seen_warn += 1;
            }
            match actions.crash_flip_reverted {
                CrashFlipRevert::Disarmed => seen_armed_disarm += 1,
                CrashFlipRevert::SpinNormal => seen_armed_spin += 1,
                CrashFlipRevert::No => {}
            }
            for bit in 0..32 {
                let was = initial_disabled & (1u32 << bit) != 0;
                let now = sh.arming_disabled & (1u32 << bit) != 0;
                if !was && now {
                    seen_set[bit] += 1;
                }
                if was && !now {
                    seen_unset[bit] += 1;
                }
            }
            // GPS, RESC und LOAD werden im C-Code hier nicht angerührt.
            assert_eq!(
                sh.arming_disabled & (disable::GPS | disable::RESC | disable::LOAD),
                initial_disabled & (disable::GPS | disable::RESC | disable::LOAD),
                "Seq {seq}, Schritt {step}: GPS/RESC/LOAD unberührt"
            );
        }
    }

    // Setzen und Löschen, wo der Oracle beide Seiten erreichen kann.
    for flag in [
        disable::BOXFAILSAFE,
        disable::NOT_DISARMED,
        disable::THROTTLE,
        disable::ANGLE,
        disable::NOPREARM,
        disable::DSHOT_TELEM,
        disable::ALTHOLD,
        disable::POSHOLD,
        disable::ARM_SWITCH,
    ] {
        let b = flag.trailing_zeros() as usize;
        assert!(seen_set[b] > 0, "{flag:#x} wurde nie gesetzt");
        assert!(seen_unset[b] > 0, "{flag:#x} wurde nie gelöscht");
    }
    // Nur Löschen: im Simulator gilt `accHasBeenCalibrated()` immer,
    // die Kalibrierungen sind fertig, und RUNAWAY_TAKEOFF /
    // CRASH_DETECTED werden hier nur gelöscht.
    for flag in [
        disable::RUNAWAY_TAKEOFF,
        disable::CRASH_DETECTED,
        disable::BOOT_GRACE_TIME,
        disable::CALIBRATING,
        disable::ACC_CALIBRATION,
    ] {
        let b = flag.trailing_zeros() as usize;
        assert!(seen_unset[b] > 0, "{flag:#x} wurde nie gelöscht");
    }
    // Nur Setzen: PARALYZE und CRASHFLIP. MOTOR_PROTOCOL bleibt
    // unberührt, weil `isMotorProtocolEnabled()` nach dem Boot
    // immer wahr ist.
    for flag in [disable::PARALYZE, disable::CRASHFLIP] {
        let b = flag.trailing_zeros() as usize;
        assert!(seen_set[b] > 0, "{flag:#x} wurde nie gesetzt");
    }
    let mp = disable::MOTOR_PROTOCOL.trailing_zeros() as usize;
    assert_eq!(seen_set[mp], 0, "MOTOR_PROTOCOL wurde gesetzt");
    assert_eq!(seen_unset[mp], 0, "MOTOR_PROTOCOL wurde gelöscht");
    // DSHOT_BITBANG (`USE_DSHOT_BITBANG`) und AUTOPILOT
    // (`ENABLE_FLIGHT_PLAN`) sind im Testziel aus.
    for flag in [disable::DSHOT_BITBANG, disable::AUTOPILOT] {
        let b = flag.trailing_zeros() as usize;
        assert_eq!(seen_set[b], 0, "{flag:#x} wurde gesetzt");
        assert_eq!(seen_unset[b], 0, "{flag:#x} wurde gelöscht");
    }
    assert!(seen_armed_disarm > 0, "Crashflip-Disarm nie beobachtet");
    assert!(seen_armed_spin > 0, "Crashflip-SpinNormal nie beobachtet");
    assert!(seen_warn > 0, "Warn-LED nie beobachtet");
}
