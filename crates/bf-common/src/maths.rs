// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/maths.c
#![allow(clippy::excessive_precision, clippy::approx_constant)]

/// C: src/main/common/maths.h:36
#[allow(non_upper_case_globals)]
pub(crate) const M_PIf: f32 = 3.14159265358979323846;

/// C: src/main/common/maths.h:38
pub(crate) const INV_PIO2: f32 = 2.0 / M_PIf;

/// C: src/main/common/maths.h:40
pub const RAD: f32 = M_PIf / 180.0;

// ---------- sin/cos approximations (FAST_MATH) ----------

/// C: src/main/common/maths.c:34
/// Pre-scaled for u = r*(π/2). Hex float literals from maths.c are
/// given as exact decimal expansions in the comments there.
fn sin_poly5_r(r: f32, s: f32) -> f32 {
    const C0: f32 = 1.5707871913909912109375;
    const C1: f32 = -0.6456851959228515625;
    const C2: f32 = 7.756288349628448486328125e-2;
    r * ((C2 * s + C1) * s + C0)
}

/// C: src/main/common/maths.c:43
fn cos_poly6_r(s: f32) -> f32 {
    const D1: f32 = -1.2336976528167724609375;
    const D2: f32 = 0.25360107421875;
    const D3: f32 = -2.04083733260631561279296875e-2;
    ((D3 * s + D2) * s + D1) * s + 1.0
}

/// C: src/main/common/maths.c:52
/// r ∈ [-0.5, 0.5], q is the quadrant index.
fn range_reduce(x: f32) -> (f32, i32) {
    let t = x * INV_PIO2;
    let qf = libm::roundf(t);
    (t - qf, qf as i32)
}

/// C: src/main/common/maths.c:62
fn sinf_quadrant_r(r: f32, q: i32) -> f32 {
    let s = r * r;
    let q = q & 3;
    if q & 1 != 0 {
        // odd: use cos, sign handled below
        let v = cos_poly6_r(s);
        if q & 2 != 0 {
            -v
        } else {
            v
        }
    } else {
        // even: use sin
        let v = sin_poly5_r(r, s);
        if q & 2 != 0 {
            -v
        } else {
            v
        }
    }
}

/// C: src/main/common/maths.c:76
fn cosf_quadrant_r(r: f32, q: i32) -> f32 {
    let s = r * r;
    let q = q & 3;
    if q & 1 != 0 {
        // odd: -sin, sign handled below
        let v = -sin_poly5_r(r, s);
        if q & 2 != 0 {
            -v
        } else {
            v
        }
    } else {
        // even: cos
        let v = cos_poly6_r(s);
        if q & 2 != 0 {
            -v
        } else {
            v
        }
    }
}

/// C: src/main/common/maths.c:90
fn sincosf_quadrant_r(r: f32, q: i32) -> (f32, f32) {
    let s = r * r;
    let q = q & 3;
    let sb = sin_poly5_r(r, s);
    let cb = cos_poly6_r(s);
    // map to base values in registers
    let sv = if q & 1 != 0 { cb } else { sb }; // odd quadrants: use cos
    let mut cv = if q & 1 != 0 { -sb } else { cb }; // odd quadrants: cos->sin mapping
    let mut sv = sv;
    // flip signs for quadrants 2 and 3
    if q & 2 != 0 {
        sv = -sv;
        cv = -cv;
    }
    (sv, cv)
}

/// C: src/main/common/maths.c:109
pub fn sin_approx(x: f32) -> f32 {
    let (r, q) = range_reduce(x);
    sinf_quadrant_r(r, q)
}

/// C: src/main/common/maths.c:117
pub fn cos_approx(x: f32) -> f32 {
    let (r, q) = range_reduce(x);
    cosf_quadrant_r(r, q)
}

/// C: src/main/common/maths.c:125
pub fn sincosf_approx(x: f32) -> (f32, f32) {
    let (r, q) = range_reduce(x);
    sincosf_quadrant_r(r, q)
}

/// C: src/main/common/maths.c:137
/// Initial implementation by Crashpilot1000 (https://github.com/Crashpilot1000/HarakiriWebstore1/blob/396715f73c6fcf859e0db0f34e12fe44bace6483/src/mw.c#L1292)
/// Polynomial coefficients by Andor (http://www.dsprelated.com/showthread/comp.dsp/21872-1.php) optimized by Ledvinap to save one multiplication
/// Max absolute error 0,000027 degree
/// atan2_approx maximum absolute error = 7.152557e-07 rads (4.098114e-05 degree)
pub fn atan2_approx(y: f32, x: f32) -> f32 {
    const ATAN_POLY_COEF1: f32 = 3.14551665884836e-07;
    const ATAN_POLY_COEF2: f32 = 0.99997356613987;
    const ATAN_POLY_COEF3: f32 = 0.14744007058297684;
    const ATAN_POLY_COEF4: f32 = 0.3099814292351353;
    const ATAN_POLY_COEF5: f32 = 0.05030176425872175;
    const ATAN_POLY_COEF6: f32 = 0.1471039133652469;
    const ATAN_POLY_COEF7: f32 = 0.6444640676891548;

    let abs_x = libm::fabsf(x);
    let abs_y = libm::fabsf(y);
    let mut res = if abs_x > abs_y { abs_x } else { abs_y }; // MAX
    if res != 0.0 {
        res = (if abs_x < abs_y { abs_x } else { abs_y }) / res; // MIN
    } else {
        res = 0.0;
    }
    res = -((((ATAN_POLY_COEF5 * res - ATAN_POLY_COEF4) * res - ATAN_POLY_COEF3) * res
        - ATAN_POLY_COEF2)
        * res
        - ATAN_POLY_COEF1)
        / ((ATAN_POLY_COEF7 * res + ATAN_POLY_COEF6) * res + 1.0);
    if abs_y > abs_x {
        res = (M_PIf / 2.0) - res;
    }
    if x < 0.0 {
        res = M_PIf - res;
    }
    if y < 0.0 {
        res = -res;
    }
    res
}

/// C: src/main/common/maths.c:164
/// http://http.developer.nvidia.com/Cg/acos.html
/// Handbook of Mathematical Functions
/// M. Abramowitz and I.A. Stegun, Ed.
/// acos_approx maximum absolute error = 6.760856e-05 rads (3.873685e-03 degree)
pub fn acos_approx(x: f32) -> f32 {
    let xa = libm::fabsf(x);
    let result = libm::sqrtf(1.0 - xa)
        * (1.5707288 + xa * (-0.2121144 + xa * (0.0742610 + (-0.0187293 * xa))));
    if x < 0.0 {
        M_PIf - result
    } else {
        result
    }
}

/// C: src/main/common/maths.c:174
pub fn asin_approx(x: f32) -> f32 {
    (M_PIf * 0.5) - acos_approx(x)
}

/// C: src/main/common/maths.c:237
pub fn degrees_to_radians(degrees: i16) -> f32 {
    degrees as f32 * RAD
}

/// C: src/main/common/maths.c:190
pub fn apply_deadband(value: i32, deadband: i32) -> i32 {
    // `abs(value)` in C overflows for `INT_MIN`; `unsigned_abs` keeps
    // the comparison defined. The result uses wrapping arithmetic.
    let inside = deadband > 0 && value.unsigned_abs() < deadband as u32;
    if inside {
        return 0;
    }
    if value >= 0 {
        value.wrapping_sub(deadband)
    } else {
        value.wrapping_add(deadband)
    }
}

/// C: src/main/common/maths.c:199
pub fn fapply_deadband(value: f32, deadband: f32) -> f32 {
    if libm::fabsf(value) < deadband {
        return 0.0;
    }
    if value >= 0.0 {
        value - deadband
    } else {
        value + deadband
    }
}

/// C: src/main/common/maths.h:96
#[allow(non_snake_case)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Stdev {
    pub m_oldM: f32,
    pub m_newM: f32,
    pub m_oldS: f32,
    pub m_newS: f32,
    pub m_n: i32,
}

impl Stdev {
    /// C: src/main/common/maths.c:208
    pub fn new() -> Self {
        Self::default()
    }

    /// C: src/main/common/maths.c:208
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// C: src/main/common/maths.c:213
    pub fn push(&mut self, x: f32) {
        self.m_n = self.m_n.wrapping_add(1);
        if self.m_n == 1 {
            self.m_oldM = x;
            self.m_newM = x;
            self.m_oldS = 0.0;
        } else {
            self.m_newM = self.m_oldM + (x - self.m_oldM) / self.m_n as f32;
            self.m_newS = self.m_oldS + (x - self.m_oldM) * (x - self.m_newM);
            self.m_oldM = self.m_newM;
            self.m_oldS = self.m_newS;
        }
    }

    /// C: src/main/common/maths.c:227
    pub fn variance(&self) -> f32 {
        if self.m_n > 1 {
            self.m_newS / self.m_n.wrapping_sub(1) as f32
        } else {
            0.0
        }
    }

    /// C: src/main/common/maths.c:232
    pub fn standard_deviation(&self) -> f32 {
        libm::sqrtf(self.variance())
    }
}

/// C: src/main/common/maths.c:242
pub fn scale_range(x: i32, src_from: i32, src_to: i32, dest_from: i32, dest_to: i32) -> i32 {
    if src_to == src_from {
        return dest_from;
    }
    // C uses `long` (64 bit on the PC oracle); keep the 64-bit
    // wrapping arithmetic and truncate the quotient as C does.
    let a = (dest_to as i64)
        .wrapping_sub(dest_from as i64)
        .wrapping_mul((x as i64).wrapping_sub(src_from as i64));
    let b = (src_to as i64).wrapping_sub(src_from as i64);
    (a.wrapping_div(b) as i32).wrapping_add(dest_from)
}

/// C: src/main/common/maths.c:249
pub fn scale_rangef(x: f32, src_from: f32, src_to: f32, dest_from: f32, dest_to: f32) -> f32 {
    let a = (dest_to - dest_from) * (x - src_from);
    let b = src_to - src_from;
    (a / b) + dest_from
}

/// C: src/main/common/maths.c:397
/// Cubic polynomial blending function
fn cubic_blend(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// C: src/main/common/maths.c:403
/// Smooth step-up transition function from 0 to 1
pub fn smooth_step_up_transition(x: f32, center: f32, width: f32) -> f32 {
    let half_width = width * 0.5;
    let left_limit = center - half_width;
    let right_limit = center + half_width;

    if x < left_limit {
        0.0
    } else if x > right_limit {
        1.0
    } else {
        let t = (x - left_limit) / width; // Normalize x within the range
        cubic_blend(t)
    }
}
