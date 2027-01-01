// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/rc.c
//! Sollraten und Vorsteuerung je Empfängerpaket; im Reglertakt werden sie geglättet.
//!
//! Die `static`-Variablen von src/main/fc/rc.c stehen als Felder von [`RcProcessor`];
//! der Aufrufer besitzt den Zustand.

use bf_common::filter::{pt1_filter_gain_from_delay, Pt1Filter};
use bf_common::maths::{sincosf_approx, RAD};
use bf_config::gen_pg::{ControlRateProfiles, RxConfig};

use crate::pid_init::FfParams;
use crate::rates::{apply_rates, ThrottleCurve, SETPOINT_RATE_LIMIT};
use crate::rc_smoothing::{RcSmoothing, RxRate};
use crate::shared::{mode, rc_us_span_to_norm, BoxId, Shared, PITCH, ROLL, THROTTLE, YAW};

/// C: src/main/fc/rc.c:178 (`SETPOINT_RATE_LIMIT_MIN`)
const SETPOINT_RATE_LIMIT_MIN: f32 = -SETPOINT_RATE_LIMIT;
/// C: src/main/fc/rc.c:179 (`SETPOINT_RATE_LIMIT_MAX`)
const SETPOINT_RATE_LIMIT_MAX: f32 = SETPOINT_RATE_LIMIT;

/// C: src/main/common/maths.h:185
fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: src/main/common/maths.h:51 (`MIN`, `_a < _b ? _a : _b`)
fn minf(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}

/// C: `feedforwardData_t` (src/main/fc/rc.h:32): Vorwerte und PT1-Filter je Achse.
/// Bleibt über [`RcProcessor::reinit`] unverändert, wie in C.
#[derive(Clone, Copy, Default)]
struct FeedforwardData {
    prev_rc_command: [f32; 3],
    prev_rc_command_delta_abs: [f32; 3],
    prev_setpoint: [f32; 3],
    prev_setpoint_speed: [f32; 3],
    prev_setpoint_speed_delta: [f32; 3],
    is_prev_packet_duplicate: [bool; 3],
    prev_rx_interval: [f32; 3],
    filter_setpoint_speed: [Pt1Filter; 3],
    filter_setpoint_delta: [Pt1Filter; 3],
}

/// C: `laggedMovingAverageCombined_t` (src/main/fc/rc.c:99): gleitender Mittelwert
/// mit eigenem Puffer. Höchstens 4 Werte; solange der Puffer nicht voll ist, wird
/// durch die Anzahl der Werte geteilt.
struct FeedforwardAverage {
    index: u16,
    window: u16,
    sum: f32,
    buf: [f32; 4],
    primed: bool,
}

impl FeedforwardAverage {
    /// C: src/main/common/filter.c:363 (`laggedMovingAverageInit`)
    fn new(window: u16) -> Self {
        Self {
            index: 0,
            window,
            sum: 0.0,
            buf: [0.0; 4],
            primed: false,
        }
    }

    /// C: src/main/common/filter.c:373 (`laggedMovingAverageUpdate`)
    fn update(&mut self, input: f32) -> f32 {
        let old = self.buf.get(self.index as usize).copied().unwrap_or(0.0);
        self.sum -= old;
        if let Some(slot) = self.buf.get_mut(self.index as usize) {
            *slot = input;
        }
        self.sum += input;
        self.index = self.index.wrapping_add(1);
        if self.index == self.window {
            self.index = 0;
            self.primed = true;
        }
        let denom = if self.primed { self.window } else { self.index };
        self.sum / denom as f32
    }
}

/// C: die `static`-Zustände von src/main/fc/rc.c rund um `processRcCommand`,
/// `calculateFeedforward` und `initRcProcessing`.
pub struct RcProcessor {
    /// C: Paketrate des Empfängers (`currentRxIntervalUs` u. a., `RxRate`).
    pub rate: RxRate,
    /// C: `rcSmoothingData` und `processRcSmoothingFilter` (`RcSmoothing`).
    pub smoothing: RcSmoothing,
    /// C: `lookupThrottleRC` (`ThrottleCurve`).
    pub curve: ThrottleCurve,
    /// C: `rawSetpoint` (rc.c:68), vor der Kamerawinkel-Mischung.
    pub raw_setpoint: [f32; 3],
    /// C: `feedforwardRaw` (rc.c:97).
    pub feedforward_raw: [f32; 3],
    /// C: `rcDeflection` (rc.c:70), Rohwert vor der Glättung.
    pub rc_deflection: [f32; 3],
    /// C: `feedforwardData` (rc.c:93).
    feedforward: FeedforwardData,
    /// C: `feedforwardYawHoldLpf` (rc.c:105).
    yaw_hold_lpf: Pt1Filter,
    /// C: `feedforwardDeltaAvg` (rc.c:100).
    delta_avg: [FeedforwardAverage; 3],
    /// C: `feedforwardAveraging` (rc.c:98).
    averaging: u16,
    /// C: `areSmoothingCutoffsPending` (rc.c:83).
    cutoffs_pending: bool,
    /// C: `scaleRawSetpointToFpvCamAngle`-Static `lastFpvCamAngleDegrees` (rc.c:265).
    last_cam_angle: i16,
    /// C: `scaleRawSetpointToFpvCamAngle`-Static `cosFactor` (rc.c:266).
    cos_factor: f32,
    /// C: `scaleRawSetpointToFpvCamAngle`-Static `sinFactor` (rc.c:267).
    sin_factor: f32,
}

impl RcProcessor {
    /// C: src/main/fc/rc.c:827 (`initRcProcessing`); schreibt `sh.max_rc_rate`.
    pub fn new(rates: &ControlRateProfiles, rx: &RxConfig, ff: &FfParams, sh: &mut Shared) -> Self {
        let mut this = Self {
            rate: RxRate::new(),
            smoothing: RcSmoothing::new(rx),
            curve: ThrottleCurve::new(rates),
            raw_setpoint: [0.0; 3],
            feedforward_raw: [0.0; 3],
            rc_deflection: [0.0; 3],
            feedforward: FeedforwardData::default(),
            yaw_hold_lpf: Pt1Filter::new(0.0),
            delta_avg: [
                FeedforwardAverage::new(0),
                FeedforwardAverage::new(0),
                FeedforwardAverage::new(0),
            ],
            averaging: 0,
            cutoffs_pending: true,
            last_cam_angle: -1,
            cos_factor: 1.0,
            sin_factor: 0.0,
        };
        this.reinit(rates, rx, ff, sh);
        this
    }

    /// Nach Wechsel des Ratenprofils: wie C `initRcProcessing` (rc.c:827). Paketrate
    /// (`rate`) und Glättungszustand (Filter in `smoothing` und `feedforward`) bleiben
    /// erhalten; `feedforward` (Vorwerte je Achse) bleibt wie in C unverändert.
    pub fn reinit(
        &mut self,
        rates: &ControlRateProfiles,
        rx: &RxConfig,
        ff: &FfParams,
        sh: &mut Shared,
    ) {
        self.curve = ThrottleCurve::new(rates);
        // C: rcSmoothingData-Konfiguration aus `rxConfig()` (rc.c:893-900);
        // die Filterzustände bleiben unverändert.
        self.smoothing.rc_smoothing = rx.rc_smoothing;
        self.smoothing.setpoint_cutoff_setting = rx.rc_smoothing_setpoint_cutoff;
        self.smoothing.throttle_cutoff_setting = rx.rc_smoothing_throttle_cutoff;
        self.smoothing.auto_smoothness_factor_setpoint =
            1.5 / (1.0 + (rx.rc_smoothing_auto_factor_rpy as f32 / 10.0));
        self.smoothing.auto_smoothness_factor_throttle =
            1.5 / (1.0 + (rx.rc_smoothing_auto_factor_throttle as f32 / 10.0));
        self.smoothing.setpoint_cutoff_hz = self.smoothing.setpoint_cutoff_setting as f32;
        self.smoothing.throttle_cutoff_hz = self.smoothing.throttle_cutoff_setting as f32;
        self.cutoffs_pending = true;
        self.update_feedforward_filters(ff);
        self.averaging = ff.averaging as u16;
        // C: `pt1FilterInit(&feedforwardYawHoldLpf, 0.0f)` (rc.c:906).
        self.yaw_hold_lpf = Pt1Filter::new(0.0);
        for axis in 0..3 {
            sh.max_rc_rate[axis] = apply_rates(rates, axis, 1.0, 1.0);
            self.feedforward_raw[axis] = 0.0;
            if self.averaging != 0 {
                self.delta_avg[axis] = FeedforwardAverage::new(self.averaging + 1);
            }
        }
        // C setzt `feedforwardSmoothed[i] = 0.0f` (rc.c:912); in Rust steht der
        // geglättete Wert in `sh.feedforward`.
        sh.feedforward = [0.0; 3];
    }

    /// C: src/main/fc/rc.c:380 (`updateFeedforwardFilters`)
    fn update_feedforward_filters(&mut self, ff: &FfParams) {
        let pt1_k = pt1_filter_gain_from_delay(ff.smooth_factor, 1.0 / self.rate.smoothed_hz);
        for axis in 0..3 {
            self.feedforward.filter_setpoint_speed[axis].set_k(pt1_k);
            self.feedforward.filter_setpoint_delta[axis].set_k(pt1_k);
        }
    }

    /// C: src/main/fc/rc.c:635 (`processRcCommand`); jeder Reglertakt.
    /// `new_data` ist true nur im Takt nach [`update_rc_commands`](crate::rc::update_rc_commands).
    /// `pid_dt` ist `targetPidLooptime * 1e-6f`.
    pub fn process(
        &mut self,
        sh: &mut Shared,
        new_data: bool,
        rates: &ControlRateProfiles,
        rx: &RxConfig,
        ff: &FfParams,
        pid_dt: f32,
    ) {
        if new_data {
            let update_smoothing =
                self.rate.should_update_smoothing(sh.rx_receiving) || self.cutoffs_pending;
            self.cutoffs_pending = false;

            if update_smoothing {
                self.update_feedforward_filters(ff);
                if rx.rc_smoothing != 0 {
                    self.smoothing.set_cutoffs(self.rate.smoothed_hz, pid_dt);
                }
            }
            sh.max_rc_deflection_abs = 0.0;
            // `yawFromAutopilot` ist false, bis der Autopilot portiert ist.
            for axis in 0..3 {
                let rc_commandf = sh.rc_command[axis];
                self.rc_deflection[axis] = rc_commandf;
                let rc_commandf_abs = libm::fabsf(rc_commandf);
                sh.rc_deflection_abs[axis] = rc_commandf_abs;
                sh.max_rc_deflection_abs = libm::fmaxf(sh.max_rc_deflection_abs, rc_commandf_abs);

                let angle_rate = apply_rates(rates, axis, rc_commandf, rc_commandf_abs);
                let rate_limit = rates.rate_limit[axis] as f32;
                self.raw_setpoint[axis] = constrainf(angle_rate, -rate_limit, rate_limit);

                self.calculate_feedforward(sh, ff, axis);
            }
            // Kamerawinkel: Mischung von Roll und Gier (rc.c:694-695).
            if rx.fpvCamAngleDegrees != 0
                && sh.box_active(BoxId::FpvAngleMix)
                && !sh.in_mode(mode::HEADFREE)
            {
                self.scale_raw_setpoint_to_fpv_cam_angle(rx);
            }
        }

        // C: `processRcSmoothingFilter` (rc.c:392) läuft bei jedem Reglertakt.
        let raw = if new_data {
            Some([
                self.raw_setpoint[ROLL],
                self.raw_setpoint[PITCH],
                self.raw_setpoint[YAW],
                sh.rc_command[THROTTLE],
            ])
        } else {
            None
        };
        self.smoothing
            .apply(sh, raw, self.feedforward_raw, self.rc_deflection);
    }

    /// C: src/main/fc/rc.c:426 (`calculateFeedforward`)
    fn calculate_feedforward(&mut self, sh: &Shared, ff: &FfParams, axis: usize) {
        let rx_interval = self.rate.interval_us as f32 * 1e-6; // seconds
        let rc_command = sh.rc_command[axis];
        let rc_command_delta = rc_command - self.feedforward.prev_rc_command[axis];
        let mut rc_command_delta_abs = libm::fabsf(rc_command_delta);
        let is_duplicate = rc_command_delta_abs == 0.0;
        let setpoint = self.raw_setpoint[axis];
        let setpoint_delta = setpoint - self.feedforward.prev_setpoint[axis];

        self.feedforward.prev_rc_command[axis] = rc_command;
        self.feedforward.prev_setpoint[axis] = setpoint;

        let mut rx_rate = self.rate.rate_hz;
        let mut setpoint_speed = 0.0;

        if ff.interpolate {
            // for Rx links which send frequent duplicate data packets, sometimes on one axis,
            // use a per-axis duplicate test
            let prev_rx_interval = self.feedforward.prev_rx_interval[axis];
            // extrapolate setpointSpeed when a duplicate is detected, to minimise steps in feedforward
            if !is_duplicate {
                // movement!
                // but, if the packet before this was also a duplicate,
                // calculate setpointSpeed over the last two intervals
                if self.feedforward.is_prev_packet_duplicate[axis] {
                    // Adjust rxRate if previous packet was duplicate
                    rx_rate = 1.0 / (rx_interval + prev_rx_interval);
                }
                setpoint_speed = setpoint_delta * rx_rate;
            } else if !self.feedforward.is_prev_packet_duplicate[axis] {
                // no movement; extrapolate a replacement setpointSpeed value for the first
                // duplicate after normal movement, but not when about to hit max deflection
                if libm::fabsf(setpoint) < 0.90 * sh.max_rc_rate[axis] {
                    // this is a single packet duplicate, and we assume that it is of approximately
                    // normal duration, hence no multiplication of prevSetpointSpeedDelta by
                    // rxInterval / prevRxInterval
                    setpoint_speed = self.feedforward.prev_setpoint_speed[axis]
                        + self.feedforward.prev_setpoint_speed_delta[axis];
                    // pretend that there was stick movement also, to hold the same jitter value
                    rc_command_delta_abs = self.feedforward.prev_rc_command_delta_abs[axis];
                }
            } else {
                // for second and all subsequent duplicates...
                // force setpoint speed to zero and zero the acceleration by setting previous
                // speed to zero; feedforward will smoothly decay
                setpoint_speed = 0.0;
                self.feedforward.prev_setpoint_speed[axis] = 0.0;
            }
            self.feedforward.prev_rx_interval[axis] = rx_interval;
        } else {
            setpoint_speed = setpoint_delta * self.rate.rate_hz;
        }
        self.feedforward.is_prev_packet_duplicate[axis] = is_duplicate;

        // Jitter attenuation factor calculation
        let mut jitter_attenuator =
            (rc_command_delta_abs + self.feedforward.prev_rc_command_delta_abs[axis]) * 0.5
                + rc_us_span_to_norm(1.0);
        jitter_attenuator *= ff.jitter_factor_inv;
        jitter_attenuator = minf(jitter_attenuator, 1.0);
        self.feedforward.prev_rc_command_delta_abs[axis] = rc_command_delta_abs;

        // Smooth the setpointSpeed value
        setpoint_speed = self.feedforward.filter_setpoint_speed[axis].apply(setpoint_speed);

        // Calculate setpointDelta from smoothed setpoint speed
        let mut setpoint_speed_delta = setpoint_speed - self.feedforward.prev_setpoint_speed[axis];
        self.feedforward.prev_setpoint_speed[axis] = setpoint_speed;

        // Smooth the setpointDelta (2nd order smoothing)
        setpoint_speed_delta =
            self.feedforward.filter_setpoint_delta[axis].apply(setpoint_speed_delta);
        self.feedforward.prev_setpoint_speed_delta[axis] = setpoint_speed_delta;

        // Calculate feedforward boost
        let feedforward_boost = setpoint_speed_delta * rx_rate * ff.boost_factor;
        let mut feedforward = setpoint_speed;

        if axis == ROLL || axis == PITCH {
            feedforward += feedforward_boost;
            feedforward *= jitter_attenuator;
            if ff.max_rate_limit != 0 && feedforward * setpoint > 0.0 {
                let limit =
                    (sh.max_rc_rate[axis] - libm::fabsf(setpoint)) * ff.max_rate_limit as f32;
                feedforward = if limit > 0.0 {
                    constrainf(feedforward, -limit, limit)
                } else {
                    0.0
                };
            }
        } else {
            feedforward *= jitter_attenuator;
            let gain = pt1_filter_gain_from_delay(ff.yaw_hold_time, rx_interval);
            self.yaw_hold_lpf.set_k(gain);
            let setpoint_lpf_yaw = self.yaw_hold_lpf.apply(setpoint);
            let feedforward_yaw_hold = ff.yaw_hold_gain * (setpoint - setpoint_lpf_yaw);
            feedforward += feedforward_yaw_hold;
        }

        // Apply feedforward transition if configured
        let use_transition = ff.transition != 0.0 && sh.rc_deflection_abs[axis] < ff.transition;
        if use_transition {
            feedforward *= sh.rc_deflection_abs[axis] * ff.transition_inv;
        }

        // Final smoothing if configured
        if self.averaging != 0 {
            feedforward = self.delta_avg[axis].update(feedforward);
        }

        self.feedforward_raw[axis] = feedforward;
    }

    /// C: src/main/fc/rc.c:262 (`scaleRawSetpointToFpvCamAngle`)
    fn scale_raw_setpoint_to_fpv_cam_angle(&mut self, rx: &RxConfig) {
        //recalculate sin/cos only when rxConfig()->fpvCamAngleDegrees changed
        let angle = rx.fpvCamAngleDegrees as i16;
        if self.last_cam_angle != angle {
            self.last_cam_angle = angle;
            let (sn, cs) = sincosf_approx(angle as f32 * RAD);
            self.sin_factor = sn;
            self.cos_factor = cs;
        }

        let roll = self.raw_setpoint[ROLL];
        let yaw = self.raw_setpoint[YAW];
        self.raw_setpoint[ROLL] = constrainf(
            roll * self.cos_factor - yaw * self.sin_factor,
            SETPOINT_RATE_LIMIT_MIN,
            SETPOINT_RATE_LIMIT_MAX,
        );
        self.raw_setpoint[YAW] = constrainf(
            yaw * self.cos_factor + roll * self.sin_factor,
            SETPOINT_RATE_LIMIT_MIN,
            SETPOINT_RATE_LIMIT_MAX,
        );
    }
}
