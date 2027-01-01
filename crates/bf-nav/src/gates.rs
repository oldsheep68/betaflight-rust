// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/position_estimator.c
//! Haltezeiten, Sprungsperre und Vertrauenswerte je Sensor.
//!
//! Die Bausteine entscheiden, ob und wie stark eine Messung in die
//! Positionsschätzung einfliesst: Die Haltezeiten überbrücken die Taktlücken
//! langsamer Sensoren, die Sprungsperre verwirft physikalisch unmögliche
//! Sprünge, und die Vertrauenswerte skalieren das Messrauschen je nach
//! Signalgüte und Bodennähe.

use crate::input::{FlowInput, GpsInput, RangeInput, Sample};

/// C: `constrainf` (`src/main/common/maths.h:185`). Wie in C, nicht `f32::clamp`:
/// Bei `low > high` liefert C `low` für `amt < low` und sonst `high`.
fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: `R_OPTICALFLOW_VEL` (`src/main/flight/position_estimator.c:107`)
const R_OPTICALFLOW_VEL: f32 = 200.0;
/// C: `GROUND_EFFECT_ALT_CM` (`src/main/flight/position_estimator.c:155`)
const GROUND_EFFECT_ALT_CM: f32 = 50.0;
/// C: `GROUND_EFFECT_FULL_ALT_CM` (`src/main/flight/position_estimator.c:156`)
const GROUND_EFFECT_FULL_ALT_CM: f32 = 20.0;
/// C: `GROUND_EFFECT_BARO_R_SCALE` (`src/main/flight/position_estimator.c:157`)
const GROUND_EFFECT_BARO_R_SCALE: f32 = 200.0;
/// C: `GROUND_EFFECT_LATCH_HOLD_US` (`src/main/flight/position_estimator.c:184`)
const GROUND_EFFECT_LATCH_HOLD_US: i32 = 1_000_000;
/// C: `GROUND_EFFECT_LATCH_FADE_US` (`src/main/flight/position_estimator.c:185`)
const GROUND_EFFECT_LATCH_FADE_US: i32 = 1_000_000;
/// C: `Z_MAX_VERTICAL_SPEED_CMS` (`src/main/flight/position_estimator.c:407`)
const Z_MAX_VERTICAL_SPEED_CMS: f32 = 4000.0;
/// C: `Z_STEP_ALLOWANCE_CM` (`src/main/flight/position_estimator.c:408`)
const Z_STEP_ALLOWANCE_CM: f32 = 50.0;
/// C: `Z_STEP_MAX_INTERVAL_S` (`src/main/flight/position_estimator.c:409`)
const Z_STEP_MAX_INTERVAL_S: f32 = 0.2;
/// C: `Z_STEP_GATE_MAX_REJECTS` (`src/main/flight/position_estimator.c:410`)
const Z_STEP_GATE_MAX_REJECTS: u8 = 10;
/// C: `OPTICALFLOW_HARDWARE_TIMEOUT_US` (`src/main/drivers/opticalflow/opticalflow.h:31`)
const OPTICALFLOW_HARDWARE_TIMEOUT_US: i32 = 100_000;

/// Barometer und Abstandssensor: Haltezeit zwischen zwei Messwerten.
///
/// C: `baroMeasurementReadyForFusion` (`src/main/flight/position_estimator.c:679`),
/// `rangefinderMeasurementReadyForFusion` (`src/main/flight/position_estimator.c:705`)
/// mit den statischen Variablen `baroDataAvailable`, `baroTimestampUs`,
/// `baroHoldDurationUs` beziehungsweise `rangefinderDataAvailable`,
/// `rangefinderTimestampUs`, `rangefinderHoldDurationUs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SampleHold {
    data_available: bool,
    timestamp_us: u32,
    hold_duration_us: i32,
}

impl SampleHold {
    /// `sample`: Zeitstempel und Intervall der neuesten Messung.
    /// C: `baroMeasurementReadyForFusion` (`src/main/flight/position_estimator.c:679`)
    pub fn ready(&mut self, now_us: u32, sample: &Sample) -> bool {
        let sample_time_us = sample.time_us;
        let has_new_data = !self.data_available || sample_time_us != self.timestamp_us;
        if has_new_data {
            self.data_available = true;
            self.timestamp_us = sample_time_us;
            self.hold_duration_us = sample.interval_us;
        }
        let sample_age_us = now_us.wrapping_sub(self.timestamp_us) as i32;
        let within_hold_interval = self.data_available
            && self.hold_duration_us > 0
            && sample_age_us >= 0
            && sample_age_us < self.hold_duration_us;
        // A new sample with no known interval has no hold window to fall inside, so
        // accept it on arrival; otherwise it must sit within its interval.
        (has_new_data && self.hold_duration_us <= 0) || within_hold_interval
    }

    /// C: `baroDataAvailable = false` (`src/main/flight/position_estimator.c:970`)
    pub fn lost(&mut self) {
        self.data_available = false;
    }
}

/// GPS: Haltezeit zwischen zwei Lösungen.
///
/// C: `gpsMeasurementReadyForFusion` (`src/main/flight/position_estimator.c:651`)
/// mit den statischen Variablen `gpsStamp`, `gpsDataAvailable`,
/// `gpsDataReceivedAtUs`, `gpsDataHoldDurationUs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpsHold {
    stamp: u16,
    data_available: bool,
    received_at_us: u32,
    hold_duration_us: i32,
}

impl GpsHold {
    /// C: `gpsMeasurementReadyForFusion` (`src/main/flight/position_estimator.c:651`)
    pub fn ready(&mut self, now_us: u32, gps: &GpsInput) -> bool {
        let has_new_data = self.stamp != gps.stamp;
        if has_new_data {
            self.stamp = gps.stamp;
            self.data_available = true;
            self.received_at_us = now_us;
            let frequency_hz = gps.frequency_hz;
            if frequency_hz > 0.0 {
                // C: `(timeUs_t)lrintf(1000000.0f / gpsFrequencyHz)`, assigned to
                // `timeDelta_t`. `long` has 32 bits on the target and the conversion
                // saturates, like `as i32`.
                self.hold_duration_us = libm::rintf(1000000.0 / frequency_hz) as i32;
            } else {
                // An invalid frequency cannot define a safe hold interval.
                self.hold_duration_us = 0;
            }
        }
        let within_hold_interval = self.data_available
            && self.hold_duration_us > 0
            && (now_us.wrapping_sub(self.received_at_us) as i32) < self.hold_duration_us;
        has_new_data || within_hold_interval
    }

    /// C: `gpsDataAvailable = false` (`src/main/flight/position_estimator.c:779`)
    pub fn lost(&mut self) {
        self.data_available = false;
    }
}

/// Optischer Fluss: Haltezeit zwischen zwei Messwerten.
///
/// C: `opticalFlowMeasurementReadyForFusion` (`src/main/flight/position_estimator.c:748`)
/// mit den statischen Variablen `opticalFlowDataAvailable`,
/// `opticalFlowTimestampUs`, `opticalFlowHoldDurationUs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct FlowHold {
    data_available: bool,
    timestamp_us: u32,
    hold_duration_us: i32,
}

impl FlowHold {
    /// C: `opticalFlowMeasurementReadyForFusion` (`src/main/flight/position_estimator.c:748`)
    pub fn ready(&mut self, now_us: u32, flow: &FlowInput) -> bool {
        let has_new_data = !self.data_available || flow.time_us != self.timestamp_us;
        if has_new_data {
            let mut source_interval_us = (flow.delay_ms as i32).wrapping_mul(1000);
            if self.data_available {
                let measured_interval_us = flow.time_us.wrapping_sub(self.timestamp_us) as i32;
                if measured_interval_us > 0
                    && measured_interval_us <= OPTICALFLOW_HARDWARE_TIMEOUT_US
                {
                    source_interval_us = measured_interval_us;
                }
            }
            self.data_available = true;
            self.timestamp_us = flow.time_us;
            self.hold_duration_us = source_interval_us;
        }
        let sample_age_us = now_us.wrapping_sub(self.timestamp_us) as i32;
        let within_hold_interval = self.data_available
            && self.hold_duration_us > 0
            && sample_age_us >= 0
            && sample_age_us < self.hold_duration_us;
        has_new_data || within_hold_interval
    }

    /// C: `opticalFlowDataAvailable = false`
    pub fn lost(&mut self) {
        self.data_available = false;
    }
}

/// GPS-Genauigkeit (mm oder mm/s) auf Kalman-Messrauschen (R) skalieren.
/// C: `gpsAccuracyR` (`src/main/flight/position_estimator.c:645`)
pub fn gps_accuracy_r(accuracy_mm: u32, denom: f32, base_r: f32, max_r: f32) -> f32 {
    let scale = constrainf(accuracy_mm as f32 / denom, 1.0, max_r / base_r);
    base_r * scale
}

/// Optischer Fluss: Messrauschen aus der Signalgüte.
/// `None`: nicht benutzen (C −1). `min_quality`: `PosHoldConfig::opticalflowQualityMin`.
/// C: `opticalFlowR` (`src/main/flight/position_estimator.c:729`)
pub fn optical_flow_r(quality: i16, min_quality: u8) -> Option<f32> {
    let min_quality = i32::from(min_quality);
    let quality = i32::from(quality);
    if quality <= min_quality {
        return None; // signal: do not use
    }
    // Scale R inversely with quality: better quality = lower noise
    let quality_norm = constrainf(
        ((quality - min_quality) as f32) / (100.0 - min_quality as f32),
        0.01,
        1.0,
    );
    Some(R_OPTICALFLOW_VEL / quality_norm)
}

/// C: `zUpdateAction_e` (`src/main/flight/position_estimator.c:412`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZAction {
    /// In gate: fuse as the source normally would
    Full,
    /// Gate held off too long: re-anchor position only
    PositionOnly,
    Reject,
}

/// Sprungsperre für die Z-Positionsquellen (Baro und Abstandssensor).
///
/// C: `zStepGate_t` (`src/main/flight/position_estimator.c:417`), `gateZPositionStep`
/// (`src/main/flight/position_estimator.c:866`)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct StepGate {
    /// Last reading allowed through, relative to this source's offset
    pub last_accepted_cm: f32,
    pub has_reference: bool,
    pub consecutive_rejects: u8,
}

impl StepGate {
    /// C: `gateZPositionStep` (`src/main/flight/position_estimator.c:866`)
    pub fn check(&mut self, measured_cm: f32, interval_us: i32) -> ZAction {
        if self.has_reference {
            let interval_s = constrainf((interval_us as f32) * 1e-6, 0.0, Z_STEP_MAX_INTERVAL_S);
            let allowance_cm = Z_STEP_ALLOWANCE_CM + Z_MAX_VERTICAL_SPEED_CMS * interval_s;
            if libm::fabsf(measured_cm - self.last_accepted_cm) > allowance_cm {
                self.consecutive_rejects = self.consecutive_rejects.wrapping_add(1);
                if self.consecutive_rejects < Z_STEP_GATE_MAX_REJECTS {
                    return ZAction::Reject;
                }
                // Held off long enough that our reference must be the stale one.
                self.consecutive_rejects = 0;
                self.last_accepted_cm = measured_cm;
                return ZAction::PositionOnly;
            }
        }
        self.consecutive_rejects = 0;
        self.last_accepted_cm = measured_cm;
        self.has_reference = true;
        ZAction::Full
    }
}

/// Bodeneffekt: R-Multiplikator für das Barometer aus der Höhe über Grund.
///
/// C: `baroGroundEffectRScale` (`src/main/flight/position_estimator.c:914`)
/// mit den statischen Variablen `groundEffectAglCm`, `groundEffectAglTimeUs`,
/// `groundEffectAglValid`.
#[derive(Clone, Copy, Debug, Default)]
pub struct GroundEffect {
    agl_cm: f32,
    agl_time_us: u32,
    agl_valid: bool,
}

impl GroundEffect {
    /// `agl_cm`: Ergebnis von [`range_altitude`] mit Mindestabstand 0.
    /// `feeds_z`: Abstandssensor zählt für die Höhe
    /// (C: `rangefinderFeedsZAltitude`, `src/main/flight/position_estimator.c:213`).
    ///
    /// C: `baroGroundEffectRScale` (`src/main/flight/position_estimator.c:914`)
    pub fn baro_r_scale(&mut self, now_us: u32, agl_cm: Option<f32>, feeds_z: bool) -> f32 {
        if !feeds_z {
            return 1.0;
        }
        let alt: f32;
        let mut fade = 1.0f32;
        match agl_cm {
            Some(a) => {
                self.agl_cm = a;
                self.agl_time_us = now_us;
                self.agl_valid = true;
                alt = a;
            }
            None => {
                if self.agl_valid {
                    // No reading this step, so hold the last height: at full strength
                    // through the hold, then released across the fade.
                    let age_us = now_us.wrapping_sub(self.agl_time_us) as i32;
                    if !(0..GROUND_EFFECT_LATCH_HOLD_US + GROUND_EFFECT_LATCH_FADE_US)
                        .contains(&age_us)
                    {
                        self.agl_valid = false;
                        return 1.0;
                    }
                    alt = self.agl_cm;
                    let fade_age_us = age_us - GROUND_EFFECT_LATCH_HOLD_US;
                    if fade_age_us > 0 {
                        fade = 1.0 - (fade_age_us as f32) / (GROUND_EFFECT_LATCH_FADE_US as f32);
                    }
                } else {
                    return 1.0; // never had a reading, so nothing to act on
                }
            }
        }
        // Interpolate trust (1/scale) rather than the scale itself, so the onset is
        // gentle through the top of the band and only turns severe near the bottom,
        // where the measured errors do the same.
        let t = constrainf(
            (alt - GROUND_EFFECT_FULL_ALT_CM) / (GROUND_EFFECT_ALT_CM - GROUND_EFFECT_FULL_ALT_CM),
            0.0,
            1.0,
        );
        let min_trust = 1.0 / GROUND_EFFECT_BARO_R_SCALE;
        let scale = 1.0 / (min_trust + t * (1.0 - min_trust));
        1.0 + (scale - 1.0) * fade
    }

    /// Verwirft die gemerkte Höhe über Grund. C: `groundEffectAglValid = false`.
    pub fn forget(&mut self) {
        self.agl_valid = false;
    }
}

/// Gültige Abstandsmessung für die Z-Fusion.
/// `range` ist nur bei gesundem Sensor `Some`.
/// C: `rangefinderSampleAltitudeCm` (`src/main/flight/position_estimator.c:199`)
pub fn range_altitude(range: Option<&RangeInput>, max_cm: f32, min_cm: f32) -> Option<f32> {
    let range = range?;
    let alt = range.altitude_cm as f32;
    if alt < min_cm || alt > max_cm {
        return None;
    }
    Some(alt)
}
