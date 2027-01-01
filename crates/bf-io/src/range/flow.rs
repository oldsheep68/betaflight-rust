// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/opticalflow.c

//! Optischen Fluss drehen und die Eigendrehung abziehen.
//!
//! Die Messung des Flusssensors (`FlowData`) wird mit der montagebedingten Drehung
//! (`rotation`) und Spiegelung (`flip_x`) in die Achsen des Copters gedreht; danach
//! wird die Eigendrehung abgezogen, die der Gyro zur Zeit der Messung gemeldet hat.
//! Zwischen einer Gyro-Bewegung und ihrem Sichtbarwerden im Fluss vergeht die Zeit
//! `gyroDelayUs`; darum hält `process` je Flussmessung einen Gyro-Wert in einem
//! Ringpuffer vor und nimmt denjenigen, dessen Alter `gyroDelayUs` am nächsten kommt
//! (C: opticalflow.c:185-188). Ist eine Achse schneller als 200 °/s, hält sie ihren
//! letzten Wert und gilt als ungültig (C: opticalflow.c:234-248).
//!
//! Nicht hier: die Erkennung und Initialisierung des Sensors (`opticalflowDetect`,
//! `dev.init`, Aufgabe T-1610 bis T-1614), das Abholen der Bytes (`opticalflowUpdate`)
//! und die DEBUG_SET-Ausgaben.

use bf_common::maths::RAD;
use bf_config::gen_pg::OpticalflowConfig;
use libm::{cosf, sinf};

use super::{FlowData, FlowInfo, FLOW_NO_NEW_DATA};

/// Tiefe des Ringpuffers für die Gyro-Kompensation. C: `MAX_GYRO_SAMPLE_DELAY`
/// (src/main/drivers/opticalflow/opticalflow.h:49)
const MAX_GYRO_SAMPLE_DELAY: usize = 16;
/// Ab dieser Eigendrehung ist die Kompensation nutzlos. C: `ROTATION_GYRO_LIMIT`
/// (src/main/sensors/opticalflow.c:71)
const ROTATION_GYRO_LIMIT: f32 = 200.0;
/// Nach dieser Zeit ohne Messung gilt der Sensor als tot. C: `OPTICALFLOW_HARDWARE_TIMEOUT_US`
/// (src/main/drivers/opticalflow/opticalflow.h:31)
const OPTICALFLOW_HARDWARE_TIMEOUT_US: i32 = 100_000;

/// C: `DEGREES_TO_RADIANS` (src/main/common/maths.h:44); `RAD` ist bitgleich
/// `M_PIf / 180.0f` aus bf_common::maths.
fn degrees_to_radians(x: f32) -> f32 {
    x * RAD
}

/// Messwert und Zustand des optischen Flusses. C: `opticalflow_t`
/// (src/main/sensors/opticalflow.h); der Aufrufer besitzt den Zustand, in C sind
/// das Modulvariablen und `static`-Variablen in `opticalflowProcess`.
pub struct OpticalFlow {
    /// Güte der letzten Messung, auch ohne neue Daten. C: `quality`
    pub quality: i16,
    /// rad/s, wie gemessen. C: `rawFlowRates`
    pub raw: [f32; 2],
    /// rad/s, gedreht und ohne Eigendrehung. C: `processedFlowRates`
    pub rates: [f32; 2],
    /// C: `flowRateValid`
    pub valid: [bool; 2],
    /// Zeit der letzten Messung. C: `timeStampUs`
    pub time_us: u32,
    /// C: `cosRotAngle` (src/main/sensors/opticalflow.c:86)
    cos_rot_angle: f32,
    /// C: `sinRotAngle` (src/main/sensors/opticalflow.c:87)
    sin_rot_angle: f32,
    /// Faktor der Spiegelung, 1.0 oder -1.0; wird auch ohne Spiegelung multipliziert.
    /// C: `opticalflowConfig()->flip_x` in `applySensorRotation`
    /// (src/main/sensors/opticalflow.c:262)
    flip: f32,
    /// C: `gyroSampleIndex` (src/main/sensors/opticalflow.c:190)
    gyro_sample_index: usize,
    /// C: `rollRate` (src/main/sensors/opticalflow.c:191)
    roll_rate: [f32; MAX_GYRO_SAMPLE_DELAY],
    /// C: `pitchRate` (src/main/sensors/opticalflow.c:192)
    pitch_rate: [f32; MAX_GYRO_SAMPLE_DELAY],
    /// C: `gyroSampleTimeUs` (src/main/sensors/opticalflow.c:193)
    gyro_sample_time_us: [u32; MAX_GYRO_SAMPLE_DELAY],
    /// Alter des Gyro-Werts, der zu einer Flussmessung gehört. C: `targetAgeUs`
    /// (src/main/sensors/opticalflow.c:200)
    target_age_us: i32,
}

impl OpticalFlow {
    /// Einstellung und Geräte-Angaben übernehmen, Uhrzeit der Initialisierung setzen.
    /// C: `opticalflowInit` (src/main/sensors/opticalflow.c:144); die Erkennung des
    /// Sensors und `dev.init` macht der Treiber, nicht dieser Typ.
    ///
    /// Die Winkel rechnet `libm` (`cosf`/`sinf`); gegen die C-Bibliothek des
    /// PC-Vergleichsbaus gilt dafür die relative Abweichung bis 1e-5 aus den
    /// Portierungsregeln, der Winkel selbst ist bitgleich.
    pub fn new(cfg: &OpticalflowConfig, info: &FlowInfo, now_us: u32) -> Self {
        let rotation = degrees_to_radians(f32::from(cfg.rotation));
        Self {
            quality: FLOW_NO_NEW_DATA,
            raw: [0.0, 0.0],
            rates: [0.0, 0.0],
            valid: [true, true],
            time_us: now_us,
            cos_rot_angle: cosf(rotation),
            sin_rot_angle: sinf(rotation),
            flip: if cfg.flip_x != 0 { -1.0 } else { 1.0 },
            gyro_sample_index: 0,
            roll_rate: [0.0; MAX_GYRO_SAMPLE_DELAY],
            pitch_rate: [0.0; MAX_GYRO_SAMPLE_DELAY],
            gyro_sample_time_us: [0; MAX_GYRO_SAMPLE_DELAY],
            target_age_us: info.gyro_delay_us as i32,
        }
    }

    /// Messung verarbeiten. `gyro_dps`: gefilterte Drehraten, X und Y.
    /// Rückgabe `false`: keine neue Messung (die Güte gilt trotzdem).
    /// C: `opticalflowProcess` (src/main/sensors/opticalflow.c:170)
    pub fn process(&mut self, data: &FlowData, gyro_dps: [f32; 2]) -> bool {
        self.quality = data.quality;
        // C: `cmp32(data.timeStampUs, opticalflow.timeStampUs)` (:176)
        if data.time_us.wrapping_sub(self.time_us) == 0 {
            return false;
        }

        let raw = data.rate;
        // C: `applySensorRotation` (src/main/sensors/opticalflow.c:261)
        let mut processed = [
            self.flip * (raw[0] * self.cos_rot_angle - raw[1] * self.sin_rot_angle),
            raw[0] * self.sin_rot_angle + raw[1] * self.cos_rot_angle,
        ];

        // Attenuate the optical flow when body rotation is detected
        // There is a delay between a detected gyro motion and this
        // being seen in the optical flow output.
        // One gyro reading is kept per flow sample; the one closest to
        // gyroDelayUs old is the one that belongs to this flow measurement.
        // C: die Statics in `opticalflowProcess` (src/main/sensors/opticalflow.c:190-198)
        self.gyro_sample_index = (self.gyro_sample_index + 1) % MAX_GYRO_SAMPLE_DELAY;
        let slot = self.gyro_sample_index;
        self.roll_rate[slot] = gyro_dps[0];
        self.pitch_rate[slot] = -gyro_dps[1];
        self.gyro_sample_time_us[slot] = data.time_us;

        // C: src/main/sensors/opticalflow.c:201-212
        let mut delayed_index = slot;
        let mut best_error_us = i32::MAX;
        for (i, &time_us) in self.gyro_sample_time_us.iter().enumerate() {
            if time_us == 0 {
                // C-COMPAT: Ein Platz mit Zeit 0 gilt in C als leer, auch wenn
                // eine Messung mit Zeit 0 ihn beschrieben hat (:204).
                continue;
            }
            // C: `cmpTimeUs(data.timeStampUs, gyroSampleTimeUs[i])` (:207)
            let age_us = data.time_us.wrapping_sub(time_us) as i32;
            // C: `ABS(ageUs - targetAgeUs)` (:208); die Subtraktion kann in C
            // vorzeichenbehaftet überlaufen (UB), gerechnet wird mit Überlauf.
            let error_us = age_us.wrapping_sub(self.target_age_us).wrapping_abs();
            // Bei gleichem Abstand gewinnt der kleinere Platz: strikter Vergleich
            // in aufsteigender Reihenfolge wie in C (:209).
            if error_us < best_error_us {
                best_error_us = error_us;
                delayed_index = i;
            }
        }
        // The gyro rates are already in the craft frame, and applySensorRotation()
        // has just put the flow in that frame too, so the rotation term is
        // subtracted as it stands. Rotating it as well would apply the sensor
        // mounting rotation twice: at opticalflow_rotation = 180 that inverts the
        // term and the compensation doubles the rotation error instead of removing it.
        // C: `delayedGyro` (src/main/sensors/opticalflow.c:219-222)
        let delayed_gyro = [
            self.roll_rate[delayed_index],
            self.pitch_rate[delayed_index],
        ];

        // Subtract the rate of body rotation (converted from dps to rad/s) from the
        // optical flow. C: src/main/sensors/opticalflow.c:231-232
        processed[0] -= degrees_to_radians(delayed_gyro[0]);
        processed[1] -= degrees_to_radians(delayed_gyro[1]);

        // Beyond this rate of body rotation the compensation cannot recover a
        // translation rate: the rotation term is larger than the signal and its
        // timing error alone exceeds it. Mark the axis unusable rather than
        // reporting zero, which a consumer would read as "not moving" and fuse.
        // C: src/main/sensors/opticalflow.c:238-239
        let x_valid = delayed_gyro[0].abs() <= ROTATION_GYRO_LIMIT;
        let y_valid = delayed_gyro[1].abs() <= ROTATION_GYRO_LIMIT;

        // For the same reason, an unusable axis holds its previous value rather than
        // being zeroed. The validity flag travels with it, so a consumer can still
        // skip the sample outright, which is what the estimator does.
        // C: src/main/sensors/opticalflow.c:247-248
        if !x_valid {
            processed[0] = self.rates[0];
        }
        if !y_valid {
            processed[1] = self.rates[1];
        }

        // C: src/main/sensors/opticalflow.c:253-257
        self.raw = raw;
        self.rates = processed;
        self.valid = [x_valid, y_valid];
        self.time_us = data.time_us;
        true
    }

    /// Seit der letzten Messung weniger als 100 ms vergangen.
    /// C: `isOpticalflowHealthy` (src/main/sensors/opticalflow.c:270)
    pub fn is_healthy(&self, now_us: u32) -> bool {
        // C: `cmp32(micros(), opticalflow.timeStampUs) < OPTICALFLOW_HARDWARE_TIMEOUT_US` (:271)
        (now_us.wrapping_sub(self.time_us) as i32) < OPTICALFLOW_HARDWARE_TIMEOUT_US
    }
}
