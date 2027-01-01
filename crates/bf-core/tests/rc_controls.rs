// SPDX-License-Identifier: GPL-3.0-or-later
//! T-905: Gasstellung und Knüppelstellungen gegen den C-Code, bitgleich.
//! Throttle: 20.000 Fälle mit und ohne 3D. Knüppel: jede Kombination aus
//! `processRcStickPositions` mit Haltezeiten 499/500 ms und 50/51 ms,
//! Wiederholung nach 250 ms und vier Aufrufe für das Schalter-Aus.

use bf_config::gen_pg::{Flight3DConfig, RxConfig};
use bf_config::pg;
use bf_core::rc_controls::{throttle_low, throttle_percent, StickCommand, StickHost, Sticks};
use bf_flight::shared::{arming, disable, feature, mode, BoxId, DisarmReason, Shared};
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }
    fn bit(&mut self) -> bool {
        self.next() & 1 == 1
    }
    fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (self.next() as f32 / 18446744073709551616.0) * (hi - lo)
    }
}

#[derive(Debug, PartialEq)]
enum Ev {
    TryArm,
    ResetTrying,
    ResetArmingDisabled,
    Disarm(DisarmReason),
    Cmd(StickCommand),
}

struct Host {
    ev: Vec<Ev>,
    trying: bool,
    receiving: bool,
}

impl Host {
    fn new() -> Self {
        Self {
            ev: Vec::new(),
            trying: false,
            receiving: true,
        }
    }
}

impl StickHost for Host {
    fn try_arm(&mut self, sh: &mut Shared) {
        self.ev.push(Ev::TryArm);
        sh.arming_flags |= arming::ARMED;
        self.trying = false;
    }
    fn trying_to_arm(&self) -> bool {
        self.trying
    }
    fn reset_trying_to_arm(&mut self) {
        self.ev.push(Ev::ResetTrying);
        self.trying = false;
    }
    fn reset_arming_disabled(&mut self) {
        self.ev.push(Ev::ResetArmingDisabled);
    }
    fn disarm(&mut self, sh: &mut Shared, reason: DisarmReason) {
        self.ev.push(Ev::Disarm(reason));
        sh.arming_flags &= !arming::ARMED;
    }
    fn failsafe_receiving(&self) -> bool {
        self.receiving
    }
    fn command(&mut self, _sh: &mut Shared, c: StickCommand) {
        self.ev.push(Ev::Cmd(c));
    }
}

/// Empfängerkonfiguration mit scharfen Schwellen: LO = -1, CE = 0, HI = 1.
fn base_rx() -> RxConfig {
    let mut rx = *test_config().get::<RxConfig>();
    rx.mincheck = 1000;
    rx.maxcheck = 2000;
    rx.midrc = 1500;
    rx
}

/// Knüppelstellung: `LO` = -1, `CE` = 0, `HI` = 1 (Reihenfolge ROLL, PITCH, YAW, THR).
fn stick_vals(roll: f32, pitch: f32, yaw: f32, thr: f32) -> [f32; 4] {
    [roll, pitch, yaw, thr]
}

#[allow(clippy::too_many_arguments)]
fn drive(
    sticks: &mut Sticks,
    host: &mut Host,
    sh: &mut Shared,
    rx: &RxConfig,
    vals: [f32; 4],
    deltas: &[i32],
    gyro_cal: bool,
    profile_switch: bool,
) {
    for &d in deltas {
        let mut rc_data = [0.0f32; 18];
        rc_data[..4].copy_from_slice(&vals);
        sh.rc_data = rc_data;
        sticks.process(host, sh, rx, d, gyro_cal, profile_switch);
    }
}

/// Aufrufe zu 4 ms: nach `n` Aufrufen steht `rcDelayMs` bei `4 * (n - 1)`.
fn calls_4ms(n: usize) -> Vec<i32> {
    vec![4000; n]
}

fn cmds(host: &Host) -> Vec<StickCommand> {
    host.ev
        .iter()
        .filter_map(|e| match e {
            Ev::Cmd(c) => Some(*c),
            _ => None,
        })
        .collect()
}

/// Haltezeit 500 ms: 126 Aufrufe zu 4 ms, dann ein weiterer Aufruf.
/// 499 ms: 125 Aufrufe zu 4 ms (496) plus 3000 µs.
fn hold_500(sticks: &mut Sticks, host: &mut Host, sh: &mut Shared, rx: &RxConfig, vals: [f32; 4]) {
    drive(sticks, host, sh, rx, vals, &calls_4ms(126), false, true);
}

fn hold_499(sticks: &mut Sticks, host: &mut Host, sh: &mut Shared, rx: &RxConfig, vals: [f32; 4]) {
    let mut d = calls_4ms(125);
    d.push(3000);
    drive(sticks, host, sh, rx, vals, &d, false, true);
}

/// Haltezeit 51 ms: 13 Aufrufe zu 4 ms (48) plus 3000 µs.
/// 50 ms: 13 Aufrufe zu 4 ms (48) plus 2000 µs.
fn hold_51(sticks: &mut Sticks, host: &mut Host, sh: &mut Shared, rx: &RxConfig, vals: [f32; 4]) {
    let mut d = calls_4ms(13);
    d.push(3000);
    drive(sticks, host, sh, rx, vals, &d, false, true);
}

fn hold_50(sticks: &mut Sticks, host: &mut Host, sh: &mut Shared, rx: &RxConfig, vals: [f32; 4]) {
    let mut d = calls_4ms(13);
    d.push(2000);
    drive(sticks, host, sh, rx, vals, &d, false, true);
}

fn fresh() -> (Sticks, Host, Shared) {
    (Sticks::new(true), Host::new(), Shared::new())
}

#[test]
fn arm_stick_499_then_500() {
    let rx = base_rx();
    let (mut sticks, mut host, mut sh) = fresh();
    let vals = stick_vals(0.0, 0.0, 1.0, -1.0); // THR_LO + YAW_HI + PIT_CE + ROL_CE
    hold_499(&mut sticks, &mut host, &mut sh, &rx, vals);
    assert!(!host.ev.contains(&Ev::TryArm), "499 ms: noch kein Arm");
    drive(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        vals,
        &[4000],
        false,
        true,
    );
    assert_eq!(host.ev.iter().filter(|e| **e == Ev::TryArm).count(), 1);
    assert!(sh.armed(), "try_arm setzt ARMED");
}

#[test]
fn disarm_stick_armed() {
    let rx = base_rx();
    let (mut sticks, mut host, mut sh) = fresh();
    sh.arming_flags |= arming::ARMED;
    let vals = stick_vals(0.0, 0.0, -1.0, -1.0); // THR_LO + YAW_LO + PIT_CE + ROL_CE
    hold_499(&mut sticks, &mut host, &mut sh, &rx, vals);
    assert!(
        !host.ev.iter().any(|e| matches!(e, Ev::Disarm(_))),
        "499 ms: noch kein Disarm"
    );
    drive(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        vals,
        &[4000],
        false,
        true,
    );
    assert!(host.ev.contains(&Ev::Disarm(DisarmReason::Sticks)));
    assert!(sticks.disarm_requested);
    assert!(!sh.armed());
}

#[test]
fn disarm_stick_unarmed_repeats_after_250ms() {
    let rx = base_rx();
    let (mut sticks, mut host, mut sh) = fresh();
    sh.arming_disabled = disable::RUNAWAY_TAKEOFF | disable::CRASH_DETECTED;
    let vals = stick_vals(0.0, 0.0, -1.0, -1.0);
    hold_500(&mut sticks, &mut host, &mut sh, &rx, vals);
    assert_eq!(cmds(&host), vec![StickCommand::DisarmRepeatBeep]);
    assert_eq!(
        sh.arming_disabled, 0,
        "RUNAWAY_TAKEOFF und CRASH_DETECTED gelöscht"
    );
    // 63 Aufrufe zu 4 ms = 252 ms nach dem ersten Beep.
    drive(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        vals,
        &calls_4ms(63),
        false,
        true,
    );
    assert_eq!(
        cmds(&host),
        vec![
            StickCommand::DisarmRepeatBeep,
            StickCommand::DisarmRepeatBeep
        ],
        "Wiederholung nach 250 ms"
    );
}

#[test]
fn stick_command_disable_blocks_arm_and_commands() {
    let rx = base_rx();
    let (mut sticks, mut host, mut sh) = fresh();
    sh.boxes.set(BoxId::StickCommandDisable as u8, true);
    hold_500(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, 0.0, 1.0, -1.0),
    );
    assert!(!host.ev.contains(&Ev::TryArm));
    hold_51(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, -1.0, -1.0, -1.0),
    );
    assert!(cmds(&host).is_empty(), "Gyro-Kalibrierung blockiert");
}

#[test]
fn armed_blocks_commands() {
    let rx = base_rx();
    let (mut sticks, mut host, mut sh) = fresh();
    sh.arming_flags |= arming::ARMED;
    hold_51(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, -1.0, -1.0, -1.0),
    );
    assert!(cmds(&host).is_empty());
}

#[test]
fn commands_fire_at_51_not_at_50() {
    let rx = base_rx();
    let cases: &[([f32; 4], StickCommand)] = &[
        (
            stick_vals(0.0, -1.0, -1.0, -1.0),
            StickCommand::CalibrateGyro,
        ),
        (
            stick_vals(-1.0, 0.0, -1.0, -1.0),
            StickCommand::PidProfile(0),
        ),
        (
            stick_vals(0.0, 1.0, -1.0, -1.0),
            StickCommand::PidProfile(1),
        ),
        (
            stick_vals(1.0, 0.0, -1.0, -1.0),
            StickCommand::PidProfile(2),
        ),
        (stick_vals(1.0, -1.0, -1.0, -1.0), StickCommand::Save),
        (stick_vals(0.0, -1.0, -1.0, 1.0), StickCommand::CalibrateAcc),
        (stick_vals(0.0, -1.0, 1.0, 1.0), StickCommand::CalibrateMag),
        (stick_vals(1.0, 0.0, -1.0, 1.0), StickCommand::VtxBand(1)),
        (stick_vals(-1.0, 0.0, -1.0, 1.0), StickCommand::VtxBand(-1)),
        (stick_vals(1.0, 0.0, 1.0, 1.0), StickCommand::VtxChannel(1)),
        (
            stick_vals(-1.0, 0.0, 1.0, 1.0),
            StickCommand::VtxChannel(-1),
        ),
    ];
    for (vals, expected) in cases {
        let (mut sticks, mut host, mut sh) = fresh();
        hold_50(&mut sticks, &mut host, &mut sh, &rx, *vals);
        assert!(cmds(&host).is_empty(), "{expected:?} bei 50 ms");
        drive(
            &mut sticks,
            &mut host,
            &mut sh,
            &rx,
            *vals,
            &[1000],
            false,
            true,
        );
        assert_eq!(cmds(&host), vec![*expected], "{expected:?} bei 51 ms");
    }
}

#[test]
fn inflight_acc_calibration_needs_feature() {
    let rx = base_rx();
    let vals = stick_vals(1.0, 1.0, -1.0, -1.0); // THR_LO + YAW_LO + PIT_HI + ROL_HI
    let (mut sticks, mut host, mut sh) = fresh();
    hold_51(&mut sticks, &mut host, &mut sh, &rx, vals);
    assert!(cmds(&host).is_empty(), "ohne FEATURE_INFLIGHT_ACC_CAL");
    let (mut sticks, mut host, mut sh) = fresh();
    sh.features |= feature::INFLIGHT_ACC_CAL;
    hold_51(&mut sticks, &mut host, &mut sh, &rx, vals);
    assert_eq!(cmds(&host), vec![StickCommand::InflightAccCalibration]);
}

#[test]
fn trim_in_angle_and_rate_profile_in_acro() {
    let rx = base_rx();
    // ANGLE: Trim + Wiederholung nach 250 ms, dann SaveTrim nach Ablegen.
    let (mut sticks, mut host, mut sh) = fresh();
    sh.flight_mode = mode::ANGLE;
    let up = stick_vals(0.0, 1.0, 0.0, 1.0); // THR_HI + YAW_CE + PIT_HI + ROL_CE
    hold_51(&mut sticks, &mut host, &mut sh, &rx, up);
    assert_eq!(cmds(&host), vec![StickCommand::Trim { roll: 0, pitch: 1 }]);
    drive(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        up,
        &calls_4ms(63),
        false,
        true,
    );
    assert_eq!(
        cmds(&host),
        vec![
            StickCommand::Trim { roll: 0, pitch: 1 },
            StickCommand::Trim { roll: 0, pitch: 1 },
        ],
        "Trim wiederholt nach 250 ms"
    );
    let away = stick_vals(0.0, 0.0, 0.0, -1.0); // THR_LO
    hold_51(&mut sticks, &mut host, &mut sh, &rx, away);
    assert_eq!(
        cmds(&host),
        vec![
            StickCommand::Trim { roll: 0, pitch: 1 },
            StickCommand::Trim { roll: 0, pitch: 1 },
            StickCommand::SaveTrim,
        ],
        "SaveTrim nach Ablegen"
    );
    // ACRO: dieselben Knüppel schalten Rateprofile.
    let cases: &[([f32; 4], StickCommand)] = &[
        (stick_vals(0.0, 1.0, 0.0, 1.0), StickCommand::RateProfile(0)),
        (
            stick_vals(0.0, -1.0, 0.0, 1.0),
            StickCommand::RateProfile(1),
        ),
        (stick_vals(1.0, 0.0, 0.0, 1.0), StickCommand::RateProfile(2)),
        (
            stick_vals(-1.0, 0.0, 0.0, 1.0),
            StickCommand::RateProfile(3),
        ),
    ];
    for (vals, expected) in cases {
        let (mut sticks, mut host, mut sh) = fresh();
        hold_51(&mut sticks, &mut host, &mut sh, &rx, *vals);
        assert_eq!(cmds(&host), vec![*expected], "{expected:?}");
    }
}

#[test]
fn camera_keys_repeat_after_150ms() {
    let rx = base_rx();
    let cases: &[([f32; 4], u8, u16)] = &[
        (stick_vals(0.0, 0.0, 1.0, 0.0), 0, 0),  // ENTER
        (stick_vals(-1.0, 0.0, 0.0, 0.0), 1, 0), // LEFT
        (stick_vals(0.0, 1.0, 0.0, 0.0), 2, 0),  // UP
        (stick_vals(1.0, 0.0, 0.0, 0.0), 3, 0),  // RIGHT
        (stick_vals(0.0, -1.0, 0.0, 0.0), 4, 0), // DOWN
    ];
    for (vals, key, hold_ms) in cases {
        let (mut sticks, mut host, mut sh) = fresh();
        hold_51(&mut sticks, &mut host, &mut sh, &rx, *vals);
        let expected = StickCommand::CameraKey {
            key: *key,
            hold_ms: *hold_ms,
        };
        assert_eq!(cmds(&host), vec![expected], "{expected:?} bei 51 ms");
        // 38 Aufrufe zu 4 ms = 152 ms nach dem ersten Aufruf.
        drive(
            &mut sticks,
            &mut host,
            &mut sh,
            &rx,
            *vals,
            &calls_4ms(38),
            false,
            true,
        );
        assert_eq!(
            cmds(&host),
            vec![expected, expected],
            "{expected:?} wiederholt"
        );
    }
    // UP mit 2000 ms Haltezeit: kein repeatAfter.
    let (mut sticks, mut host, mut sh) = fresh();
    let long_up = stick_vals(0.0, 1.0, 0.0, -1.0); // THR_LO + YAW_CE + PIT_HI + ROL_CE
    hold_51(&mut sticks, &mut host, &mut sh, &rx, long_up);
    assert_eq!(
        cmds(&host),
        vec![StickCommand::CameraKey {
            key: 2,
            hold_ms: 2000
        }]
    );
}

#[test]
fn non_stick_arm_and_disarm_fourth_call() {
    let rx = base_rx();
    // ARM-Schalter an: try_arm.
    let (mut sticks, mut host, mut sh) = (Sticks::new(false), Host::new(), Shared::new());
    sh.boxes.set(BoxId::Arm as u8, true);
    sh.rc_data = [0.0; 18];
    sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    assert_eq!(host.ev, vec![Ev::TryArm]);
    // ARM-Schalter aus, scharf, Empfang gültig: Disarm erst am vierten Aufruf.
    let (mut sticks, mut host, mut sh) = (Sticks::new(false), Host::new(), Shared::new());
    sh.arming_flags |= arming::ARMED;
    host.receiving = true;
    for _ in 0..3 {
        sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    }
    assert!(
        !host.ev.iter().any(|e| matches!(e, Ev::Disarm(_))),
        "drei Aufrufe: kein Disarm"
    );
    sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    assert!(
        host.ev.contains(&Ev::Disarm(DisarmReason::Switch)),
        "vierter Aufruf: Disarm"
    );
    // Empfang ungültig und Failsafe-Schalter aus: kein Disarm.
    let (mut sticks, mut host, mut sh) = (Sticks::new(false), Host::new(), Shared::new());
    sh.arming_flags |= arming::ARMED;
    host.receiving = false;
    for _ in 0..6 {
        sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    }
    assert!(!host.ev.iter().any(|e| matches!(e, Ev::Disarm(_))));
    // Failsafe-Schalter an: Disarm am vierten Aufruf trotz ungültigem Empfang.
    let (mut sticks, mut host, mut sh) = (Sticks::new(false), Host::new(), Shared::new());
    sh.arming_flags |= arming::ARMED;
    host.receiving = false;
    sh.boxes.set(BoxId::Failsafe as u8, true);
    for _ in 0..4 {
        sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    }
    assert!(host.ev.contains(&Ev::Disarm(DisarmReason::Switch)));
}

#[test]
fn throttle_status_and_percent_match_c() {
    let fc = Fc::new();
    fc.boot(&test_config());
    let mut cfg = test_config();
    let rx_idx = pg::find(24).unwrap();
    let f3d_idx = pg::find(26).unwrap();
    let status = unsafe { fc.func::<extern "C" fn() -> u8>("calculateThrottleStatus") };
    let percent = unsafe { fc.func::<extern "C" fn() -> i8>("calculateThrottlePercent") };
    let mut rng = Rng(0x905123);
    for trial in 0..20_000 {
        let rx = cfg.get_mut::<RxConfig>();
        rx.mincheck = rng.range(900, 1100) as u16;
        rx.maxcheck = rng.range(1900, 2100) as u16;
        rx.midrc = rng.range(1400, 1600) as u16;
        let f3d = cfg.get_mut::<Flight3DConfig>();
        f3d.deadband3d_throttle = rng.range(1, 100) as u16;
        f3d.switched_mode3d = rng.bit() as u8;
        let f3d_cfg = *cfg.get::<Flight3DConfig>();
        let rx_cfg = *cfg.get::<RxConfig>();
        fc.set_pg(24, cfg.bytes(rx_idx));
        fc.set_pg(26, cfg.bytes(f3d_idx));
        let throttle = rng.f32_range(-1.2, 1.2);
        let mut rc_data = [0.0f32; 18];
        rc_data[3] = throttle;
        fc.write("rcData", rc_data);
        let features = if rng.bit() { feature::F3D } else { 0 };
        fc.write("runtimeFeatureMask", features);
        let box3d = rng.bit();
        fc.write(
            "rcModeActivationMask",
            if box3d {
                1u64 << (BoxId::Box3d as u8)
            } else {
                0
            },
        );
        let mut sh = Shared::new();
        sh.rc_data = rc_data;
        sh.features = features;
        if box3d {
            sh.boxes.set(BoxId::Box3d as u8, true);
        }
        let c_status = status();
        let rust_low = throttle_low(&sh, &rx_cfg, &f3d_cfg);
        assert_eq!(
            c_status,
            if rust_low { 0 } else { 1 },
            "Trial {trial}: calculateThrottleStatus (throttle {throttle}, mincheck {}, midrc {}, deadband {}, switched {}, f3d {}, box3d {})",
            rx_cfg.mincheck,
            rx_cfg.midrc,
            f3d_cfg.deadband3d_throttle,
            f3d_cfg.switched_mode3d,
            features != 0,
            box3d
        );
        assert_eq!(
            percent(),
            throttle_percent(&sh, &rx_cfg, &f3d_cfg),
            "Trial {trial}: calculateThrottlePercent (throttle {throttle})"
        );
    }
}

// Host, dessen try_arm nicht scharf macht und isTryingToArm=true meldet
// (C: `tryArm()` + `isTryingToArm()` -> doNotRepeat=false, Wiederholung).
struct TryingHost {
    ev: Vec<Ev>,
}
impl StickHost for TryingHost {
    fn try_arm(&mut self, _sh: &mut Shared) {
        self.ev.push(Ev::TryArm);
    }
    fn trying_to_arm(&self) -> bool {
        true
    }
    fn reset_trying_to_arm(&mut self) {
        self.ev.push(Ev::ResetTrying);
    }
    fn reset_arming_disabled(&mut self) {
        self.ev.push(Ev::ResetArmingDisabled);
    }
    fn disarm(&mut self, sh: &mut Shared, reason: DisarmReason) {
        self.ev.push(Ev::Disarm(reason));
        sh.arming_flags &= !arming::ARMED;
    }
    fn failsafe_receiving(&self) -> bool {
        true
    }
    fn command(&mut self, _sh: &mut Shared, c: StickCommand) {
        self.ev.push(Ev::Cmd(c));
    }
}

#[test]
fn arm_stick_repeats_while_trying() {
    let rx = base_rx();
    let mut sticks = Sticks::new(true);
    let mut host = TryingHost { ev: Vec::new() };
    let mut sh = Shared::new();
    let vals = stick_vals(0.0, 0.0, 1.0, -1.0);
    for _ in 0..126 {
        sh.rc_data = [0.0f32; 18];
        sh.rc_data[..4].copy_from_slice(&vals);
        sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    }
    assert_eq!(host.ev.iter().filter(|e| **e == Ev::TryArm).count(), 1);
    sh.rc_data = [0.0f32; 18];
    sh.rc_data[..4].copy_from_slice(&vals);
    sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    assert_eq!(
        host.ev.iter().filter(|e| **e == Ev::TryArm).count(),
        2,
        "isTryingToArm -> doNotRepeat=false -> Wiederholung"
    );
}

// Host, dessen try_arm nicht scharf macht (C: tryArm() bei CALIBRATING
// scharf nicht) und isTryingToArm=false meldet.
struct NoArmHost {
    ev: Vec<Ev>,
}
impl StickHost for NoArmHost {
    fn try_arm(&mut self, _sh: &mut Shared) {
        self.ev.push(Ev::TryArm);
    }
    fn trying_to_arm(&self) -> bool {
        false
    }
    fn reset_trying_to_arm(&mut self) {
        self.ev.push(Ev::ResetTrying);
    }
    fn reset_arming_disabled(&mut self) {
        self.ev.push(Ev::ResetArmingDisabled);
    }
    fn disarm(&mut self, sh: &mut Shared, reason: DisarmReason) {
        self.ev.push(Ev::Disarm(reason));
        sh.arming_flags &= !arming::ARMED;
    }
    fn failsafe_receiving(&self) -> bool {
        true
    }
    fn command(&mut self, _sh: &mut Shared, c: StickCommand) {
        self.ev.push(Ev::Cmd(c));
    }
}

#[test]
fn arm_stick_repeats_when_calibrating_and_gyro_cal_on_first_arm() {
    let rx = base_rx();
    let mut sticks = Sticks::new(true);
    let mut host = NoArmHost { ev: Vec::new() };
    let mut sh = Shared::new();
    sh.arming_disabled = disable::CALIBRATING;
    let vals = stick_vals(0.0, 0.0, 1.0, -1.0);
    for _ in 0..126 {
        sh.rc_data = [0.0f32; 18];
        sh.rc_data[..4].copy_from_slice(&vals);
        sticks.process(&mut host, &mut sh, &rx, 4000, true, true);
    }
    assert_eq!(host.ev.iter().filter(|e| **e == Ev::TryArm).count(), 1);
    sh.rc_data = [0.0f32; 18];
    sh.rc_data[..4].copy_from_slice(&vals);
    sticks.process(&mut host, &mut sh, &rx, 4000, true, true);
    assert_eq!(
        host.ev.iter().filter(|e| **e == Ev::TryArm).count(),
        2,
        "CALIBRATING + gyro_cal_on_first_arm -> Wiederholung"
    );
    // Ohne gyro_cal_on_first_arm: keine Wiederholung.
    let mut sticks = Sticks::new(true);
    let mut host = NoArmHost { ev: Vec::new() };
    let mut sh = Shared::new();
    sh.arming_disabled = disable::CALIBRATING;
    for _ in 0..126 {
        sh.rc_data = [0.0f32; 18];
        sh.rc_data[..4].copy_from_slice(&vals);
        sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    }
    assert_eq!(host.ev.iter().filter(|e| **e == Ev::TryArm).count(), 1);
    sh.rc_data = [0.0f32; 18];
    sh.rc_data[..4].copy_from_slice(&vals);
    sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    assert_eq!(
        host.ev.iter().filter(|e| **e == Ev::TryArm).count(),
        1,
        "CALIBRATING ohne gyro_cal_on_first_arm -> keine Wiederholung"
    );
}

#[test]
fn arm_stick_when_armed_resets_arming_disabled() {
    let rx = base_rx();
    let (mut sticks, mut host, mut sh) = fresh();
    sh.arming_flags |= arming::ARMED;
    hold_500(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, 0.0, 1.0, -1.0),
    );
    assert!(!host.ev.contains(&Ev::TryArm));
    assert!(host.ev.contains(&Ev::ResetArmingDisabled));
}

#[test]
fn profile_switch_off_blocks_pid_and_rate_but_not_other_commands() {
    let rx = base_rx();
    let (mut sticks, mut host, mut sh) = fresh();
    drive(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(-1.0, 0.0, -1.0, -1.0), // PID profile 0
        &calls_4ms(13),
        false,
        false,
    );
    drive(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(-1.0, 0.0, -1.0, -1.0),
        &[3000],
        false,
        false,
    );
    assert!(
        cmds(&host).is_empty(),
        "PID-Profile ohne enableStickProfileSwitch"
    );
    let (mut sticks, mut host, mut sh) = fresh();
    drive(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, 1.0, 0.0, 1.0), // Rate profile 0 (ACRO)
        &calls_4ms(13),
        false,
        false,
    );
    drive(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, 1.0, 0.0, 1.0),
        &[3000],
        false,
        false,
    );
    assert!(
        cmds(&host).is_empty(),
        "Rate-Profile ohne enableStickProfileSwitch"
    );
    let (mut sticks, mut host, mut sh) = fresh();
    drive(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, -1.0, -1.0, -1.0), // Gyro-Kalibrierung
        &calls_4ms(13),
        false,
        false,
    );
    drive(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, -1.0, -1.0, -1.0),
        &[3000],
        false,
        false,
    );
    assert_eq!(cmds(&host), vec![StickCommand::CalibrateGyro]);
}

#[test]
fn non_stick_mode_still_fires_stick_commands_when_unarmed() {
    // C: !isUsingSticksToArm-Branch endet ohne return; Gate (nicht scharf,
    // rcDelayMs > 50) lässt Knüppelbefehle durch.
    let rx = base_rx();
    let (mut sticks, mut host, mut sh) = (Sticks::new(false), Host::new(), Shared::new());
    hold_51(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, -1.0, -1.0, -1.0),
    );
    assert_eq!(cmds(&host), vec![StickCommand::CalibrateGyro]);
}

#[test]
fn switch_disarm_ticks_reset_on_arm_box() {
    let rx = base_rx();
    let (mut sticks, mut host, mut sh) = (Sticks::new(false), Host::new(), Shared::new());
    sh.arming_flags |= arming::ARMED;
    host.receiving = true;
    for _ in 0..3 {
        sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    }
    assert!(!host.ev.iter().any(|e| matches!(e, Ev::Disarm(_))));
    sh.boxes.set(BoxId::Arm as u8, true);
    sticks.process(&mut host, &mut sh, &rx, 4000, false, true); // rcDisarmTicks = 0
    sh.boxes.set(BoxId::Arm as u8, false);
    for _ in 0..3 {
        sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    }
    assert!(
        !host.ev.iter().any(|e| matches!(e, Ev::Disarm(_))),
        "Ticks nach ARM-Schalter neu zählen"
    );
    sticks.process(&mut host, &mut sh, &rx, 4000, false, true);
    assert!(host.ev.contains(&Ev::Disarm(DisarmReason::Switch)));
}

#[test]
fn save_trim_also_when_throttle_centered_after_trim() {
    let rx = base_rx();
    let (mut sticks, mut host, mut sh) = fresh();
    sh.flight_mode = mode::ANGLE;
    hold_51(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, 1.0, 0.0, 1.0),
    );
    assert_eq!(cmds(&host), vec![StickCommand::Trim { roll: 0, pitch: 1 }]);
    hold_51(
        &mut sticks,
        &mut host,
        &mut sh,
        &rx,
        stick_vals(0.0, 0.0, 0.0, 0.0),
    ); // THR_CE != THR_HI
    assert_eq!(
        cmds(&host),
        vec![
            StickCommand::Trim { roll: 0, pitch: 1 },
            StickCommand::SaveTrim
        ]
    );
}

// Knüppel-Arm gegen den C-Code (`armingFlags` via `processRcStickPositions`)
// ist mit dem aktuellen Orakel nicht treibbar: `getTaskDeltaTimeUs(TASK_SELF)`
// liest `currentTask->taskLatestDeltaTimeUs`, das nur der Scheduler setzt;
// `fly`/`bf_task` und ein direkter `scheduler()`-Aufruf setzen es nicht.
// Die Rust-Seite ist über den aufzeichnenden Host abgedeckt
// (`arm_stick_499_then_500`); das Schalter-Arm im C-Code deckt
// `bf-oracle-fc/tests/boot.rs` ab. Offener Punkt, siehe Bericht.
