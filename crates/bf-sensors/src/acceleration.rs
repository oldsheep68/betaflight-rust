// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/acceleration.c und src/main/sensors/acceleration_init.c

use crate::alignment::SensorOrientation;
use crate::gyro_config::AccelerometerConfig;
use bf_common::filter::{pt2_filter_gain, Pt2Filter};
use bf_common::vector::Vector3;

/// C: src/main/sensors/acceleration_init.c:451 (`CALIBRATING_ACC_CYCLES`)
const CALIBRATING_ACC_CYCLES: u16 = 400;

/// C: src/main/sensors/acceleration_init.c:492 (`InflightcalibratingA == 50`)
const INFLIGHT_ACC_CYCLES: u16 = 50;

/// C: src/main/sensors/acceleration.c:121 (`accUpdate`): eine Konfigurationsänderung,
/// die gespeichert werden muss.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccEvent {
    None,
    /// Konfiguration geändert, bitte speichern
    Save,
}

/// C: src/main/sensors/acceleration.c (`acc_t`) und
/// src/main/sensors/acceleration_init.c (`accelerationRuntime_t`):
/// ein Beschleunigungssensor. Die Nullpunkte, `calibration_completed`
/// und `trims` liegen in der Konfiguration.
pub struct Acceleration {
    pub adc: Vector3,
    pub jerk: Vector3,
    pub magnitude: f32,
    pub jerk_magnitude: f32,
    pub updated_once: bool,
    orientation: SensorOrientation,
    acc_1g: u16,
    /// C: `acc.dev.acc_1G_rec`
    pub acc_1g_rec: f32,
    sample_rate_hz: u16,
    lpf_cut_hz: u16,
    filters: [Pt2Filter; 3],
    prev: Vector3,
    calibrating: u16,
    cal_sum: [i32; 3],
    inflight_cycles: u16,
    inflight_sum: [i32; 3],
    inflight_saved_zero: [i16; 3],
    inflight_saved_trims: [i16; 2],
    inflight_enabled: bool,
    inflight_active: bool,
    inflight_measurement_done: bool,
    inflight_save_requested: bool,
}

impl Acceleration {
    /// C: src/main/sensors/acceleration_init.c:388 (`accInitFilters`) und
    /// 401 (`accInit`): Filter nur einrichten, wenn Grenzfrequenz und
    /// Abtastrate ungleich 0 sind; `acc_1g` 0 ergibt Kehrwert 0.
    /// Der Vorgängerwert für den Ruck beginnt ohne Nullprobe bei 0.
    pub fn new(
        config: &AccelerometerConfig,
        orientation: SensorOrientation,
        acc_1g: u16,
        sample_rate_hz: u16,
    ) -> Self {
        let lpf_cut_hz = if sample_rate_hz != 0 {
            config.lpf_hz
        } else {
            0
        };
        let filters = if lpf_cut_hz != 0 {
            let k = pt2_filter_gain(lpf_cut_hz as f32, 1.0 / sample_rate_hz as f32);
            [Pt2Filter::new(k); 3]
        } else {
            [Pt2Filter::new(0.0); 3]
        };
        Self {
            adc: Vector3::default(),
            jerk: Vector3::default(),
            magnitude: 0.0,
            jerk_magnitude: 0.0,
            updated_once: false,
            orientation,
            acc_1g,
            acc_1g_rec: if acc_1g == 0 {
                0.0
            } else {
                1.0 / acc_1g as f32
            },
            sample_rate_hz,
            lpf_cut_hz,
            filters,
            prev: Vector3::default(),
            calibrating: 0,
            cal_sum: [0; 3],
            inflight_cycles: 0,
            inflight_sum: [0; 3],
            inflight_saved_zero: [0; 3],
            inflight_saved_trims: [0; 2],
            inflight_enabled: false,
            inflight_active: false,
            inflight_measurement_done: false,
            inflight_save_requested: false,
        }
    }

    /// C: src/main/sensors/acceleration_init.c:431 (`accStartCalibration`)
    pub fn start_calibration(&mut self) {
        self.calibrating = CALIBRATING_ACC_CYCLES;
    }

    /// C: src/main/sensors/acceleration_init.c:436 (`accIsCalibrationComplete`)
    pub fn is_calibrated_now(&self) -> bool {
        self.calibrating == 0
    }

    /// C: src/main/fc/core.c:793 (`InflightcalibratingA = 50`):
    /// Messung im Flug starten.
    pub fn inflight_start(&mut self) {
        self.inflight_cycles = INFLIGHT_ACC_CYCLES;
        self.inflight_active = true;
    }

    /// C: src/main/sensors/acceleration_init.c:525
    /// (`AccInflightCalibrationSavetoEEProm`): Übernahmeauftrag setzen.
    pub fn inflight_save(&mut self) {
        self.inflight_save_requested = true;
    }

    /// C: src/main/sensors/acceleration_init.c:513
    /// (`AccInflightCalibrationMeasurementDone`): Messung im Flug fertig?
    pub fn inflight_done(&self) -> bool {
        self.inflight_measurement_done
    }

    /// C: src/main/sensors/acceleration.c:70 (`featureIsEnabled` mit
    /// `FEATURE_INFLIGHT_ACC_CAL`)
    pub fn set_inflight_enabled(&mut self, on: bool) {
        self.inflight_enabled = on;
    }

    /// C: src/main/sensors/acceleration.c:58 (`alignAccelerometer`)
    fn align(&self, raw: [i16; 3]) -> Vector3 {
        let [x, y, z] = raw;
        self.orientation.apply(Vector3 {
            x: x as f32,
            y: y as f32,
            z: z as f32,
        })
    }

    /// C: src/main/sensors/acceleration_init.c:451
    /// (`performAccelerometerCalibration`): 400 Proben summieren, dann
    /// Mittelwert (Z minus `acc_1g`) in `config.zero`, `trims` zurücksetzen
    /// und `calibration_completed` setzen. Rückgabe: Speichern nötig.
    fn perform_ground_calibration(&mut self, config: &mut AccelerometerConfig) -> bool {
        for axis in 0..3 {
            if self.calibrating == CALIBRATING_ACC_CYCLES {
                if let Some(slot) = self.cal_sum.get_mut(axis) {
                    *slot = 0;
                }
            }
            if let Some(slot) = self.cal_sum.get_mut(axis) {
                // `a[axis] += adc`: erst als `f32` addieren, dann abschneiden.
                *slot = (*slot as f32 + component(&self.adc, axis)) as i32;
            }
            set_component(&mut self.adc, axis, 0.0);
            if let Some(slot) = config.zero.get_mut(axis) {
                *slot = 0;
            }
        }
        let mut saved = false;
        if self.calibrating == 1 {
            if let Some(slot) = config.zero.get_mut(0) {
                *slot = ((self.cal_sum.first().copied().unwrap_or(0)
                    + (CALIBRATING_ACC_CYCLES / 2) as i32)
                    / CALIBRATING_ACC_CYCLES as i32) as i16;
            }
            if let Some(slot) = config.zero.get_mut(1) {
                *slot = ((self.cal_sum.get(1).copied().unwrap_or(0)
                    + (CALIBRATING_ACC_CYCLES / 2) as i32)
                    / CALIBRATING_ACC_CYCLES as i32) as i16;
            }
            if let Some(slot) = config.zero.get_mut(2) {
                *slot = ((self.cal_sum.get(2).copied().unwrap_or(0)
                    + (CALIBRATING_ACC_CYCLES / 2) as i32)
                    / CALIBRATING_ACC_CYCLES as i32
                    - self.acc_1g as i32) as i16;
            }
            config.trims = [0; 2];
            config.calibration_completed = 1;
            saved = true;
        }
        self.calibrating -= 1;
        saved
    }

    /// C: src/main/sensors/acceleration_init.c:485
    /// (`performInflightAccelerationCalibration`): 50 Proben summieren,
    /// am Ende alte Nullpunkte und `trims` wiederherstellen; bei
    /// Übernahmeauftrag Mittelwert (Z minus `acc_1g`) übernehmen,
    /// `trims` zurücksetzen und `calibration_completed` setzen.
    /// Rückgabe: Speichern nötig.
    fn perform_inflight_calibration(&mut self, config: &mut AccelerometerConfig) -> bool {
        if self.inflight_cycles == INFLIGHT_ACC_CYCLES {
            self.inflight_saved_zero = config.zero;
            self.inflight_saved_trims = config.trims;
        }
        if self.inflight_cycles > 0 {
            for axis in 0..3 {
                if self.inflight_cycles == INFLIGHT_ACC_CYCLES {
                    if let Some(slot) = self.inflight_sum.get_mut(axis) {
                        *slot = 0;
                    }
                }
                if let Some(slot) = self.inflight_sum.get_mut(axis) {
                    // `b[axis] += adc`: erst als `f32` addieren, dann abschneiden.
                    *slot = (*slot as f32 + component(&self.adc, axis)) as i32;
                }
                set_component(&mut self.adc, axis, 0.0);
                if let Some(slot) = config.zero.get_mut(axis) {
                    *slot = 0;
                }
            }
            if self.inflight_cycles == 1 {
                self.inflight_active = false;
                self.inflight_measurement_done = true;
                config.zero = self.inflight_saved_zero;
                config.trims = self.inflight_saved_trims;
            }
            self.inflight_cycles -= 1;
        }
        let mut saved = false;
        if self.inflight_save_requested {
            self.inflight_save_requested = false;
            if let Some(slot) = config.zero.get_mut(0) {
                *slot = (self.inflight_sum.first().copied().unwrap_or(0)
                    / INFLIGHT_ACC_CYCLES as i32) as i16;
            }
            if let Some(slot) = config.zero.get_mut(1) {
                *slot = (self.inflight_sum.get(1).copied().unwrap_or(0)
                    / INFLIGHT_ACC_CYCLES as i32) as i16;
            }
            if let Some(slot) = config.zero.get_mut(2) {
                *slot = (self.inflight_sum.get(2).copied().unwrap_or(0)
                    / INFLIGHT_ACC_CYCLES as i32
                    - self.acc_1g as i32) as i16;
            }
            config.trims = [0; 2];
            config.calibration_completed = 1;
            saved = true;
        }
        saved
    }

    /// C: src/main/sensors/acceleration.c:121 (`accUpdate`): ausrichten,
    /// Kalibrierung, Kalibrierung im Flug, Nullpunkt abziehen,
    /// Tiefpass PT2, Ruck, Beträge.
    pub fn update(&mut self, raw: [i16; 3], config: &mut AccelerometerConfig) -> AccEvent {
        self.adc = self.align(raw);
        let mut saved = false;
        if !self.is_calibrated_now() {
            saved |= self.perform_ground_calibration(config);
        }
        if self.inflight_enabled {
            saved |= self.perform_inflight_calibration(config);
        }
        // C: src/main/sensors/acceleration.c:82 (`applyAccelerationTrims`)
        self.adc.x -= config.zero.first().copied().unwrap_or(0) as f32;
        self.adc.y -= config.zero.get(1).copied().unwrap_or(0) as f32;
        self.adc.z -= config.zero.get(2).copied().unwrap_or(0) as f32;
        // C: src/main/sensors/acceleration.c:89 (`postProcessAccelerometer`)
        for axis in 0..3 {
            let mut value = component(&self.adc, axis);
            if self.lpf_cut_hz != 0 {
                if let Some(filter) = self.filters.get_mut(axis) {
                    value = filter.apply(value);
                    set_component(&mut self.adc, axis, value);
                }
            }
            let jerk = (value - component(&self.prev, axis)) * self.sample_rate_hz as f32;
            set_component(&mut self.jerk, axis, jerk);
            set_component(&mut self.prev, axis, value);
        }
        self.magnitude = self.adc.norm() * self.acc_1g_rec;
        self.jerk_magnitude = self.jerk.norm() * self.acc_1g_rec;
        self.updated_once = true;
        if saved {
            AccEvent::Save
        } else {
            AccEvent::None
        }
    }
}

/// C: src/main/common/vector.h:39 (`vector3_t`): Komponente einer Achse.
fn component(v: &Vector3, axis: usize) -> f32 {
    match axis {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

/// C: src/main/common/vector.h:39 (`vector3_t`): Komponente einer Achse setzen.
fn set_component(v: &mut Vector3, axis: usize, value: f32) {
    match axis {
        0 => v.x = value,
        1 => v.y = value,
        _ => v.z = value,
    }
}
