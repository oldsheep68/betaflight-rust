// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro.c und gyro_filter_impl.c

use crate::alignment::SensorOrientation;
use crate::gyro_cal::{CalEvent, GyroCalibration};
use crate::gyro_config::GyroConfig;
use crate::gyro_filters::GyroFilters;
use crate::gyro_guard::{SlewLimiter, SpinGuard};
use bf_common::filter::{pt1_filter_gain, Pt1Filter};
use bf_common::vector::Vector3;
use bf_flight::dyn_notch::{DynNotch, DynNotchConfig};
use bf_flight::rpm_filter::{MotorRpm, RpmFilter, RpmFilterConfig};

/// C: src/main/sensors/gyro.h:57 (`GYRO_IMU_DOWNSAMPLE_CUTOFF_HZ`)
const GYRO_IMU_DOWNSAMPLE_CUTOFF_HZ: f32 = 200.0;

/// C: src/main/sensors/gyro.c (`gyro_t`) und src/main/sensors/gyro_init.c
/// (`gyroInitFilters`): die Konfiguration und Laufzeiten, aus denen der
/// Gyro aufgebaut wird. `target_looptime_us` ist die Steuerzykluszeit,
/// also `sample_looptime_us * pid_denom`.
#[derive(Clone, Copy, Debug)]
pub struct GyroSetup {
    pub config: GyroConfig,
    pub dyn_notch: DynNotchConfig,
    pub rpm: RpmFilterConfig,
    pub orientation: SensorOrientation,
    pub scale: f32,
    pub has_overflow_protection: bool,
    pub sample_looptime_us: u32,
    pub target_looptime_us: u32,
    pub max_yaw_rate: i32,
}

/// C: src/main/sensors/gyro.c (`gyro_t`): ein Gyro mit einem Sensor.
/// `adc` ist `gyroADC`, `filtered` ist `gyroADCf` und `imu` ist
/// `gyroGetFilteredDownsampled`.
pub struct Gyro {
    pub adc: [f32; 3],
    pub filtered: [f32; 3],
    pub imu: [f32; 3],
    config: GyroConfig,
    orientation: SensorOrientation,
    scale: f32,
    has_overflow_protection: bool,
    calibration: GyroCalibration,
    calibration_cycles: i32,
    slew: SlewLimiter,
    filters: GyroFilters,
    dyn_notch: DynNotch,
    rpm: RpmFilter,
    guard: SpinGuard,
    pending: [f32; 3],
    pending_valid: bool,
    avg_sum: [f32; 3],
    avg_count: u8,
    imu_filters: [Pt1Filter; 3],
}

impl Gyro {
    /// Grad je Sekunde je Rohschritt. C: `gyro.rawSensorDev->scale`
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// C: src/main/sensors/gyro_init.c (`gyroInit`/`gyroInitFilters`) und
    /// src/main/sensors/gyro.c (`gyroInitSensor`): Filter und Schutz
    /// einrichten. Die Kalibrierung wird hier nicht gestartet; wie in
    /// `bf_gyro_init` erfolgt das mit `start_calibration(false)`.
    pub fn new(setup: &GyroSetup) -> Self {
        let imu_k = pt1_filter_gain(
            GYRO_IMU_DOWNSAMPLE_CUTOFF_HZ,
            setup.target_looptime_us as f32 * 1e-6,
        );
        Self {
            adc: [0.0; 3],
            filtered: [0.0; 3],
            imu: [0.0; 3],
            config: setup.config,
            orientation: setup.orientation,
            scale: setup.scale,
            has_overflow_protection: setup.has_overflow_protection,
            calibration: GyroCalibration::new(),
            calibration_cycles: GyroCalibration::cycles_for(
                setup.config.calibration_duration,
                setup.sample_looptime_us,
            ),
            slew: SlewLimiter::new(),
            filters: GyroFilters::new(
                &setup.config,
                setup.sample_looptime_us,
                setup.target_looptime_us,
            ),
            dyn_notch: DynNotch::new(&setup.dyn_notch, setup.target_looptime_us),
            rpm: RpmFilter::new(&setup.rpm, setup.target_looptime_us),
            guard: SpinGuard::new(
                &setup.config,
                setup.has_overflow_protection,
                setup.max_yaw_rate,
                setup.scale,
            ),
            pending: [0.0; 3],
            pending_valid: false,
            avg_sum: [0.0; 3],
            avg_count: 0,
            imu_filters: [Pt1Filter::new(imu_k); 3],
        }
    }

    /// Filter mit geänderten Einstellungen neu einrichten, der Rest läuft weiter.
    ///
    /// C: src/main/sensors/gyro_init.c:232 (`gyroInitFilters`)
    #[inline(never)]
    pub fn init_filters(
        &mut self,
        config: &GyroConfig,
        dyn_notch: &DynNotchConfig,
        rpm: &RpmFilterConfig,
        sample_looptime_us: u32,
        target_looptime_us: u32,
    ) {
        self.config = *config;
        self.filters = GyroFilters::new(config, sample_looptime_us, target_looptime_us);
        self.dyn_notch = DynNotch::new(dyn_notch, target_looptime_us);
        self.rpm = RpmFilter::new(rpm, target_looptime_us);
        let k = pt1_filter_gain(
            GYRO_IMU_DOWNSAMPLE_CUTOFF_HZ,
            target_looptime_us as f32 * 1e-6,
        );
        self.imu_filters = [Pt1Filter::new(k); 3];
    }

    /// C: src/main/sensors/gyro.c:192 (`gyroStartCalibration`)
    pub fn start_calibration(&mut self, first_arming: bool) {
        self.calibration
            .start(first_arming, self.calibration_cycles);
    }

    /// C: src/main/sensors/gyro.c:155 (`gyroIsCalibrationComplete`)
    pub fn is_calibrated(&self) -> bool {
        self.calibration.is_complete()
    }

    /// C: src/main/sensors/gyro.c:380 (`gyroUpdateSensor`) und 427
    /// (`gyroUpdate`): eine Rohprobe. Während der Kalibrierung bleibt
    /// `adc` unverändert; die Probenflüssigkeit für den Filter läuft
    /// mit dem alten `adc` weiter.
    fn accumulate(&mut self, values: &[f32; 3]) {
        if self.filters.has_downsample_filter() {
            for (axis, &input) in values.iter().enumerate() {
                let value = self.filters.downsample(axis, input);
                if let Some(slot) = self.pending.get_mut(axis) {
                    *slot = value;
                }
            }
            self.pending_valid = true;
            return;
        }
        // C: src/main/sensors/gyro.c:451 – `sampleSum` je Achse und
        // `sampleCount` einmal pro `gyroUpdate`; `gyro.h:86`:
        // `sampleCount` ist `uint8_t`. `GyroFilters` zählt mit `u32`,
        // daher wird der Wrap hier emuliert.
        for (axis, &input) in values.iter().enumerate() {
            if let Some(sum) = self.avg_sum.get_mut(axis) {
                *sum += input;
            }
        }
        self.avg_count = self.avg_count.wrapping_add(1);
        for axis in 0..3 {
            let value = if self.avg_count == 0 {
                0.0
            } else {
                self.avg_sum.get(axis).copied().unwrap_or(0.0) / self.avg_count as f32
            };
            if let Some(slot) = self.pending.get_mut(axis) {
                *slot = value;
            }
        }
        self.pending_valid = true;
    }

    pub fn update(&mut self, raw: [i16; 3]) -> CalEvent {
        if !self.calibration.is_complete() {
            let event = self.calibration.push(
                raw,
                self.calibration_cycles,
                self.config.movement_calibration_threshold,
                self.config.offset_yaw,
            );
            let adc = self.adc;
            self.accumulate(&adc);
            return event;
        }
        let active = self.config.check_overflow == 0 && !self.has_overflow_protection;
        let mut value = Vector3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        for (axis, raw_axis) in raw.iter().enumerate() {
            let limited = self.slew.apply(axis, *raw_axis, active);
            let zero = self.calibration.zero.get(axis).copied().unwrap_or(0.0);
            let component = limited as f32 - zero;
            match axis {
                0 => value.x = component,
                1 => value.y = component,
                _ => value.z = component,
            }
        }
        let aligned = self.orientation.apply(value);
        for (axis, component) in [aligned.x, aligned.y, aligned.z].into_iter().enumerate() {
            if let Some(slot) = self.adc.get_mut(axis) {
                *slot = component * self.scale;
            }
        }
        let adc = self.adc;
        self.accumulate(&adc);
        CalEvent::Finished
    }

    /// C: src/main/sensors/gyro.c:492 (`gyroFiltering`) und
    /// src/main/sensors/gyro_filter_impl.c:22 (`filterGyro`): erst
    /// Downsample/Mittelwert oder LPF2, dann der RPM-Filter für alle
    /// drei Achsen gemeinsam, dann je Achse Notch 1, Notch 2, LPF 1,
    /// `dynNotchPush`/`dynNotchFilter`, danach `dynNotchUpdate`,
    /// Überlauf, Gierspin und schließlich der PT1 bei 200 Hz für die
    /// Lage – außer bei Überlauf. Ohne neue Proben seit der letzten
    /// Filterung und ohne LPF2 ist die Eingabe 0, nicht 0/0.
    pub fn filter(&mut self, now_us: u32, motors: &MotorRpm, throttle_percent: u8) {
        let mut input = [0.0; 3];
        for (axis, slot) in input.iter_mut().enumerate() {
            *slot = if self.filters.has_downsample_filter() || self.pending_valid {
                self.pending.get(axis).copied().unwrap_or(0.0)
            } else {
                0.0
            };
        }
        self.rpm.run(&mut input, motors);
        for (axis, &input_value) in input.iter().enumerate() {
            let mut value = self.filters.apply_static(axis, input_value);
            if self.dyn_notch.is_active() {
                self.dyn_notch.push(axis, value);
                value = self.dyn_notch.filter(axis, value);
            }
            if let Some(slot) = self.filtered.get_mut(axis) {
                *slot = value;
            }
        }
        if self.dyn_notch.is_active() {
            self.dyn_notch.update(throttle_percent);
        }
        if !self.filters.has_downsample_filter() {
            self.avg_sum = [0.0; 3];
            self.avg_count = 0;
            self.pending_valid = false;
        }
        self.guard.update(now_us, &self.filtered);
        if !self.guard.overflow_detected() {
            for axis in 0..3 {
                if let Some(slot) = self.imu.get_mut(axis) {
                    *slot = self.imu_filters[axis].apply(self.filtered[axis]);
                }
            }
        }
    }

    /// C: src/main/flight/pid.c:1728 (`dynLpfGyroUpdate`)
    pub fn update_dyn_lpf(&mut self, throttle: f32) {
        self.filters.update_dyn_lpf(throttle);
    }

    /// C: src/main/sensors/gyro.c:645 (`gyroOverflowDetected`)
    pub fn overflow_detected(&self) -> bool {
        self.guard.overflow_detected()
    }

    /// C: src/main/sensors/gyro.c:652 (`gyroYawSpinDetected`)
    pub fn yaw_spin_detected(&self) -> bool {
        self.guard.yaw_spin_detected()
    }

    /// C: src/main/sensors/gyro.c:661 (`gyroAbsRateDps`)
    pub fn abs_rate_dps(&self, axis: usize) -> u16 {
        libm::fabsf(self.filtered.get(axis).copied().unwrap_or(0.0)) as u16
    }
}
