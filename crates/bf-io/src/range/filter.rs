// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/rangefinder.c

//! Medianfilter über fünf Messwerte, Güte aus der Streuung und
//! Neigungsausgleich für Abstandssensoren.

use bf_common::maths::cos_approx;

use super::{DeviceInfo, Now, HARDWARE_FAILURE, NO_NEW_DATA, OUT_OF_RANGE};

/// 500 ms ohne Antwort gelten noch als erreichbar, danach als Hardwarefehler.
/// C: `RANGEFINDER_HARDWARE_TIMEOUT_MS` (src/main/sensors/rangefinder.c:73)
const HARDWARE_TIMEOUT_MS: u32 = 500;

/// Ab dieser Güte gilt die Streuung als zu gross für den bisherigen Abstand.
/// C: `RANGEFINDER_DYNAMIC_THRESHOLD` (src/main/sensors/rangefinder.c:75)
const DYNAMIC_THRESHOLD: i16 = 600;

/// C: `RANGEFINDER_DYNAMIC_FACTOR` (src/main/sensors/rangefinder.c:76)
const DYNAMIC_FACTOR: i32 = 75;

/// Zahl der Messwerte im Medianfilter.
/// C: `DISTANCE_SAMPLES_MEDIAN` (src/main/sensors/rangefinder.c:225)
const MEDIAN_SAMPLES: usize = 5;

/// Zahl der Messwerte in der Güte.
/// C: `SNR_SAMPLES` (src/main/sensors/rangefinder.c:243)
const SNR_SAMPLES: usize = 5;

/// C: `DECIDEGREES_TO_RADIANS(angle)` = `(angle) / 10.0f * 0.0174532925f`
/// (src/main/common/maths.h:43)
#[allow(clippy::excessive_precision, clippy::approx_constant)]
fn decidegrees_to_radians(angle: f32) -> f32 {
    angle / 10.0 * 0.0174532925
}

/// Median von fünf Werten über das Sortiernetz von Devillard.
/// C: `quickMedianFilter5` (src/main/common/maths.c:287)
fn quick_median_filter5(v: &[i32; MEDIAN_SAMPLES]) -> i32 {
    /// C: `QMF_SORT(a, b)`: tauschen, wenn `a > b` (src/main/common/maths.c:272)
    fn sort2(p: &mut [i32; MEDIAN_SAMPLES], a: usize, b: usize) {
        if p[a] > p[b] {
            p.swap(a, b);
        }
    }
    let mut p = *v;
    sort2(&mut p, 0, 1);
    sort2(&mut p, 3, 4);
    sort2(&mut p, 0, 3);
    sort2(&mut p, 1, 4);
    sort2(&mut p, 1, 2);
    sort2(&mut p, 2, 3);
    sort2(&mut p, 1, 2);
    p[2]
}

/// Abstand zum Boden mit Medianfilter, Güte und Neigungsausgleich.
/// C: `rangefinder_t` (src/main/sensors/rangefinder.h:60)
pub struct Rangefinder {
    /// Kosinus des grössten noch verwertbaren Neigungswinkels. C: `maxTiltCos`
    pub max_tilt_cos: f32,
    /// Rohwert des Abstands in cm. C: `rawAltitude`
    pub raw_cm: i32,
    /// Neigungskorrigierter Abstand in cm. C: `calculatedAltitude`
    pub altitude_cm: i32,
    /// Zeit der letzten gültigen Antwort. C: `lastValidResponseTimeMs`
    pub last_valid_ms: u32,
    /// Zeit des letzten Messwerts. C: `lastDataTimeUs`
    pub sample_time_us: u32,
    /// Abstand der letzten beiden Messwerte in µs. C: `dataIntervalUs`
    pub interval_us: i32,
    /// C: `snrThresholdReached`
    pub snr_reached: bool,
    /// C: `dynamicDistanceThreshold`
    pub threshold_cm: i32,
    /// C: `snr`
    pub snr: i16,
    /// Puffer von `applyMedianFilter`; in C `static` in der Funktion,
    /// Startwerte wie dort (nullinitialisiert).
    median_samples: [i32; MEDIAN_SAMPLES],
    median_index: usize,
    median_ready: bool,
    /// Puffer von `computePseudoSnr`; in C `static` in der Funktion,
    /// Startwerte wie dort (`previousReading` beginnt bei `RANGEFINDER_OUT_OF_RANGE`).
    snr_samples: [i16; SNR_SAMPLES],
    snr_index: usize,
    snr_previous: i32,
    snr_ready: bool,
}

impl Rangefinder {
    /// C: `rangefinderInit` (src/main/sensors/rangefinder.c:197)
    pub fn new(info: &DeviceInfo, now_ms: u32) -> Self {
        Self {
            max_tilt_cos: cos_approx(decidegrees_to_radians(info.cone_extended as f32 / 2.0)),
            raw_cm: OUT_OF_RANGE,
            altitude_cm: OUT_OF_RANGE,
            last_valid_ms: now_ms,
            sample_time_us: 0,
            interval_us: 0,
            snr_reached: false,
            threshold_cm: 0,
            snr: 0,
            median_samples: [0; MEDIAN_SAMPLES],
            median_index: 0,
            median_ready: false,
            snr_samples: [0; SNR_SAMPLES],
            snr_index: 0,
            snr_previous: OUT_OF_RANGE,
            snr_ready: false,
        }
    }

    /// Nur Messwerte im Bereich übernimmt der Filter; sobald fünf beisammen
    /// sind, gilt der Median der letzten fünf, sonst der neue Wert.
    /// C: `applyMedianFilter` (src/main/sensors/rangefinder.c:223)
    fn apply_median_filter(&mut self, new_reading: i32) -> i32 {
        if new_reading > OUT_OF_RANGE {
            // only accept samples that are in range
            if let Some(sample) = self.median_samples.get_mut(self.median_index) {
                *sample = new_reading;
            }
            self.median_index += 1;
            if self.median_index == MEDIAN_SAMPLES {
                self.median_index = 0;
                self.median_ready = true;
            }
        }
        if self.median_ready {
            quick_median_filter5(&self.median_samples)
        } else {
            new_reading
        }
    }

    /// Güte aus der Streuung der letzten fünf Messwerte; vor der fünften
    /// Messung ist sie `RANGEFINDER_OUT_OF_RANGE`.
    /// C: `computePseudoSnr` (src/main/sensors/rangefinder.c:241)
    fn compute_pseudo_snr(&mut self, new_reading: i32) -> i16 {
        let delta = new_reading.wrapping_sub(self.snr_previous);
        let sample = (delta.wrapping_mul(delta) / 10).clamp(0, 6400) as i16;
        if let Some(slot) = self.snr_samples.get_mut(self.snr_index) {
            *slot = sample;
        }
        self.snr_index += 1;
        if self.snr_index == SNR_SAMPLES {
            self.snr_index = 0;
            self.snr_ready = true;
        }
        self.snr_previous = new_reading;

        if !self.snr_ready {
            return OUT_OF_RANGE as i16;
        }
        let mut pseudo_snr: i16 = 0;
        for &sample in self.snr_samples.iter() {
            pseudo_snr = pseudo_snr.wrapping_add(sample);
        }
        // C vergleicht das int16_t in `constrain` als int.
        i32::from(pseudo_snr).clamp(0, 32000) as i16
    }

    /// Verarbeitet einen Messwert. `distance` ist das Ergebnis von
    /// `take_distance`; bei `NO_NEW_DATA` ändert sich nichts, auch die Zeit
    /// nicht, und die Methode meldet `false`.
    /// C: `rangefinderProcess` (src/main/sensors/rangefinder.c:314)
    pub fn process(&mut self, distance: i32, now: Now, cos_tilt: f32) -> bool {
        // If driver reported no new measurement - don't do anything
        if distance == NO_NEW_DATA {
            return false;
        }

        // Timestamp actual device samples, so that consumers can measure the true
        // hardware data rate rather than the (possibly faster) driver poll rate
        if self.sample_time_us != 0 {
            let interval_us = now.us.wrapping_sub(self.sample_time_us) as i32;
            if interval_us > 0 {
                self.interval_us = interval_us;
            }
        }
        self.sample_time_us = now.us;

        if distance >= 0 {
            self.last_valid_ms = now.ms;
            self.raw_cm = self.apply_median_filter(distance);
        } else if distance == OUT_OF_RANGE {
            self.last_valid_ms = now.ms;
            self.raw_cm = OUT_OF_RANGE;
        } else {
            // Invalid response / hardware failure
            self.raw_cm = HARDWARE_FAILURE;
        }

        self.snr = self.compute_pseudo_snr(distance);

        if !self.snr_reached && self.raw_cm > 0 {
            if self.snr < DYNAMIC_THRESHOLD && self.threshold_cm < self.raw_cm {
                self.threshold_cm = self.raw_cm * DYNAMIC_FACTOR / 100;
            }
            if self.snr >= DYNAMIC_THRESHOLD {
                self.snr_reached = true;
            }
        }

        // Neigungsausgleich: ist die Neigung zu gross oder der Rohwert
        // ungültig, liegt der Grund ausserhalb des Messbereichs.
        if cos_tilt < self.max_tilt_cos || self.raw_cm < 0 {
            self.altitude_cm = OUT_OF_RANGE;
        } else {
            self.altitude_cm = (self.raw_cm as f32 * cos_tilt) as i32;
        }

        true
    }

    /// C: `rangefinderIsHealthy` (src/main/sensors/rangefinder.c:417)
    pub fn is_healthy(&self, now_ms: u32) -> bool {
        now_ms.wrapping_sub(self.last_valid_ms) < HARDWARE_TIMEOUT_MS
    }
}
