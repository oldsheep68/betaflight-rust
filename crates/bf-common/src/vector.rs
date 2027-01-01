// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/vector.c

use crate::maths::{atan2_approx, sincosf_approx};

/// C: src/main/common/vector.h:32
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector2 {
    pub x: f32,
    pub y: f32,
}

impl Vector2 {
    /// C: src/main/common/vector.c:44
    pub fn add(&self, other: &Self) -> Self {
        Self {
            x: self.x + other.x,
            y: self.y + other.y,
        }
    }

    /// C: src/main/common/vector.c:52
    pub fn sub(&self, other: &Self) -> Self {
        Self {
            x: self.x - other.x,
            y: self.y - other.y,
        }
    }

    /// C: src/main/common/vector.c:60
    pub fn scale(&self, k: f32) -> Self {
        Self {
            x: self.x * k,
            y: self.y * k,
        }
    }

    /// C: src/main/common/vector.c:68
    pub fn dot(&self, other: &Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    /// C: src/main/common/vector.c:73
    pub fn cross(&self, other: &Self) -> f32 {
        self.x * other.y - self.y * other.x
    }

    /// C: src/main/common/vector.c:78
    pub fn norm_sq(&self) -> f32 {
        self.dot(self)
    }

    /// C: src/main/common/vector.c:83
    pub fn norm(&self) -> f32 {
        libm::sqrtf(self.norm_sq())
    }

    /// C: src/main/common/vector.c:88
    pub fn normalize(&self) -> Self {
        let norm_sq = self.norm_sq();
        if norm_sq > 0.0 {
            self.scale(1.0 / libm::sqrtf(norm_sq))
        } else {
            Self::default()
        }
    }

    /// C: src/main/common/vector.c:101
    /// rotate 2d vector by angle
    /// angle is in radians and positive means counterclockwise
    pub fn rotate(&self, angle: f32) -> Self {
        let (sin, cos) = sincosf_approx(angle);
        Self {
            x: self.x * cos - self.y * sin,
            y: self.x * sin + self.y * cos,
        }
    }

    /// C: src/main/common/vector.c:113
    /// The angle between a and b, 0 to pi radians, whichever way round is shorter.
    pub fn angle(&self, other: &Self) -> f32 {
        atan2_approx(libm::fabsf(self.cross(other)), self.dot(other))
    }
}

/// C: src/main/common/vector.h:39
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vector3 {
    /// C: src/main/common/vector.c:132
    pub fn add(&self, other: &Self) -> Self {
        Self {
            x: self.x + other.x,
            y: self.y + other.y,
            z: self.z + other.z,
        }
    }

    /// C: src/main/common/vector.c:141
    pub fn sub(&self, other: &Self) -> Self {
        Self {
            x: self.x - other.x,
            y: self.y - other.y,
            z: self.z - other.z,
        }
    }

    /// C: src/main/common/vector.c:150
    pub fn scale(&self, k: f32) -> Self {
        Self {
            x: self.x * k,
            y: self.y * k,
            z: self.z * k,
        }
    }

    /// C: src/main/common/vector.c:159
    pub fn dot(&self, other: &Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    /// C: src/main/common/vector.c:164
    pub fn cross(&self, other: &Self) -> Self {
        Self {
            x: self.y * other.z - self.z * other.y,
            y: self.z * other.x - self.x * other.z,
            z: self.x * other.y - self.y * other.x,
        }
    }

    /// C: src/main/common/vector.c:177
    pub fn norm_sq(&self) -> f32 {
        self.dot(self)
    }

    /// C: src/main/common/vector.c:182
    pub fn norm(&self) -> f32 {
        libm::sqrtf(self.norm_sq())
    }

    /// C: src/main/common/vector.c:187
    pub fn normalize(&self) -> Self {
        let norm_sq = self.norm_sq();
        if norm_sq > 0.0 {
            // Hopefully sqrt(nonzero) is quite large
            self.scale(1.0 / libm::sqrtf(norm_sq))
        } else {
            Self::default()
        }
    }
}

/// C: src/main/common/vector.h:46
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Matrix33 {
    pub m: [[f32; 3]; 3],
}

impl Matrix33 {
    /// C: src/main/common/vector.c:198
    pub fn mul_vec(&self, v: &Vector3) -> Vector3 {
        Vector3 {
            x: self.m[0][0] * v.x + self.m[0][1] * v.y + self.m[0][2] * v.z,
            y: self.m[1][0] * v.x + self.m[1][1] * v.y + self.m[1][2] * v.z,
            z: self.m[2][0] * v.x + self.m[2][1] * v.y + self.m[2][2] * v.z,
        }
    }

    /// C: src/main/common/vector.c:209
    pub fn trn_mul_vec(&self, v: &Vector3) -> Vector3 {
        Vector3 {
            x: self.m[0][0] * v.x + self.m[1][0] * v.y + self.m[2][0] * v.z,
            y: self.m[0][1] * v.x + self.m[1][1] * v.y + self.m[2][1] * v.z,
            z: self.m[0][2] * v.x + self.m[1][2] * v.y + self.m[2][2] * v.z,
        }
    }

    /// C: src/main/common/vector.c:220
    pub fn from_angles(roll: f32, pitch: f32, yaw: f32) -> Self {
        let (sinx, cosx) = sincosf_approx(roll);
        let (siny, cosy) = sincosf_approx(pitch);
        let (sinz, cosz) = sincosf_approx(yaw);
        Self {
            m: [
                [cosz * cosy, -cosy * sinz, siny],
                [
                    sinz * cosx + sinx * cosz * siny,
                    cosz * cosx - sinx * sinz * siny,
                    -sinx * cosy,
                ],
                [
                    sinx * sinz - cosz * cosx * siny,
                    sinx * cosz + sinz * cosx * siny,
                    cosy * cosx,
                ],
            ],
        }
    }

    /// C: src/main/common/vector.c:249
    pub fn yaw_z(yaw: f32) -> Self {
        let (sin_yaw, cos_yaw) = sincosf_approx(yaw);
        Self {
            m: [
                [cos_yaw, -sin_yaw, 0.0],
                [sin_yaw, cos_yaw, 0.0],
                [0.0, 0.0, 1.0],
            ],
        }
    }
}
