// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro.c

use bf_common::maths::Stdev;

/// C: src/main/sensors/gyro.c:214 (`performGyroCalibration`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalEvent {
    Running,
    Restarted,
    Finished,
}

/// C: src/main/sensors/gyro.h:72 (`gyroCalibration_t`) und
/// src/main/sensors/gyro.c:192 (`gyroStartCalibration`)
pub struct GyroCalibration {
    pub zero: [f32; 3],
    sum: [f32; 3],
    var: [Stdev; 3],
    cycles_remaining: i32,
    first_arming_started: bool,
}

impl Default for GyroCalibration {
    fn default() -> Self {
        Self::new()
    }
}

impl GyroCalibration {
    /// C: src/main/sensors/gyro.c:148 (`isGyroSensorCalibrationComplete`)
    /// und 192 (`gyroStartCalibration`): ohne Start ist die Kalibrierung
    /// abgeschlossen und der Nullpunkt ist 0.
    pub const fn new() -> Self {
        Self {
            zero: [0.0; 3],
            sum: [0.0; 3],
            var: [
                Stdev {
                    m_oldM: 0.0,
                    m_newM: 0.0,
                    m_oldS: 0.0,
                    m_newS: 0.0,
                    m_n: 0,
                },
                Stdev {
                    m_oldM: 0.0,
                    m_newM: 0.0,
                    m_oldS: 0.0,
                    m_newS: 0.0,
                    m_n: 0,
                },
                Stdev {
                    m_oldM: 0.0,
                    m_newM: 0.0,
                    m_oldS: 0.0,
                    m_newS: 0.0,
                    m_n: 0,
                },
            ],
            cycles_remaining: 0,
            first_arming_started: false,
        }
    }

    /// C: src/main/sensors/gyro.c:171 (`gyroCalculateCalibratingCycles`)
    /// `gyroCalibrationDuration * 10000 / sampleLooptime`; bei
    /// `sample_looptime_us == 0` gilt 0 statt einer Division durch 0.
    pub fn cycles_for(duration: u16, sample_looptime_us: u32) -> i32 {
        if sample_looptime_us == 0 {
            return 0;
        }
        ((duration as i64 * 10000) / sample_looptime_us as i64) as i32
    }

    /// C: src/main/sensors/gyro.c:192 (`gyroStartCalibration`) mit
    /// 189 (`gyroSetCalibrationCycles`): die bereits gestartete
    /// Erstschaftschaltung wird nicht neu gestartet.
    pub fn start(&mut self, first_arming: bool, cycles: i32) {
        if first_arming && self.first_arming_started {
            return;
        }
        self.cycles_remaining = cycles;
        if first_arming {
            self.first_arming_started = true;
        }
    }

    /// C: src/main/sensors/gyro.c:148 (`isGyroSensorCalibrationComplete`)
    pub fn is_complete(&self) -> bool {
        self.cycles_remaining == 0
    }

    /// C: src/main/sensors/gyro.c:209 (`isFirstArmingGyroCalibrationRunning`)
    pub fn is_first_arming_running(&self) -> bool {
        self.first_arming_started && !self.is_complete()
    }

    /// C: src/main/sensors/gyro.c:214 (`performGyroCalibration`)
    /// Meldungen, Piepser und Statistik entfallen; `CalEvent` ersetzt sie.
    /// Scheitert eine Achse, bleiben die bereits gesetzten Nullpunkte der
    /// anderen Achsen bestehen, bis der nächste erste Zyklus sie löscht.
    pub fn push(&mut self, raw: [i16; 3], cycles: i32, threshold: u8, offset_yaw: i16) -> CalEvent {
        if self.cycles_remaining == 0 {
            return CalEvent::Finished;
        }
        let mut cal_failed = false;
        for (axis, &value) in raw.iter().enumerate() {
            // C: 174 `isOnFirstGyroCalibrationCycle` und 166
            // `isOnFinalGyroCalibrationCycle` werden je Achse geprüft.
            if self.cycles_remaining == cycles {
                self.sum[axis] = 0.0;
                self.var[axis].clear();
                self.zero[axis] = 0.0;
            }
            self.sum[axis] += value as f32;
            self.var[axis].push(value as f32);
            if self.cycles_remaining == 1 {
                let stddev = self.var[axis].standard_deviation();
                if threshold != 0 && stddev > threshold as f32 {
                    cal_failed = true;
                } else if cycles != 0 {
                    self.zero[axis] = self.sum[axis] / cycles as f32;
                    if axis == 2 {
                        self.zero[axis] -= offset_yaw as f32 / 100.0;
                    }
                }
            }
        }
        if cal_failed {
            self.cycles_remaining = cycles;
            return CalEvent::Restarted;
        }
        let was_final = self.cycles_remaining == 1;
        self.cycles_remaining -= 1;
        if was_final {
            CalEvent::Finished
        } else {
            CalEvent::Running
        }
    }
}
