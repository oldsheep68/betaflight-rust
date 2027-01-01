// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/sdft.c

use crate::maths::{cos_approx, sin_approx, M_PIf};

/// C: src/main/common/sdft.h:36
pub const SDFT_SAMPLE_SIZE: usize = 72;

/// C: src/main/common/sdft.h:37
pub const SDFT_BIN_COUNT: usize = SDFT_SAMPLE_SIZE / 2;

/// C: src/main/common/sdft.c:27
/// damping factor for guaranteed SDFT stability (r < 1.0f)
const SDFT_R: f32 = 0.9999;

/// C: src/main/common/sdft.h:39
#[derive(Clone, Copy, Debug)]
pub struct Sdft {
    pub idx: usize,
    pub start_bin: usize,
    pub end_bin: usize,
    pub batch_size: usize,
    pub num_batches: usize,
    pub samples: [f32; SDFT_SAMPLE_SIZE],
    /// Realteil, Imaginärteil
    pub data: [[f32; 2]; SDFT_BIN_COUNT],
    /// C: `rPowerN` (static): SDFT_R to the power of SDFT_SAMPLE_SIZE.
    r_power_n: f32,
    /// C: `twiddle` (static): Drehfaktoren je Bin.
    twiddle: [[f32; 2]; SDFT_BIN_COUNT],
}

impl Sdft {
    /// C: src/main/common/sdft.c:38
    pub fn new(start_bin: i32, end_bin: i32, num_batches: i32) -> Self {
        let start = start_bin.clamp(0, SDFT_BIN_COUNT as i32 - 1) as usize;
        let end = end_bin.clamp(start as i32, SDFT_BIN_COUNT as i32 - 1) as usize;
        let num_batches = num_batches.max(1) as usize;
        let batch_size = (end - start + 1) / num_batches;

        let r_power_n = libm::powf(SDFT_R, SDFT_SAMPLE_SIZE as f32);
        let c = 2.0 * M_PIf / SDFT_SAMPLE_SIZE as f32;
        let mut twiddle = [[0.0f32; 2]; SDFT_BIN_COUNT];
        for i in 0..SDFT_BIN_COUNT {
            let phi = c * i as f32;
            if let Some(t) = twiddle.get_mut(i) {
                *t = [SDFT_R * cos_approx(phi), SDFT_R * sin_approx(phi)];
            }
        }

        Self {
            idx: 0,
            start_bin: start,
            end_bin: end,
            batch_size,
            num_batches,
            samples: [0.0; SDFT_SAMPLE_SIZE],
            data: [[0.0; 2]; SDFT_BIN_COUNT],
            r_power_n,
            twiddle,
        }
    }

    /// `data[i] = twiddle[i] * (data[i] + delta)`, ausgeschrieben als
    /// (a+bi)(c+di) = (ac − bd) + (ad + bc)i mit c = re + delta.
    fn apply_twiddle(&mut self, i: usize, delta: f32) {
        let Some(t) = self.twiddle.get(i).copied() else {
            return;
        };
        if let Some(d) = self.data.get_mut(i) {
            let c = d[0] + delta;
            let new_re = t[0] * c - t[1] * d[1];
            let new_im = t[0] * d[1] + t[1] * c;
            *d = [new_re, new_im];
        }
    }

    /// C: src/main/common/sdft.c:177
    /// Needed for proper windowing at the edges of active range
    fn update_edges(&mut self, value: f32, batch_idx: usize) {
        // First bin outside of lower range
        if self.start_bin > 0 && batch_idx == 0 {
            self.apply_twiddle(self.start_bin - 1, value);
        }

        // First bin outside of upper range
        if self.end_bin < SDFT_BIN_COUNT - 1 && batch_idx == self.num_batches - 1 {
            self.apply_twiddle(self.end_bin + 1, value);
        }
    }

    /// C: src/main/common/sdft.c:68
    /// Add new sample to frequency spectrum
    pub fn push(&mut self, sample: f32) {
        let old = self.samples.get(self.idx).copied().unwrap_or(0.0);
        let delta = sample - self.r_power_n * old;

        if let Some(s) = self.samples.get_mut(self.idx) {
            *s = sample;
        }
        self.idx = (self.idx + 1) % SDFT_SAMPLE_SIZE;

        for i in self.start_bin..=self.end_bin {
            self.apply_twiddle(i, delta);
        }

        self.update_edges(delta, 0);
    }

    /// C: src/main/common/sdft.c:83
    /// Add new sample to frequency spectrum in parts
    pub fn push_batch(&mut self, sample: f32, batch_idx: usize) {
        let batch_start = self
            .batch_size
            .saturating_mul(batch_idx)
            .saturating_add(self.start_bin);

        let old = self.samples.get(self.idx).copied().unwrap_or(0.0);
        let delta = sample - self.r_power_n * old;

        let batch_end = if batch_idx == self.num_batches - 1 {
            if let Some(s) = self.samples.get_mut(self.idx) {
                *s = sample;
            }
            self.idx = (self.idx + 1) % SDFT_SAMPLE_SIZE;
            self.end_bin + 1
        } else {
            batch_start.saturating_add(self.batch_size)
        };

        for i in batch_start..batch_end {
            self.apply_twiddle(i, delta);
        }

        self.update_edges(delta, batch_idx);
    }

    /// C: src/main/common/sdft.c:106
    /// Get squared magnitude of frequency spectrum
    pub fn mag_sq(&self, out: &mut [f32; SDFT_BIN_COUNT]) {
        for i in self.start_bin..=self.end_bin {
            if let (Some(d), Some(o)) = (self.data.get(i).copied(), out.get_mut(i)) {
                *o = d[0] * d[0] + d[1] * d[1];
            }
        }
    }

    /// C: src/main/common/sdft.c:169
    /// Apply square root to the whole sdft range
    fn apply_sqrt(&self, out: &mut [f32; SDFT_BIN_COUNT]) {
        for i in self.start_bin..=self.end_bin {
            if let Some(d) = out.get_mut(i) {
                *d = libm::sqrtf(*d);
            }
        }
    }

    /// C: src/main/common/sdft.c:119
    /// Get magnitude of frequency spectrum (slower)
    pub fn magnitude(&self, out: &mut [f32; SDFT_BIN_COUNT]) {
        self.mag_sq(out);
        self.apply_sqrt(out);
    }

    fn data_at(&self, i: usize) -> [f32; 2] {
        self.data.get(i).copied().unwrap_or([0.0; 2])
    }

    /// C: src/main/common/sdft.c:127
    /// Get squared magnitude of frequency spectrum with Hann window applied
    /// Hann window in frequency domain: X[k] = -0.25 * X[k-1] +0.5 * X[k] -0.25 * X[k+1]
    pub fn win_sq(&self, out: &mut [f32; SDFT_BIN_COUNT]) {
        // Apply window at the lower edge of active range
        let val = if self.start_bin == 0 {
            let a = self.data_at(self.start_bin);
            let b = self.data_at(self.start_bin + 1);
            [a[0] - b[0], a[1] - b[1]]
        } else {
            let a = self.data_at(self.start_bin);
            let prev = self.data_at(self.start_bin - 1);
            let next = self.data_at(self.start_bin + 1);
            [
                a[0] - 0.5 * (prev[0] + next[0]),
                a[1] - 0.5 * (prev[1] + next[1]),
            ]
        };
        if let Some(o) = out.get_mut(self.start_bin) {
            *o = val[0] * val[0] + val[1] * val[1];
        }

        for i in (self.start_bin + 1)..self.end_bin {
            let a = self.data_at(i);
            let prev = self.data_at(i - 1);
            let next = self.data_at(i + 1);
            let val = [
                a[0] - 0.5 * (prev[0] + next[0]),
                a[1] - 0.5 * (prev[1] + next[1]),
            ];
            if let Some(o) = out.get_mut(i) {
                *o = val[0] * val[0] + val[1] * val[1];
            }
        }

        // Apply window at the upper edge of active range
        let val = if self.end_bin == SDFT_BIN_COUNT - 1 {
            let a = self.data_at(self.end_bin);
            let b = self.data_at(self.end_bin - 1);
            [a[0] - b[0], a[1] - b[1]]
        } else {
            let a = self.data_at(self.end_bin);
            let prev = if self.end_bin > 0 {
                self.data_at(self.end_bin - 1)
            } else {
                [0.0; 2]
            };
            let next = self.data_at(self.end_bin + 1);
            [
                a[0] - 0.5 * (prev[0] + next[0]),
                a[1] - 0.5 * (prev[1] + next[1]),
            ]
        };
        if let Some(o) = out.get_mut(self.end_bin) {
            *o = val[0] * val[0] + val[1] * val[1];
        }
    }

    /// C: src/main/common/sdft.c:162
    /// Get magnitude of frequency spectrum with Hann window applied (slower)
    pub fn window(&self, out: &mut [f32; SDFT_BIN_COUNT]) {
        self.win_sq(out);
        self.apply_sqrt(out);
    }
}
