// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/filter.c
#![allow(clippy::excessive_precision, clippy::approx_constant)]
use crate::maths::{sin_approx, sincosf_approx, M_PIf, RAD};

/// C: src/main/common/filter.c:31
/// PTn cutoff correction = 1 / sqrt(2^(1/n) - 1)
pub const CUTOFF_CORRECTION_PT2: f32 = 1.553773974;

/// C: src/main/common/filter.c:32
pub const CUTOFF_CORRECTION_PT3: f32 = 1.961459177;

/// C: src/main/common/filter.h:30
#[allow(non_snake_case, non_camel_case_types)]
pub enum LowpassFilterType {
    FILTER_PT1 = 0,
    FILTER_SVF,
    FILTER_PT2,
    FILTER_PT3,
}

// ---------- NULL filter ----------

/// C: src/main/common/filter.c:37
pub fn null_filter_apply(input: f32) -> f32 {
    input
}

// ---------- PT1 ----------

/// C: src/main/common/filter.c:45
pub fn pt1_filter_gain(f_cut: f32, d_t: f32) -> f32 {
    let omega = 2.0 * M_PIf * f_cut * d_t;
    omega / (omega + 1.0)
}

/// C: src/main/common/filter.c:52
/// Calculates filter gain based on delay (time constant of filter) - time it takes for filter response to reach 63.2% of a step input.
pub fn pt1_filter_gain_from_delay(delay: f32, d_t: f32) -> f32 {
    if delay <= 0.0 {
        return 1.0; // gain = 1 means no filtering
    }
    d_t / (d_t + delay)
}

/// C: src/main/common/filter.h:37
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pt1Filter {
    pub state: f32,
    pub k: f32,
}

impl Pt1Filter {
    /// C: src/main/common/filter.c:63
    pub fn new(k: f32) -> Self {
        Self { state: 0.0, k }
    }

    /// C: src/main/common/filter.c:69
    pub fn set_k(&mut self, k: f32) {
        self.k = k;
    }

    /// C: src/main/common/filter.c:74
    pub fn apply(&mut self, input: f32) -> f32 {
        self.state = self.state + self.k * (input - self.state);
        self.state
    }
}

// ---------- PT2 ----------

/// C: src/main/common/filter.c:82
/// shift f_cut to satisfy -3dB cutoff condition
pub fn pt2_filter_gain(f_cut: f32, d_t: f32) -> f32 {
    pt1_filter_gain(f_cut * CUTOFF_CORRECTION_PT2, d_t)
}

/// C: src/main/common/filter.c:89
/// Calculates filter gain based on delay (time constant of filter) - time it takes for filter response to reach 63.2% of a step input.
pub fn pt2_filter_gain_from_delay(delay: f32, d_t: f32) -> f32 {
    if delay <= 0.0 {
        return 1.0; // gain = 1 means no filtering
    }
    d_t / (d_t + delay * CUTOFF_CORRECTION_PT2)
}

/// C: src/main/common/filter.h:42
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pt2Filter {
    pub state: f32,
    pub state1: f32,
    pub k: f32,
}

impl Pt2Filter {
    /// C: src/main/common/filter.c:100
    pub fn new(k: f32) -> Self {
        Self {
            state: 0.0,
            state1: 0.0,
            k,
        }
    }

    /// C: src/main/common/filter.c:107
    pub fn set_k(&mut self, k: f32) {
        self.k = k;
    }

    /// C: src/main/common/filter.c:112
    pub fn apply(&mut self, input: f32) -> f32 {
        self.state1 = self.state1 + self.k * (input - self.state1);
        self.state = self.state + self.k * (self.state1 - self.state);
        self.state
    }
}

// ---------- PT3 ----------

/// C: src/main/common/filter.c:121
/// shift f_cut to satisfy -3dB cutoff condition
pub fn pt3_filter_gain(f_cut: f32, d_t: f32) -> f32 {
    pt1_filter_gain(f_cut * CUTOFF_CORRECTION_PT3, d_t)
}

/// C: src/main/common/filter.c:128
/// Calculates filter gain based on delay (time constant of filter) - time it takes for filter response to reach 63.2% of a step input.
pub fn pt3_filter_gain_from_delay(delay: f32, d_t: f32) -> f32 {
    if delay <= 0.0 {
        return 1.0; // gain = 1 means no filtering
    }
    d_t / (d_t + delay * CUTOFF_CORRECTION_PT3)
}

/// C: src/main/common/filter.h:48
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pt3Filter {
    pub state: f32,
    pub state1: f32,
    pub state2: f32,
    pub k: f32,
}

impl Pt3Filter {
    /// C: src/main/common/filter.c:139
    pub fn new(k: f32) -> Self {
        Self {
            state: 0.0,
            state1: 0.0,
            state2: 0.0,
            k,
        }
    }

    /// C: src/main/common/filter.c:147
    pub fn set_k(&mut self, k: f32) {
        self.k = k;
    }

    /// C: src/main/common/filter.c:152
    pub fn apply(&mut self, input: f32) -> f32 {
        self.state1 = self.state1 + self.k * (input - self.state1);
        self.state2 = self.state2 + self.k * (self.state1 - self.state2);
        self.state = self.state + self.k * (self.state2 - self.state);
        self.state
    }
}

// ---------- SVF filters ----------

/// C: src/main/common/filter.c:164
/// get notch filter Q given center frequency (f0) and lower cutoff frequency (f1)
/// Q = f0 / (f2 - f1) ; f2 = f0^2 / f1
pub fn filter_get_notch_q(center_freq: f32, cutoff_freq: f32) -> f32 {
    center_freq * cutoff_freq / (center_freq * center_freq - cutoff_freq * cutoff_freq)
}

/// C: src/main/common/filter.h:58
/// SVF filter in TPT form
/// heavily optimized to work as a lowpass filter
/// Q is always 0.7071 or butterworth
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SvfLowpass {
    pub f: f32,
    pub a1: f32,
    pub a2: f32,
    pub ic1: f32,
    pub ic2: f32,
}

impl SvfLowpass {
    /// C: src/main/common/filter.c:169
    pub fn new(filter_freq: f32, dt: f32) -> Self {
        let mut filter = Self {
            f: 0.0,
            a1: 0.0,
            a2: 0.0,
            ic1: 0.0,
            ic2: 0.0,
        };
        filter.update(filter_freq, dt);
        // zero initial samples
        filter.ic2 = 0.0;
        filter.ic1 = 0.0;
        filter
    }

    /// C: src/main/common/filter.c:178
    pub fn update(&mut self, filter_freq: f32, dt: f32) {
        const INV_BUTTERWORTH_Q: f32 = 1.41421356237; // Q is always set to this value, we can remove Q
        let (sn, cs) = sincosf_approx(M_PIf * filter_freq * dt);
        let f = sn / cs;
        let inv_denom = 1.0 / (1.0 + f * (f + INV_BUTTERWORTH_Q));
        self.a1 = inv_denom;
        self.a2 = f * inv_denom;
        self.f = f;
    }

    /// C: src/main/common/filter.c:192
    /// Computes a SVF filter in TPT form on a sample
    pub fn apply(&mut self, input: f32) -> f32 {
        let a1 = self.a1;
        let a2 = self.a2;
        let f = self.f;
        let ic1 = self.ic1;
        let ic2 = self.ic2;
        let v3 = input - ic2;
        let v1 = a1 * ic1 + a2 * v3;
        let v2 = ic2 + f * v1;
        self.ic1 = 2.0 * v1 - ic1;
        self.ic2 = 2.0 * v2 - ic2;
        v2
    }
}

/// C: src/main/common/filter.h:70
/// SVF filter in TPT form
/// this version will have issues if you change Q on the fly
/// Q must remain constant across updates as Q is baked into ic1q
/// heavily optimized to work as a notch filter
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SvfNotch {
    pub a1: f32,
    pub a2q: f32,  // a2 * q
    pub fq: f32,   // f * Q
    pub ic1q: f32, // State 1 scaled by q
    pub ic2: f32,  // State 2 (unscaled)
}

impl SvfNotch {
    /// C: src/main/common/filter.c:210
    pub fn new(filter_freq: f32, dt: f32, q: f32) -> Self {
        let mut filter = Self {
            a1: 0.0,
            a2q: 0.0,
            fq: 0.0,
            ic1q: 0.0,
            ic2: 0.0,
        };
        filter.update(filter_freq, dt, q);
        filter.ic1q = 0.0; // State 1 scaled by q
        filter.ic2 = 0.0; // State 2 (unscaled)
        filter
    }

    /// C: src/main/common/filter.c:218
    pub fn update(&mut self, filter_freq: f32, dt: f32, q: f32) {
        let (sn, cs) = sincosf_approx(M_PIf * filter_freq * dt);
        let f = sn / cs;
        let q_inv = 1.0 / q; // Still need this for a1/a2
        let inv_denom = 1.0 / (1.0 + f * (f + q_inv));
        self.a1 = inv_denom;
        self.a2q = (f * inv_denom) * q_inv;
        self.fq = f * q; // Division replaced by multiplication
    }

    /// C: src/main/common/filter.c:232
    pub fn apply(&mut self, input: f32) -> f32 {
        let a1 = self.a1;
        let a2q = self.a2q;
        let fq = self.fq;
        let v3 = input - self.ic2;
        let v1q = a1 * self.ic1q + a2q * v3; // This is now (q * BP)
        let v2 = self.ic2 + fq * v1q; // Equivalent to ic2 + f * BP
                                      // Update scaled states
        self.ic1q = 2.0 * v1q - self.ic1q;
        self.ic2 = 2.0 * v2 - self.ic2;
        input - v1q
    }
}

/// C: src/main/common/filter.h:80
/// SVF filter in TPT form
/// heavily optimized to work as a notch filter with a weight
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy)]
pub struct RpmNotch {
    pub f: f32,
    pub a1: f32,
    pub a2: f32,
    pub wq: f32, // q * weight — fully precomputed notch+weight term
    pub ic1: [f32; 3],
    pub ic2: [f32; 3],
}

impl RpmNotch {
    /// C: src/main/common/filter.c:248
    pub fn new(filter_freq: f32, dt: f32, q: f32, weight: f32) -> Self {
        let mut filter = Self {
            f: 0.0,
            a1: 0.0,
            a2: 0.0,
            wq: 0.0,
            ic1: [0.0; 3],
            ic2: [0.0; 3],
        };
        filter.update(filter_freq, dt, q, weight);
        // zero initial samples
        for slot in filter.ic1.iter_mut() {
            *slot = 0.0;
        }
        for slot in filter.ic2.iter_mut() {
            *slot = 0.0;
        }
        filter
    }

    /// C: src/main/common/filter.c:258
    pub fn update(&mut self, filter_freq: f32, dt: f32, q: f32, weight: f32) {
        let (sn, cs) = sincosf_approx(M_PIf * filter_freq * dt);
        let f = sn / cs;
        let q_inv = 1.0 / q;
        let a1 = 1.0 / (1.0 + f * (f + q_inv));
        self.f = f;
        self.a1 = a1;
        self.a2 = f * a1;
        self.wq = q_inv * weight;
    }

    /// C: src/main/common/filter.c:273
    pub fn apply(&mut self, input: &mut [f32; 3]) {
        let a1 = self.a1;
        let a2 = self.a2;
        let f = self.f;
        let wq = self.wq;
        for i in 0..3 {
            let ic2 = self.ic2.get(i).copied().unwrap_or(0.0);
            let ic1 = self.ic1.get(i).copied().unwrap_or(0.0);
            let inp = input.get(i).copied().unwrap_or(0.0);
            let v3 = inp - ic2;
            let v1 = a1 * ic1 + a2 * v3;
            let v2 = ic2 + f * v1;
            if let Some(slot) = self.ic1.get_mut(i) {
                *slot = 2.0 * v1 - ic1;
            }
            if let Some(slot) = self.ic2.get_mut(i) {
                *slot = 2.0 * v2 - ic2;
            }
            if let Some(slot) = input.get_mut(i) {
                *slot -= wq * v1;
            }
        }
    }
}

// ---------- Phase Compensator (Lead-Lag-Compensator) ----------

/// C: src/main/common/filter.h:89
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy)]
pub struct PhaseComp {
    pub b0: f32,
    pub b1: f32,
    pub a1: f32,
    pub x1: f32,
    pub y1: f32,
}

impl PhaseComp {
    /// C: src/main/common/filter.c:292
    pub fn new(center_freq_hz: f32, center_phase_deg: f32, looptime_us: u32) -> Self {
        let mut filter = Self {
            b0: 0.0,
            b1: 0.0,
            a1: 0.0,
            x1: 0.0,
            y1: 0.0,
        };
        filter.update(center_freq_hz, center_phase_deg, looptime_us);
        filter.x1 = 0.0;
        filter.y1 = 0.0;
        filter
    }

    /// C: src/main/common/filter.c:300
    pub fn update(&mut self, center_freq_hz: f32, center_phase_deg: f32, looptime_us: u32) {
        let omega = 2.0 * M_PIf * center_freq_hz * looptime_us as f32 * 1e-6;
        let sn = sin_approx(center_phase_deg * RAD);
        let gain = (1.0 + sn) / (1.0 - sn);
        // approximate prewarping (series expansion)
        let alpha = (12.0 - omega * omega) / (6.0 * omega * libm::sqrtf(gain));
        self.b0 = 1.0 + alpha * gain;
        self.b1 = 2.0 - self.b0;
        self.a1 = 1.0 - alpha;
        let a0 = 1.0 / (1.0 + alpha);
        self.b0 *= a0;
        self.b1 *= a0;
        self.a1 *= a0;
    }

    /// C: src/main/common/filter.c:318
    pub fn apply(&mut self, input: f32) -> f32 {
        // compute result
        let result = self.b0 * input + self.b1 * self.x1 - self.a1 * self.y1;
        // shift input to x1 and result to y1
        self.x1 = input;
        self.y1 = result;
        result
    }

    /// C: src/main/common/filter.c:330
    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }
}

// ---------- Slew filter with limit ----------

/// C: src/main/common/filter.h:94
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy)]
pub struct SlewFilter {
    pub state: f32,
    pub slewLimit: f32,
    pub threshold: f32,
}

impl SlewFilter {
    /// C: src/main/common/filter.c:338
    pub fn new(slew_limit: f32, threshold: f32) -> Self {
        Self {
            state: 0.0,
            slewLimit: slew_limit,
            threshold,
        }
    }

    /// C: src/main/common/filter.c:345
    pub fn apply(&mut self, input: f32) -> f32 {
        if self.state >= self.threshold {
            if input >= self.state - self.slewLimit {
                self.state = input;
            }
        } else if self.state <= -self.threshold {
            if input <= self.state + self.slewLimit {
                self.state = input;
            }
        } else {
            self.state = input;
        }
        self.state
    }
}

// ---------- Moving average ----------

/// C: src/main/common/filter.h:100
#[allow(non_snake_case)]
pub struct LaggedMovingAverage<'a> {
    pub movingWindowIndex: u16,
    pub windowSize: u16,
    pub movingSum: f32,
    pub buf: &'a mut [f32],
    pub primed: bool,
}

impl<'a> LaggedMovingAverage<'a> {
    /// C: src/main/common/filter.c:363
    pub fn new(window_size: u16, buf: &'a mut [f32]) -> Self {
        // C: memset(filter->buf, 0, windowSize * sizeof(float));
        for slot in buf.iter_mut() {
            *slot = 0.0;
        }
        Self {
            movingWindowIndex: 0,
            windowSize: window_size,
            movingSum: 0.0,
            buf,
            primed: false,
        }
    }

    /// C: src/main/common/filter.c:373
    pub fn update(&mut self, input: f32) -> f32 {
        let old = self
            .buf
            .get(self.movingWindowIndex as usize)
            .copied()
            .unwrap_or(0.0);
        self.movingSum -= old;
        if let Some(slot) = self.buf.get_mut(self.movingWindowIndex as usize) {
            *slot = input;
        }
        self.movingSum += input;
        self.movingWindowIndex = self.movingWindowIndex.wrapping_add(1);
        if self.movingWindowIndex == self.windowSize {
            self.movingWindowIndex = 0;
            self.primed = true;
        }
        let denom = if self.primed {
            self.windowSize
        } else {
            self.movingWindowIndex
        };
        self.movingSum / denom as f32
    }
}

// ---------- Simple fixed-point lowpass filter based on integer math ----------

/// C: src/main/common/filter.h:108
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy)]
pub struct SimpleLowpass {
    pub fp: i32,
    pub beta: i32,
    pub fpShift: i32,
}

impl SimpleLowpass {
    /// C: src/main/common/filter.c:390
    pub fn new(beta: i32, fp_shift: i32) -> Self {
        Self {
            fp: 0,
            beta,
            fpShift: fp_shift,
        }
    }

    /// C: src/main/common/filter.c:397
    pub fn update(&mut self, new_val: i32) -> i32 {
        // Shift amounts are assumed to be in 0..31, as in the C contract;
        // `as u32` wraps negative values instead of panicking.
        self.fp = self.fp.wrapping_shl(self.beta as u32).wrapping_sub(self.fp);
        self.fp = self
            .fp
            .wrapping_add(new_val.wrapping_shl(self.fpShift as u32));
        self.fp = self.fp.wrapping_shr(self.beta as u32);
        self.fp.wrapping_shr(self.fpShift as u32)
    }
}

// ---------- Mean accumulator ----------

/// C: src/main/common/filter.h:114
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy)]
pub struct MeanAccumulator {
    pub accumulator: i32,
    pub count: i32,
}

impl Default for MeanAccumulator {
    fn default() -> Self {
        Self::new()
    }
}

impl MeanAccumulator {
    /// C: src/main/common/filter.c:408
    pub fn new() -> Self {
        Self {
            accumulator: 0,
            count: 0,
        }
    }

    /// C: src/main/common/filter.c:414
    pub fn add(&mut self, new_val: i8) {
        self.accumulator += new_val as i32;
        self.count += 1;
    }

    /// C: src/main/common/filter.c:420
    pub fn calc(&mut self, default_value: i8) -> i8 {
        if self.count != 0 {
            let ret_val = (self.accumulator / self.count) as i8;
            *self = Self::new();
            ret_val
        } else {
            default_value
        }
    }
}
