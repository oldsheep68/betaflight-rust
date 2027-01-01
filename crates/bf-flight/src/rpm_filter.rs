// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/rpm_filter.c

use bf_common::filter::RpmNotch;

/// C: src/main/flight/rpm_filter.c:45
pub const RPM_FILTER_DURATION_S: f32 = 0.001;
/// C: src/main/flight/rpm_filter.h:27
pub const RPM_FILTER_HARMONICS_MAX: usize = 3;
/// C: src/main/target/common_defaults_post.h:434
pub const MAX_SUPPORTED_MOTORS: usize = 8;

/// C: src/main/flight/rpm_filter.h:33
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RpmFilterConfig {
    pub harmonics: u8,
    pub weights: [u8; 3],
    pub min_hz: u8,
    pub fade_range_hz: u16,
    pub q: u16,
    pub lpf_hz: u16,
}

impl RpmFilterConfig {
    /// C: src/main/flight/rpm_filter.c:68
    /// PGN 544: 12 Bytes, little-endian.
    /// Zu kurz: `None`.
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let bytes = b.get(0..12)?;
        Some(Self {
            harmonics: bytes.first().copied()?,
            weights: [
                bytes.get(1).copied()?,
                bytes.get(2).copied()?,
                bytes.get(3).copied()?,
            ],
            min_hz: bytes.get(4).copied()?,
            fade_range_hz: u16::from_le_bytes([bytes.get(6).copied()?, bytes.get(7).copied()?]),
            q: u16::from_le_bytes([bytes.get(8).copied()?, bytes.get(9).copied()?]),
            lpf_hz: u16::from_le_bytes([bytes.get(10).copied()?, bytes.get(11).copied()?]),
        })
    }
}

/// C: src/main/flight/rpm_filter.c:75, 109, 121, 140
/// Die in C über Funktionen abgefragten Bedingungen
/// (`useDshotTelemetry`, `getMotorFrequencyHz`, `getMotorCount`,
/// `schedulerGetCycleTimeMultiplier`) werden hier als Werte übergeben.
/// `hz` enthält höchstens 8 Motoren.
pub struct MotorRpm<'a> {
    pub telemetry: bool,
    pub hz: &'a [f32],
    pub cycle_time_multiplier: f32,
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

/// C: src/main/flight/rpm_filter.c:47
pub struct RpmFilter {
    // settings
    num_harmonics: usize,
    configured_harmonics: usize,
    weights: [f32; RPM_FILTER_HARMONICS_MAX],
    min_hz: f32,
    max_hz: f32,
    fade_range_hz: f32,
    q: f32,
    dt: f32,
    // state
    notch: [[RpmNotch; RPM_FILTER_HARMONICS_MAX]; MAX_SUPPORTED_MOTORS],
    notch_updates_per_iteration: i32,
    motor_index: usize,
    harmonic_index: usize,
    initialized: bool,
}

impl RpmFilter {
    /// C: src/main/flight/rpm_filter.c:68
    /// Telemetrie und Motorzahl sind hier noch unbekannt; die Entscheidung,
    /// ob RPM-Filterung eingerichtet wird, trifft `run` beim ersten Aufruf
    /// mit Telemetrie und `harmonics != 0`.
    pub fn new(config: &RpmFilterConfig, looptime_us: u32) -> Self {
        let configured_harmonics =
            core::cmp::min(config.harmonics as usize, RPM_FILTER_HARMONICS_MAX);
        let mut weights = [0.0f32; RPM_FILTER_HARMONICS_MAX];
        for (slot, weight) in weights.iter_mut().zip(config.weights.iter()) {
            *slot = constrainf(*weight as f32 / 100.0, 0.0, 1.0);
        }
        let min_hz = config.min_hz as f32;
        let dt = looptime_us as f32 * 1e-6;
        // Wie C's FAST_DATA_ZERO_INIT (rpm_filter.c:66): alle Notches exakt
        // null. Die Einrichtung aus `rpmFilterInit` (C:100-103) holt
        // `init_from_run` beim ersten Lauf nach, sobald Motorzahl und
        // Harmonische bekannt sind; nicht eingerichtete Notches bleiben
        // wie in C wirkungslos null.
        let notch = [[RpmNotch {
            f: 0.0,
            a1: 0.0,
            a2: 0.0,
            wq: 0.0,
            ic1: [0.0; 3],
            ic2: [0.0; 3],
        }; RPM_FILTER_HARMONICS_MAX]; MAX_SUPPORTED_MOTORS];
        Self {
            num_harmonics: 0,
            configured_harmonics,
            weights,
            min_hz,
            max_hz: 0.48 * 1e6 / looptime_us as f32,
            fade_range_hz: config.fade_range_hz as f32,
            q: config.q as f32 / 100.0,
            dt,
            notch,
            notch_updates_per_iteration: 0,
            motor_index: 0,
            harmonic_index: 0,
            initialized: false,
        }
    }

    fn init_from_run(&mut self, telemetry: bool, motor_count: usize) {
        if self.initialized || !telemetry || self.configured_harmonics == 0 {
            return;
        }
        self.initialized = true;
        self.num_harmonics = self.configured_harmonics;
        // C: rpmFilterInit, Notch-Schleife (rpm_filter.c:100-103): nur die
        // bei der Einrichtung vorhandenen Motoren und Harmonischen, mit
        // Gewicht 0; der Rest bleibt wie in C null.
        for motor in 0..motor_count {
            for i in 0..self.num_harmonics {
                if let Some(row) = self.notch.get_mut(motor) {
                    if let Some(slot) = row.get_mut(i) {
                        *slot = RpmNotch::new(self.min_hz * (i + 1) as f32, self.dt, self.q, 0.0);
                    }
                }
            }
        }
        let loop_iterations_per_update = RPM_FILTER_DURATION_S / self.dt;
        let num_notches_per_axis = motor_count as f32 * self.num_harmonics as f32;
        self.notch_updates_per_iteration =
            libm::ceilf(num_notches_per_axis / loop_iterations_per_update) as i32;
    }

    /// C: src/main/flight/rpm_filter.c:107
    fn update(&mut self, motors: &MotorRpm, motor_count: usize) {
        if !motors.telemetry || self.num_harmonics == 0 || motor_count == 0 {
            return;
        }
        let corrected_dt = self.dt * motors.cycle_time_multiplier;
        for _ in 0..self.notch_updates_per_iteration {
            if let Some(harmonic_weight) = self.weights.get(self.harmonic_index) {
                if *harmonic_weight > 0.0 {
                    let frequency_hz = constrainf(
                        (self.harmonic_index + 1) as f32
                            * motors.hz.get(self.motor_index).copied().unwrap_or(0.0),
                        self.min_hz,
                        self.max_hz,
                    );
                    let margin_hz = frequency_hz - self.min_hz;
                    let mut weight = 1.0f32;
                    if margin_hz < self.fade_range_hz {
                        weight = margin_hz / self.fade_range_hz;
                    }
                    weight *= *harmonic_weight;
                    if let Some(row) = self.notch.get_mut(self.motor_index) {
                        if let Some(notch) = row.get_mut(self.harmonic_index) {
                            notch.update(frequency_hz, corrected_dt, self.q, weight);
                        }
                    }
                }
            }
            self.harmonic_index = (self.harmonic_index + 1) % self.num_harmonics;
            if self.harmonic_index == 0 {
                self.motor_index = (self.motor_index + 1) % motor_count;
            }
        }
    }

    /// C: src/main/flight/rpm_filter.c:145
    fn apply(&mut self, input: &mut [f32; 3], motor_count: usize) {
        for i in 0..self.num_harmonics {
            if let Some(weight) = self.weights.get(i) {
                if *weight <= 0.0 {
                    continue;
                }
                for motor in 0..motor_count {
                    if let Some(row) = self.notch.get_mut(motor) {
                        if let Some(notch) = row.get_mut(i) {
                            notch.apply(input);
                        }
                    }
                }
            }
        }
    }

    /// C: src/main/flight/rpm_filter.c:161
    pub fn run(&mut self, input: &mut [f32; 3], motors: &MotorRpm) {
        let motor_count = core::cmp::min(motors.hz.len(), MAX_SUPPORTED_MOTORS);
        self.init_from_run(motors.telemetry, motor_count);
        self.update(motors, motor_count);
        self.apply(input, motor_count);
    }
}
