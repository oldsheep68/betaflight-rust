// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/mixer.c
//! `calculateThrottleAndCurrentMotorEndpoints` gegen C, je Takt: Gas,
//! Motorgrenzen und I-Hold nach Richtungswechsel. Eingaben werden aus dem
//! Rust-Zustand in die C-Globale geschrieben (`armingFlags`, `rcCommand`,
//! `rcModeActivationMask`, `throttleRaised`, `crashFlipModeActive`,
//! `reverseMotors`, `motorProtocolDshot`, `minMotorFrequencyHz`,
//! `batteryCellCount`, `voltageMeter`, `throttleAngleCorrection` und die
//! `mixerRuntime`-Felder), dann wird die C-Funktion aufgerufen und danach
//! `Throttle::update`.
//! `getBatterySagCellVoltage` liest `voltageMeter.sagFiltered / batteryCellCount`
//! (`src/main/sensors/battery.c:628`), daher `batteryCellCount` = 1.

use bf_common::filter::Pt1Filter;
use bf_config::gen_pg::{CustomMotorMixer, Flight3DConfig, RxConfig};
use bf_config::pg::{find, Config};
use bf_flight::mixer_init::MixerRuntime;
use bf_flight::mixer_throttle::Throttle;
use bf_flight::motor_range::MotorEndpoints;
use bf_flight::shared::{arming, Shared, THROTTLE};
use bf_oracle_fc::{flight::test_config, Fc};

const STEPS: usize = 20_000;
const BOX3D: u8 = 25; // C: BOX3D
const PG_RX: u16 = 24; // C: PG_RX_CONFIG
const PG_FLIGHT3D: u16 = 26; // C: PG_FLIGHT3D_CONFIG

type CalcFn = extern "C" fn(u32);

fn assert_f(actual: f32, c: f32, what: &str, step: usize) {
    assert_eq!(
        actual.to_bits(),
        c.to_bits(),
        "{what} an Schritt {step}: {actual:?} != {c:?}"
    );
}

fn push_pg(fc: &Fc, cfg: &Config, pgn: u16) {
    let idx = find(pgn).expect("PGN fehlt");
    assert!(
        fc.set_pg(pgn, cfg.bytes(idx)),
        "set_pg({pgn}) fehlgeschlagen"
    );
}

fn set_rx(fc: &Fc, cfg: &mut Config, midrc: u16, mincheck: u16) {
    cfg.get_mut::<RxConfig>().midrc = midrc;
    cfg.get_mut::<RxConfig>().mincheck = mincheck;
    push_pg(fc, cfg, PG_RX);
}

fn set_f3d(fc: &Fc, cfg: &mut Config, switched: u8, deadband_throttle: u16) {
    cfg.get_mut::<Flight3DConfig>().switched_mode3d = switched;
    cfg.get_mut::<Flight3DConfig>().deadband3d_throttle = deadband_throttle;
    push_pg(fc, cfg, PG_FLIGHT3D);
}

/// `MixerRuntime` wie `MixerRuntime::zero` (`src/mixer_init.rs`), dann Felder setzen.
fn base_rt() -> MixerRuntime {
    MixerRuntime {
        mixer_mode: 0,
        motor_count: 4,
        current: [CustomMotorMixer {
            throttle: 0.0,
            roll: 0.0,
            pitch: 0.0,
            yaw: 0.0,
        }; 8],
        launch: [CustomMotorMixer {
            throttle: 0.0,
            roll: 0.0,
            pitch: 0.0,
            yaw: 0.0,
        }; 8],
        feature3d_enabled: false,
        ends: MotorEndpoints {
            low: 0.25,
            high: 1.0,
            disarm: 0.1,
            deadband3d_high: 0.65,
            deadband3d_low: 0.35,
        },
        dyn_idle_max_increase: 0.0,
        dyn_idle_start_increase: 0.0,
        dyn_idle_min_rps: 0.0,
        dyn_idle_p_gain: 0.0,
        prev_min_rps: 0.0,
        dyn_idle_i_gain: 0.0,
        dyn_idle_d_gain: 0.0,
        dyn_idle_i: 0.0,
        min_rps_delay_k: 0.0,
        vbat_sag_compensation_factor: 0.0,
        vbat_full: 420.0,
        vbat_range_to_compensate: 100.0,
        rpm_limiter_rpm_limit: 0.0,
        rpm_limiter_throttle_scale: 0.0,
        rpm_limiter_initial_throttle_scale: 0.0,
        rpm_limiter_p_gain: 0.0,
        rpm_limiter_i_gain: 0.0,
        rpm_limiter_d_gain: 0.0,
        rpm_limiter_i: 0.0,
        rpm_limiter_average_rpm_filter: Pt1Filter::new(0.0),
        rpm_limiter_throttle_scale_offset_filter: Pt1Filter::new(0.0),
        ez_landing_threshold: 0.0,
        ez_landing_limit: 0.0,
        ez_landing_speed: 0.0,
    }
}

fn set_rt_fields(fc: &Fc, rt: &MixerRuntime) {
    fc.set_field(
        "mixerRuntime.feature3dEnabled",
        rt.feature3d_enabled as u8 as f64,
    );
    fc.set_field("mixerRuntime.motorOutputLow", rt.ends.low as f64);
    fc.set_field("mixerRuntime.motorOutputHigh", rt.ends.high as f64);
    fc.set_field(
        "mixerRuntime.deadbandMotor3dHigh",
        rt.ends.deadband3d_high as f64,
    );
    fc.set_field(
        "mixerRuntime.deadbandMotor3dLow",
        rt.ends.deadband3d_low as f64,
    );
    fc.set_field(
        "mixerRuntime.dynIdleMaxIncrease",
        rt.dyn_idle_max_increase as f64,
    );
    fc.set_field(
        "mixerRuntime.dynIdleStartIncrease",
        rt.dyn_idle_start_increase as f64,
    );
    fc.set_field("mixerRuntime.dynIdleMinRps", rt.dyn_idle_min_rps as f64);
    fc.set_field("mixerRuntime.dynIdlePGain", rt.dyn_idle_p_gain as f64);
    fc.set_field("mixerRuntime.prevMinRps", rt.prev_min_rps as f64);
    fc.set_field("mixerRuntime.dynIdleIGain", rt.dyn_idle_i_gain as f64);
    fc.set_field("mixerRuntime.dynIdleDGain", rt.dyn_idle_d_gain as f64);
    fc.set_field("mixerRuntime.dynIdleI", rt.dyn_idle_i as f64);
    fc.set_field("mixerRuntime.minRpsDelayK", rt.min_rps_delay_k as f64);
    fc.set_field(
        "mixerRuntime.vbatSagCompensationFactor",
        rt.vbat_sag_compensation_factor as f64,
    );
    fc.set_field("mixerRuntime.vbatFull", rt.vbat_full as f64);
    fc.set_field(
        "mixerRuntime.vbatRangeToCompensate",
        rt.vbat_range_to_compensate as f64,
    );
}

/// C-Eingaben aus dem Rust-Zustand schreiben (ohne `pidData`, das separat gesetzt wird).
fn set_c_inputs(fc: &Fc, rt: &MixerRuntime, sh: &Shared, dshot: bool, sag_filtered: u16) {
    set_rt_fields(fc, rt);
    fc.write::<u8>("armingFlags", sh.arming_flags);
    fc.write::<[f32; 4]>("rcCommand", sh.rc_command);
    fc.write::<[u32; 3]>(
        "rcModeActivationMask",
        [sh.boxes.0 as u32, (sh.boxes.0 >> 32) as u32, 0],
    );
    fc.write::<bool>("core.c:throttleRaised", sh.throttle_raised);
    fc.write::<bool>("core.c:crashFlipModeActive", sh.crash_flip);
    fc.write::<bool>("rc.c:reverseMotors", sh.motors_reversed);
    fc.write::<bool>("motor.c:motorProtocolDshot", dshot);
    fc.write::<f32>("dshot.c:minMotorFrequencyHz", sh.min_motor_hz);
    fc.write::<u8>("battery.c:batteryCellCount", 1);
    // `voltageMeter_t`: displayFiltered, voltageStablePrevFiltered,
    // voltageStableLastUpdate (u32), voltageStableBits, unfiltered,
    // sagFiltered, lowVoltageCutoff.
    let mut vm = [0u8; 16];
    vm[12] = sag_filtered as u8;
    vm[13] = (sag_filtered >> 8) as u8;
    fc.write::<[u8; 16]>("battery.c:voltageMeter", vm);
    fc.write::<i32>(
        "mixer.c:throttleAngleCorrection",
        sh.throttle_angle_correction,
    );
}

/// C-Funktion aufrufen und Ausgaben mit Rust vergleichen.
fn run_and_compare(fc: &Fc, th: &Throttle, sh: &Shared, rt: &MixerRuntime, step: usize) {
    assert_f(
        th.throttle,
        fc.read::<f32>("mixer.c:throttle"),
        "throttle",
        step,
    );
    assert_f(
        th.rc_throttle,
        fc.read::<f32>("mixer.c:rcThrottle"),
        "rcThrottle",
        step,
    );
    assert_f(
        sh.rc_throttle,
        fc.read::<f32>("mixer.c:rcThrottle"),
        "sh.rc_throttle",
        step,
    );
    assert_f(
        th.output_min,
        fc.read::<f32>("mixer.c:motorOutputMin"),
        "motorOutputMin",
        step,
    );
    assert_f(
        th.range_min,
        fc.read::<f32>("mixer.c:motorRangeMin"),
        "motorRangeMin",
        step,
    );
    assert_f(
        th.range_max,
        fc.read::<f32>("mixer.c:motorRangeMax"),
        "motorRangeMax",
        step,
    );
    assert_f(
        th.output_range,
        fc.read::<f32>("mixer.c:motorOutputRange"),
        "motorOutputRange",
        step,
    );
    assert_eq!(
        th.mix_sign,
        fc.read::<i8>("mixer.c:motorOutputMixSign"),
        "motorOutputMixSign an Schritt {step}"
    );
    assert_f(
        rt.prev_min_rps,
        fc.field("mixerRuntime.prevMinRps") as f32,
        "prevMinRps",
        step,
    );
    assert_f(
        rt.dyn_idle_i,
        fc.field("mixerRuntime.dynIdleI") as f32,
        "dynIdleI",
        step,
    );
    for axis in 0..3 {
        assert_f(
            sh.pid[axis].i,
            fc.field(&format!("pidData[{axis}].I")) as f32,
            "pidData.I",
            step,
        );
    }
}

fn calc_fn(fc: &Fc) -> CalcFn {
    unsafe { fc.func::<CalcFn>("mixer.c:calculateThrottleAndCurrentMotorEndpoints") }
}

#[test]
fn normal_non3d() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    set_rx(&fc, &mut cfg, 1500, 1100);
    set_f3d(&fc, &mut cfg, 0, 200);
    let calc = calc_fn(&fc);
    let mut rt = base_rt();
    let mut sh = Shared::new();
    let mut th = Throttle::new();
    for i in 0..STEPS {
        sh.arming_flags = arming::ARMED;
        sh.rc_command[THROTTLE] = ((i * 37) % 1001) as f32 / 1000.0;
        sh.throttle_angle_correction = ((i % 101) as i32) - 50;
        sh.min_motor_hz = 0.0;
        sh.sag_cell_voltage = 400;
        set_c_inputs(&fc, &rt, &sh, false, 400);
        let now = 1_000_000 + (i as u32) * 1000;
        calc(now);
        th.update(
            &mut rt,
            &mut sh,
            cfg.get::<Flight3DConfig>(),
            1500,
            1100,
            false,
            now,
        );
        run_and_compare(&fc, &th, &sh, &rt, i);
    }
    assert_eq!(th.mix_sign, 1);
}

#[test]
fn dynamic_idle_before_and_after_takeoff() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    set_rx(&fc, &mut cfg, 1500, 1100);
    set_f3d(&fc, &mut cfg, 0, 200);
    let calc = calc_fn(&fc);
    let mut rt = base_rt();
    rt.dyn_idle_min_rps = 200.0;
    rt.dyn_idle_p_gain = 0.01;
    rt.dyn_idle_i_gain = 0.001;
    rt.dyn_idle_d_gain = 0.005;
    rt.dyn_idle_max_increase = 0.4;
    rt.dyn_idle_start_increase = 0.1;
    rt.min_rps_delay_k = 0.5;
    let mut sh = Shared::new();
    let mut th = Throttle::new();
    let mut positive_ticks = 0usize;
    for i in 0..STEPS {
        sh.arming_flags = arming::ARMED;
        sh.rc_command[THROTTLE] = 0.3;
        sh.throttle_raised = i >= STEPS / 2;
        // Vor dem Abheben stehen die Motoren (minRps 0); danach steigt die Drehzahl.
        sh.min_motor_hz = if i < STEPS / 2 {
            0.0
        } else {
            ((i - STEPS / 2) as f32 / 2000.0 * 250.0).min(250.0)
        };
        sh.sag_cell_voltage = 400;
        set_c_inputs(&fc, &rt, &sh, true, 400);
        let now = 1_000_000 + (i as u32) * 1000;
        calc(now);
        th.update(
            &mut rt,
            &mut sh,
            cfg.get::<Flight3DConfig>(),
            1500,
            1100,
            true,
            now,
        );
        run_and_compare(&fc, &th, &sh, &rt, i);
        if th.motor_range_min_increase > 0.0 {
            positive_ticks += 1;
        }
    }
    assert!(positive_ticks > 1000, "Dynamisches Idle muss eingreifen");
    // Nach dem Abheben (minRps 250 > dynIdleMinRps 200) fällt der Increase wieder auf 0.
    assert_eq!(th.motor_range_min_increase, 0.0);
    assert_eq!(th.range_min, rt.ends.low);
}

#[test]
fn voltage_compensation() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    set_rx(&fc, &mut cfg, 1500, 1100);
    set_f3d(&fc, &mut cfg, 0, 200);
    let calc = calc_fn(&fc);
    let mut rt = base_rt();
    rt.vbat_sag_compensation_factor = 0.5;
    rt.vbat_full = 420.0;
    rt.vbat_range_to_compensate = 100.0;
    let mut sh = Shared::new();
    let mut th = Throttle::new();
    let mut reduced_ticks = 0usize;
    for i in 0..STEPS {
        sh.arming_flags = arming::ARMED;
        sh.rc_command[THROTTLE] = 0.5;
        // Zellspannung von 420 auf 320 0,01 V.
        let sag = 420u16 - ((i * 10 / 2000) as u16).min(100);
        sh.sag_cell_voltage = sag; // batteryCellCount = 1, sagFiltered / 1
        set_c_inputs(&fc, &rt, &sh, false, sag);
        let now = 1_000_000 + (i as u32) * 1000;
        calc(now);
        th.update(
            &mut rt,
            &mut sh,
            cfg.get::<Flight3DConfig>(),
            1500,
            1100,
            false,
            now,
        );
        run_and_compare(&fc, &th, &sh, &rt, i);
        if th.range_max < rt.ends.high {
            reduced_ticks += 1;
        }
    }
    assert!(
        reduced_ticks > 0,
        "Spannungskompensation muss range_max senken"
    );
    assert!(th.range_max < rt.ends.high);
}

#[test]
fn three_d_both_deadband_types() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    set_rx(&fc, &mut cfg, 1500, 1100);
    let calc = calc_fn(&fc);
    let mut rt = base_rt();
    rt.feature3d_enabled = true;
    let mut sh = Shared::new();
    let mut th = Throttle::new();
    let mut sign_changes = 0usize;
    let mut prev_sign = th.mix_sign;
    let mut pid_zero_ticks = 0usize;
    for i in 0..STEPS {
        let phase_b = i >= STEPS / 2;
        if i == STEPS / 2 {
            // Zweiter Deadband-Typ: BOX3D / switched_mode3d, mincheck-Hälfte.
            set_f3d(&fc, &mut cfg, 1, 200);
        } else if i == 0 {
            // Erster Deadband-Typ: deadband3d_throttle, kein BOX3D.
            set_f3d(&fc, &mut cfg, 0, 200);
        }
        sh.arming_flags = if i < 100 { 0 } else { arming::ARMED };
        sh.rc_command[THROTTLE] = ((i * 53) % 2001) as f32 / 1000.0 - 1.0;
        sh.boxes.set(BOX3D, phase_b);
        sh.motors_reversed = phase_b && i % 2 == 0;
        sh.crash_flip = false;
        // I vor jedem Takt neu setzen, damit der I-Hold sichtbar wird.
        for axis in sh.pid.iter_mut() {
            axis.i = 3.0;
        }
        for axis in 0..3 {
            fc.set_field(&format!("pidData[{axis}].I"), 3.0);
        }
        set_c_inputs(&fc, &rt, &sh, phase_b, 400);
        let now = 1_000_000 + (i as u32) * 1000;
        calc(now);
        th.update(
            &mut rt,
            &mut sh,
            cfg.get::<Flight3DConfig>(),
            1500,
            1100,
            phase_b,
            now,
        );
        run_and_compare(&fc, &th, &sh, &rt, i);
        if th.mix_sign != prev_sign {
            sign_changes += 1;
            prev_sign = th.mix_sign;
        }
        if sh.pid[0].i == 0.0 {
            pid_zero_ticks += 1;
        }
    }
    assert!(sign_changes > 100, "3D-Zweige müssen mehrfach wechseln");
    assert!(
        pid_zero_ticks > 0,
        "I-Hold nach Richtungswechsel muss wirken"
    );
}

#[test]
fn reversal_iterm_hold_250ms() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    set_rx(&fc, &mut cfg, 1500, 1100);
    set_f3d(&fc, &mut cfg, 1, 200);
    let calc = calc_fn(&fc);
    let mut rt = base_rt();
    rt.feature3d_enabled = true;
    let mut sh = Shared::new();
    sh.boxes.set(BOX3D, true);
    let mut th = Throttle::new();
    let mut zero_ticks = 0usize;
    let mut flipped_at: Option<usize> = None;
    for i in 0..STEPS {
        sh.arming_flags = arming::ARMED;
        sh.rc_command[THROTTLE] = if i < 5000 { 1.0 } else { -1.0 };
        for axis in sh.pid.iter_mut() {
            axis.i = 3.0;
        }
        for axis in 0..3 {
            fc.set_field(&format!("pidData[{axis}].I"), 3.0);
        }
        set_c_inputs(&fc, &rt, &sh, false, 400);
        let now = 1_000_000 + (i as u32) * 1000;
        calc(now);
        th.update(
            &mut rt,
            &mut sh,
            cfg.get::<Flight3DConfig>(),
            1500,
            1100,
            false,
            now,
        );
        run_and_compare(&fc, &th, &sh, &rt, i);
        if i == 5000 && th.mix_sign == -1 && flipped_at.is_none() {
            flipped_at = Some(i);
        }
        if sh.pid[0].i == 0.0 {
            zero_ticks += 1;
        }
    }
    assert_eq!(flipped_at, Some(5000));
    // 250 ms bei 1 ms Takt: 250 Ticks nach dem Startwechsel (0 -> 1) plus
    // 250 Ticks nach dem Wechsel bei Schritt 5000.
    assert_eq!(
        zero_ticks, 500,
        "I-Hold muss 250 ms pro Richtungswechsel dauern"
    );
}

#[test]
fn clock_overflow() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    set_rx(&fc, &mut cfg, 1500, 1100);
    set_f3d(&fc, &mut cfg, 1, 200);
    let calc = calc_fn(&fc);
    let mut rt = base_rt();
    rt.feature3d_enabled = true;
    let mut sh = Shared::new();
    sh.boxes.set(BOX3D, true);
    let mut th = Throttle::new();
    let mut zero_ticks = 0usize;
    for i in 0..STEPS {
        sh.arming_flags = arming::ARMED;
        sh.rc_command[THROTTLE] = if i < 100 { 1.0 } else { -1.0 };
        for axis in sh.pid.iter_mut() {
            axis.i = 3.0;
        }
        for axis in 0..3 {
            fc.set_field(&format!("pidData[{axis}].I"), 3.0);
        }
        set_c_inputs(&fc, &rt, &sh, false, 400);
        // Uhr startet knapp vor dem Überlauf und läuft über u32::MAX.
        let now = u32::MAX.wrapping_sub(100).wrapping_add((i as u32) * 1000);
        calc(now);
        th.update(
            &mut rt,
            &mut sh,
            cfg.get::<Flight3DConfig>(),
            1500,
            1100,
            false,
            now,
        );
        run_and_compare(&fc, &th, &sh, &rt, i);
        if sh.pid[0].i == 0.0 {
            zero_ticks += 1;
        }
    }
    // Startwechsel (0 -> 1) ab Schritt 0 und Wechsel bei Schritt 100 überlappen:
    // der zweite setzt reversalTimeUs neu, Hold läuft bis Schritt 350.
    assert_eq!(
        zero_ticks, 350,
        "I-Hold über den Uhr-Überlauf muss 250 ms dauern"
    );
}

/// Crash-Flip in 3D (`|| isCrashFlipModeActive()` im ersten Zweig) und in
/// Nicht-3D (`motorRangeMax = isCrashFlipModeActive() ? high : …`).
/// Von den Bestandstests nicht abgedeckt.
#[test]
fn crash_flip_paths() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    set_rx(&fc, &mut cfg, 1500, 1100);
    set_f3d(&fc, &mut cfg, 1, 200);
    let calc = calc_fn(&fc);
    let mut rt = base_rt();
    let mut sh = Shared::new();
    let mut th = Throttle::new();

    // Phase A: 3D mit Crash-Flip. Der erste Zweig muss INVERTED waehlen,
    // auch wenn das Gas im NORMAL-Bereich liegt.
    rt.feature3d_enabled = true;
    sh.boxes.set(BOX3D, true);
    for i in 0..2000usize {
        sh.arming_flags = arming::ARMED;
        sh.crash_flip = true;
        sh.motors_reversed = false;
        sh.rc_command[THROTTLE] = ((i * 37) % 2001) as f32 / 1000.0 - 1.0;
        let dshot = i % 2 == 0;
        for axis in sh.pid.iter_mut() {
            axis.i = 3.0;
        }
        for axis in 0..3 {
            fc.set_field(&format!("pidData[{axis}].I"), 3.0);
        }
        set_c_inputs(&fc, &rt, &sh, dshot, 400);
        let now = 1_000_000 + (i as u32) * 1000;
        calc(now);
        th.update(
            &mut rt,
            &mut sh,
            cfg.get::<Flight3DConfig>(),
            1500,
            1100,
            dshot,
            now,
        );
        run_and_compare(&fc, &th, &sh, &rt, i);
        assert_eq!(
            th.mix_sign, -1,
            "Crash-Flip muss INVERTED erzwingen (Schritt {i})"
        );
    }

    // Phase B: Nicht-3D mit Spannungsausgleich am vollen Akku. Ohne
    // Crash-Flip senkt die Daempfung range_max, mit Crash-Flip bleibt es
    // motorOutputHigh.
    rt.feature3d_enabled = false;
    rt.vbat_sag_compensation_factor = 0.5;
    rt.vbat_full = 420.0;
    rt.vbat_range_to_compensate = 100.0;
    for i in 0..2000usize {
        sh.arming_flags = arming::ARMED;
        sh.crash_flip = i >= 1000;
        sh.rc_command[THROTTLE] = 0.5;
        sh.sag_cell_voltage = 420;
        for axis in sh.pid.iter_mut() {
            axis.i = 3.0;
        }
        for axis in 0..3 {
            fc.set_field(&format!("pidData[{axis}].I"), 3.0);
        }
        set_c_inputs(&fc, &rt, &sh, false, 420);
        let now = 5_000_000 + (i as u32) * 1000;
        calc(now);
        th.update(
            &mut rt,
            &mut sh,
            cfg.get::<Flight3DConfig>(),
            1500,
            1100,
            false,
            now,
        );
        run_and_compare(&fc, &th, &sh, &rt, i);
        if sh.crash_flip {
            assert_eq!(
                th.range_max, rt.ends.high,
                "Crash-Flip muss range_max auf high halten (Schritt {i})"
            );
        } else {
            assert!(
                th.range_max < rt.ends.high,
                "Ohne Crash-Flip muss die Daempfung wirken (Schritt {i})"
            );
        }
    }
}

/// midrc/mincheck-Extreme im 3D-Switched-Mode: Ganzzahldivision
/// `(mincheck - 1000) / 2` (mincheck 999 ergibt 0, nicht -0,5), umgekehrtes
/// Totband (mincheck 900) und beide Eingangsbereiche 0 (mincheck 2000:
/// Division durch null, inf/NaN muessen bitgleich bleiben).
#[test]
fn midrc_mincheck_extremes() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    set_f3d(&fc, &mut cfg, 1, 200);
    let calc = calc_fn(&fc);
    let mut rt = base_rt();
    rt.feature3d_enabled = true;
    let mut sh = Shared::new();
    sh.boxes.set(BOX3D, true);
    let mut th = Throttle::new();
    let cases = [
        (1200u16, 1100u16),
        (1500, 900),
        (1500, 999),
        (1500, 1000),
        (1500, 2000),
        (1800, 1050),
    ];
    let mut step = 0usize;
    for (midrc, mincheck) in cases {
        set_rx(&fc, &mut cfg, midrc, mincheck);
        for i in 0..=400usize {
            sh.arming_flags = arming::ARMED;
            sh.crash_flip = false;
            sh.motors_reversed = false;
            // Sweep von -1,0 bis 1,0 inklusive exakt 0,0 und 1,0.
            sh.rc_command[THROTTLE] = (i as f32 - 200.0) / 200.0;
            let dshot = i % 2 == 0;
            for axis in sh.pid.iter_mut() {
                axis.i = 3.0;
            }
            for axis in 0..3 {
                fc.set_field(&format!("pidData[{axis}].I"), 3.0);
            }
            set_c_inputs(&fc, &rt, &sh, dshot, 400);
            let now = 10_000_000 + (step as u32) * 1000;
            calc(now);
            th.update(
                &mut rt,
                &mut sh,
                cfg.get::<Flight3DConfig>(),
                midrc,
                mincheck,
                dshot,
                now,
            );
            run_and_compare(&fc, &th, &sh, &rt, step);
            step += 1;
        }
    }
}

/// Exakte Totband-Grenzen: `<=`/`>=` an deadBandLow/deadBandHigh und am
/// gespeicherten rcThrottlePrevious, dazu die Disarmed-Regel
/// (`rcThrottlePrevious = midThrottle`). Die Grenzen werden mit denselben
/// Helpers wie in `Throttle::update` gerechnet, also bitgleich.
#[test]
fn deadband_boundary_equality() {
    let mut cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    set_rx(&fc, &mut cfg, 1500, 1100);
    set_f3d(&fc, &mut cfg, 0, 200);
    let calc = calc_fn(&fc);
    let mut rt = base_rt();
    rt.feature3d_enabled = true;
    let mut sh = Shared::new();
    let mut th = Throttle::new();

    let mid = bf_flight::shared::rc_us_to_throttle(1500.0);
    let off = bf_flight::shared::rc_us_span_to_throttle(200.0);
    let low = mid - off;
    let high = mid + off;

    // (rc_command, armed, erwartetes mix_sign)
    let script: &[(f32, bool, i8)] = &[
        (high, true, 1),         // NORMAL, previous = high
        (low, true, -1),         // exakt low: `<=` waehlt INVERTED
        (mid, true, -1),         // previous == low: `<=` waehlt INVERTED_TO_DEADBAND
        (high, true, 1),         // exakt high: `>=` waehlt NORMAL
        (mid, true, 1),          // previous == high > low: NORMAL_TO_DEADBAND
        (low - 0.001, true, -1), // knapp unter low: INVERTED, previous = low - 0,001
        (mid, false, 1),         // disarmed setzt previous = mid: NORMAL_TO_DEADBAND
        (mid, true, 1),          // previous bleibt mid > low: NORMAL_TO_DEADBAND
        (high + 0.001, true, 1), // knapp ueber high: NORMAL
        (low + 0.001, true, 1),  // im Totband, previous > low: NORMAL_TO_DEADBAND
    ];
    for (i, &(rc, armed, want_sign)) in script.iter().enumerate() {
        sh.arming_flags = if armed { arming::ARMED } else { 0 };
        sh.crash_flip = false;
        sh.motors_reversed = false;
        sh.rc_command[THROTTLE] = rc;
        for axis in sh.pid.iter_mut() {
            axis.i = 3.0;
        }
        for axis in 0..3 {
            fc.set_field(&format!("pidData[{axis}].I"), 3.0);
        }
        set_c_inputs(&fc, &rt, &sh, false, 400);
        let now = 20_000_000 + (i as u32) * 1000;
        calc(now);
        th.update(
            &mut rt,
            &mut sh,
            cfg.get::<Flight3DConfig>(),
            1500,
            1100,
            false,
            now,
        );
        run_and_compare(&fc, &th, &sh, &rt, i);
        assert_eq!(th.mix_sign, want_sign, "mix_sign an Schritt {i}");
    }
}
