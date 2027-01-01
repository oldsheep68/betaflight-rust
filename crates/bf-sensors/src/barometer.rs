// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/barometer.c

use bf_config::gen_pg::BarometerConfig;

/// C: src/main/sensors/barometer.c:172 (`NUM_CALIBRATION_CYCLES`)
/// 10 seconds init_delay + 100 * 25 ms = 12.5 seconds before valid baro altitude
pub const NUM_CALIBRATION_CYCLES: u16 = 100;

/// C: src/main/sensors/barometer.c:173 (`NUM_GROUND_LEVEL_CYCLES`)
/// calibrate baro to new ground level (10 * 25 ms = ~250 ms non blocking)
pub const NUM_GROUND_LEVEL_CYCLES: u16 = 10;

/// Höhe über dem Startpunkt und Abgleich des Barometers. Besitzt die in C
/// modulweit `static` Variablen (src/main/sensors/barometer.c:175-180) sowie die
/// Felder von `baro` (src/main/sensors/barometer.h:65, barometer.c:63), soweit
/// sie für Höhe und Abgleich gebraucht werden. Der Ablauf am Bus (`baroUpdate`
/// ohne den Zustand `BARO_STATE_PRESSURE_SAMPLE`) ist nicht Teil dieser Struktur.
pub struct BaroAltitude {
    /// C: `calibrationCycles` (src/main/sensors/barometer.c:175)
    calibration_cycles: u16,
    /// C: `calibrationCycleCount` (src/main/sensors/barometer.c:176)
    calibration_cycle_count: u16,
    /// C: `baroGroundAltitude` (src/main/sensors/barometer.c:177)
    ground_altitude: f32,
    /// C: `baroTemperatureAtCalibration` (src/main/sensors/barometer.c:178)
    temperature_at_calibration: i32,
    /// C: `baroCalibrated` (src/main/sensors/barometer.c:179)
    calibrated: bool,
    /// C: `baro.altitude` (src/main/sensors/barometer.h:67)
    altitude: f32,
    /// C: `baro.lastDataTimeUs` (src/main/sensors/barometer.h:70)
    last_data_time_us: u32,
    /// C: `baro.dataIntervalUs` (src/main/sensors/barometer.h:71)
    data_interval_us: i32,
}

impl Default for BaroAltitude {
    fn default() -> Self {
        Self::new()
    }
}

impl BaroAltitude {
    /// C: Anfangswerte der `static` Variablen in src/main/sensors/barometer.c:175-180
    /// und der nullainitialisierten Felder von `baro` (barometer.c:63):
    /// nicht abgeglichen, 0 Durchgänge.
    pub const fn new() -> Self {
        Self {
            calibration_cycles: 0,
            calibration_cycle_count: 0,
            ground_altitude: 0.0,
            temperature_at_calibration: 0,
            calibrated: false,
            altitude: 0.0,
            last_data_time_us: 0,
            data_interval_us: 0,
        }
    }

    /// C: src/main/sensors/barometer.c:396 (`baroIsCalibrated`)
    pub fn is_calibrated(&self) -> bool {
        self.calibrated
    }

    /// C: src/main/sensors/barometer.c:401 (`baroStartCalibration`), 100 Messungen.
    /// Der Zweig für `BARO_VIRTUAL` entfällt: es gibt nur echte Bausteine.
    pub fn start_calibration(&mut self) {
        self.temperature_at_calibration = 0;
        self.ground_altitude = 0.0;
        self.calibrated = false;
        self.calibration_cycles = NUM_CALIBRATION_CYCLES;
        self.calibration_cycle_count = 0;
    }

    /// C: src/main/sensors/barometer.c:414 (`baroSetGroundLevel`), 10 Messungen.
    pub fn set_ground_level(&mut self) {
        self.ground_altitude = 0.0;
        self.temperature_at_calibration = 0;
        self.calibrated = false;
        self.calibration_cycles = NUM_GROUND_LEVEL_CYCLES;
        self.calibration_cycle_count = 0;
    }

    /// Neue Messung: Druck in Pa, Temperatur in 0,01 °C. Entspricht dem Zustand
    /// `BARO_STATE_PRESSURE_SAMPLE` in src/main/sensors/barometer.c:504-546.
    pub fn sample(&mut self, pressure: i32, temperature: i32, cfg: &BarometerConfig, now_us: u32) {
        // If baro.pressure is invalid then skip altitude counting / call of calibration cycle
        if pressure > 0 {
            let altitude = pressure_to_altitude(pressure as f32);
            if self.calibrated {
                // zero baro altitude
                self.altitude = altitude - self.ground_altitude;
                // correct physical barometers for temperature drift; der Zweig für
                // `BARO_VIRTUAL` entfällt, es gibt nur echte Bausteine.
                // `(Temperatur - Mittel) * Drift` ist eine Ganzzahl, erst die
                // Division durch 1000 ist `f32` (barometer.c:524-525).
                let drift = temperature
                    .wrapping_sub(self.temperature_at_calibration)
                    .wrapping_mul(i32::from(cfg.baroTempDriftCmPer10C));
                self.altitude -= drift as f32 / 1000.0;
            } else {
                // establish stable baroGroundAltitude value to zero baro altitude with
                self.perform_calibration_cycle(altitude, temperature);
                self.altitude = 0.0;
            }
            if self.last_data_time_us != 0 {
                // C: `cmpTimeUs(currentTimeUs, baro.lastDataTimeUs)`
                let interval_us = now_us.wrapping_sub(self.last_data_time_us) as i32;
                if interval_us > 0 {
                    self.data_interval_us = interval_us;
                }
            }
            self.last_data_time_us = now_us;
        } else if !self.calibrated {
            // return 0 during calibration, reuse last value otherwise
            self.altitude = 0.0;
        }
    }

    /// C: src/main/sensors/barometer.c:584 (`getBaroAltitude`)
    pub fn altitude_cm(&self) -> f32 {
        self.altitude
    }

    /// C: src/main/sensors/barometer.c:589 (`getBaroLatestSampleTimeUs`)
    /// 0 heisst „noch keine Messung".
    pub fn last_sample_us(&self) -> u32 {
        self.last_data_time_us
    }

    /// C: src/main/sensors/barometer.c:594 (`getBaroSampleIntervalUs`)
    pub fn interval_us(&self) -> i32 {
        self.data_interval_us
    }

    /// C: src/main/sensors/barometer.c:599 (`performBaroCalibrationCycle`)
    fn perform_calibration_cycle(&mut self, altitude: f32, temperature: i32) {
        self.ground_altitude += altitude;
        self.temperature_at_calibration = self.temperature_at_calibration.wrapping_add(temperature);
        self.calibration_cycle_count = self.calibration_cycle_count.wrapping_add(1);

        if self.calibration_cycle_count >= self.calibration_cycles {
            // simple average; der Zähler wurde eben erhöht und ist hier nie 0
            self.ground_altitude /= f32::from(self.calibration_cycle_count);
            self.temperature_at_calibration = self
                .temperature_at_calibration
                .checked_div(i32::from(self.calibration_cycle_count))
                .unwrap_or(0);

            self.calibrated = true;
            self.calibration_cycle_count = 0;
        }
    }
}

/// C: src/main/sensors/barometer.c:438 (`pressureToAltitude`)
fn pressure_to_altitude(pressure: f32) -> f32 {
    (1.0f32 - libm::powf(pressure / 101325.0f32, 0.190295f32)) * 4433000.0f32
}
