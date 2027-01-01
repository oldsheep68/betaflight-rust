// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/position_estimator.{c,h}
//! Messwerte für die Positionsschätzung und ihr Ergebnis.

use bf_common::vector::{Matrix33, Vector3};
use bf_io::data::GpsData;

/// Osten, Norden, oben. C: `ENU_E`, `ENU_N`, `ENU_U`; auf der Ebene auch `EF_EAST`, `EF_NORTH`
pub const EAST: usize = 0;
pub const NORTH: usize = 1;
pub const UP: usize = 2;

/// Takt der Positionsschätzung. C: `TASK_POSITION_RATE_HZ`
pub const POSITION_RATE_HZ: u32 = 100;

const GRAVITY_CMSS: f32 = 980.665;

/// Zeit und Abstand der Messungen eines Sensors.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub time_us: u32,
    pub interval_us: i32,
}

/// GPS mit Fix.
#[derive(Clone, Copy, Debug)]
pub struct GpsInput<'a> {
    pub data: &'a GpsData,
    /// Ändert sich mit jeder neuen Lösung. C: `gpsHasNewData`
    pub stamp: u16,
    /// C: `getGpsDataFrequencyHz()`
    pub frequency_hz: f32,
    /// C: `GPS_cosLat`
    pub cos_lat: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct BaroInput {
    /// C: `getBaroAltitude()`
    pub altitude_cm: f32,
    pub sample: Sample,
}

#[derive(Clone, Copy, Debug)]
pub struct RangeInput {
    /// Abstand zum Boden, −1 = ausser Reichweite. C: `rangefinderGetLatestAltitude()`
    pub altitude_cm: i32,
    pub sample: Sample,
}

/// C: `opticalflow_t`
#[derive(Clone, Copy, Debug)]
pub struct FlowInput {
    pub quality: i16,
    /// rad/s, C: `processedFlowRates`
    pub rates: [f32; 2],
    pub valid: [bool; 2],
    pub time_us: u32,
    /// C: `dev.delayMs`
    pub delay_ms: u32,
    /// C: `dev.gyroDelayUs`
    pub gyro_delay_us: u32,
}

/// Messwerte eines Durchlaufs. `None`: Der Sensor fehlt oder ist ausgefallen.
#[derive(Clone, Copy, Debug)]
pub struct NavInputs<'a> {
    pub now_us: u32,
    /// Beschleunigung nach Osten, Norden, oben in cm/s², siehe [`linear_accel_enu`]
    pub accel: Vector3,
    /// `Some` nur mit `sensors(SENSOR_GPS) && STATE(GPS_FIX)`
    pub gps: Option<GpsInput<'a>>,
    /// `Some` nur mit `sensors(SENSOR_BARO)`
    pub baro: Option<BaroInput>,
    /// `Some` nur mit `sensors(SENSOR_RANGEFINDER) && rangefinderIsHealthy()`
    pub range: Option<RangeInput>,
    /// `Some` nur mit `sensors(SENSOR_OPTICALFLOW) && isOpticalflowHealthy()`
    pub flow: Option<FlowInput>,
}

/// Ergebnis in cm, cm/s, cm/s² nach Osten, Norden, oben; Nullpunkt ist der Ort des Scharfschaltens.
/// C: `positionEstimate3d_t`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Estimate {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub acceleration: [f32; 3],
    /// 0 bis 1
    pub trust_xy: f32,
    pub trust_z: f32,
    pub valid_xy: bool,
    pub valid_z: bool,
}

/// Beschleunigung ohne Erdanziehung in cm/s² nach Osten, Norden, oben.
/// `acc`: C `acc.accADC`, `acc_1g_rec`: C `acc.dev.acc_1G_rec`, `r_mat`: C `rMat` (Körper nach Nord-West-oben).
/// C: src/main/flight/position_estimator.c:621 (`getLinearAccelENU`)
pub fn linear_accel_enu(acc: &Vector3, acc_1g_rec: f32, r_mat: &Matrix33) -> Vector3 {
    let ef = r_mat.mul_vec(&acc.scale(acc_1g_rec));
    Vector3 {
        x: -ef.y * GRAVITY_CMSS,
        y: ef.x * GRAVITY_CMSS,
        z: (ef.z - 1.0) * GRAVITY_CMSS,
    }
}
