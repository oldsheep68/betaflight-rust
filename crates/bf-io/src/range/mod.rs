// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/rangefinder/rangefinder.h

//! Abstandssensoren und optische Flusssensoren an einer seriellen Schnittstelle.

pub mod filter;
pub mod flow;
pub mod lidar_tf;
pub mod micolink;
pub mod nooploop;
pub mod pb04;
pub mod upt1;

/// Ausserhalb des Messbereichs. C: `RANGEFINDER_OUT_OF_RANGE`
pub const OUT_OF_RANGE: i32 = -1;
/// Sensor antwortet nicht. C: `RANGEFINDER_HARDWARE_FAILURE`
pub const HARDWARE_FAILURE: i32 = -2;
/// Seit der letzten Abfrage nichts Neues. C: `RANGEFINDER_NO_NEW_DATA`
pub const NO_NEW_DATA: i32 = -3;

/// Werte der Einstellung `rangefinder_hardware`. C: `rangefinderType_e` (src/main/sensors/rangefinder.h)
pub mod hardware {
    pub const TFMINI: u8 = 2;
    pub const TF02: u8 = 3;
    pub const MTF01: u8 = 4;
    pub const MTF02: u8 = 5;
    pub const MTF01P: u8 = 6;
    pub const MTF02P: u8 = 7;
    pub const TFNOVA: u8 = 8;
    pub const NOOPLOOP_F2: u8 = 9;
    pub const NOOPLOOP_F2P: u8 = 10;
    pub const NOOPLOOP_F2PH: u8 = 11;
    pub const NOOPLOOP_F: u8 = 12;
    pub const NOOPLOOP_FP: u8 = 13;
    pub const NOOPLOOP_F2MINI: u8 = 14;
    pub const UPT1: u8 = 15;
    pub const PB04: u8 = 16;
}

/// Werte der Einstellung `opticalflow_hardware`. C: `opticalflowType_e` (src/main/sensors/opticalflow.h)
pub mod flow_hardware {
    pub const MT: u8 = 1;
    pub const UPT1: u8 = 2;
    pub const PB04: u8 = 3;
}

/// Güte einer Flussmessung ohne brauchbaren Abstand. C: `OPTICALFLOW_OUT_OF_RANGE`
pub const FLOW_OUT_OF_RANGE: i16 = -1;
/// Noch keine Flussmessung. C: `OPTICALFLOW_NO_NEW_DATA`
pub const FLOW_NO_NEW_DATA: i16 = -3;

/// Uhrzeit eines Durchlaufs. C: `millis()` und `micros()`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Now {
    pub ms: u32,
    pub us: u32,
}

/// Angaben eines Sensors. C: `rangefinderDev_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Abstand der Abfragen
    pub delay_ms: u32,
    pub max_range_cm: i16,
    /// Öffnungswinkel in Zehntelgrad
    pub cone: i16,
    pub cone_extended: i16,
}

/// Angaben eines Flusssensors. C: `opticalflowDev_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlowInfo {
    /// Abstand der Abfragen
    pub delay_ms: u32,
    pub min_range_cm: i16,
    pub min_quality: u8,
    /// So alt ist der Gyro-Wert, der zu einer Flussmessung gehört
    pub gyro_delay_us: u32,
}

/// Messung eines Flusssensors. C: `opticalflowData_t`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlowData {
    pub time_us: u32,
    /// 0 bis 100 oder [`FLOW_OUT_OF_RANGE`]
    pub quality: i16,
    /// rad/s
    pub rate: [f32; 2],
    pub range_valid: bool,
    pub flow_valid: bool,
    pub dt_valid: bool,
}
