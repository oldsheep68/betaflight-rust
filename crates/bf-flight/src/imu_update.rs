// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/imu.c

use bf_common::maths::{acos_approx, cos_approx, degrees_to_radians, sin_approx, RAD};
use bf_config::gen_pg::{ImuConfig, ThrottleCorrectionConfig};

use crate::imu::Imu;
use crate::shared::{mode, sensor, Shared};

/// C: src/main/flight/imu.c:85
const ATTITUDE_RESET_QUIET_TIME: u32 = 250_000;
/// C: src/main/flight/imu.c:86
const ATTITUDE_RESET_GYRO_LIMIT: f32 = 15.0;
/// C: src/main/flight/imu.c:87
const ATTITUDE_RESET_ACTIVE_TIME: u32 = 500_000;

/// C: src/main/flight/imu.c:352
fn imu_is_accelerometer_healthy(acc_magnitude: f32) -> bool {
    // Accept accel readings only in range 0.9g - 1.1g
    (0.9 < acc_magnitude) && (acc_magnitude < 1.1)
}

/// C: src/main/common/time.h:48
fn cmp_time_us(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// C: `acc.accADC`, `acc.accMagnitude`, `acc.isAccelUpdatedAtLeastOnce`
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AccInput {
    pub adc: [f32; 3],
    pub magnitude: f32,
    pub updated_once: bool,
}

/// C: src/main/flight/imu.c:477 (Zustand von `imuCalcKpGain`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArState {
    Armed,
    Restart,
    Quiet,
    Reset,
    Disarmed,
}

/// C: src/main/flight/imu.c (Zustand von `imuCalculateEstimatedAttitude`,
/// `imuCalcKpGain`, `calculateThrottleAngleCorrection` und `isUpright`)
pub struct Attitude {
    pub imu: Imu,
    /// C: `imuRuntimeConfig.imuDcmKp`
    pub dcm_kp: f32,
    /// C: `smallAngleCosZ`
    pub small_angle_cos_z: f32,
    /// C: `throttleAngleScale`
    pub throttle_angle_scale: f32,
    /// C: `throttleAngleValue`
    pub throttle_angle_value: i32,
    /// C: `arState` in `imuCalcKpGain`
    pub ar_state: ArState,
    /// C: `stateTimeout` in `imuCalcKpGain`
    pub state_timeout: u32,
    /// C: `previousIMUUpdateTime` in `imuCalculateEstimatedAttitude`
    pub previous_imu_update_time: u32,
}

impl Attitude {
    /// C: src/main/flight/imu.c:186 (`imuConfigure`) und
    /// src/main/flight/imu.c:205 (`imuInit`).
    pub fn new(cfg: &ImuConfig, throttle: &ThrottleCorrectionConfig) -> Self {
        Self {
            imu: Imu::new(cfg, throttle),
            dcm_kp: cfg.imu_dcm_kp as f32 / 10000.0,
            small_angle_cos_z: cos_approx(degrees_to_radians(cfg.small_angle as i16)),
            throttle_angle_scale: (1800.0 / core::f32::consts::PI)
                * (900.0 / throttle.throttle_correction_angle as f32),
            throttle_angle_value: throttle.throttle_correction_value as i32,
            ar_state: ArState::Disarmed,
            state_timeout: 0,
            previous_imu_update_time: 0,
        }
    }

    /// Einstellungen neu übernehmen; die geschätzte Lage bleibt.
    ///
    /// C: src/main/flight/imu.c:186 (`imuConfigure`)
    pub fn configure(&mut self, cfg: &ImuConfig, throttle: &ThrottleCorrectionConfig) {
        let fresh = Self::new(cfg, throttle);
        self.imu.set_dcm_ki(cfg);
        self.dcm_kp = fresh.dcm_kp;
        self.small_angle_cos_z = fresh.small_angle_cos_z;
        self.throttle_angle_scale = fresh.throttle_angle_scale;
        self.throttle_angle_value = fresh.throttle_angle_value;
    }

    /// C: src/main/flight/imu.c:472
    /// `gyro_dps` in Grad/s, `armed` ist `ARMING_FLAG(ARMED)`.
    pub fn kp_gain(&mut self, now_us: u32, armed: bool, use_acc: bool, gyro_dps: [f32; 3]) -> f32 {
        if !armed {
            // If gyro activity exceeds the threshold then restart the quiet period.
            // Also, if the attitude reset has been complete and there is subsequent gyro activity then
            //  start the reset cycle again. This addresses the case where the pilot rights the craft after a crash.
            if libm::fabsf(gyro_dps[0]) > ATTITUDE_RESET_GYRO_LIMIT
                || libm::fabsf(gyro_dps[1]) > ATTITUDE_RESET_GYRO_LIMIT
                || libm::fabsf(gyro_dps[2]) > ATTITUDE_RESET_GYRO_LIMIT
                || !use_acc
            {
                self.ar_state = ArState::Restart;
            }

            match self.ar_state {
                ArState::Armed | ArState::Restart => {
                    self.state_timeout = now_us.wrapping_add(ATTITUDE_RESET_QUIET_TIME);
                    self.ar_state = ArState::Quiet;
                    // fallthrough
                    if cmp_time_us(now_us, self.state_timeout) >= 0 {
                        self.state_timeout = now_us.wrapping_add(ATTITUDE_RESET_ACTIVE_TIME);
                        self.ar_state = ArState::Reset;
                    }
                    // low gain (default value of 0.25) during quiet phase
                    self.dcm_kp
                }
                ArState::Quiet => {
                    if cmp_time_us(now_us, self.state_timeout) >= 0 {
                        self.state_timeout = now_us.wrapping_add(ATTITUDE_RESET_ACTIVE_TIME);
                        self.ar_state = ArState::Reset;
                    }
                    // low gain (default value of 0.25) during quiet phase
                    self.dcm_kp
                }
                ArState::Reset => {
                    if cmp_time_us(now_us, self.state_timeout) >= 0 {
                        self.ar_state = ArState::Disarmed;
                    }
                    // high gain, 100x greater than normal, or 25, after quiet period
                    self.dcm_kp * 100.0
                }
                ArState::Disarmed => {
                    // Scale the kP to converge 10x faster when disarmed, ie 2.5
                    self.dcm_kp * 10.0
                }
            }
        } else {
            self.ar_state = ArState::Armed;
            self.dcm_kp
        }
    }

    /// C: src/main/flight/imu.c:910 (`imuUpdateAttitude`) mit
    /// `imuCalculateEstimatedAttitude` (Zeilen 795 ff.). Kursfehler
    /// (`magErr`, `cogErr`) sind 0, bis GPS und Kompass portiert sind.
    /// `gyro_avg` in Grad/s. `false`: keine Beschleunigung, nichts gerechnet.
    pub fn update(
        &mut self,
        now_us: u32,
        sh: &mut Shared,
        gyro_avg: [f32; 3],
        acc: &AccInput,
    ) -> bool {
        if sh.has_sensor(sensor::ACC) && acc.updated_once {
            // beim ersten Aufruf zählt `dt` ab 0, wie in C
            let delta_t = now_us.wrapping_sub(self.previous_imu_update_time) as i32;
            self.previous_imu_update_time = now_us;
            let dt = delta_t as f32 * 1e-6;

            let use_acc = imu_is_accelerometer_healthy(acc.magnitude);
            let kp = self.kp_gain(now_us, sh.armed(), use_acc, gyro_avg);
            self.imu.mahony(
                dt,
                [gyro_avg[0] * RAD, gyro_avg[1] * RAD, gyro_avg[2] * RAD],
                use_acc,
                acc.adc,
                0.0,
                kp,
            );
            self.imu.update_euler(sh);

            // Update the throttle correction for angle and supply it to the mixer
            let throttle_angle_correction = if self.throttle_angle_value != 0
                && sh.in_mode(mode::ANGLE | mode::HORIZON)
                && sh.armed()
            {
                self.calculate_throttle_angle_correction()
            } else {
                0
            };
            sh.throttle_angle_correction = throttle_angle_correction;
            true
        } else {
            sh.jerk_magnitude = 0.0;
            false
        }
    }

    /// C: src/main/flight/imu.c:897
    fn calculate_throttle_angle_correction(&self) -> i32 {
        /*
         * Use 0 as the throttle angle correction if we are inverted, vertical or with a
         * small angle < 0.86 deg
         * TODO: Define this small angle in config.
         */
        if self.imu.cos_tilt() <= 0.015 {
            return 0;
        }
        let mut angle =
            libm::rintf(acos_approx(self.imu.cos_tilt()) * self.throttle_angle_scale) as i32;
        if angle > 900 {
            angle = 900;
        }
        libm::rintf(
            self.throttle_angle_value as f32
                * sin_approx(angle as f32 / (900.0 * core::f32::consts::PI / 2.0)),
        ) as i32
    }

    /// C: src/main/flight/imu.c:1056
    pub fn is_upright(&self, sh: &Shared) -> bool {
        !sh.has_sensor(sensor::ACC)
            || (self.imu.established && self.imu.cos_tilt() > self.small_angle_cos_z)
    }
}
