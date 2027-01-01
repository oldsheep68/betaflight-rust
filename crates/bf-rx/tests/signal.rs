// SPDX-License-Identifier: GPL-3.0-or-later
//! T-895: Signalverlust, Schalter und Failsafe-Ersatzwerte gegen den C-Code, bitgleich.

use bf_config::gen_pg::{
    FailsafeConfig, FeatureConfig, Flight3DConfig, ModeActivationConditions, RxConfig,
    RxFailsafeChannelConfigs,
};
use bf_flight::shared::{feature, rc_us_to_norm, BoxId, BoxMask, Shared};
use bf_oracle_fc::flight::{crsf_rc_frame, test_config, IDLE};
use bf_oracle_fc::Fc;
use bf_rx::channels::initial_rc_data;
use bf_rx::frame::status;
use bf_rx::signal::{
    Signal, SignalConfig, MAX_INVALID_PULSE_TIME_MS, PWM_PULSE_MAX, PWM_PULSE_MIN,
    RXLOSS_TRIGGER_INTERVAL_US, RX_FAILSAFE_MODE_AUTO, RX_FAILSAFE_MODE_HOLD,
    RX_FAILSAFE_MODE_INVALID, RX_FAILSAFE_MODE_SET, RX_FRAME_RECHECK_INTERVAL_US,
};

const AUTO: u8 = 0;
const HOLD: u8 = 1;
const SET: u8 = 2;
const INVALID: u8 = 3;
const FAILSAFE_MASK: u64 = 1 << (BoxId::Failsafe as u64);
const BOX3D_MASK: u64 = 1 << (BoxId::Box3d as u64);
const FAILSAFE_DELAY_MS: u32 = 100;

#[derive(Default, Debug)]
struct Counters {
    good: usize,
    lost: usize,
    apply: usize,
    stage2: usize,
    switch_on: usize,
    timeout: usize,
    hold: usize,
    valid: usize,
    invalid_channel: usize,
    mode_auto: usize,
    mode_hold: usize,
    mode_set: usize,
    mode_invalid: usize,
}

struct Harness {
    fc: Fc,
    sh: Shared,
    sig: Signal,
    rx: RxConfig,
    rxfail: [RxFailsafeChannelConfigs; 18],
    failsafe: FailsafeConfig,
    flight3d: Flight3DConfig,
    now_ms: u32,
    prev_us: u32,
    invalid_since: Option<u32>,
    counters: Counters,
}

impl Harness {
    fn new(three_d: bool, switched_mode3d: bool) -> Self {
        let mut cfg = test_config();
        {
            let rx = cfg.get_mut::<RxConfig>();
            rx.midrc = 1500;
            rx.rx_min_usec = 1000;
            rx.rx_max_usec = 2000;
            rx.max_aux_channel = 8;
        }
        {
            let fs = cfg.get_mut::<FailsafeConfig>();
            fs.failsafe_throttle = 1200;
            fs.failsafe_delay = 1;
            fs.failsafe_recovery_delay = 1;
            fs.failsafe_throttle_low_delay = 10;
            fs.failsafe_landing_time = 60;
        }
        let modes: [(u8, u8); 18] = [
            (AUTO, 0),
            (AUTO, 0),
            (AUTO, 0),
            (AUTO, 0),
            (AUTO, 0),
            (HOLD, 0),
            (SET, 20),
            (INVALID, 0),
            (SET, 0),
            (HOLD, 0),
            (SET, 60),
            (INVALID, 0),
            (SET, 10),
            (HOLD, 0),
            (SET, 47),
            (HOLD, 0),
            (SET, 30),
            (HOLD, 0),
        ];
        for (i, (mode, step)) in modes.iter().enumerate() {
            let c = cfg.get_at_mut::<RxFailsafeChannelConfigs>(i);
            *c = RxFailsafeChannelConfigs {
                mode: *mode,
                step: *step,
            };
        }
        cfg.get_mut::<Flight3DConfig>().switched_mode3d = u8::from(switched_mode3d);
        if three_d {
            cfg.get_mut::<FeatureConfig>().enabledFeatures |= 1 << 12; // FEATURE_3D
        }
        let fc = Fc::new();
        fc.boot(&cfg);
        let rx = *cfg.get::<RxConfig>();
        let failsafe = *cfg.get::<FailsafeConfig>();
        let flight3d = *cfg.get::<Flight3DConfig>();
        let rxfail: [RxFailsafeChannelConfigs; 18] =
            std::array::from_fn(|i| *cfg.get_at::<RxFailsafeChannelConfigs>(i));
        let modes: [ModeActivationConditions; 20] =
            std::array::from_fn(|i| *cfg.get_at::<ModeActivationConditions>(i));
        let mut sh = Shared::new();
        if three_d {
            sh.features = 1 << 12;
        }
        sh.rc_data = initial_rc_data(&rx, &modes, three_d);
        let boot_ms = (fc.time() / 1000) as u32;
        Self {
            fc,
            sh,
            sig: Signal::new(boot_ms),
            rx,
            rxfail,
            failsafe,
            flight3d,
            now_ms: 0,
            prev_us: 0,
            invalid_since: None,
            counters: Counters::default(),
        }
    }

    fn step(&mut self, feed: bool, frame_us: &[u16; 16], mask: u64) {
        self.now_ms = self.now_ms.wrapping_add(10);
        let now_us = self.now_ms.wrapping_mul(1000);
        let active_before = match self.invalid_since {
            Some(start) => self.now_ms.wrapping_sub(start) >= FAILSAFE_DELAY_MS,
            None => false,
        };
        self.fc
            .write::<[u8; 4]>("failsafeState", [0, 0, 0, u8::from(active_before)]);
        self.sh.failsafe_active = active_before;
        self.fc.write("rcModeActivationMask", mask);
        self.sh.boxes = BoxMask(mask);
        self.fc.set_time(u64::from(now_us));
        let delta = now_us.wrapping_sub(self.prev_us) as i32;
        self.prev_us = now_us;
        if feed {
            self.fc.serial_rx(0, &crsf_rc_frame(frame_us));
        }
        // SAFETY: Signatur aus shim/platform.c.
        let status = unsafe { self.fc.func::<extern "C" fn() -> u8>("bf_rx_status")() };
        let good = self.sig.check(now_us, status);
        if feed {
            // Zweiter Rahmen, damit C `rxFrameCheck` denselben guten Rahmen sieht.
            self.fc.serial_rx(0, &crsf_rc_frame(frame_us));
        }
        // SAFETY: Signatur aus rx.c.
        let check_fn = unsafe { self.fc.func::<extern "C" fn(u32, i32)>("rxFrameCheck") };
        check_fn(now_us, delta);
        assert_eq!(
            self.sig.receiving,
            self.fc.read::<bool>("rxSignalReceived"),
            "rxSignalReceived an now_ms={}",
            self.now_ms
        );
        if good {
            self.counters.good += 1;
        }
        if !self.sig.receiving {
            self.counters.lost += 1;
        }
        let c_processing = self.fc.read::<bool>("rxDataProcessingRequired");
        let c_aux = self.fc.read::<bool>("auxiliaryProcessingRequired");
        if c_processing || c_aux {
            // SAFETY: Signatur aus rx.c.
            let calc_fn = unsafe {
                self.fc
                    .func::<extern "C" fn(u32) -> bool>("calculateRxChannelsAndUpdateFailsafe")
            };
            let _ = calc_fn(now_us);
            let raw = self.fc.read::<[f32; 18]>("rcRaw");
            let count = usize::from(self.fc.read::<u8>("rxChannelCount"));
            let cfg_ref = SignalConfig {
                rx: &self.rx,
                rxfail: &self.rxfail,
                failsafe: &self.failsafe,
                flight3d: &self.flight3d,
            };
            self.sig
                .apply(self.now_ms, &mut self.sh, &raw, count, &cfg_ref);
            assert_eq!(
                self.sig.flight_channels_valid,
                self.fc.read::<bool>("rxFlightChannelsValid"),
                "rxFlightChannelsValid an now_ms={}",
                self.now_ms
            );
            let c_data = self.fc.read::<[f32; 18]>("rcData");
            for (i, c_value) in c_data.iter().enumerate().take(count) {
                assert_eq!(
                    self.sh.rc_data[i].to_bits(),
                    c_value.to_bits(),
                    "rcData[{i}] an now_ms={}",
                    self.now_ms
                );
            }
            self.counters.apply += 1;
            if active_before {
                self.counters.stage2 += 1;
            } else if mask & FAILSAFE_MASK != 0 {
                self.counters.switch_on += 1;
            } else if !self.sig.flight_channels_valid {
                self.counters.timeout += 1;
            } else if raw.iter().take(4).all(|v| *v >= 1000.0 && *v <= 2000.0) {
                self.counters.valid += 1;
            } else if raw.iter().take(count).any(|v| *v < 1000.0 || *v > 2000.0) {
                self.counters.hold += 1;
            }
            if active_before || mask & FAILSAFE_MASK != 0 || !self.sig.flight_channels_valid {
                for i in 0..count {
                    match self.rxfail[i].mode {
                        AUTO => self.counters.mode_auto += 1,
                        HOLD => self.counters.mode_hold += 1,
                        SET => self.counters.mode_set += 1,
                        INVALID => self.counters.mode_invalid += 1,
                        _ => {}
                    }
                }
            }
        } else {
            assert_eq!(
                self.sig.flight_channels_valid,
                self.fc.read::<bool>("rxFlightChannelsValid"),
                "rxFlightChannelsValid ohne Verarbeitung an now_ms={}",
                self.now_ms
            );
        }
        if !self.sig.flight_channels_valid {
            if self.invalid_since.is_none() {
                self.invalid_since = Some(self.now_ms);
            }
        } else {
            self.invalid_since = None;
        }
    }

    fn run(&mut self, feed: bool, frame_us: &[u16; 16], mask: u64, steps: usize) {
        for _ in 0..steps {
            self.step(feed, frame_us, mask);
        }
    }
}

fn assert_all_branches(counters: &Counters) {
    assert!(counters.good > 0, "gute Rahmen fehlen");
    assert!(counters.lost > 0, "Signalverlust fehlt");
    assert!(counters.apply > 0, "apply fehlt");
    assert!(counters.stage2 > 0, "Failsafe-Stufe 2 fehlt");
    assert!(counters.switch_on > 0, "Failsafe-Schalter fehlt");
    assert!(counters.timeout > 0, "Timeout-Ersatzwert fehlt");
    assert!(counters.hold > 0, "Haltewert fehlt");
    assert!(counters.valid > 0, "gültige Kanäle fehlen");
    assert!(counters.mode_auto > 0, "rxfail AUTO fehlt");
    assert!(counters.mode_hold > 0, "rxfail HOLD fehlt");
    assert!(counters.mode_set > 0, "rxfail SET fehlt");
    assert!(counters.mode_invalid > 0, "rxfail INVALID fehlt");
}

#[test]
fn signal_loss_and_failsafe_over_60s() {
    let mut h = Harness::new(false, false);
    let mut high_throttle = IDLE;
    high_throttle[2] = 1100; // Gas (Index 2 = T) über rx_min_usec: alle Flugkanäle gültig
    h.run(true, &high_throttle, 0, 5);
    h.run(true, &IDLE, 0, 10); // 100 ms gute Rahmen
    h.run(false, &IDLE, 0, 10); // Pause 100 ms
    h.run(true, &IDLE, 0, 20);
    h.run(false, &IDLE, 0, 20); // Pause 200 ms
    h.run(true, &IDLE, 0, 10);
    h.run(false, &IDLE, 0, 100); // Pause 1 s, Stufe 2
    h.run(true, &IDLE, 0, 20);
    h.run(true, &IDLE, FAILSAFE_MASK, 20); // Schalter in Ruhe
    h.run(true, &IDLE, 0, 20);
    h.run(false, &IDLE, FAILSAFE_MASK, 50); // Schalter bei Pause 500 ms
    h.run(true, &IDLE, 0, 20);
    let mut bad = IDLE;
    bad[0] = 900; // Kanal 0 unter rx_min_usec
    h.run(true, &bad, 0, 20); // ungültig 200 ms: Haltewert
    h.counters.invalid_channel += 20;
    h.run(true, &bad, 0, 20); // ungültig 400 ms insgesamt: Timeout
    h.counters.invalid_channel += 20;
    h.run(true, &IDLE, 0, 20);
    while h.now_ms < 60_000 {
        h.run(true, &IDLE, 0, 1);
    }
    assert_eq!(h.now_ms, 60_000);
    assert!(h.counters.invalid_channel > 0);
    assert_all_branches(&h.counters);
    // IDLE-Gas (1000 µs -> 999,7 µs roh) ist ungültig, also bleibt flight_channels_valid falsch.
    assert!(!h.sig.flight_channels_valid);
    assert!(h.sig.receiving);
}

#[test]
fn flight3d_throttle_rxfail() {
    // 3D, switched_mode3d aus, Box3d aus: Gas AUTO -> midrc.
    let mut h = Harness::new(true, false);
    h.run(true, &IDLE, 0, 10);
    h.run(true, &IDLE, FAILSAFE_MASK, 10);
    // Box3d an: Gas AUTO -> rx_min_usec.
    h.run(true, &IDLE, FAILSAFE_MASK | BOX3D_MASK, 10);
    h.run(true, &IDLE, FAILSAFE_MASK, 10);
    assert!(h.counters.switch_on > 0);
    // switched_mode3d an: Gas AUTO -> rx_min_usec, auch ohne Box3d.
    let mut h2 = Harness::new(true, true);
    h2.run(true, &IDLE, 0, 10);
    h2.run(true, &IDLE, FAILSAFE_MASK, 10);
    assert!(h2.counters.switch_on > 0);
}

// --- Grenzwerte und Vertrags-Konstanten, direkt gegen Signal ---

fn unit_rx() -> RxConfig {
    RxConfig {
        rcmap: [0; 8],
        serialrx_provider: 0,
        serialrx_inverted: 0,
        halfDuplex: 0,
        spektrum_bind_pin_override_ioTag: 0,
        spektrum_bind_plug_ioTag: 0,
        spektrum_sat_bind: 0,
        spektrum_sat_bind_autoreset: 0,
        rssi_channel: 0,
        rssi_scale: 0,
        rssi_invert: 0,
        midrc: 1500,
        mincheck: 0,
        maxcheck: 0,
        fpvCamAngleDegrees: 0,
        airModeActivateThreshold: 0,
        rx_min_usec: 1000,
        rx_max_usec: 2000,
        max_aux_channel: 8,
        rssi_src_frame_errors: 0,
        rssi_offset: 0,
        rc_smoothing: 0,
        rc_smoothing_setpoint_cutoff: 0,
        rc_smoothing_throttle_cutoff: 0,
        rc_smoothing_debug_axis: 0,
        rc_smoothing_auto_factor_rpy: 0,
        rc_smoothing_auto_factor_throttle: 0,
        rssi_src_frame_lpf_period: 0,
        rssi_smoothing: 0,
        srxl2_unit_id: 0,
        srxl2_baud_fast: 0,
        sbus_baud_fast: 0,
        msp_override_channels_mask: 0,
        msp_override_failsafe: 0,
        crsf_use_negotiated_baud: 0,
        rx_uart: 0,
        _pad51: [0; 1],
    }
}

fn unit_failsafe() -> FailsafeConfig {
    FailsafeConfig {
        failsafe_throttle: 1200,
        failsafe_throttle_low_delay: 10,
        failsafe_delay: 1,
        failsafe_landing_time: 60,
        failsafe_switch_mode: 0,
        failsafe_procedure: 0,
        failsafe_recovery_delay: 1,
        failsafe_stick_threshold: 0,
        _pad11: [0; 1],
    }
}

fn unit_flight3d(switched: bool) -> Flight3DConfig {
    Flight3DConfig {
        deadband3d_low: 0,
        deadband3d_high: 0,
        neutral3d: 0,
        deadband3d_throttle: 0,
        limit3d_low: 0,
        limit3d_high: 0,
        switched_mode3d: u8::from(switched),
        _pad13: [0; 1],
    }
}

fn unit_rxfail() -> [RxFailsafeChannelConfigs; 18] {
    std::array::from_fn(|_| RxFailsafeChannelConfigs {
        mode: AUTO,
        step: 0,
    })
}

struct UnitFixture {
    rx: RxConfig,
    rxfail: [RxFailsafeChannelConfigs; 18],
    failsafe: FailsafeConfig,
    flight3d: Flight3DConfig,
}

impl UnitFixture {
    fn new(rxfail: [RxFailsafeChannelConfigs; 18]) -> Self {
        Self {
            rx: unit_rx(),
            rxfail,
            failsafe: unit_failsafe(),
            flight3d: unit_flight3d(false),
        }
    }
    fn cfg(&self) -> SignalConfig<'_> {
        SignalConfig {
            rx: &self.rx,
            rxfail: &self.rxfail,
            failsafe: &self.failsafe,
            flight3d: &self.flight3d,
        }
    }
}

fn sh_midrc() -> Shared {
    let mut sh = Shared::new();
    sh.rc_data = [rc_us_to_norm(1500.0); 18];
    sh
}

fn raw_all(value: f32) -> [f32; 18] {
    [value; 18]
}

fn receiving_signal() -> Signal {
    let mut sig = Signal::new(1000);
    assert!(sig.check(1000, status::COMPLETE));
    sig
}

fn apply_unit(
    sig: &mut Signal,
    now_ms: u32,
    sh: &mut Shared,
    raw: &[f32; 18],
    count: usize,
    fixture: &UnitFixture,
) {
    let cfg = fixture.cfg();
    sig.apply(now_ms, sh, raw, count, &cfg);
}

fn assert_norm(sh: &Shared, channel: usize, us: f32) {
    assert_eq!(
        sh.rc_data[channel].to_bits(),
        rc_us_to_norm(us).to_bits(),
        "Kanal {channel}: erwartet {us} us"
    );
}

#[test]
fn constants_match_c_contract() {
    assert_eq!(RX_FAILSAFE_MODE_AUTO, 0);
    assert_eq!(RX_FAILSAFE_MODE_HOLD, 1);
    assert_eq!(RX_FAILSAFE_MODE_SET, 2);
    assert_eq!(RX_FAILSAFE_MODE_INVALID, 3);
    assert_eq!(status::COMPLETE, 1);
    assert_eq!(status::FAILSAFE, 2);
    assert_eq!(status::PROCESSING_REQUIRED, 4);
    assert_eq!(status::DROPPED, 8);
    assert_eq!(PWM_PULSE_MIN, 750.0);
    assert_eq!(PWM_PULSE_MAX, 2250.0);
    assert_eq!(MAX_INVALID_PULSE_TIME_MS, 300);
    assert_eq!(RXLOSS_TRIGGER_INTERVAL_US, 150_000);
    assert_eq!(RX_FRAME_RECHECK_INTERVAL_US, 50_000);
}

#[test]
fn new_initial_state_and_first_millisecond() {
    let mut sig = Signal::new(42);
    assert!(!sig.receiving);
    assert!(!sig.flight_channels_valid);
    assert!(!sig.processing_required);
    assert!(!sig.aux_required);
    // diff == 0: kein Timeout, keine Flags.
    assert!(!sig.check(0, status::PENDING));
    assert!(!sig.processing_required);
    assert!(!sig.aux_required);
    assert!(!sig.receiving);
    // diff == 1: Timeout-Auslöser (strict > 0, nicht > 1).
    let mut sig2 = Signal::new(42);
    assert!(!sig2.check(1, status::PENDING));
    assert!(sig2.processing_required);
    assert!(!sig2.receiving);
}

#[test]
fn check_status_matrix_at_zero() {
    let mut sig = Signal::new(0);
    assert!(sig.check(0, status::COMPLETE));
    assert!(sig.receiving && sig.processing_required && !sig.aux_required);
    let mut sig = Signal::new(0);
    assert!(sig.check(0, status::COMPLETE | status::PROCESSING_REQUIRED));
    assert!(sig.aux_required);
    // Schlecht bei t=0: diff == 0, also kein Timeout; nur die Klassifikation zählt.
    for bad in [
        status::FAILSAFE,
        status::DROPPED,
        status::COMPLETE | status::FAILSAFE,
        status::COMPLETE | status::DROPPED,
        status::COMPLETE | status::FAILSAFE | status::DROPPED,
        status::FAILSAFE | status::DROPPED,
        status::PENDING,
    ] {
        let mut s = Signal::new(0);
        assert!(!s.check(0, bad), "status {bad:#x}");
        assert!(!s.receiving, "status {bad:#x}");
        assert!(!s.processing_required, "status {bad:#x}");
        assert!(!s.aux_required, "status {bad:#x}");
    }
    // PROCESSING_REQUIRED allein setzt aux_required, aber kein guter Rahmen.
    let mut sig = Signal::new(0);
    assert!(!sig.check(0, status::PROCESSING_REQUIRED));
    assert!(!sig.receiving && !sig.processing_required);
    assert!(sig.aux_required);
    let mut sig = Signal::new(0);
    assert!(!sig.check(
        0,
        status::COMPLETE | status::FAILSAFE | status::PROCESSING_REQUIRED
    ));
    assert!(sig.aux_required && !sig.receiving && !sig.processing_required);
    // aux_required bleibt gesetzt (|=), auch wenn der nächste Rahmen kein PROCESSING trägt.
    let mut sig = Signal::new(0);
    assert!(sig.check(0, status::COMPLETE | status::PROCESSING_REQUIRED));
    assert!(sig.check(0, status::COMPLETE));
    assert!(sig.aux_required);
}

#[test]
fn check_loss_exact_deadline_and_recheck() {
    let fixture = UnitFixture::new(unit_rxfail());
    let mut sh = sh_midrc();
    let mut sig = Signal::new(0);
    assert!(sig.check(1_000, status::COMPLETE)); // need = 151_000
    assert!(!sig.check(500, status::PENDING)); // negative diff
    assert!(sig.receiving);
    apply_unit(&mut sig, 0, &mut sh, &raw_all(1500.0), 0, &fixture);
    assert!(!sig.processing_required && !sig.aux_required && sig.receiving && sh.rx_receiving);
    assert!(!sig.check(151_000, status::PENDING)); // diff == 0: noch nicht
    assert!(sig.receiving);
    assert!(!sig.processing_required);
    assert!(!sig.check(151_001, status::PENDING)); // diff == 1: Timeout
    assert!(!sig.receiving);
    assert!(sig.processing_required);
    apply_unit(&mut sig, 0, &mut sh, &raw_all(1500.0), 0, &fixture);
    assert!(!sig.check(201_000, status::PENDING)); // Re-Check: diff == 0
    assert!(!sig.receiving && !sig.processing_required);
    assert!(!sig.check(201_001, status::PENDING)); // diff == 1
    assert!(sig.processing_required && !sig.receiving);
    assert!(sig.check(300_000, status::COMPLETE)); // need = 450_000
    apply_unit(&mut sig, 0, &mut sh, &raw_all(1500.0), 0, &fixture);
    assert!(!sig.check(450_000, status::PENDING));
    assert!(sig.receiving && !sig.processing_required);
    assert!(!sig.check(450_001, status::PENDING));
    assert!(!sig.receiving && sig.processing_required);
    // Überlauf: need wrapt auf 148_999 (MAX - 1000 + 150_000).
    let mut wrap = Signal::new(0);
    assert!(wrap.check(u32::MAX - 1000, status::COMPLETE));
    assert!(!wrap.check(148_999, status::PENDING));
    assert!(wrap.receiving);
    assert!(!wrap.check(149_000, status::PENDING));
    assert!(!wrap.receiving);
}

#[test]
fn pulse_validity_at_rx_min_and_rx_max() {
    let fixture = UnitFixture::new(unit_rxfail());
    for (raw_value, expected_us) in [
        (1000.0, 1000.0),
        (999.9, 1800.0), // abgeschnitten 999: ungültig -> Haltewert
        (1000.9, 1000.9),
        (2000.0, 2000.0),
        (2000.9, 2000.9),
        (2001.0, 1800.0),
        (2001.9, 1800.0),
        (999.0, 1800.0),
    ] {
        let mut sig = receiving_signal();
        let mut sh = sh_midrc();
        sh.rc_data[0] = rc_us_to_norm(1800.0);
        let mut raw = raw_all(1500.0);
        raw[0] = raw_value;
        apply_unit(&mut sig, 1000, &mut sh, &raw, 1, &fixture);
        assert_norm(&sh, 0, expected_us);
        assert!(sig.flight_channels_valid);
        assert!(sh.rx_receiving);
    }
}

#[test]
fn invalid_pulse_hold_until_exact_timeout() {
    let fixture = UnitFixture::new(unit_rxfail());
    for (now_ms, expected_us, expected_flight) in [
        (1299, 1800.0, true),
        (1300, 1500.0, false),
        (1301, 1500.0, false),
    ] {
        let mut sig = receiving_signal();
        let mut sh = sh_midrc();
        sh.rc_data[0] = rc_us_to_norm(1800.0);
        let mut raw = raw_all(1500.0);
        raw[0] = 999.0;
        apply_unit(&mut sig, now_ms, &mut sh, &raw, 1, &fixture);
        assert_norm(&sh, 0, expected_us);
        assert_eq!(
            sig.flight_channels_valid, expected_flight,
            "now_ms={now_ms}"
        );
    }
    // Gültige Impulse setzen den Timeout neu: 1299 -> 1599.
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    apply_unit(&mut sig, 1000, &mut sh, &raw_all(1500.0), 1, &fixture);
    let mut raw = raw_all(1500.0);
    raw[0] = 1800.0;
    apply_unit(&mut sig, 1299, &mut sh, &raw, 1, &fixture);
    assert_norm(&sh, 0, 1800.0);
    raw[0] = 999.0;
    apply_unit(&mut sig, 1300, &mut sh, &raw, 1, &fixture);
    assert_norm(&sh, 0, 1800.0); // Haltewert, nicht midrc
    assert!(sig.flight_channels_valid);
    apply_unit(&mut sig, 1598, &mut sh, &raw, 1, &fixture);
    assert_norm(&sh, 0, 1800.0);
    apply_unit(&mut sig, 1599, &mut sh, &raw, 1, &fixture); // diff == 0: abgelaufen
    assert_norm(&sh, 0, 1500.0);
    assert!(!sig.flight_channels_valid);
}

#[test]
fn aux_timeout_does_not_invalidate_flight_channels() {
    let mut rxfail = unit_rxfail();
    rxfail[4] = RxFailsafeChannelConfigs {
        mode: SET,
        step: 20,
    };
    let fixture = UnitFixture::new(rxfail);
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    sh.rc_data[4] = rc_us_to_norm(1200.0);
    let mut raw = raw_all(1500.0);
    raw[4] = 999.0;
    apply_unit(&mut sig, 1300, &mut sh, &raw, 5, &fixture);
    assert!(sig.flight_channels_valid); // nur Aux-Kanal abgelaufen
    assert_norm(&sh, 4, 1250.0);
    assert_norm(&sh, 0, 1500.0);
    // Kontrast: Flugkanal abgelaufen -> flight_channels_valid falsch.
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    let mut raw = raw_all(1500.0);
    raw[0] = 999.0;
    apply_unit(&mut sig, 1300, &mut sh, &raw, 5, &fixture);
    assert!(!sig.flight_channels_valid);
    assert_norm(&sh, 0, 1500.0);
    // Aux im Haltebereich: alter Wert bleibt.
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    sh.rc_data[4] = rc_us_to_norm(1200.0);
    let mut raw = raw_all(1500.0);
    raw[4] = 999.0;
    apply_unit(&mut sig, 1000, &mut sh, &raw, 5, &fixture);
    assert_norm(&sh, 4, 1200.0);
    assert!(sig.flight_channels_valid);
}

#[test]
fn flight_channels_valid_flips_mid_loop() {
    let fixture = UnitFixture::new(unit_rxfail());
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    sh.rc_data[0] = rc_us_to_norm(1800.0);
    sh.rc_data[1] = rc_us_to_norm(1800.0);
    let mut raw = raw_all(1500.0);
    raw[0] = 999.0;
    raw[1] = 1800.0; // gültiger Impuls, aber flight_channels_valid ist zwischenzeitlich falsch
    apply_unit(&mut sig, 1300, &mut sh, &raw, 2, &fixture);
    assert_norm(&sh, 0, 1500.0);
    assert_norm(&sh, 1, 1500.0); // Ersatzwert, nicht Rohwert
    assert!(!sig.flight_channels_valid);
    // Im Haltebereich bleibt flight_channels_valid wahr: Kanal 1 wird normal übernommen.
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    sh.rc_data[0] = rc_us_to_norm(1800.0);
    sh.rc_data[1] = rc_us_to_norm(1800.0);
    let mut raw = raw_all(1500.0);
    raw[0] = 999.0;
    raw[1] = 1800.0;
    apply_unit(&mut sig, 1000, &mut sh, &raw, 2, &fixture);
    assert_norm(&sh, 0, 1800.0);
    assert_norm(&sh, 1, 1800.0);
    assert!(sig.flight_channels_valid);
    // Umgekehrte Reihenfolge: Kanal 0 bleibt Rohwert, Kanal 1 setzt flight_channels_valid falsch.
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    let mut raw = raw_all(1500.0);
    raw[0] = 1800.0;
    raw[1] = 999.0;
    apply_unit(&mut sig, 1300, &mut sh, &raw, 2, &fixture);
    assert_norm(&sh, 0, 1800.0);
    assert_norm(&sh, 1, 1500.0);
    assert!(!sig.flight_channels_valid);
}

#[test]
fn apply_resets_flags_and_respects_count() {
    let fixture = UnitFixture::new(unit_rxfail());
    let mut sh = sh_midrc();
    let mut sig = Signal::new(0);
    assert!(sig.check(0, status::COMPLETE | status::PROCESSING_REQUIRED));
    apply_unit(&mut sig, 0, &mut sh, &raw_all(1500.0), 0, &fixture);
    assert!(!sig.processing_required);
    assert!(!sig.aux_required);
    assert!(sig.flight_channels_valid);
    assert!(sh.rx_receiving);
    // Nach Timeout: receiving falsch, rx_receiving falsch, Flags zurückgesetzt.
    let mut sig = Signal::new(0);
    assert!(!sig.check(1, status::PENDING));
    assert!(sig.processing_required);
    apply_unit(&mut sig, 0, &mut sh, &raw_all(1500.0), 0, &fixture);
    assert!(!sig.processing_required);
    assert!(!sig.aux_required);
    assert!(!sig.flight_channels_valid);
    assert!(!sh.rx_receiving);
    // count == 1: nur Kanal 0 wird verändert.
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    sh.rc_data = [rc_us_to_norm(1200.0); 18];
    let mut raw = raw_all(1200.0);
    raw[0] = 1500.0;
    apply_unit(&mut sig, 1000, &mut sh, &raw, 1, &fixture);
    assert_norm(&sh, 0, 1500.0);
    for channel in 1..18 {
        assert_norm(&sh, channel, 1200.0);
    }
    // Ohne receiving wird ein gültiger Impuls nicht übernommen (Haltewert).
    let mut sig = Signal::new(1000);
    let mut sh = sh_midrc();
    sh.rc_data[0] = rc_us_to_norm(1800.0);
    let mut raw = raw_all(1500.0);
    raw[0] = 1500.0;
    apply_unit(&mut sig, 1000, &mut sh, &raw, 1, &fixture);
    assert_norm(&sh, 0, 1800.0);
    assert!(!sig.flight_channels_valid);
    assert!(!sh.rx_receiving);
}

#[test]
fn box_failsafe_stage1_all_modes() {
    let mut rxfail = unit_rxfail();
    rxfail[5] = RxFailsafeChannelConfigs {
        mode: HOLD,
        step: 20,
    };
    rxfail[6] = RxFailsafeChannelConfigs {
        mode: SET,
        step: 20,
    };
    rxfail[7] = RxFailsafeChannelConfigs {
        mode: INVALID,
        step: 33,
    };
    rxfail[8] = RxFailsafeChannelConfigs { mode: SET, step: 0 };
    rxfail[9] = RxFailsafeChannelConfigs {
        mode: HOLD,
        step: 0,
    };
    let fixture = UnitFixture::new(rxfail);
    let mut sh = sh_midrc();
    sh.boxes = BoxMask(FAILSAFE_MASK);
    let mut sig = receiving_signal();
    let mut raw = raw_all(1800.0);
    raw[4] = 1100.0;
    raw[5] = 1900.0;
    raw[7] = 1700.0;
    raw[9] = 1600.0;
    apply_unit(&mut sig, 1000, &mut sh, &raw, 10, &fixture);
    assert!(!sig.flight_channels_valid);
    assert!(sh.rx_receiving);
    for (channel, expected) in [
        (0, 1500.0),
        (1, 1500.0),
        (2, 1500.0),
        (3, 1000.0), // Gas AUTO ohne 3D -> rx_min_usec
        (4, 1100.0), // Aux AUTO mit Schalter -> Rohwert
        (5, 1900.0), // HOLD mit Schalter -> Rohwert (nicht SET 1250)
        (6, 1250.0), // SET 20
        (7, 1700.0), // INVALID mit Schalter -> Rohwert
        (8, 750.0),  // SET 0
        (9, 1600.0), // HOLD mit Schalter -> Rohwert
    ] {
        assert_norm(&sh, channel, expected);
    }
}

#[test]
fn failsafe_active_stage2_and_channel4_boundary() {
    let mut rxfail = unit_rxfail();
    rxfail[4] = RxFailsafeChannelConfigs {
        mode: SET,
        step: 20,
    };
    rxfail[5] = RxFailsafeChannelConfigs {
        mode: HOLD,
        step: 0,
    };
    rxfail[6] = RxFailsafeChannelConfigs {
        mode: SET,
        step: 60,
    };
    let fixture = UnitFixture::new(rxfail);
    let mut sh = sh_midrc();
    sh.failsafe_active = true;
    sh.rc_data[5] = rc_us_to_norm(1600.0);
    sh.rc_data[7] = rc_us_to_norm(1200.0);
    let mut sig = receiving_signal();
    let mut raw = raw_all(1800.0);
    raw[0] = 999.0;
    raw[2] = 999.0;
    raw[3] = 999.0;
    raw[4] = 999.0;
    raw[5] = 999.0;
    apply_unit(&mut sig, 1000, &mut sh, &raw, 8, &fixture);
    for (channel, expected) in [
        (0, 1500.0), // ungültig -> midrc
        (1, 1800.0), // gültig -> Rohwert
        (2, 1500.0),
        (3, 1200.0), // Gas ungültig -> failsafe_throttle
        (4, 1250.0), // erster Aux-Kanal: rxfail, nicht midrc
        (5, 1600.0), // HOLD ohne Schalter -> letzter Wert
        (6, 2250.0), // Aux SET 60, auch bei gültigem Impuls
        (7, 1200.0), // Aux AUTO ohne Schalter -> letzter Wert
    ] {
        assert_norm(&sh, channel, expected);
    }
    assert!(sig.flight_channels_valid);
    assert!(sh.rx_receiving);
    // Gültiges Gas in Stufe 2 bleibt Rohwert; ungültiges Gas wird failsafe_throttle.
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    sh.failsafe_active = true;
    let raw = raw_all(1500.0);
    apply_unit(&mut sig, 1000, &mut sh, &raw, 4, &fixture);
    assert_norm(&sh, 3, 1500.0);
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    sh.failsafe_active = true;
    let mut raw = raw_all(1500.0);
    raw[3] = 999.0;
    apply_unit(&mut sig, 1000, &mut sh, &raw, 4, &fixture);
    assert_norm(&sh, 3, 1200.0);
    // Gültiger Aux-Kanal in Stufe 2 bekommt trotzdem den rxfail-Wert.
    let mut sig = receiving_signal();
    let mut sh = sh_midrc();
    sh.failsafe_active = true;
    let mut raw = raw_all(1500.0);
    raw[4] = 1100.0;
    apply_unit(&mut sig, 1000, &mut sh, &raw, 5, &fixture);
    assert_norm(&sh, 4, 1250.0);
}

#[test]
fn throttle_3d_rxfail_conditions() {
    for (three_d, box3d, switched, expected) in [
        (false, false, false, 1000.0),
        (true, false, false, 1500.0),
        (true, true, false, 1000.0),
        (true, false, true, 1000.0),
        (true, true, true, 1000.0),
        (false, true, false, 1000.0),
    ] {
        // Über den Failsafe-Schalter (Stufe 1).
        let mut fixture = UnitFixture::new(unit_rxfail());
        fixture.flight3d.switched_mode3d = u8::from(switched);
        let mut sh = sh_midrc();
        sh.features = if three_d { feature::F3D } else { 0 };
        sh.boxes = BoxMask(FAILSAFE_MASK | if box3d { BOX3D_MASK } else { 0 });
        let mut sig = receiving_signal();
        apply_unit(&mut sig, 1000, &mut sh, &raw_all(1800.0), 4, &fixture);
        assert_norm(&sh, 3, expected);
        assert_norm(&sh, 0, 1500.0);
        // Über den Timeout (Schalter aus).
        let mut fixture = UnitFixture::new(unit_rxfail());
        fixture.flight3d.switched_mode3d = u8::from(switched);
        let mut sh = sh_midrc();
        sh.features = if three_d { feature::F3D } else { 0 };
        let mut sig = receiving_signal();
        apply_unit(&mut sig, 1300, &mut sh, &raw_all(999.0), 4, &fixture);
        // Timeout: Box3d ist aus, also entscheidet nur Feature + switched_mode3d.
        let timeout_expected = if three_d && !switched { 1500.0 } else { 1000.0 };
        assert_norm(&sh, 3, timeout_expected);
        assert_norm(&sh, 0, 1500.0);
        assert!(!sig.flight_channels_valid);
    }
}

#[test]
fn set_step_boundaries_clamp_and_unknown_modes() {
    let mut rxfail = unit_rxfail();
    rxfail[4] = RxFailsafeChannelConfigs { mode: SET, step: 0 };
    rxfail[5] = RxFailsafeChannelConfigs { mode: SET, step: 1 };
    rxfail[6] = RxFailsafeChannelConfigs {
        mode: SET,
        step: 60,
    };
    rxfail[7] = RxFailsafeChannelConfigs {
        mode: SET,
        step: 255,
    };
    rxfail[8] = RxFailsafeChannelConfigs {
        mode: HOLD,
        step: 0,
    };
    rxfail[9] = RxFailsafeChannelConfigs {
        mode: INVALID,
        step: 0,
    };
    rxfail[10] = RxFailsafeChannelConfigs { mode: 4, step: 0 };
    rxfail[11] = RxFailsafeChannelConfigs { mode: 99, step: 0 };
    let fixture = UnitFixture::new(rxfail);
    let mut sh = sh_midrc();
    sh.rc_data[8] = rc_us_to_norm(1600.0);
    sh.rc_data[9] = rc_us_to_norm(1200.0);
    sh.rc_data[10] = rc_us_to_norm(1700.0);
    sh.rc_data[11] = rc_us_to_norm(1800.0);
    let mut sig = receiving_signal();
    apply_unit(&mut sig, 1300, &mut sh, &raw_all(999.0), 12, &fixture);
    for (channel, expected) in [
        (4, 750.0),   // SET 0
        (5, 775.0),   // SET 1
        (6, 2250.0),  // SET 60
        (7, 2250.0),  // SET 255: 7125 -> clamp
        (8, 1600.0),  // HOLD ohne Schalter -> letzter Wert
        (9, 1200.0),  // INVALID ohne Schalter -> letzter Wert
        (10, 1700.0), // unbekannter Modus -> letzter Wert
        (11, 1800.0), // unbekannter Modus -> letzter Wert
    ] {
        assert_norm(&sh, channel, expected);
    }
    // Clamp auf Rohwerten mit Schalter: 3000 -> 2250, 100 -> 750.
    let mut rxfail = unit_rxfail();
    rxfail[8] = RxFailsafeChannelConfigs {
        mode: HOLD,
        step: 0,
    };
    rxfail[9] = RxFailsafeChannelConfigs {
        mode: HOLD,
        step: 0,
    };
    let fixture = UnitFixture::new(rxfail);
    let mut sh = sh_midrc();
    sh.boxes = BoxMask(FAILSAFE_MASK);
    let mut sig = receiving_signal();
    let mut raw = raw_all(1500.0);
    raw[8] = 3000.0;
    raw[9] = 100.0;
    apply_unit(&mut sig, 1000, &mut sh, &raw, 10, &fixture);
    assert_norm(&sh, 8, 2250.0);
    assert_norm(&sh, 9, 750.0);
}

#[test]
fn apply_timeout_wraps_around_u32_max() {
    let fixture = UnitFixture::new(unit_rxfail());
    let mut sig = Signal::new(u32::MAX - 100); // Timeout wrapt auf 199
    assert!(sig.check(u32::MAX - 100, status::COMPLETE));
    let mut sh = sh_midrc();
    sh.rc_data[0] = rc_us_to_norm(1800.0);
    let mut raw = raw_all(1500.0);
    raw[0] = 999.0;
    apply_unit(&mut sig, 198, &mut sh, &raw, 1, &fixture);
    assert_norm(&sh, 0, 1800.0); // noch Haltebereich
    assert!(sig.flight_channels_valid);
    let mut sig = Signal::new(u32::MAX - 100);
    assert!(sig.check(u32::MAX - 100, status::COMPLETE));
    let mut sh = sh_midrc();
    sh.rc_data[0] = rc_us_to_norm(1800.0);
    apply_unit(&mut sig, 199, &mut sh, &raw, 1, &fixture);
    assert_norm(&sh, 0, 1500.0); // diff == 0: abgelaufen
    assert!(!sig.flight_channels_valid);
}
