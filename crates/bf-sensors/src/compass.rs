// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/compass.c
#![allow(clippy::excessive_precision, clippy::approx_constant)]

use bf_common::vector::Vector3;
use bf_config::gen_pg::CompassConfig;

use crate::alignment::{matrix_from_decidegrees, BoardAlignment, SensorAlign, SensorOrientation};

/// C: src/main/sensors/compass.c:79 (`LAMBDA_MIN`)
/// minimal adaptive forgetting factor, range: [0.90, 0.99], currently tuned for 200 Hz
/// (TASK_COMPASS_RATE_HZ) and update rate of compassBiasEstimatorApply(), not the mag readout
/// rate. offline evaluations showed that 10 Hz is ok, 50 Hz is better and above 100 Hz is good.
/// TBC with online tests.
const LAMBDA_MIN: f32 = 0.95;

/// C: src/main/sensors/compass.c:83 (`P0`)
/// value to initialize P(0) = diag([P0, P0, P0, P0]), typically in range: (1, 1000)
const P0: f32 = 1.0e2;

/// C: src/main/sensors/compass.c:85 (`CALIBRATION_WAIT_US`)
/// wait for movement to start and trigger the calibration routine in us
const CALIBRATION_WAIT_US: u32 = 15 * 1000 * 1000;

/// C: src/main/sensors/compass.c:87 (`CALIBRATION_TIME_US`)
/// duration of the calibration phase in us
const CALIBRATION_TIME_US: u32 = 30 * 1000 * 1000;

/// C: src/main/sensors/compass.c:104 (`COMPASS_RECHECK_INTERVAL_US`)
/// If we check for new mag data, and there is none, try again in 1000us
const COMPASS_RECHECK_INTERVAL_US: i32 = 1000;

/// C: src/main/sensors/compass.h:29 (`TASK_COMPASS_RATE_HZ` = 40) mit
/// `TASK_PERIOD_HZ(hz)` = 1000000 / hz aus src/main/scheduler/scheduler.h:27
const TASK_PERIOD_US: u32 = 1_000_000 / 40;

/// C: `RAD` aus src/main/common/maths.h:40 (`M_PIf / 180.0f`), bitgleich mit
/// dem Literal 0.0174532925f; `DEGREES_TO_RADIANS(x)` ist `x * RAD`.
const RAD: f32 = 0.0174532925;

/// C: src/main/sensors/compass.c:86 (`GYRO_NORM_SQUARED_MIN`)
/// minimal value that has to be reached so that the calibration routine starts in (rad/sec)^2,
/// a relatively high value so that the calibration routine is not triggered too early.
/// `sq(DEGREES_TO_RADIANS(350.0f))`, aus `RAD` gerechnet, nicht gerundet.
const GYRO_NORM_SQUARED_MIN: f32 = {
    let r = 350.0f32 * RAD;
    r * r
};

/// C: compassBiasEstimator_t, gleiche Reihenfolge (src/main/sensors/compass.h:82-88)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BiasEstimator {
    pub lambda_min: f32,
    pub lambda: f32,
    pub b: [f32; 3],
    pub theta: [f32; 4],
    pub u: [[f32; 4]; 4],
    pub d: [f32; 4],
}

impl BiasEstimator {
    /// C: src/main/sensors/compass.c:726 (`compassBiasEstimatorInit`)
    pub fn new(lambda_min: f32, p0: f32) -> Self {
        // memset(cBE, 0, sizeof(*cBE)); // zero contained IEEE754 floats
        let mut est = Self::default();
        // create identity matrix
        for (i, row) in est.u.iter_mut().enumerate() {
            row[i] = 1.0;
        }
        est.update(lambda_min, p0);
        est.lambda = lambda_min;
        est
    }

    /// C: src/main/sensors/compass.c:740 (`compassBiasEstimatorUpdate`)
    /// reset / update the compass bias estimator, this can be used after the compass bias
    /// estimator did already run to achieve faster convergence for the next run
    pub fn update(&mut self, lambda_min: f32, p0: f32) {
        self.lambda_min = lambda_min;
        // update diagonal entries for faster convergence
        for d in &mut self.d {
            *d = p0;
        }
    }

    /// C: src/main/sensors/compass.c:751 (`compassBiasEstimatorApply`)
    /// apply one estimation step of the compass bias estimator.
    /// Division durch 0 ergibt wie in C NaN oder unendlich, keine Sonderbehandlung.
    /// Die Indexschleifen bilden die C-Schleifen mit ihrer Reihenfolge exakt ab.
    #[allow(clippy::needless_range_loop)]
    pub fn apply(&mut self, mag: &Vector3) {
        // update phi
        let mut phi = [0.0f32; 4];
        phi[0] = mag.x * mag.x + mag.y * mag.y + mag.z * mag.z;
        phi[1] = mag.x;
        phi[2] = mag.y;
        phi[3] = mag.z;

        // update e
        let mut e = 1.0f32;
        for i in 0..4 {
            e -= phi[i] * self.theta[i];
        }

        // U D U^T
        let mut f = [0.0f32; 4];
        let mut v = [0.0f32; 4];
        for i in 0..4 {
            f[i] = 0.0;
            for j in 0..=i {
                f[i] += self.u[j][i] * phi[j];
            }
            v[i] = self.d[i] * f[i];
        }

        // first iteration
        let mut alpha = [0.0f32; 4];
        let mut k = [0.0f32; 4];
        alpha[0] = self.lambda + v[0] * f[0];
        self.d[0] /= alpha[0];
        k[0] = v[0];

        // rest of the iterations
        for i in 1..4 {
            alpha[i] = alpha[i - 1] + v[i] * f[i];
            self.d[i] *= alpha[i - 1] / (alpha[i] * self.lambda);
            for j in 0..i {
                let du = -(f[i] / alpha[i - 1]) * k[j];
                k[j] += v[i] * self.u[j][i];
                self.u[j][i] += du;
            }
            k[i] += v[i];
        }

        // parameter-update
        for i in 0..4 {
            self.theta[i] += (k[i] / alpha[3]) * e;
        }

        // bias update
        for i in 0..3 {
            self.b[i] = -0.5f32 * self.theta[i + 1] / self.theta[0];
        }

        // compute zn
        let mut phi_trans_u_v = 0.0f32;
        for i in 0..4 {
            let mut u_v = 0.0f32;
            for j in i..4 {
                u_v += self.u[i][j] * v[j];
            }
            phi_trans_u_v += phi[i] * u_v;
        }
        let zn = self.lambda / (self.lambda + phi_trans_u_v);

        // update lambda
        self.lambda = self.lambda_min + (1.0f32 - self.lambda_min) * (zn * zn);
    }
}

/// Was der Abgleich nach aussen meldet: die Töne `BEEPER_READY_BEEP`,
/// `BEEPER_GYRO_CALIBRATED` (mit `saveConfigAndNotify`) und
/// `BEEPER_ACC_CALIBRATION_FAIL` aus src/main/sensors/compass.c:644-672.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompassEvent {
    Started,
    Finished,
    Failed,
}

/// Ausrichtung, Abgleich und Bias-Schätzer des Kompasses. Besitzt die in C
/// modulweit `static` Variablen (src/main/sensors/compass.c:88-96) sowie
/// `mag.magADC` (src/main/sensors/compass.h:73-76). Der Ablauf am Bus
/// (`compassUpdate` vor dem Parsen der Daten) ist nicht Teil dieser Struktur.
pub struct Compass {
    /// C: `magDev.magAlignment` und `magDev.rotationMatrix` (src/main/sensors/compass.c:532-548)
    orientation: SensorOrientation,
    /// C: `compassBiasEstimator` (src/main/sensors/compass.c:96)
    estimator: BiasEstimator,
    /// C: `magCalEndTime` (src/main/sensors/compass.c:88)
    cal_end_time_us: u32,
    /// C: `didMovementStart` (src/main/sensors/compass.c:89)
    did_movement_start: bool,
    /// C: `magCalProcessActive` (src/main/sensors/compass.c:90)
    cal_process_active: bool,
    /// C: `compassHasBeenCalibrated` (src/main/sensors/compass.c:91)
    has_been_calibrated: bool,
    /// C: `compassReadIntervalUs` (src/main/sensors/compass.c:108)
    read_interval_us: u32,
    /// C: `mag.magADC` (src/main/sensors/compass.h:75)
    field: Vector3,
    /// C: `LED0_ON` im letzten `sample` (src/main/sensors/compass.c:653)
    calibration_led: bool,
}

impl Compass {
    /// C: src/main/sensors/compass.c:512 (`compassInit`) ab `magDev.magAlignment = alignment`.
    /// `driver_align`: Vorgabe des Treibers, gilt bei `mag_alignment == 0` (`ALIGN_DEFAULT`).
    /// `odr_hz`: 0 = unbekannt, dann gilt die Periode des Kompass-Tasks.
    pub fn new(
        cfg: &CompassConfig,
        driver_align: SensorAlign,
        board: BoardAlignment,
        odr_hz: u16,
    ) -> Self {
        // C: compass.c:532-536
        let align = if cfg.mag_alignment != SensorAlign::Default as u8 {
            SensorAlign::from_u8(cfg.mag_alignment)
        } else {
            driver_align
        };
        // C: compass.c:538-548: Custom alignments are applied via a transposed rotation
        // matrix (matrixTrnVectorMul), which reverses rotation direction. Negate angles for
        // mag so the resulting rotation matches the user-entered convention and the
        // standard CW alignments.
        let custom = matrix_from_decidegrees([
            cfg.mag_customAlignment_roll.wrapping_neg(),
            cfg.mag_customAlignment_pitch.wrapping_neg(),
            cfg.mag_customAlignment_yaw.wrapping_neg(),
        ]);
        let orientation = SensorOrientation {
            align,
            custom,
            board,
        };

        // C: compass.c:550
        let estimator = BiasEstimator::new(LAMBDA_MIN, P0);

        // C: compass.c:552
        let has_been_calibrated = Self::has_calibration(cfg);

        // C: compass.c:554-562
        let read_interval_us = if odr_hz != 0 {
            // For Mags that send data at a fixed ODR, we wait some quiet period after a read
            // before checking for new data; allow two re-check intervals, plus a margin for
            // clock variations in mag vs FC. `odrInterval` ist `uint16_t`, der Quotient wird
            // mit `as u16` abgeschnitten, danach mit `i32` weitergerechnet.
            let odr_interval = (1_000_000i32 / i32::from(odr_hz)) as u16 as i32;
            (odr_interval - 2 * COMPASS_RECHECK_INTERVAL_US - odr_interval / 20) as u32
        } else {
            // Mags which have no specified ODR will be pinged at the compass task rate
            TASK_PERIOD_US
        };

        Self {
            orientation,
            estimator,
            cal_end_time_us: 0,
            did_movement_start: false,
            cal_process_active: false,
            has_been_calibrated,
            read_interval_us,
            field: Vector3::default(),
            calibration_led: false,
        }
    }

    /// C: src/main/sensors/compass.c:504 (`compassHasCalibration`)
    fn has_calibration(cfg: &CompassConfig) -> bool {
        cfg.magZero_values_roll != 0 || cfg.magZero_values_pitch != 0 || cfg.magZero_values_yaw != 0
    }

    /// C: src/main/sensors/compass.c:108 (`compassReadIntervalUs`)
    pub fn read_interval_us(&self) -> u32 {
        self.read_interval_us
    }

    /// C: src/main/sensors/compass.c:576 (`compassStartCalibration`) ohne den Ton
    /// `BEEPER_ACC_CALIBRATION`, der Sache des Aufrufers ist. `now_us` ist `micros()`.
    pub fn start_calibration(&mut self, now_us: u32) {
        // starting now, the user has CALIBRATION_WAIT_US to start moving the quad and
        // trigger the actual calibration routine
        self.cal_process_active = true;
        self.cal_end_time_us = now_us.wrapping_add(CALIBRATION_WAIT_US);
        self.did_movement_start = false;
        // reset / update the compass bias estimator for faster convergence
        self.estimator.update(LAMBDA_MIN, P0);
    }

    /// C: `magCalProcessActive` (src/main/sensors/compass.c:90)
    pub fn is_calibrating(&self) -> bool {
        self.cal_process_active
    }

    /// C: `didMovementStart` (src/main/sensors/compass.c:89)
    pub fn did_movement_start(&self) -> bool {
        self.did_movement_start
    }

    /// Neuer Messwert in Achsen des Bausteins, `gyro_dps` aus `gyroGetFilteredDownsampled`.
    /// Entspricht dem Datenzweig von `compassUpdate` (src/main/sensors/compass.c:619-687);
    /// die Bus- und Lesezustände davor sind nicht Teil dieser Funktion. Gibt das
    /// Ereignis des Abgleichs zurück, falls in diesem Messwert eines anfiel.
    pub fn sample(
        &mut self,
        raw: [i16; 3],
        gyro_dps: [f32; 3],
        cfg: &mut CompassConfig,
        now_us: u32,
    ) -> Option<CompassEvent> {
        self.calibration_led = false;
        // if we get here, we have new data to parse (compass.c:619-622)
        let mut mag_adc = Vector3 {
            x: f32::from(raw[0]),
            y: f32::from(raw[1]),
            z: f32::from(raw[2]),
        };
        // C: compass.c:627-631; das Drehen inkl. Boardausrichtung übernimmt
        // `SensorOrientation::apply` (alignSensorViaMatrix/alignSensorViaRotation mit alignBoard).
        mag_adc = self.orientation.apply(mag_adc);

        let mut event = None;
        // ** perform calibration, if initiated by switch or Configurator button **
        if self.cal_process_active {
            // C: `cmpTimeUs(magCalEndTime, currentTimeUs) > 0`
            if (self.cal_end_time_us.wrapping_sub(now_us)) as i32 > 0 {
                // compare squared norm of rotation rate to GYRO_NORM_SQUARED_MIN
                let mut gyro_norm_squared = 0.0f32;
                for g in gyro_dps {
                    let rad = g * RAD;
                    gyro_norm_squared += rad * rad;
                }
                if !self.did_movement_start && gyro_norm_squared > GYRO_NORM_SQUARED_MIN {
                    // movement has started
                    // C: beeper(BEEPER_READY_BEEP)
                    event = Some(CompassEvent::Started);
                    // zero the old cal/bias values; `calibrationCompleted` ändert C hier nicht
                    cfg.magZero_values_roll = 0;
                    cfg.magZero_values_pitch = 0;
                    cfg.magZero_values_yaw = 0;
                    self.did_movement_start = true;
                    // the user has CALIBRATION_TIME_US from now to move the quad in all directions
                    self.cal_end_time_us = now_us.wrapping_add(CALIBRATION_TIME_US);
                }
                // start acquiring mag data and computing new cal factors
                if self.did_movement_start {
                    // LED will flash at task rate while calibrating, looks like 'ON' all the time.
                    // C: LED0_ON
                    self.calibration_led = true;
                    self.estimator.apply(&mag_adc);
                }
            } else {
                // mag cal process is not complete until the new cal values are saved
                // if movement started, accept whatever cal/bias values are available at the
                // end of the movement period
                if self.did_movement_start {
                    // C: `magZero->raw[axis] = lrintf(compassBiasEstimator.b[axis])`
                    cfg.magZero_values_roll = libm::rintf(self.estimator.b[0]) as i32 as i16;
                    cfg.magZero_values_pitch = libm::rintf(self.estimator.b[1]) as i32 as i16;
                    cfg.magZero_values_yaw = libm::rintf(self.estimator.b[2]) as i32 as i16;
                    self.has_been_calibrated = Self::has_calibration(cfg);
                    // C: beeper(BEEPER_GYRO_CALIBRATED) + saveConfigAndNotify()
                    event = Some(CompassEvent::Finished);
                } else {
                    // there was no movement, and no new calibration values were saved
                    // C: beeper(BEEPER_ACC_CALIBRATION_FAIL)
                    event = Some(CompassEvent::Failed);
                }
                // didMovementStart remains true until next run
                // signal that the calibration process is finalised, whether successful or not
                self.cal_process_active = false;
            }
        }

        // remove saved cal/bias; this is zero while calibrating.
        // Der Abzug geschieht nach dem Abgleich, also im letzten Schritt schon mit den neuen Werten.
        mag_adc.x -= f32::from(cfg.magZero_values_roll);
        mag_adc.y -= f32::from(cfg.magZero_values_pitch);
        mag_adc.z -= f32::from(cfg.magZero_values_yaw);
        self.field = mag_adc;
        event
    }

    /// C: `mag.magADC` (src/main/sensors/compass.h:75)
    pub fn field(&self) -> Vector3 {
        self.field
    }

    /// C: src/main/sensors/compass.c:565 (`compassIsHealthy`)
    /// fail if all axes report zero, the original isHealthy check
    fn is_healthy(&self) -> bool {
        self.field.x != 0.0 || self.field.y != 0.0 || self.field.z != 0.0
    }

    /// C: `compassHasBeenCalibrated && compassIsHealthy()` (src/main/sensors/compass.c:565-573,
    /// 579-584); ohne `sensors(SENSOR_MAG)` aus `compassEnabledAndCalibrated`.
    pub fn is_calibrated(&self) -> bool {
        self.has_been_calibrated && self.is_healthy()
    }

    /// C: `LED0_ON` lief im letzten `sample` (src/main/sensors/compass.c:653)
    pub fn calibration_led(&self) -> bool {
        self.calibration_led
    }
}
