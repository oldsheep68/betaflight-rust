// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/imu.c

use bf_common::maths::{
    acos_approx, atan2_approx, cos_approx, degrees_to_radians, sincosf_approx, RAD,
};
use bf_common::vector::Matrix33;
use bf_config::gen_pg::{ImuConfig, ThrottleCorrectionConfig};

use crate::shared::{mode, Shared};

/// C: src/main/flight/imu.h:33
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quaternion {
    pub w: f32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// C: src/main/flight/imu.h:39
impl Quaternion {
    /// C: src/main/flight/imu.h:39
    pub const fn initial() -> Self {
        Self {
            w: 1.0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
        }
    }
}

/// C: src/main/flight/imu.h:41
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuaternionProducts {
    pub ww: f32,
    pub wx: f32,
    pub wy: f32,
    pub wz: f32,
    pub xx: f32,
    pub xy: f32,
    pub xz: f32,
    pub yy: f32,
    pub yz: f32,
    pub zz: f32,
}

/// C: src/main/flight/imu.h:44
impl QuaternionProducts {
    /// C: src/main/flight/imu.h:44
    pub const fn initial() -> Self {
        Self {
            ww: 1.0,
            wx: 0.0,
            wy: 0.0,
            wz: 0.0,
            xx: 0.0,
            xy: 0.0,
            xz: 0.0,
            yy: 0.0,
            yz: 0.0,
            zz: 0.0,
        }
    }
}

/// C: src/main/flight/imu.c:135
fn quaternion_compute_products(quat: &Quaternion) -> QuaternionProducts {
    QuaternionProducts {
        ww: quat.w * quat.w,
        wx: quat.w * quat.x,
        wy: quat.w * quat.y,
        wz: quat.w * quat.z,
        xx: quat.x * quat.x,
        xy: quat.x * quat.y,
        xz: quat.x * quat.z,
        yy: quat.y * quat.y,
        yz: quat.y * quat.z,
        zz: quat.z * quat.z,
    }
}

/// C: src/main/flight/imu.c:83
const SPIN_RATE_LIMIT: f32 = 20.0;

/// C: src/main/flight/imu.c:233
fn inv_sqrt(x: f32) -> f32 {
    1.0 / libm::sqrtf(x)
}

/// C: src/main/common/maths.h:27
fn sq(x: f32) -> f32 {
    x * x
}

/// C: src/main/flight/imu.c:1023
fn quaternion_multiplication(q1: &Quaternion, q2: &Quaternion) -> Quaternion {
    // A - H: Quaternion multiplication algorithm
    let a = (q1.w + q1.x) * (q2.w + q2.x);
    let b = (q1.z - q1.y) * (q2.y - q2.z);
    let c = (q1.w - q1.x) * (q2.y + q2.z);
    let d = (q1.y + q1.z) * (q2.w - q2.x);
    let e = (q1.x + q1.z) * (q2.x + q2.y);
    let f = (q1.x - q1.z) * (q2.x - q2.y);
    let g = (q1.w + q1.y) * (q2.w - q2.z);
    let h = (q1.w - q1.y) * (q2.w + q2.z);
    Quaternion {
        w: b + (-e - f + g + h) / 2.0,
        x: a - (e + f + g + h) / 2.0,
        y: c + (e - f + g - h) / 2.0,
        z: d + (e - f - g + h) / 2.0,
    }
}

pub struct Imu {
    /// C: `q`
    pub q: Quaternion,
    /// C: `headfree`
    pub headfree: Quaternion,
    /// C: `offset`
    pub offset: Quaternion,
    /// C: `rMat`
    pub r_mat: Matrix33,
    /// C: `qP`
    q_p: QuaternionProducts,
    /// C: `attitudeIsEstablished`
    pub established: bool,
    /// C: `imuRuntimeConfig.imuDcmKi`
    dcm_ki: f32,
    /// C: `integralFBx`, `integralFBy`, `integralFBz`
    integral_fb: [f32; 3],
}

impl Imu {
    /// C: src/main/flight/imu.c:186 (`imuConfigure`) und
    /// src/main/flight/imu.c:205 (`imuInit`).
    pub fn new(cfg: &ImuConfig, throttle: &ThrottleCorrectionConfig) -> Self {
        // `imuConfigure`: Werte, die in dieser Aufgabe keine Rolle spielen,
        // werden gelesen, aber nicht gehalten.
        let _dcm_kp = cfg.imu_dcm_kp as f32 / 10000.0;
        let _declination_rad = (cfg.mag_declination as f32 / 10.0) * RAD;
        let _small_angle_cos_z = cos_approx(degrees_to_radians(cfg.small_angle as i16));
        let _throttle_angle_scale =
            (1800.0 / core::f32::consts::PI) * (900.0 / throttle.throttle_correction_angle as f32);
        let _throttle_angle_value = throttle.throttle_correction_value;

        let mut imu = Self {
            q: Quaternion::initial(),
            headfree: Quaternion::initial(),
            offset: Quaternion::initial(),
            r_mat: Matrix33 { m: [[0.0; 3]; 3] },
            q_p: QuaternionProducts::initial(),
            established: false,
            dcm_ki: cfg.imu_dcm_ki as f32 / 10000.0,
            integral_fb: [0.0, 0.0, 0.0],
        };
        // `imuInit`: `canUseGPSHeading` und `imuIsHeadingValid` sind
        // nicht im Umfang; nur die Drehmatrix wird aufgebaut.
        imu.compute_rotation_matrix();
        imu
    }

    /// C: src/main/flight/imu.c:191 (`imuRuntimeConfig.imuDcmKi`)
    pub fn set_dcm_ki(&mut self, cfg: &ImuConfig) {
        self.dcm_ki = cfg.imu_dcm_ki as f32 / 10000.0;
    }

    /// C: src/main/flight/imu.c:149
    fn compute_rotation_matrix(&mut self) {
        self.q_p = quaternion_compute_products(&self.q);
        let q_p = self.q_p;
        self.r_mat.m = [
            [
                1.0 - 2.0 * q_p.yy - 2.0 * q_p.zz,
                2.0 * (q_p.xy + -q_p.wz),
                2.0 * (q_p.xz - -q_p.wy),
            ],
            [
                2.0 * (q_p.xy - -q_p.wz),
                1.0 - 2.0 * q_p.xx - 2.0 * q_p.zz,
                2.0 * (q_p.yz + -q_p.wx),
            ],
            [
                2.0 * (q_p.xz + -q_p.wy),
                2.0 * (q_p.yz - -q_p.wx),
                1.0 - 2.0 * q_p.xx - 2.0 * q_p.yy,
            ],
        ];
    }

    /// C: src/main/flight/imu.c:243
    /// `heading_err` ist die Summe `headingErrCog + headingErrMag` aus C.
    pub fn mahony(
        &mut self,
        dt: f32,
        gyro: [f32; 3],
        use_acc: bool,
        acc: [f32; 3],
        heading_err: f32,
        kp: f32,
    ) {
        let mut gx = gyro[0];
        let mut gy = gyro[1];
        let mut gz = gyro[2];
        let mut ax = acc[0];
        let mut ay = acc[1];
        let mut az = acc[2];

        // Calculate general spin rate (rad/s)
        let spin_rate = libm::sqrtf(sq(gx) + sq(gy) + sq(gz));

        let mut ex = 0.0;
        let mut ey = 0.0;
        let mut ez = 0.0;

        // Add error from magnetometer and Cog
        ex += self.r_mat.m[2][0] * heading_err;
        ey += self.r_mat.m[2][1] * heading_err;
        ez += self.r_mat.m[2][2] * heading_err;

        // Use measured acceleration vector
        let mut recip_acc_norm = sq(ax) + sq(ay) + sq(az);
        if use_acc && recip_acc_norm > 0.01 {
            // Normalise accelerometer measurement; useAcc is true when all smoothed
            // acc axes are within 20% of 1G
            recip_acc_norm = inv_sqrt(recip_acc_norm);

            ax *= recip_acc_norm;
            ay *= recip_acc_norm;
            az *= recip_acc_norm;

            // Error is sum of cross product between estimated direction and
            // measured direction of gravity.
            ex += ay * self.r_mat.m[2][2] - az * self.r_mat.m[2][1];
            ey += az * self.r_mat.m[2][0] - ax * self.r_mat.m[2][2];
            ez += ax * self.r_mat.m[2][1] - ay * self.r_mat.m[2][0];
        }

        // Compute and apply integral feedback if enabled
        if self.dcm_ki > 0.0 {
            // Stop integrating if spinning beyond the certain limit
            if spin_rate < SPIN_RATE_LIMIT * RAD {
                self.integral_fb[0] += self.dcm_ki * ex * dt;
                self.integral_fb[1] += self.dcm_ki * ey * dt;
                self.integral_fb[2] += self.dcm_ki * ez * dt;
            }
        } else {
            self.integral_fb = [0.0, 0.0, 0.0];
        }

        // Apply proportional and integral feedback
        gx += kp * ex + self.integral_fb[0];
        gy += kp * ey + self.integral_fb[1];
        gz += kp * ez + self.integral_fb[2];

        // Integrate rate of change of quaternion
        gx *= 0.5 * dt;
        gy *= 0.5 * dt;
        gz *= 0.5 * dt;

        let buffer = self.q;
        self.q.w += -buffer.x * gx - buffer.y * gy - buffer.z * gz;
        self.q.x += buffer.w * gx + buffer.y * gz - buffer.z * gy;
        self.q.y += buffer.w * gy - buffer.x * gz + buffer.z * gx;
        self.q.z += buffer.w * gz + buffer.x * gy - buffer.y * gx;

        // Normalize quaternion
        let inv_sqrt = inv_sqrt(sq(self.q.w) + sq(self.q.x) + sq(self.q.y) + sq(self.q.z));
        self.q.w *= inv_sqrt;
        self.q.x *= inv_sqrt;
        self.q.y *= inv_sqrt;
        self.q.z *= inv_sqrt;

        // Update rotation matrix
        self.compute_rotation_matrix();

        // Attitude is now established
        self.established = true;
    }

    /// C: src/main/flight/imu.c:329
    pub fn update_euler(&self, sh: &mut Shared) {
        if sh.in_mode(mode::HEADFREE) {
            let buffer = quaternion_compute_products(&self.headfree);
            sh.attitude = [
                libm::rintf(
                    atan2_approx(
                        2.0 * (buffer.wx + buffer.yz),
                        1.0 - 2.0 * (buffer.xx + buffer.yy),
                    ) * (1800.0 / core::f32::consts::PI),
                ) as i16,
                libm::rintf(
                    (0.5 * core::f32::consts::PI - acos_approx(2.0 * (buffer.wy - buffer.xz)))
                        * (1800.0 / core::f32::consts::PI),
                ) as i16,
                libm::rintf(
                    -atan2_approx(
                        2.0 * (buffer.wz + buffer.xy),
                        1.0 - 2.0 * (buffer.yy + buffer.zz),
                    ) * (1800.0 / core::f32::consts::PI),
                ) as i16,
            ];
        } else {
            sh.attitude = [
                libm::rintf(
                    atan2_approx(self.r_mat.m[2][1], self.r_mat.m[2][2])
                        * (1800.0 / core::f32::consts::PI),
                ) as i16,
                libm::rintf(
                    (0.5 * core::f32::consts::PI - acos_approx(-self.r_mat.m[2][0]))
                        * (1800.0 / core::f32::consts::PI),
                ) as i16,
                libm::rintf(
                    -atan2_approx(self.r_mat.m[1][0], self.r_mat.m[0][0])
                        * (1800.0 / core::f32::consts::PI),
                ) as i16,
            ];
        }
        if sh.attitude[2] < 0 {
            sh.attitude[2] += 3600;
        }
    }

    /// C: src/main/flight/imu.c:950
    pub fn cos_tilt(&self) -> f32 {
        self.r_mat.m[2][2]
    }

    /// C: src/main/flight/imu.c:945
    pub fn sin_pitch(&self) -> f32 {
        -self.r_mat.m[2][0]
    }

    /// C: src/main/flight/imu.c:1005
    pub fn headfree_offset_set(&mut self, sh: &Shared) -> bool {
        if sh.attitude[0].unsigned_abs() < 450 && sh.attitude[1].unsigned_abs() < 450 {
            let yaw = -atan2_approx(
                2.0 * (self.q_p.wz + self.q_p.xy),
                1.0 - 2.0 * (self.q_p.yy + self.q_p.zz),
            );
            let (sin, cos) = sincosf_approx(yaw / 2.0);
            self.offset = Quaternion {
                w: cos,
                x: 0.0,
                y: 0.0,
                z: sin,
            };
            true
        } else {
            false
        }
    }

    /// C: src/main/flight/imu.c:1040
    pub fn headfree_transform(&mut self, v: &mut [f32; 3]) {
        // Transform body vector into earth frame by using headfree quaternion
        self.headfree = quaternion_multiplication(&self.offset, &self.q);
        let buffer = quaternion_compute_products(&self.headfree);
        let x = (buffer.ww + buffer.xx - buffer.yy - buffer.zz) * v[0]
            + 2.0 * (buffer.xy + buffer.wz) * v[1]
            + 2.0 * (buffer.xz - buffer.wy) * v[2];
        let y = 2.0 * (buffer.xy - buffer.wz) * v[0]
            + (buffer.ww - buffer.xx + buffer.yy - buffer.zz) * v[1]
            + 2.0 * (buffer.yz + buffer.wx) * v[2];
        let z = 2.0 * (buffer.xz + buffer.wy) * v[0]
            + 2.0 * (buffer.yz - buffer.wx) * v[1]
            + (buffer.ww - buffer.xx - buffer.yy + buffer.zz) * v[2];
        v[0] = x;
        v[1] = y;
        v[2] = z;
    }
}
