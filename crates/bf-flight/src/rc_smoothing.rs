// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/rc.c
//! Paketrate des Empfängers und Glättung der Knüppelwerte.
//!
//! Die `static`-Variablen der C-Funktionen stehen als Felder von [`RxRate`]
//! bzw. [`RcSmoothing`]; der Aufrufer besitzt den Zustand.

use bf_common::filter::{pt3_filter_gain, Pt3Filter};
use bf_config::gen_pg::RxConfig;

use crate::shared::{mode, Shared, THROTTLE, YAW};

/// C: src/main/fc/rc.c:61
pub const RX_INTERVAL_MIN_US: i32 = 800;
/// C: src/main/fc/rc.c:62
pub const RX_INTERVAL_MAX_US: i32 = 65500;
/// C: src/main/fc/rc.c:63
pub const RX_INTERVAL_MEDIAN_COUNT: usize = 7;

/// C: src/main/common/maths.c:298
/// Median der 7 Werte; sortiert eine Kopie, die Quelle bleibt unverändert.
pub fn quick_median_filter7(v: &[i32; RX_INTERVAL_MEDIAN_COUNT]) -> i32 {
    let mut p = *v;
    fn sort(p: &mut [i32; 7], a: usize, b: usize) {
        if p[a] > p[b] {
            p.swap(a, b);
        }
    }
    sort(&mut p, 0, 5);
    sort(&mut p, 0, 3);
    sort(&mut p, 1, 6);
    sort(&mut p, 2, 4);
    sort(&mut p, 0, 1);
    sort(&mut p, 3, 5);
    sort(&mut p, 2, 6);
    sort(&mut p, 2, 3);
    sort(&mut p, 3, 6);
    sort(&mut p, 4, 5);
    sort(&mut p, 1, 4);
    sort(&mut p, 1, 3);
    sort(&mut p, 3, 4);
    p[3]
}

/// Gemessene Paketrate des Empfängers.
/// C: `currentRxIntervalUs`, `previousRxIntervalUs`, `currentRxRateHz`,
/// `smoothedRxRateHz` (Start 100) und `isRxRateValid` aus src/main/fc/rc.c:76-82.
pub struct RxRate {
    pub interval_us: u16,
    pub previous_interval_us: u16,
    pub rate_hz: f32,
    pub valid: bool,
    pub smoothed_hz: f32,
    last_rx_time_us: u32,
    median_intervals: [i32; RX_INTERVAL_MEDIAN_COUNT],
    median_index: usize,
    valid_count: i32,
    outlier_count: i32,
    prev_outlier_sign: i8,
}

impl RxRate {
    pub fn new() -> Self {
        Self {
            interval_us: 0,
            previous_interval_us: 0,
            rate_hz: 0.0,
            valid: false,
            smoothed_hz: 100.0,
            last_rx_time_us: 0,
            median_intervals: [0; RX_INTERVAL_MEDIAN_COUNT],
            median_index: 0,
            valid_count: 0,
            outlier_count: 0,
            prev_outlier_sign: 0,
        }
    }

    /// C: src/main/fc/rc.c:280 (`updateRcRefreshRate`)
    /// `frame_us` ist `rxRuntimeState.lastRcFrameTimeUs` des Treibers, 0 = unbekannt.
    pub fn update(&mut self, now_us: u32, receiving: bool, frame_us: u32) {
        let mut delta: i32 = 0;

        if receiving {
            self.previous_interval_us = self.interval_us;
            let rx_time = if frame_us != 0 { frame_us } else { now_us };
            if self.last_rx_time_us != 0 {
                delta = rx_time.wrapping_sub(self.last_rx_time_us) as i32;
            }
            self.last_rx_time_us = rx_time;
        } else if self.last_rx_time_us != 0 {
            // Kein Paket empfangen: `delta` läuft ab dem letzten Paket bis jetzt weiter,
            // `last_rx_time_us` bleibt.
            delta = now_us.wrapping_sub(self.last_rx_time_us) as i32;
        }

        let clamped = delta.clamp(RX_INTERVAL_MIN_US, RX_INTERVAL_MAX_US);
        self.interval_us = clamped as u16;
        self.rate_hz = 1e6 / self.interval_us as f32;
        self.valid = delta == clamped;
    }

    /// C: src/main/fc/rc.c:561 (`medianRxRateHz`)
    fn median_rx_rate_hz(&mut self) -> f32 {
        if self.median_intervals[self.median_index] == 0 {
            for slot in self.median_intervals.iter_mut() {
                *slot = self.interval_us as i32;
            }
        }
        self.median_intervals[self.median_index] = self.interval_us as i32;
        self.median_index = (self.median_index + 1) % RX_INTERVAL_MEDIAN_COUNT;
        1e6 / quick_median_filter7(&self.median_intervals) as f32
    }

    /// C: src/main/fc/rc.c:577 (`shouldUpdateSmoothing`)
    /// `receiving` ist `isRxReceivingSignal()`.
    pub fn should_update_smoothing(&mut self, receiving: bool) -> bool {
        if receiving && self.valid {
            let rx_rate_hz = self.median_rx_rate_hz();
            let delta_rate_hz = rx_rate_hz - self.smoothed_hz;
            let is_outlier = delta_rate_hz.abs() > self.smoothed_hz * 0.2;

            if is_outlier {
                let current_sign = if delta_rate_hz < 0.0 { -1i8 } else { 1i8 };
                if self.outlier_count == 0 {
                    self.prev_outlier_sign = current_sign;
                    self.outlier_count += 1;
                } else if current_sign != self.prev_outlier_sign {
                    // Reset outlier count if outlier sign reverses, as often happens at 1000Hz
                    // with a true change, all new packet delta will have the same sign.
                    self.outlier_count = 0;
                    self.prev_outlier_sign = current_sign;
                } else {
                    self.outlier_count += 1;
                }
                self.valid_count = 0;
            } else {
                // First-order smoothing toward new value for non-outliers
                self.smoothed_hz += 0.1 * delta_rate_hz;
                self.valid_count += 1;
                self.outlier_count = 0;
            }

            if self.valid_count >= 3 {
                self.valid_count = 0;
                // indicate that filter cutoffs should be updated to smoothedRxRateHz
                return true;
            }
            if self.outlier_count >= 3 {
                // Link rate likely changed — snap smoothing accumulator to current value
                self.smoothed_hz = rx_rate_hz;
                self.outlier_count = 0;
            }
        } else {
            // Signal lost or invalid widths, reset counts, but hold last stable and smoothed values
            self.valid_count = 0;
            self.outlier_count = 0;
        }
        false
    }
}

impl Default for RxRate {
    fn default() -> Self {
        Self::new()
    }
}

/// C: `MAX` aus src/main/common/maths.h (`x > y ? x : y`).
fn maxf(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

/// PT3-Glättung der Knüppelwerte.
/// C: `rcSmoothingFilter_t` (`rcSmoothingData`) und `processRcSmoothingFilter`
/// aus src/main/fc/rc.c.
pub struct RcSmoothing {
    pub rc_smoothing: u8,
    pub setpoint_cutoff_setting: u8,
    pub throttle_cutoff_setting: u8,
    pub setpoint_cutoff_hz: f32,
    pub throttle_cutoff_hz: f32,
    pub auto_smoothness_factor_setpoint: f32,
    pub auto_smoothness_factor_throttle: f32,
    pub filter_setpoint: [Pt3Filter; 4],
    pub filter_rc_deflection: [Pt3Filter; 2],
    pub filter_feedforward: [Pt3Filter; 3],
    rx_data_to_smooth: [f32; 4],
}

impl RcSmoothing {
    /// C: src/main/fc/rc.c:884 (`rcInit`, `USE_RC_SMOOTHING_FILTER`-Teil).
    pub fn new(rx: &RxConfig) -> Self {
        Self {
            rc_smoothing: rx.rc_smoothing,
            setpoint_cutoff_setting: rx.rc_smoothing_setpoint_cutoff,
            throttle_cutoff_setting: rx.rc_smoothing_throttle_cutoff,
            setpoint_cutoff_hz: rx.rc_smoothing_setpoint_cutoff as f32,
            throttle_cutoff_hz: rx.rc_smoothing_throttle_cutoff as f32,
            auto_smoothness_factor_setpoint: 1.5
                / (1.0 + (rx.rc_smoothing_auto_factor_rpy as f32 / 10.0)),
            auto_smoothness_factor_throttle: 1.5
                / (1.0 + (rx.rc_smoothing_auto_factor_throttle as f32 / 10.0)),
            filter_setpoint: [Pt3Filter::new(0.0); 4],
            filter_rc_deflection: [Pt3Filter::new(0.0); 2],
            filter_feedforward: [Pt3Filter::new(0.0); 3],
            rx_data_to_smooth: [0.0; 4],
        }
    }

    /// C: src/main/fc/rc.c:340 (`rcSmoothingSetFilterCutoffs`)
    /// `pid_dt` ist `targetPidLooptime * 1e-6f`.
    pub fn set_cutoffs(&mut self, smoothed_rx_hz: f32, pid_dt: f32) {
        // don't let any RC smoothing filter cutoff go below 15Hz
        const MIN_CUTOFF_HZ: f32 = 15.0;

        // Calculate setpoint cutoff (auto if setting is 0, otherwise use manual value)
        let setpoint_cutoff = if self.setpoint_cutoff_setting == 0 {
            maxf(
                MIN_CUTOFF_HZ,
                smoothed_rx_hz * self.auto_smoothness_factor_setpoint,
            )
        } else {
            self.setpoint_cutoff_setting as f32
        };
        // Calculate throttle cutoff (auto if setting is 0, otherwise use manual value)
        let throttle_cutoff = if self.throttle_cutoff_setting == 0 {
            maxf(
                MIN_CUTOFF_HZ,
                smoothed_rx_hz * self.auto_smoothness_factor_throttle,
            )
        } else {
            self.throttle_cutoff_setting as f32
        };

        // C speichert die Cutoffs zuerst in `uint16_t`-Felder und nutzt die
        // abgeschnittenen Werte für `pt3FilterGain` (rc.c:349-357).
        let setpoint_cutoff = setpoint_cutoff as u16 as f32;
        let throttle_cutoff = throttle_cutoff as u16 as f32;
        // Always update all filters with their respective cutoffs
        let pt3_k_sp = pt3_filter_gain(setpoint_cutoff, pid_dt);
        let pt3_k_thr = pt3_filter_gain(throttle_cutoff, pid_dt);

        // Update setpoint and feedforward filters
        for i in 0..=YAW {
            self.filter_setpoint[i].set_k(pt3_k_sp);
            self.filter_feedforward[i].set_k(pt3_k_sp);
        }
        // Update throttle filter with its own cutoff
        self.filter_setpoint[THROTTLE].set_k(pt3_k_thr);
        // Update RC deflection filters with setpoint cutoff
        for i in 0..=1 {
            self.filter_rc_deflection[i].set_k(pt3_k_sp);
        }

        self.setpoint_cutoff_hz = setpoint_cutoff;
        self.throttle_cutoff_hz = throttle_cutoff;
    }

    /// C: src/main/fc/rc.c:392 (`processRcSmoothingFilter`)
    /// Bei jedem Reglertakt. `raw` ist nur bei neuen Daten gesetzt: Roll, Nick, Gier
    /// in °/s und Gas (`rcCommand[THROTTLE]`).
    pub fn apply(
        &mut self,
        sh: &mut Shared,
        raw: Option<[f32; 4]>,
        ff_raw: [f32; 3],
        deflection_raw: [f32; 3],
    ) {
        if let Some(raw) = raw {
            // Get new values to be smoothed
            self.rx_data_to_smooth = raw;
        }

        if self.rc_smoothing == 0 {
            // `getSetpointRate` gibt den Rohwert zurück: `raw`, `ff_raw` und
            // `deflection_raw` direkt übernehmen, das Gas bleibt.
            if let Some(raw) = raw {
                sh.setpoint = [raw[0], raw[1], raw[2]];
                sh.feedforward = ff_raw;
                sh.rc_deflection = deflection_raw;
            }
            return;
        }

        // Apply smoothing filters when RC smoothing is enabled
        for i in 0..4 {
            let v = self.filter_setpoint[i].apply(self.rx_data_to_smooth[i]);
            if i == THROTTLE {
                sh.rc_command[i] = v;
            } else {
                sh.setpoint[i] = v;
            }
        }
        for axis in 0..3 {
            sh.feedforward[axis] = self.filter_feedforward[axis].apply(ff_raw[axis]);
            // Horizon mode smoothing of rcDeflection on pitch and roll to provide a smooth angle element
            sh.rc_deflection[axis] = if sh.in_mode(mode::HORIZON) && axis < YAW {
                self.filter_rc_deflection[axis].apply(deflection_raw[axis])
            } else {
                deflection_raw[axis]
            };
        }
    }
}
