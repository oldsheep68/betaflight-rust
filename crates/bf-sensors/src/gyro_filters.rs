// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro_init.c
use crate::gyro_config::GyroConfig;
use bf_common::filter::{
    filter_get_notch_q, pt1_filter_gain, pt2_filter_gain, pt3_filter_gain, Pt1Filter, Pt2Filter,
    Pt3Filter, SvfLowpass, SvfNotch,
};

/// C: src/main/common/filter.h (FILTER_PT1/SVF/PT2/PT3), init in gyro_init.c:89
#[derive(Clone, Copy, Debug)]
pub enum Lowpass {
    None,
    Pt1(Pt1Filter),
    Svf(SvfLowpass),
    Pt2(Pt2Filter),
    Pt3(Pt3Filter),
}

impl Lowpass {
    /// C: src/main/sensors/gyro_init.c:89 (gyroInitFilters, LPF init)
    /// `kind`: 0 = PT1, 1 = SVF, 2 = PT2, 3 = PT3; unbekannt oder hz 0 = kein Filter.
    pub fn new(kind: u8, hz: u16, looptime_us: u32) -> Self {
        if hz == 0 || looptime_us == 0 {
            return Self::None;
        }
        let dt = looptime_us as f32 * 1e-6;
        match kind {
            0 => Self::Pt1(Pt1Filter::new(pt1_filter_gain(hz as f32, dt))),
            1 => {
                if (hz as u32) <= nyquist(looptime_us) {
                    Self::Svf(SvfLowpass::new(hz as f32, dt))
                } else {
                    Self::None
                }
            }
            2 => Self::Pt2(Pt2Filter::new(pt2_filter_gain(hz as f32, dt))),
            3 => Self::Pt3(Pt3Filter::new(pt3_filter_gain(hz as f32, dt))),
            _ => Self::None,
        }
    }

    /// C: src/main/common/filter.c (pt1/pt2/pt3/svf apply)
    pub fn apply(&mut self, input: f32) -> f32 {
        match self {
            Self::None => input,
            Self::Pt1(filter) => filter.apply(input),
            Self::Svf(filter) => filter.apply(input),
            Self::Pt2(filter) => filter.apply(input),
            Self::Pt3(filter) => filter.apply(input),
        }
    }
}

/// C: src/main/sensors/gyro_init.c:93 (calculateNyquistAdjustedNotchHz)
/// `looptime == 0` ergibt 0, also kein Filter.
fn nyquist(looptime_us: u32) -> u32 {
    if looptime_us == 0 {
        return 0;
    }
    ((1000000 / 2 / looptime_us) as f32 * 0.95) as u32
}

/// C: src/main/sensors/gyro_init.c:93-115 (calculateNyquistAdjustedNotchHz + svfNotchInit)
fn init_notch(notch_hz: u16, cutoff_hz: u16, target_looptime_us: u32) -> [Option<SvfNotch>; 3] {
    let mut hz = notch_hz;
    let nyq = nyquist(target_looptime_us);
    if (hz as u32) > nyq {
        if (cutoff_hz as u32) < nyq {
            hz = nyq as u16;
        } else {
            hz = 0;
        }
    }
    if hz != 0 && cutoff_hz != 0 {
        let q = filter_get_notch_q(hz as f32, cutoff_hz as f32);
        let dt = target_looptime_us as f32 * 1e-6;
        [Some(SvfNotch::new(hz as f32, dt, q)); 3]
    } else {
        [None; 3]
    }
}

/// C: src/main/sensors/gyro_init.c:89 (gyroInitFilters)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DynKind {
    None,
    Pt1,
    Svf,
    Pt2,
    Pt3,
}

/// C: src/main/sensors/gyro_init.c (gyroInitFilters) + src/main/sensors/gyro.c (gyroUpdate/filterGyro)
pub struct GyroFilters {
    lpf1: [Lowpass; 3],
    lpf2: [Lowpass; 3],
    notch1: [Option<SvfNotch>; 3],
    notch2: [Option<SvfNotch>; 3],
    downsample_enabled: bool,
    sample_sum: [f32; 3],
    sample_count: [u32; 3],
    dyn_kind: DynKind,
    dyn_min: u16,
    dyn_max: u16,
    dyn_expo: u8,
    target_looptime_us: u32,
}

impl GyroFilters {
    /// C: src/main/sensors/gyro_init.c:89 (gyroInitFilters)
    pub fn new(config: &GyroConfig, sample_looptime_us: u32, target_looptime_us: u32) -> Self {
        let lpf1_hz = if config.lpf1_dyn_min_hz > 0 {
            config.lpf1_dyn_min_hz
        } else {
            config.lpf1_static_hz
        };
        let lpf1 = [Lowpass::new(config.lpf1_type, lpf1_hz, target_looptime_us); 3];
        let lpf2 = [Lowpass::new(config.lpf2_type, config.lpf2_static_hz, sample_looptime_us); 3];
        let downsample_enabled = !matches!(lpf2[0], Lowpass::None);
        let notch1 = init_notch(
            config.soft_notch_hz_1,
            config.soft_notch_cutoff_1,
            target_looptime_us,
        );
        let notch2 = init_notch(
            config.soft_notch_hz_2,
            config.soft_notch_cutoff_2,
            target_looptime_us,
        );
        let dyn_kind = if config.lpf1_dyn_min_hz > 0 {
            match config.lpf1_type {
                0 => DynKind::Pt1,
                1 => DynKind::Svf,
                2 => DynKind::Pt2,
                3 => DynKind::Pt3,
                _ => DynKind::None,
            }
        } else {
            DynKind::None
        };
        Self {
            lpf1,
            lpf2,
            notch1,
            notch2,
            downsample_enabled,
            sample_sum: [0.0; 3],
            sample_count: [0; 3],
            dyn_kind,
            dyn_min: config.lpf1_dyn_min_hz,
            dyn_max: config.lpf1_dyn_max_hz,
            dyn_expo: config.lpf1_dyn_expo,
            target_looptime_us,
        }
    }

    /// C: src/main/sensors/gyro_init.c:89 (downsampleFilterEnabled)
    pub fn has_downsample_filter(&self) -> bool {
        self.downsample_enabled
    }

    /// C: src/main/sensors/gyro.c:419 (gyroUpdate, lowpass2FilterApplyFn)
    /// Ohne Downsample-Filter: Mittelwert der Proben bis zum nächsten `apply_static`
    /// (C: sampleSum/sampleCount, Durchschnitt in filterGyro).
    pub fn downsample(&mut self, axis: usize, input: f32) -> f32 {
        if self.downsample_enabled {
            if let Some(lpf) = self.lpf2.get_mut(axis) {
                return lpf.apply(input);
            }
            return input;
        }
        if let Some(sum) = self.sample_sum.get_mut(axis) {
            *sum += input;
        }
        if let Some(count) = self.sample_count.get_mut(axis) {
            *count += 1;
        }
        let sum = match self.sample_sum.get(axis) {
            Some(value) => *value,
            None => 0.0,
        };
        let count = match self.sample_count.get(axis) {
            Some(value) => *value,
            None => 0,
        };
        if count == 0 {
            input
        } else {
            sum / count as f32
        }
    }

    /// C: src/main/sensors/gyro_filter_impl.c (GYRO_FILTER_FUNCTION_NAME)
    /// Notch 1, Notch 2, dann LPF 1. Setzt danach die Downsample-Summe der Achse zurück.
    pub fn apply_static(&mut self, axis: usize, input: f32) -> f32 {
        if let Some(sum) = self.sample_sum.get_mut(axis) {
            *sum = 0.0;
        }
        if let Some(count) = self.sample_count.get_mut(axis) {
            *count = 0;
        }
        let mut value = input;
        if let Some(slot) = self.notch1.get_mut(axis) {
            if let Some(notch) = slot.as_mut() {
                value = notch.apply(value);
            }
        }
        if let Some(slot) = self.notch2.get_mut(axis) {
            if let Some(notch) = slot.as_mut() {
                value = notch.apply(value);
            }
        }
        if let Some(lpf) = self.lpf1.get_mut(axis) {
            value = lpf.apply(value);
        }
        value
    }

    /// C: src/main/flight/pid.c:1728 (dynLpfGyroUpdate)
    pub fn update_dyn_lpf(&mut self, throttle: f32) {
        if self.dyn_kind == DynKind::None {
            return;
        }
        // Deaktivierter LPF 1 bleibt deaktiviert.
        if matches!(self.lpf1[0], Lowpass::None) {
            return;
        }
        let cutoff_freq = if self.dyn_expo > 0 {
            dyn_lpf_cutoff_freq(throttle, self.dyn_min, self.dyn_max, self.dyn_expo)
        } else {
            (dyn_throttle(throttle) * self.dyn_max as f32).max(self.dyn_min as f32)
        };
        let dt = self.target_looptime_us as f32 * 1e-6;
        match self.dyn_kind {
            DynKind::Pt1 => {
                for lpf in self.lpf1.iter_mut() {
                    if let Lowpass::Pt1(filter) = lpf {
                        filter.set_k(pt1_filter_gain(cutoff_freq, dt));
                    }
                }
            }
            DynKind::Svf => {
                let cutoff = cutoff_freq.min(0.475 / dt);
                for lpf in self.lpf1.iter_mut() {
                    if let Lowpass::Svf(filter) = lpf {
                        filter.update(cutoff, dt);
                    }
                }
            }
            DynKind::Pt2 => {
                for lpf in self.lpf1.iter_mut() {
                    if let Lowpass::Pt2(filter) = lpf {
                        filter.set_k(pt2_filter_gain(cutoff_freq, dt));
                    }
                }
            }
            DynKind::Pt3 => {
                for lpf in self.lpf1.iter_mut() {
                    if let Lowpass::Pt3(filter) = lpf {
                        filter.set_k(pt3_filter_gain(cutoff_freq, dt));
                    }
                }
            }
            DynKind::None => {}
        }
    }
}

/// C: src/main/flight/pid.c:1722 (dynThrottle)
pub fn dyn_throttle(throttle: f32) -> f32 {
    throttle * (1.0 - (throttle * throttle) / 3.0) * 1.5
}

/// C: src/main/flight/pid.c:1728 (dynLpfCutoffFreq)
pub fn dyn_lpf_cutoff_freq(throttle: f32, min: u16, max: u16, expo: u8) -> f32 {
    let expof = expo as f32 / 10.0;
    let curve = throttle * (1.0 - throttle) * expof + throttle;
    (max as f32 - min as f32) * curve + min as f32
}
