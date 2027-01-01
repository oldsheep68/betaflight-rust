// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/mixer.c
//! Gas und Motorgrenzen je Takt: `calculateThrottleAndCurrentMotorEndpoints`.
//! Die C-Globale `throttle`/`rcThrottle`/`motorOutput*`/`motorRange*`/
//! `motorOutputMixSign` und die Funktions-statics `rcThrottlePrevious`/
//! `reversalTimeUs`/`itermHoldActive`/`motorRangeMinIncrease` werden hier
//! als [`Throttle`] getragen. `throttleAngleCorrection`, `wasThrottleRaised`,
//! `getMinMotorFrequencyHz`, `getBatterySagCellVoltage` und
//! `isCrashFlipModeActive`/`isMotorsReversed` kommen aus [`Shared`];
//! `pidResetIterm` setzt `sh.pid[i].i` auf 0.

use crate::mixer_init::MixerRuntime;
use crate::shared::{rc_us_span_to_throttle, rc_us_to_throttle, BoxId, Shared, THROTTLE};
use bf_config::gen_pg::Flight3DConfig;

/// C: `src/main/flight/mixer.c:118-125` (Globale) und `:130-133` (Funktions-statics).
/// `throttle`, `rcThrottle`, `motorOutputMin`, `motorRangeMin`, `motorRangeMax`,
/// `motorOutputRange`, `motorOutputMixSign`, `rcThrottlePrevious`,
/// `reversalTimeUs`, `itermHoldActive`, `motorRangeMinIncrease`.
pub struct Throttle {
    pub throttle: f32,
    pub rc_throttle: f32,
    pub output_min: f32,
    pub range_min: f32,
    pub range_max: f32,
    pub output_range: f32,
    pub mix_sign: i8,
    pub rc_throttle_previous: f32,
    pub reversal_time_us: u32,
    pub iterm_hold_active: bool,
    pub motor_range_min_increase: f32,
}

impl Throttle {
    /// C: `FAST_DATA_ZERO_INIT` (`src/main/flight/mixer.c:118-133`).
    pub fn new() -> Self {
        Self {
            throttle: 0.0,
            rc_throttle: 0.0,
            output_min: 0.0,
            range_min: 0.0,
            range_max: 0.0,
            output_range: 0.0,
            mix_sign: 0,
            rc_throttle_previous: 0.0,
            reversal_time_us: 0,
            iterm_hold_active: false,
            motor_range_min_increase: 0.0,
        }
    }

    /// C: `calculateThrottleAndCurrentMotorEndpoints` (`src/main/flight/mixer.c:128`).
    /// `midrc`/`mincheck` sind `rxConfig()->midrc`/`mincheck`, `dshot` ist
    /// `isMotorProtocolDshot()`, `now_us` ist `currentTimeUs`.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        rt: &mut MixerRuntime,
        sh: &mut Shared,
        f3d: &Flight3DConfig,
        midrc: u16,
        mincheck: u16,
        dshot: bool,
        now_us: u32,
    ) {
        // Jeder Zweig weist beide Werte vor dem abschliessenden `constrainf` zu.
        let mut throttle;
        let current_throttle_input_range;
        if rt.feature3d_enabled {
            let mid_throttle = rc_us_to_throttle(f32::from(midrc));

            if !sh.armed() {
                // When disarmed set to mid_rc. It always results in positive direction after arming.
                self.rc_throttle_previous = mid_throttle;
            }

            let (rc_command_3d_dead_band_low, rc_command_3d_dead_band_high) =
                if sh.box_active(BoxId::Box3d) || f3d.switched_mode3d != 0 {
                    // The min_check range is halved because the output throttle is scaled to half the range.
                    // So by using half of min_check we maintain the same low-throttle deadband
                    // stick travel as normal non-3D mode.
                    let mincheck_offset =
                        rc_us_span_to_throttle(((i32::from(mincheck) - 1000) / 2) as f32);
                    (
                        mid_throttle - mincheck_offset,
                        mid_throttle + mincheck_offset,
                    )
                } else {
                    (
                        mid_throttle - rc_us_span_to_throttle(f32::from(f3d.deadband3d_throttle)),
                        mid_throttle + rc_us_span_to_throttle(f32::from(f3d.deadband3d_throttle)),
                    )
                };

            let rc_command_throttle_range_3d_low = rc_command_3d_dead_band_low;
            let rc_command_throttle_range_3d_high = 1.0 - rc_command_3d_dead_band_high;
            let mix_sign: i8;

            if sh.rc_command[THROTTLE] <= rc_command_3d_dead_band_low || sh.crash_flip {
                // INVERTED
                self.range_min = rt.ends.low;
                self.range_max = rt.ends.deadband3d_low;
                if dshot {
                    self.output_min = rt.ends.low;
                    self.output_range = rt.ends.deadband3d_low - rt.ends.low;
                } else {
                    self.output_min = rt.ends.deadband3d_low;
                    self.output_range = rt.ends.low - rt.ends.deadband3d_low;
                }
                mix_sign = -1;
                self.rc_throttle_previous = sh.rc_command[THROTTLE];
                throttle = rc_command_3d_dead_band_low - sh.rc_command[THROTTLE];
                current_throttle_input_range = rc_command_throttle_range_3d_low;
            } else if sh.rc_command[THROTTLE] >= rc_command_3d_dead_band_high {
                // NORMAL
                self.range_min = rt.ends.deadband3d_high;
                self.range_max = rt.ends.high;
                self.output_min = rt.ends.deadband3d_high;
                self.output_range = rt.ends.high - rt.ends.deadband3d_high;
                mix_sign = 1;
                self.rc_throttle_previous = sh.rc_command[THROTTLE];
                throttle = sh.rc_command[THROTTLE] - rc_command_3d_dead_band_high;
                current_throttle_input_range = rc_command_throttle_range_3d_high;
            } else if (self.rc_throttle_previous <= rc_command_3d_dead_band_low
                && f3d.switched_mode3d == 0)
                || sh.motors_reversed
            {
                // INVERTED_TO_DEADBAND
                self.range_min = rt.ends.low;
                self.range_max = rt.ends.deadband3d_low;
                if dshot {
                    self.output_min = rt.ends.low;
                    self.output_range = rt.ends.deadband3d_low - rt.ends.low;
                } else {
                    self.output_min = rt.ends.deadband3d_low;
                    self.output_range = rt.ends.low - rt.ends.deadband3d_low;
                }
                mix_sign = -1;
                throttle = 0.0;
                current_throttle_input_range = rc_command_throttle_range_3d_low;
            } else {
                // NORMAL_TO_DEADBAND
                self.range_min = rt.ends.deadband3d_high;
                self.range_max = rt.ends.high;
                self.output_min = rt.ends.deadband3d_high;
                self.output_range = rt.ends.high - rt.ends.deadband3d_high;
                mix_sign = 1;
                throttle = 0.0;
                current_throttle_input_range = rc_command_throttle_range_3d_high;
            }

            if mix_sign != self.mix_sign {
                self.mix_sign = mix_sign;
                self.reversal_time_us = now_us;
                self.iterm_hold_active = true;
            }

            // keep iterm zero for 250ms after motor reversal
            if self.iterm_hold_active {
                if (now_us.wrapping_sub(self.reversal_time_us) as i32) < 250000 {
                    // C: `pidResetIterm` (`src/main/flight/pid.c:320`)
                    for axis in sh.pid.iter_mut() {
                        axis.i = 0.0;
                    }
                } else {
                    self.iterm_hold_active = false;
                }
            }
        } else {
            throttle = sh.rc_command[THROTTLE]
                + rc_us_span_to_throttle(sh.throttle_angle_correction as f32);
            current_throttle_input_range = 1.0;
            if rt.dyn_idle_min_rps > 0.0 {
                let max_increase = if sh.throttle_raised {
                    rt.dyn_idle_max_increase
                } else {
                    rt.dyn_idle_start_increase
                };
                let mut min_rps = sh.min_motor_hz;
                let mut rps_error = rt.dyn_idle_min_rps - min_rps;
                // PT1 type lowpass delay and smoothing for D
                min_rps = rt.prev_min_rps + rt.min_rps_delay_k * (min_rps - rt.prev_min_rps);
                let dyn_idle_d = (rt.prev_min_rps - min_rps) * rt.dyn_idle_d_gain;
                rt.prev_min_rps = min_rps;
                let dyn_idle_p = rps_error * rt.dyn_idle_p_gain;
                rps_error = if -0.1 > rps_error { -0.1 } else { rps_error }; // I rises fast, falls slowly
                rt.dyn_idle_i += rps_error * rt.dyn_idle_i_gain;
                rt.dyn_idle_i = constrainf(rt.dyn_idle_i, 0.0, max_increase);
                self.motor_range_min_increase =
                    constrainf(dyn_idle_p + rt.dyn_idle_i + dyn_idle_d, 0.0, max_increase);
            } else {
                self.motor_range_min_increase = 0.0;
            }

            let mut motor_range_attenuation_factor = 0.0;
            // reduce motorRangeMax when battery is full
            if rt.vbat_sag_compensation_factor > 0.0 {
                let current_cell_voltage = sh.sag_cell_voltage;
                // batteryGoodness = 1 when voltage is above vbatFull, and 0 when voltage is below vbatLow
                let battery_goodness = 1.0
                    - constrainf(
                        (rt.vbat_full - f32::from(current_cell_voltage))
                            / rt.vbat_range_to_compensate,
                        0.0,
                        1.0,
                    );
                motor_range_attenuation_factor = (rt.vbat_range_to_compensate / rt.vbat_full)
                    * battery_goodness
                    * rt.vbat_sag_compensation_factor;
            }
            self.range_max = if sh.crash_flip {
                rt.ends.high
            } else {
                rt.ends.high - motor_range_attenuation_factor * (rt.ends.high - rt.ends.low)
            };
            self.range_min =
                rt.ends.low + self.motor_range_min_increase * (rt.ends.high - rt.ends.low);
            self.output_min = self.range_min;
            self.output_range = self.range_max - self.range_min;
            self.mix_sign = 1;
        }

        throttle = constrainf(throttle / current_throttle_input_range, 0.0, 1.0);
        self.throttle = throttle;
        self.rc_throttle = throttle;
        sh.rc_throttle = throttle;
    }
}

impl Default for Throttle {
    fn default() -> Self {
        Self::new()
    }
}

/// C: `constrainf` (`src/main/common/maths.h:185`)
fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}
