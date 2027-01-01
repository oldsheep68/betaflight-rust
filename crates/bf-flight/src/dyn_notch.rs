// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/dyn_notch_filter.c

use bf_common::filter::{pt1_filter_gain, SvfNotch};
use bf_common::sdft::{Sdft, SDFT_BIN_COUNT, SDFT_SAMPLE_SIZE};

/// C: src/main/flight/dyn_notch_filter.c:72
pub const DYN_NOTCH_SMOOTH_HZ: f32 = 4.0;
/// C: src/main/flight/dyn_notch_filter.c:73
pub const DYN_NOTCH_CALC_TICKS: i32 = 12; // XYZ_AXIS_COUNT * STEP_COUNT
/// C: src/main/flight/dyn_notch_filter.c:74
pub const DYN_NOTCH_OSD_MIN_THROTTLE: u8 = 20;
/// C: src/main/flight/dyn_notch_filter.c:75
pub const DYN_NOTCH_UPDATE_MIN_HZ: u32 = 2000;
/// C: src/main/flight/dyn_notch_filter.c:76
pub const DYN_NOTCH_FLOOR_MIN_HZ: f32 = 60.0;
/// C: src/main/flight/dyn_notch_filter.h:29
pub const DYN_NOTCH_COUNT_MAX: usize = 7;
/// C: src/main/common/axis.h:31
pub const XYZ_AXIS_COUNT: usize = 3;

/// C: src/main/flight/dyn_notch_filter.c:78
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynNotchConfig {
    pub min_hz: u16,
    pub max_hz: u16,
    pub q: u16,
    pub count: u8,
}

impl DynNotchConfig {
    /// C: src/main/flight/dyn_notch_filter.c:78
    /// PGN 554: 8 Bytes, `u16, u16, u16, u8` little-endian.
    /// Zu kurz: `None`.
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let bytes = b.get(0..8)?;
        Some(Self {
            min_hz: u16::from_le_bytes([bytes.first().copied()?, bytes.get(1).copied()?]),
            max_hz: u16::from_le_bytes([bytes.get(2).copied()?, bytes.get(3).copied()?]),
            q: u16::from_le_bytes([bytes.get(4).copied()?, bytes.get(5).copied()?]),
            count: bytes.get(6).copied()?,
        })
    }
}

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

/// C: src/main/flight/dyn_notch_filter.c:87
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Window,
    DetectPeaks,
    CalcFrequencies,
    UpdateFilters,
}

impl Step {
    fn next(self) -> Self {
        match self {
            Step::Window => Step::DetectPeaks,
            Step::DetectPeaks => Step::CalcFrequencies,
            Step::CalcFrequencies => Step::UpdateFilters,
            Step::UpdateFilters => Step::Window,
        }
    }
}

/// C: src/main/flight/dyn_notch_filter.c:91
#[derive(Clone, Copy, Debug, Default)]
struct Peak {
    bin: i32,
    value: f32,
}

#[derive(Clone, Copy, Debug)]
struct State {
    tick: i32,
    step: Step,
    axis: i32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            tick: 0,
            step: Step::Window,
            axis: 0,
        }
    }
}

/// C: src/main/flight/dyn_notch_filter.c:96
pub struct DynNotch {
    // dynNotch_t
    q: f32,
    min_hz: f32,
    max_hz: f32,
    count: usize,
    max_center_freq: i32,
    center_freq: [[f32; DYN_NOTCH_COUNT_MAX]; XYZ_AXIS_COUNT],
    dt: f32,
    notch: [[SvfNotch; DYN_NOTCH_COUNT_MAX]; XYZ_AXIS_COUNT],
    // Globale Variablen
    sample_index: i32,
    sample_count: i32,
    sample_count_rcp: f32,
    sample_accumulator: [f32; XYZ_AXIS_COUNT],
    sample_avg: [f32; XYZ_AXIS_COUNT],
    state: State,
    sdft: [Sdft; XYZ_AXIS_COUNT],
    peaks: [Peak; DYN_NOTCH_COUNT_MAX],
    sdft_data: [f32; SDFT_BIN_COUNT],
    sdft_sample_rate_hz: f32,
    sdft_resolution_hz: f32,
    sdft_start_bin: i32,
    sdft_end_bin: i32,
    sdft_floor_start_bin: i32,
    sdft_noise_threshold: f32,
    pt1_looptime_s: f32,
}

impl DynNotch {
    /// C: src/main/flight/dyn_notch_filter.c:105
    pub fn new(config: &DynNotchConfig, looptime_us: u32) -> Self {
        let mut dyn_notch = Self {
            q: 0.0,
            min_hz: 0.0,
            max_hz: 0.0,
            count: 0,
            max_center_freq: 0,
            center_freq: [[0.0; DYN_NOTCH_COUNT_MAX]; XYZ_AXIS_COUNT],
            dt: 0.0,
            notch: [[SvfNotch::new(0.0, 0.0, 0.0); DYN_NOTCH_COUNT_MAX]; XYZ_AXIS_COUNT],
            sample_index: 0,
            sample_count: 0,
            sample_count_rcp: 0.0,
            sample_accumulator: [0.0; XYZ_AXIS_COUNT],
            sample_avg: [0.0; XYZ_AXIS_COUNT],
            state: State::default(),
            sdft: [Sdft::new(0, 0, 1); XYZ_AXIS_COUNT],
            peaks: [Peak::default(); DYN_NOTCH_COUNT_MAX],
            sdft_data: [0.0; SDFT_BIN_COUNT],
            sdft_sample_rate_hz: 0.0,
            sdft_resolution_hz: 0.0,
            sdft_start_bin: 0,
            sdft_end_bin: 0,
            sdft_floor_start_bin: 0,
            sdft_noise_threshold: 0.0,
            pt1_looptime_s: 0.0,
        };

        if !update_rate_supported(looptime_us) {
            dyn_notch.count = 0;
            return dyn_notch;
        }

        dyn_notch.dt = looptime_us as f32 * 1e-6;
        let looprate_hz = 1e6 / looptime_us as f32;
        let nyquist_hz = looprate_hz / 2.0;
        dyn_notch.q = config.q as f32 / 100.0;
        dyn_notch.min_hz = config.min_hz as f32;
        dyn_notch.max_hz = if dyn_notch.min_hz > config.max_hz as f32 {
            dyn_notch.min_hz
        } else {
            config.max_hz as f32
        };
        if dyn_notch.max_hz > nyquist_hz {
            dyn_notch.max_hz = nyquist_hz;
        }
        // C liest `count` unbegrenzt aus dem Flash und indiziert damit
        // ohne Prüfung; Rust begrenzt auf DYN_NOTCH_COUNT_MAX.
        dyn_notch.count = core::cmp::min(config.count as usize, DYN_NOTCH_COUNT_MAX);
        dyn_notch.max_center_freq = 0;

        let max_hz_config = if config.min_hz > config.max_hz {
            config.min_hz
        } else {
            config.max_hz
        };
        dyn_notch.sample_count = if max_hz_config == 0 {
            1
        } else {
            let denom = 2u32
                .wrapping_mul(looptime_us)
                .wrapping_mul(max_hz_config as u32);
            let quotient = 1_000_000u32.checked_div(denom).unwrap_or(0);
            core::cmp::max(1, quotient) as i32
        };
        dyn_notch.sample_count_rcp = 1.0 / dyn_notch.sample_count as f32;

        dyn_notch.sdft_sample_rate_hz = looprate_hz / dyn_notch.sample_count as f32;
        dyn_notch.sdft_resolution_hz = dyn_notch.sdft_sample_rate_hz / SDFT_SAMPLE_SIZE as f32;
        dyn_notch.sdft_start_bin = core::cmp::max(
            1,
            libm::rintf(dyn_notch.min_hz / dyn_notch.sdft_resolution_hz) as i32,
        );
        dyn_notch.sdft_end_bin = core::cmp::min(
            SDFT_BIN_COUNT as i32 - 1,
            libm::rintf(dyn_notch.max_hz / dyn_notch.sdft_resolution_hz) as i32,
        );
        dyn_notch.sdft_floor_start_bin = core::cmp::max(
            dyn_notch.sdft_start_bin,
            libm::rintf(DYN_NOTCH_FLOOR_MIN_HZ / dyn_notch.sdft_resolution_hz) as i32,
        );
        if dyn_notch.sdft_floor_start_bin > dyn_notch.sdft_end_bin - 3 {
            dyn_notch.sdft_floor_start_bin = dyn_notch.sdft_start_bin;
        }

        dyn_notch.pt1_looptime_s = DYN_NOTCH_CALC_TICKS as f32 / looprate_hz;

        dyn_notch.reset_state();

        for axis in 0..XYZ_AXIS_COUNT {
            if let Some(sdft) = dyn_notch.sdft.get_mut(axis) {
                *sdft = Sdft::new(
                    dyn_notch.sdft_start_bin,
                    dyn_notch.sdft_end_bin,
                    dyn_notch.sample_count,
                );
            }
        }

        for axis in 0..XYZ_AXIS_COUNT {
            for p in 0..dyn_notch.count {
                let center_freq = (p as f32 + 0.5) * (dyn_notch.max_hz - dyn_notch.min_hz)
                    / dyn_notch.count as f32
                    + dyn_notch.min_hz;
                if let Some(row) = dyn_notch.center_freq.get_mut(axis) {
                    if let Some(slot) = row.get_mut(p) {
                        *slot = center_freq;
                    }
                }
                if let Some(row) = dyn_notch.notch.get_mut(axis) {
                    if let Some(notch) = row.get_mut(p) {
                        *notch = SvfNotch::new(center_freq, dyn_notch.dt, dyn_notch.q);
                    }
                }
            }
        }

        dyn_notch
    }

    /// C: src/main/flight/dyn_notch_filter.c:186
    fn reset_state(&mut self) {
        self.sample_index = 0;
        self.state.tick = 0;
        self.state.step = Step::Window;
        self.state.axis = 0;
        self.sample_accumulator = [0.0; XYZ_AXIS_COUNT];
        self.sample_avg = [0.0; XYZ_AXIS_COUNT];
        for peak in self.peaks.iter_mut() {
            peak.bin = 0;
            peak.value = 0.0;
        }
    }

    /// C: src/main/flight/dyn_notch_filter.c:212
    pub fn is_active(&self) -> bool {
        self.count > 0
    }

    /// C: src/main/flight/dyn_notch_filter.c:217
    pub fn push(&mut self, axis: usize, sample: f32) {
        if let Some(slot) = self.sample_accumulator.get_mut(axis) {
            *slot += sample;
        }
    }

    /// C: src/main/flight/dyn_notch_filter.c:223
    pub fn update(&mut self, throttle_percent: u8) {
        if self.sample_index == self.sample_count {
            self.sample_index = 0;
            for axis in 0..XYZ_AXIS_COUNT {
                if let Some(slot) = self.sample_avg.get_mut(axis) {
                    *slot = self.sample_accumulator.get(axis).copied().unwrap_or(0.0)
                        * self.sample_count_rcp;
                }
                if let Some(slot) = self.sample_accumulator.get_mut(axis) {
                    *slot = 0.0;
                }
            }
            self.state.tick = DYN_NOTCH_CALC_TICKS;
        }

        for axis in 0..XYZ_AXIS_COUNT {
            if let Some(sdft) = self.sdft.get_mut(axis) {
                sdft.push_batch(
                    self.sample_avg.get(axis).copied().unwrap_or(0.0),
                    self.sample_index as usize,
                );
            }
        }
        self.sample_index += 1;

        if self.state.tick > 0 {
            self.process(throttle_percent);
            self.state.tick -= 1;
        }
    }

    /// C: src/main/flight/dyn_notch_filter.c:245
    fn process(&mut self, throttle_percent: u8) {
        match self.state.step {
            Step::Window => {
                if let Some(sdft_mut) = self.sdft.get_mut(self.state.axis as usize) {
                    sdft_mut.win_sq(&mut self.sdft_data);
                }
                self.sdft_noise_threshold = 0.0;
                let mut bin = self.sdft_floor_start_bin;
                while bin <= self.sdft_end_bin {
                    if bin >= 0 {
                        if let Some(value) = self.sdft_data.get(bin as usize) {
                            self.sdft_noise_threshold += *value;
                        }
                    }
                    bin += 1;
                }
            }
            Step::DetectPeaks => {
                for p in 0..self.count {
                    if let Some(peak) = self.peaks.get_mut(p) {
                        peak.bin = 0;
                        peak.value = 0.0;
                    }
                }
                let mut bin = self.sdft_start_bin + 1;
                while bin < self.sdft_end_bin {
                    let found = if bin >= 1 {
                        let current = self.sdft_data.get(bin as usize).copied().unwrap_or(0.0);
                        let previous = self
                            .sdft_data
                            .get((bin - 1) as usize)
                            .copied()
                            .unwrap_or(0.0);
                        let next = self
                            .sdft_data
                            .get((bin + 1) as usize)
                            .copied()
                            .unwrap_or(0.0);
                        current > previous && current > next
                    } else {
                        false
                    };
                    if found {
                        let current = self.sdft_data.get(bin as usize).copied().unwrap_or(0.0);
                        for p in 0..self.count {
                            if current > self.peaks.get(p).map(|peak| peak.value).unwrap_or(0.0) {
                                let mut k = self.count;
                                while k > p + 1 {
                                    k -= 1;
                                    let src =
                                        self.peaks.get(k - 1).copied().unwrap_or(Peak::default());
                                    if let Some(dst) = self.peaks.get_mut(k) {
                                        *dst = src;
                                    }
                                }
                                if let Some(peak) = self.peaks.get_mut(p) {
                                    peak.bin = bin;
                                    peak.value = current;
                                }
                                break;
                            }
                        }
                        bin += 1;
                    }
                    bin += 1;
                }
                // Aufsteigend nach `bin` sortieren, leere Peaks am Ende.
                let mut p = self.count;
                while p > 1 {
                    p -= 1;
                    for k in 0..p {
                        let right_bin = self.peaks.get(k + 1).map(|peak| peak.bin).unwrap_or(0);
                        let left_bin = self.peaks.get(k).map(|peak| peak.bin).unwrap_or(0);
                        if left_bin > right_bin && right_bin != 0 {
                            let left = self.peaks.get(k).copied().unwrap_or(Peak::default());
                            let right = self.peaks.get(k + 1).copied().unwrap_or(Peak::default());
                            if let Some(slot) = self.peaks.get_mut(k) {
                                *slot = right;
                            }
                            if let Some(slot) = self.peaks.get_mut(k + 1) {
                                *slot = left;
                            }
                        }
                    }
                }
            }
            Step::CalcFrequencies => {
                let mut peak_count: i32 = 0;
                for p in 0..self.count {
                    let peak_bin = self.peaks.get(p).map(|peak| peak.bin).unwrap_or(0);
                    if peak_bin > self.sdft_floor_start_bin {
                        if peak_bin >= 1 {
                            if let Some(value) = self.sdft_data.get((peak_bin - 1) as usize) {
                                self.sdft_noise_threshold -= 0.75 * *value;
                            }
                            if let Some(value) = self.sdft_data.get(peak_bin as usize) {
                                self.sdft_noise_threshold -= *value;
                            }
                            if let Some(value) = self.sdft_data.get((peak_bin + 1) as usize) {
                                self.sdft_noise_threshold -= 0.75 * *value;
                            }
                        }
                        peak_count += 1;
                    }
                }
                self.sdft_noise_threshold /=
                    (self.sdft_end_bin - self.sdft_floor_start_bin - peak_count + 1) as f32;
                self.sdft_noise_threshold *= 2.0;

                let axis = self.state.axis as usize;
                for p in 0..self.count {
                    let peak_bin = self.peaks.get(p).map(|peak| peak.bin).unwrap_or(0);
                    let peak_value = self.peaks.get(p).map(|peak| peak.value).unwrap_or(0.0);
                    if peak_bin != 0 && peak_value > self.sdft_noise_threshold {
                        let mut mean_bin = peak_bin as f32;
                        let y0 = self
                            .sdft_data
                            .get((peak_bin - 1) as usize)
                            .copied()
                            .unwrap_or(0.0);
                        let y1 = self
                            .sdft_data
                            .get(peak_bin as usize)
                            .copied()
                            .unwrap_or(0.0);
                        let y2 = self
                            .sdft_data
                            .get((peak_bin + 1) as usize)
                            .copied()
                            .unwrap_or(0.0);
                        let denom = 2.0 * (y0 - 2.0 * y1 + y2);
                        if denom != 0.0 {
                            mean_bin += (y0 - y2) / denom;
                        }
                        let center_freq = constrainf(
                            mean_bin * self.sdft_resolution_hz,
                            self.min_hz,
                            self.max_hz,
                        );
                        let cutoff_mult =
                            constrainf(peak_value / self.sdft_noise_threshold, 1.0, 10.0);
                        let gain =
                            pt1_filter_gain(DYN_NOTCH_SMOOTH_HZ * cutoff_mult, self.pt1_looptime_s);
                        if let Some(row) = self.center_freq.get_mut(axis) {
                            if let Some(slot) = row.get_mut(p) {
                                *slot += gain * (center_freq - *slot);
                            }
                        }
                    }
                }
                // C: ausserhalb der Peak-Schleife, bei Gas über dem Limit immer.
                if throttle_percent > DYN_NOTCH_OSD_MIN_THROTTLE {
                    for q in 0..self.count {
                        let value = self
                            .center_freq
                            .get(axis)
                            .and_then(|row| row.get(q))
                            .copied()
                            .unwrap_or(0.0);
                        if value > self.max_center_freq as f32 {
                            self.max_center_freq = value as i32;
                        }
                    }
                }
            }
            Step::UpdateFilters => {
                let axis = self.state.axis as usize;
                for p in 0..self.count {
                    let peak_bin = self.peaks.get(p).map(|peak| peak.bin).unwrap_or(0);
                    let peak_value = self.peaks.get(p).map(|peak| peak.value).unwrap_or(0.0);
                    if peak_bin != 0 && peak_value > self.sdft_noise_threshold {
                        let center_freq = self
                            .center_freq
                            .get(axis)
                            .and_then(|row| row.get(p))
                            .copied()
                            .unwrap_or(0.0);
                        if let Some(row) = self.notch.get_mut(axis) {
                            if let Some(notch) = row.get_mut(p) {
                                notch.update(center_freq, self.dt, self.q);
                            }
                        }
                    }
                }
                self.state.axis = (self.state.axis + 1) % XYZ_AXIS_COUNT as i32;
            }
        }
        self.state.step = self.state.step.next();
    }

    /// C: src/main/flight/dyn_notch_filter.c:435
    pub fn filter(&mut self, axis: usize, value: f32) -> f32 {
        let mut value = value;
        for p in 0..self.count {
            if let Some(row) = self.notch.get_mut(axis) {
                if let Some(notch) = row.get_mut(p) {
                    value = notch.apply(value);
                }
            }
        }
        value
    }

    /// C: src/main/flight/dyn_notch_filter.c:464
    pub fn max_fft(&self) -> i32 {
        self.max_center_freq
    }

    /// C: src/main/flight/dyn_notch_filter.c:470
    pub fn reset_max_fft(&mut self) {
        self.max_center_freq = 0;
    }
}

/// C: src/main/flight/dyn_notch_filter.c:102
pub fn update_rate_supported(looptime_us: u32) -> bool {
    looptime_us != 0 && looptime_us <= 1_000_000 / DYN_NOTCH_UPDATE_MIN_HZ
}
