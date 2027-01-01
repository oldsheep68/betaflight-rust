// SPDX-License-Identifier: GPL-3.0-or-later

use bf_config::gen_pg::RxConfig;
use bf_config::pg::Config;
use bf_flight::rc_smoothing::{RcSmoothing, RxRate};
use bf_flight::shared::{mode, Shared, THROTTLE};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

fn assert_bits(actual: f32, expected: f32, what: &str, step: usize) {
    assert_eq!(
        actual.to_bits(),
        expected.to_bits(),
        "{what} an Schritt {step}: {actual:?} != {expected:?}"
    );
}

fn boot() -> (Config, Fc) {
    let cfg = test_config();
    let fc = Fc::new();
    fc.boot(&cfg);
    (cfg, fc)
}

fn boot_with_rx(edit: impl FnOnce(&mut RxConfig)) -> (Config, Fc) {
    let mut cfg = test_config();
    edit(cfg.get_mut::<RxConfig>());
    let fc = Fc::new();
    fc.boot(&cfg);
    (cfg, fc)
}

#[derive(Debug)]
struct RateCounters {
    valid: usize,
    invalid: usize,
    should_update: usize,
}

fn step_rate(
    fc: &Fc,
    rust: &mut RxRate,
    now_us: u32,
    receiving: bool,
    frame_us: u32,
    step: usize,
    counters: &mut RateCounters,
) {
    // SAFETY: Signatur aus rc.c:280.
    let update_fn = unsafe { fc.func::<extern "C" fn(u32, bool)>("updateRcRefreshRate") };
    update_fn(now_us, receiving);
    rust.update(now_us, receiving, frame_us);
    assert_eq!(
        rust.interval_us,
        fc.read::<u16>("currentRxIntervalUs"),
        "currentRxIntervalUs an Schritt {step}"
    );
    assert_eq!(
        rust.previous_interval_us,
        fc.read::<u16>("previousRxIntervalUs"),
        "previousRxIntervalUs an Schritt {step}"
    );
    assert_bits(
        rust.rate_hz,
        fc.read::<f32>("currentRxRateHz"),
        "currentRxRateHz",
        step,
    );
    assert_eq!(
        rust.valid,
        fc.read::<bool>("isRxRateValid"),
        "isRxRateValid an Schritt {step}"
    );
    if rust.valid {
        counters.valid += 1;
    } else {
        counters.invalid += 1;
    }
    // C: `shouldUpdateSmoothing` liest `isRxReceivingSignal()` (`rxSignalReceived`).
    fc.write("rxSignalReceived", receiving);
    // SAFETY: Signatur aus rc.c:577.
    let smoothing_fn = unsafe { fc.func::<extern "C" fn() -> bool>("shouldUpdateSmoothing") };
    let c_ret = smoothing_fn();
    let r_ret = rust.should_update_smoothing(receiving);
    assert_eq!(r_ret, c_ret, "shouldUpdateSmoothing an Schritt {step}");
    if r_ret {
        counters.should_update += 1;
    }
    assert_bits(
        rust.smoothed_hz,
        fc.read::<f32>("smoothedRxRateHz"),
        "smoothedRxRateHz",
        step,
    );
}

fn run_rate_pattern(
    fc: &Fc,
    rust: &mut RxRate,
    start_us: u32,
    intervals: &[u32],
    receiving: bool,
    frame_us: u32,
    counters: &mut RateCounters,
) {
    let mut now = start_us;
    for (step, &interval) in intervals.iter().enumerate() {
        now = now.wrapping_add(interval);
        step_rate(fc, rust, now, receiving, frame_us, step, counters);
    }
}

#[test]
fn rx_rate_matches_c() {
    for (hz, interval) in [
        (50u32, 20_000u32),
        (150, 6_667),
        (250, 4_000),
        (500, 2_000),
        (1000, 1_000),
    ] {
        let (_, fc) = boot();
        let mut rust = RxRate::new();
        let mut counters = RateCounters {
            valid: 0,
            invalid: 0,
            should_update: 0,
        };
        run_rate_pattern(
            &fc,
            &mut rust,
            1_000_000,
            &[interval; 60],
            true,
            0,
            &mut counters,
        );
        assert!(counters.valid > 0, "{hz} Hz: keine gültige Rate");
        assert!(
            counters.should_update > 0,
            "{hz} Hz: shouldUpdateSmoothing nie true"
        );
        // Nach 60 Paketen muss die geglättete Rate bei der Paketrate liegen.
        let expected = 1e6 / interval as f32;
        assert!(
            (rust.smoothed_hz - expected).abs() < expected * 0.05,
            "{hz} Hz: smoothed {0} != {expected}",
            rust.smoothed_hz
        );
    }

    // ELRS-Muster: 6,7 / 6,7 / 13,3 ms.
    let (_, fc) = boot();
    let mut rust = RxRate::new();
    let mut counters = RateCounters {
        valid: 0,
        invalid: 0,
        should_update: 0,
    };
    let mut pattern: Vec<u32> = Vec::new();
    for _ in 0..20 {
        pattern.extend([6_700, 6_700, 13_300]);
    }
    run_rate_pattern(&fc, &mut rust, 1_000_000, &pattern, true, 0, &mut counters);
    assert!(
        counters.valid > 0 && counters.should_update > 0,
        "ELRS: {counters:?}"
    );

    // Ratenwechsel: 100 Hz, dann 250 Hz.
    let (_, fc) = boot();
    let mut rust = RxRate::new();
    let mut counters = RateCounters {
        valid: 0,
        invalid: 0,
        should_update: 0,
    };
    run_rate_pattern(
        &fc,
        &mut rust,
        1_000_000,
        &[10_000; 20],
        true,
        0,
        &mut counters,
    );
    run_rate_pattern(
        &fc,
        &mut rust,
        1_200_000,
        &[4_000; 20],
        true,
        0,
        &mut counters,
    );
    assert!(counters.should_update > 0, "Ratenwechsel: {counters:?}");
    assert!(
        (rust.smoothed_hz - 250.0).abs() < 12.5,
        "smoothed {0} nach Wechsel",
        rust.smoothed_hz
    );

    // Aussetzer: Signal weg, `delta` läuft weiter, danach wieder Pakete.
    let (_, fc) = boot();
    let mut rust = RxRate::new();
    let mut counters = RateCounters {
        valid: 0,
        invalid: 0,
        should_update: 0,
    };
    run_rate_pattern(
        &fc,
        &mut rust,
        1_000_000,
        &[4_000; 10],
        true,
        0,
        &mut counters,
    );
    run_rate_pattern(
        &fc,
        &mut rust,
        1_040_000,
        &[10_000; 8],
        false,
        0,
        &mut counters,
    );
    run_rate_pattern(
        &fc,
        &mut rust,
        1_120_000,
        &[4_000; 10],
        true,
        0,
        &mut counters,
    );
    assert!(counters.invalid > 0, "Aussetzer: keine ungültige Rate");
    assert!(
        counters.valid > 0 && counters.should_update > 0,
        "Aussetzer: {counters:?}"
    );
}

/// Setzt `rxRuntimeState.lastRcFrameTimeUs` über die Bytes der Struktur
/// (Offset wird durch `bf_rx_frame_time` geprüft).
fn set_frame_time(fc: &Fc, value: u32) -> usize {
    let bytes = fc.read::<[u8; 96]>("rxRuntimeState");
    for offset in [52usize, 48] {
        let mut probe = bytes;
        probe[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        fc.write("rxRuntimeState", probe);
        // SAFETY: Signatur aus shim/platform.c.
        let frame_time_fn = unsafe { fc.func::<extern "C" fn() -> u32>("bf_rx_frame_time") };
        let read_back = frame_time_fn();
        if read_back == value {
            return offset;
        }
        fc.write("rxRuntimeState", bytes);
    }
    panic!("lastRcFrameTimeUs-Offset nicht gefunden");
}

#[test]
fn rx_rate_uses_frame_time() {
    let (_, fc) = boot();
    let mut rust = RxRate::new();
    let mut counters = RateCounters {
        valid: 0,
        invalid: 0,
        should_update: 0,
    };
    let mut now = 1_000_000u32;
    let mut frame_us = 1_000_000u32;
    let mut offset = 52usize;
    for step in 0..20 {
        now = now.wrapping_add(5_000);
        frame_us = frame_us.wrapping_add(2_000); // Treiberzeit: 500 Hz, `now` läuft schneller.
        offset = set_frame_time(&fc, frame_us);
        step_rate(&fc, &mut rust, now, true, frame_us, step, &mut counters);
    }
    assert!(
        offset == 48 || offset == 52,
        "Offset von lastRcFrameTimeUs: {offset}"
    );
    assert!(
        counters.valid > 0 && counters.should_update > 0,
        "{counters:?}"
    );
    assert!(
        (rust.smoothed_hz - 500.0).abs() < 25.0,
        "smoothed {0}",
        rust.smoothed_hz
    );
}

fn set_c_cutoffs(fc: &Fc, smoothed: f32) {
    fc.write("smoothedRxRateHz", smoothed);
    let ptr = fc.addr("rcSmoothingData");
    // SAFETY: Signatur aus rc.c:340, Zeiger auf `rcSmoothingData`.
    let cutoffs_fn =
        unsafe { fc.func::<extern "C" fn(*mut core::ffi::c_void)>("rcSmoothingSetFilterCutoffs") };
    cutoffs_fn(ptr);
}

fn assert_filter_k(fc: &Fc, rust: &RcSmoothing) {
    let bytes = fc.read::<[u8; 160]>("rcSmoothingData");
    let k_at = |offset: usize| -> f32 {
        f32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    };
    // pt3Filter_t: state, state1, state2, k (16 Byte je Filter).
    for i in 0..4 {
        assert_bits(
            rust.filter_setpoint[i].k,
            k_at(12 + 16 * i),
            "filterSetpoint k",
            i,
        );
    }
    for i in 0..2 {
        assert_bits(
            rust.filter_rc_deflection[i].k,
            k_at(76 + 16 * i),
            "filterRcDeflection k",
            i,
        );
    }
    for i in 0..3 {
        assert_bits(
            rust.filter_feedforward[i].k,
            k_at(108 + 16 * i),
            "filterFeedforward k",
            i,
        );
    }
    // C speichert die Cutoffs als `uint16_t`: abgeschnitten, nicht gerundet.
    let u16_at = |offset: usize| -> u16 { u16::from_le_bytes([bytes[offset], bytes[offset + 1]]) };
    assert_eq!(
        rust.setpoint_cutoff_hz,
        u16_at(146) as f32,
        "setpointCutoffFrequency"
    );
    assert_eq!(
        rust.throttle_cutoff_hz,
        u16_at(148) as f32,
        "throttleCutoffFrequency"
    );
}

#[test]
fn smoothing_matches_c() {
    let (cfg, fc) = boot_with_rx(|rx| {
        rx.rc_smoothing = 1;
        rx.rc_smoothing_setpoint_cutoff = 0;
        rx.rc_smoothing_throttle_cutoff = 0;
        rx.rc_smoothing_auto_factor_rpy = 5;
        rx.rc_smoothing_auto_factor_throttle = 3;
    });
    let mut rust = RcSmoothing::new(cfg.get::<RxConfig>());
    let pid_dt = fc.read::<u32>("targetPidLooptime") as f32 * 1e-6;
    set_c_cutoffs(&fc, 250.0);
    rust.set_cutoffs(250.0, pid_dt);
    assert_filter_k(&fc, &rust);

    let mut rng = Rng::new(1);
    let mut sh = Shared::new();
    let (mut new_data, mut no_data, mut horizon, mut no_horizon) = (0usize, 0usize, 0usize, 0usize);
    for step in 0..200 {
        let raw = if step % 3 != 0 {
            Some([
                rng.f32_range(-600.0, 600.0),
                rng.f32_range(-600.0, 600.0),
                rng.f32_range(-600.0, 600.0),
                rng.f32_range(0.0, 1.0),
            ])
        } else {
            None
        };
        let ff = [
            rng.f32_range(-100.0, 100.0),
            rng.f32_range(-100.0, 100.0),
            rng.f32_range(-100.0, 100.0),
        ];
        let deflection = [
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
        ];
        let horizon_on = step % 2 == 0;
        if horizon_on {
            horizon += 1;
        } else {
            no_horizon += 1;
        }
        if raw.is_some() {
            new_data += 1;
        } else {
            no_data += 1;
        }

        if let Some(raw) = raw {
            fc.write("rawSetpoint", [raw[0], raw[1], raw[2]]);
            fc.write("rcCommand", [0.0, 0.0, 0.0, raw[THROTTLE]]);
        }
        fc.write("feedforwardRaw", ff);
        fc.write("rcDeflection", deflection);
        fc.write::<u16>(
            "flightModeFlags",
            if horizon_on { mode::HORIZON } else { 0 },
        );
        fc.write("isRxDataNew", raw.is_some());
        // SAFETY: Signatur aus rc.c:392.
        let smoothing_fn = unsafe { fc.func::<extern "C" fn()>("processRcSmoothingFilter") };
        smoothing_fn();

        sh.set_mode(mode::HORIZON, horizon_on);
        rust.apply(&mut sh, raw, ff, deflection);

        let c_setpoint = fc.read::<[f32; 3]>("setpointRate");
        let c_ff = fc.read::<[f32; 3]>("feedforwardSmoothed");
        let c_deflection = fc.read::<[f32; 3]>("rcDeflectionSmoothed");
        let c_throttle = fc.read::<[f32; 4]>("rcCommand")[THROTTLE];
        for axis in 0..3 {
            assert_bits(sh.setpoint[axis], c_setpoint[axis], "setpointRate", step);
            assert_bits(
                sh.feedforward[axis],
                c_ff[axis],
                "feedforwardSmoothed",
                step,
            );
            assert_bits(
                sh.rc_deflection[axis],
                c_deflection[axis],
                "rcDeflectionSmoothed",
                step,
            );
        }
        assert_bits(
            sh.rc_command[THROTTLE],
            c_throttle,
            "rcCommand[THROTTLE]",
            step,
        );
    }
    assert!(
        new_data > 0 && no_data > 0 && horizon > 0 && no_horizon > 0,
        "Zweige: {new_data} {no_data} {horizon} {no_horizon}"
    );
}

#[test]
fn smoothing_disabled_matches_c() {
    let (cfg, fc) = boot_with_rx(|rx| {
        rx.rc_smoothing = 0;
        rx.rc_smoothing_setpoint_cutoff = 40;
        rx.rc_smoothing_throttle_cutoff = 25;
    });
    let mut rust = RcSmoothing::new(cfg.get::<RxConfig>());
    let mut rng = Rng::new(2);
    let mut sh = Shared::new();
    sh.rc_command[THROTTLE] = 0.37;
    fc.write::<[f32; 4]>("rcCommand", [0.0, 0.0, 0.0, 0.37]);
    for step in 0..50 {
        let raw = [
            rng.f32_range(-600.0, 600.0),
            rng.f32_range(-600.0, 600.0),
            rng.f32_range(-600.0, 600.0),
            rng.f32_range(0.0, 1.0),
        ];
        let ff = [
            rng.f32_range(-100.0, 100.0),
            rng.f32_range(-100.0, 100.0),
            rng.f32_range(-100.0, 100.0),
        ];
        let deflection = [
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
            rng.f32_range(-1.0, 1.0),
        ];
        fc.write("rawSetpoint", [raw[0], raw[1], raw[2]]);
        fc.write("feedforwardRaw", ff);
        fc.write("rcDeflection", deflection);
        fc.write("isRxDataNew", true);
        // SAFETY: Signatur aus rc.c:392.
        let smoothing_fn = unsafe { fc.func::<extern "C" fn()>("processRcSmoothingFilter") };
        smoothing_fn();

        rust.apply(&mut sh, Some(raw), ff, deflection);

        // C gibt bei `rc_smoothing == 0` die Rohwerte zurück; das Gas bleibt.
        assert_bits(sh.setpoint[0], raw[0], "setpoint", step);
        assert_bits(sh.setpoint[1], raw[1], "setpoint", step);
        assert_bits(sh.setpoint[2], raw[2], "setpoint", step);
        assert_bits(sh.feedforward[0], ff[0], "feedforward", step);
        assert_bits(sh.feedforward[1], ff[1], "feedforward", step);
        assert_bits(sh.feedforward[2], ff[2], "feedforward", step);
        assert_bits(sh.rc_deflection[0], deflection[0], "rcDeflection", step);
        assert_bits(sh.rc_deflection[1], deflection[1], "rcDeflection", step);
        assert_bits(sh.rc_deflection[2], deflection[2], "rcDeflection", step);
        assert_bits(sh.rc_command[THROTTLE], 0.37, "Gas bleibt", step);
        assert_bits(
            fc.read::<[f32; 4]>("rcCommand")[THROTTLE],
            0.37,
            "C Gas bleibt",
            step,
        );
    }
}
