// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/mixer.c
//! Crashflip: Motoren aus Stabeinschlag statt Gas, gedämpft nach Lage und
//! Drehgeschwindigkeit. `applyCrashFlipModeToMotors` trägt die
//! Funktions-statics `isTiltAngleAtStartSet` und `tiltAngleAtStart` sowie
//! die Globale `crashflipSuccess` hier; `isCrashFlipModeActive`,
//! `getRcDeflection`/`getRcDeflectionAbs`, `getCosTiltAngle`,
//! `sensors(SENSOR_ACC)` und `gyro.gyroADCf` kommen aus [`Shared`],
//! `motorOutputMin`/`motorOutputRange` aus [`Throttle`].

use crate::mixer_init::MixerRuntime;
use crate::mixer_throttle::Throttle;
use crate::shared::{sensor, Shared, PITCH, ROLL, YAW};
use bf_config::gen_pg::MixerConfig;

/// C: `CRASHFLIP_MOTOR_DEADBAND` (`src/main/flight/mixer.c:74`)
const CRASHFLIP_MOTOR_DEADBAND: f32 = 0.02;
/// C: `CRASHFLIP_STICK_DEADBAND` (`src/main/flight/mixer.c:75`)
const CRASHFLIP_STICK_DEADBAND: f32 = 0.15;

/// C: `src/main/flight/mixer.c:290-413` (Funktions-statics und Globale).
/// `isTiltAngleAtStartSet`, `tiltAngleAtStart`, `crashflipSuccess`.
pub struct CrashFlip {
    pub is_tilt_angle_at_start_set: bool,
    pub tilt_angle_at_start: f32,
    pub crashflip_success: bool,
}

impl CrashFlip {
    /// C: `FAST_DATA_ZERO_INIT` (`src/main/flight/mixer.c:290-294,126`).
    pub fn new() -> Self {
        Self {
            is_tilt_angle_at_start_set: false,
            tilt_angle_at_start: 1.0,
            crashflip_success: false,
        }
    }

    /// C: `applyCrashFlipModeToMotors` (`src/main/flight/mixer.c:290`).
    /// `cos_tilt` ist `getCosTiltAngle()` (`rMat.m[2][2]`).
    /// `false`: nicht aktiv, Motoren unverändert.
    pub fn apply(
        &mut self,
        rt: &MixerRuntime,
        thr: &Throttle,
        sh: &Shared,
        cfg: &MixerConfig,
        cos_tilt: f32,
        motor: &mut [f32; 8],
    ) -> bool {
        if !sh.crash_flip {
            self.is_tilt_angle_at_start_set = false;
            // signal that crashflip mode is off
            return false;
        }

        let stick_deflection_pitch_abs = sh.rc_deflection_abs[PITCH];
        let stick_deflection_roll_abs = sh.rc_deflection_abs[ROLL];
        let stick_deflection_yaw_abs = sh.rc_deflection_abs[YAW];

        let mut sign_pitch = if sh.rc_deflection[PITCH] < 0.0 {
            1.0
        } else {
            -1.0
        };
        let mut sign_roll = if sh.rc_deflection[ROLL] < 0.0 {
            1.0
        } else {
            -1.0
        };
        let mut sign_yaw = (if sh.rc_deflection[YAW] < 0.0 {
            1.0
        } else {
            -1.0
        }) * (if cfg.yaw_motors_reversed != 0 {
            1.0
        } else {
            -1.0
        });

        let mut stick_deflection_length = libm::sqrtf(
            stick_deflection_pitch_abs * stick_deflection_pitch_abs
                + stick_deflection_roll_abs * stick_deflection_roll_abs,
        );

        if stick_deflection_yaw_abs
            > if stick_deflection_pitch_abs > stick_deflection_roll_abs {
                stick_deflection_pitch_abs
            } else {
                stick_deflection_roll_abs
            }
        {
            // If yaw is the dominant, disable pitch and roll
            stick_deflection_length = stick_deflection_yaw_abs;
            sign_roll = 0.0;
            sign_pitch = 0.0;
        } else {
            // If pitch/roll dominant, disable yaw
            sign_yaw = 0.0;
        }

        let cos_phi = if stick_deflection_length > 0.0 {
            (stick_deflection_pitch_abs + stick_deflection_roll_abs)
                / (libm::sqrtf(2.0) * stick_deflection_length)
        } else {
            0.0
        };
        let cos_threshold = libm::sqrtf(3.0) / 2.0; // cos(30 deg)

        if cos_phi < cos_threshold {
            // Enforce either roll or pitch exclusively, if not on diagonal
            if stick_deflection_roll_abs > stick_deflection_pitch_abs {
                sign_pitch = 0.0;
            } else {
                sign_roll = 0.0;
            }
        }

        // Calculate crashflipPower from stick deflection with a reasonable amount of stick deadband
        let mut crashflip_power = if stick_deflection_length > CRASHFLIP_STICK_DEADBAND {
            stick_deflection_length
        } else {
            0.0
        };

        // calculate flipPower attenuators
        let crashflip_rate_limit = f32::from(cfg.crashflip_rate) * 10.0; // eg 35 = no power by 350 deg/s
        let half_complete = 0.5; // attitude or rate changes less that this will be ignored

        // disable both attenuators if the user's crashflip_rate is zero
        if crashflip_rate_limit > 0.0 {
            // calculate flipPower attenuators, both defaulting to 1.0
            let mut crashflip_attitude_attenuator = 1.0;
            // Calculate an attenuator based on change of attitude (requires Acc)
            if sh.has_sensor(sensor::ACC) {
                let tilt_angle = cos_tilt; // -1 if flat inverted, 0 when 90° (on edge), +1 when flat and upright
                if !self.is_tilt_angle_at_start_set {
                    // first run after activating crashFlip mode...
                    self.tilt_angle_at_start = tilt_angle;
                    self.is_tilt_angle_at_start_set = true;
                    self.crashflip_success = false;
                }
                // attitudeChangeNeeded is 1.0 at the start, decreasing to 0 when attitude change exceeds approx 90 degrees
                let attitude_change_needed = libm::fmaxf(
                    1.0 - libm::fabsf(tilt_angle - self.tilt_angle_at_start),
                    0.0,
                );
                // no attenuation unless a significant attitude change has occurred
                crashflip_attitude_attenuator = if attitude_change_needed > half_complete {
                    1.0
                } else {
                    attitude_change_needed / half_complete
                };

                self.crashflip_success = attitude_change_needed == 0.0;
            }
            // Calculate an attenuation factor based on rate of rotation
            let gyro_rate = libm::fmaxf(libm::fabsf(sh.gyro[ROLL]), libm::fabsf(sh.gyro[PITCH]));
            let gyro_rate_change = libm::fminf(gyro_rate / crashflip_rate_limit, 1.0);
            // no attenuation unless a significant gyro rate change has occurred
            let crashflip_rate_attenuator = if gyro_rate_change < half_complete {
                1.0
            } else {
                (1.0 - gyro_rate_change) / half_complete
            };

            crashflip_power *= crashflip_attitude_attenuator * crashflip_rate_attenuator;
        }

        for (i, m) in motor.iter_mut().enumerate().take(rt.motor_count) {
            let mut motor_output_normalised = sign_pitch * rt.current[i].pitch
                + sign_roll * rt.current[i].roll
                + sign_yaw * rt.current[i].yaw;

            if motor_output_normalised < 0.0 {
                if cfg.crashflip_motor_percent > 0 {
                    motor_output_normalised =
                        -motor_output_normalised * f32::from(cfg.crashflip_motor_percent) / 100.0;
                } else {
                    motor_output_normalised = 0.0;
                }
            }

            let scaled = crashflip_power * motor_output_normalised;
            motor_output_normalised = if scaled > 1.0 { 1.0 } else { scaled };
            let mut motor_output = thr.output_min + motor_output_normalised * thr.output_range;

            // set motors to disarm value when intended increase is less than deadband value
            if motor_output_normalised < CRASHFLIP_MOTOR_DEADBAND {
                motor_output = rt.ends.disarm;
            }

            *m = motor_output;
        }

        // signal that crashflip mode has been applied to motors
        true
    }
}

impl Default for CrashFlip {
    fn default() -> Self {
        Self::new()
    }
}
