// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/position_estimator.c
//! Senkrechte Positionsschätzung: Höhe aus GPS, Barometer und Abstandssensor,
//! mit allen Nullpunkten und ihrem gegenseitigen Abgleich.
//!
//! Ein Durchlauf entspricht dem Z-Anteil von `positionEstimatorUpdate`: Beschleunigung
//! und Vorhersage, dann die Messungen in der Reihenfolge GPS, Barometer, Abstandssensor,
//! der Abgleich des wandernden Nullpunkts gegen die Anker und zuletzt Gültigkeit und
//! Vertrauen. Ost und Nord gehören nicht hierher (T-1546).
//!
//! `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER` und `USE_POSITION_HOLD` sind auf allen
//! Boards an, `USE_WING` und `USE_FLIGHT_PLAN` aus; die `#ifdef`-Zweige dafür entfallen.

use bf_config::gen_pg::PositionConfig;
use bf_flight::shared::{mode, Shared};

use crate::gates::{gps_accuracy_r, range_altitude, GroundEffect, SampleHold, StepGate, ZAction};
use crate::input::{NavInputs, POSITION_RATE_HZ};
use crate::kalman::Kalman;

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

/// C: `Q_JERK_Z` (`src/main/flight/position_estimator.c:109`)
const Q_JERK_Z: f32 = 3000.0;
/// C: `R_ACCEL_Z` (`src/main/flight/position_estimator.c:110`)
const R_ACCEL_Z: f32 = 500.0;
/// C: `R_BARO_ALT` (`src/main/flight/position_estimator.c:111`)
const R_BARO_ALT: f32 = 70.0;
/// C: `R_GPS_VEL_Z_BASE` (`src/main/flight/position_estimator.c:112`)
const R_GPS_VEL_Z_BASE: f32 = 100.0;
/// C: `R_GPS_ALT_BASE` (`src/main/flight/position_estimator.c:113`)
const R_GPS_ALT_BASE: f32 = 200.0;
/// C: `R_RANGEFINDER_ALT` (`src/main/flight/position_estimator.c:114`)
const R_RANGEFINDER_ALT: f32 = 100.0;
/// C: `GPS_VEL_ACCURACY_DENOM` (`src/main/flight/position_estimator.c:115`)
const GPS_VEL_ACCURACY_DENOM: f32 = 300.0;
/// C: `GPS_ALT_ACCURACY_DENOM` (`src/main/flight/position_estimator.c:117`)
const GPS_ALT_ACCURACY_DENOM: f32 = 1500.0;
/// C: `INITIAL_POS_VAR` (`src/main/flight/position_estimator.c:119`)
const INITIAL_POS_VAR: f32 = 10000.0;
/// C: `INITIAL_VEL_VAR` (`src/main/flight/position_estimator.c:120`)
const INITIAL_VEL_VAR: f32 = 10000.0;
/// C: `INITIAL_ACCEL_VAR` (`src/main/flight/position_estimator.c:121`)
const INITIAL_ACCEL_VAR: f32 = 10000.0;
/// C: `MEASUREMENT_TIMEOUT_US` (`src/main/flight/position_estimator.c:129`)
const MEASUREMENT_TIMEOUT_US: i32 = 2_000_000;
/// C: `RANGEFINDER_MIN_ALT_CM` (`src/main/flight/position_estimator.c:131`).
/// In C eine `int`-Konstante; im Vergleich mit `float` wird sie zu `10.0f` gewandelt.
const RANGEFINDER_MIN_ALT_CM: f32 = 10.0;
/// C: `RANGEFINDER_NEAR_FIELD_MIN_CM` (`src/main/flight/position_estimator.c:138`)
const RANGEFINDER_NEAR_FIELD_MIN_CM: f32 = 0.0;
/// C: `RANGEFINDER_NEAR_FIELD_R_SCALE` (`src/main/flight/position_estimator.c:139`)
const RANGEFINDER_NEAR_FIELD_R_SCALE: f32 = 4.0;
/// C: `Z_ON_GROUND_TOLERANCE_CM` (`src/main/flight/position_estimator.c:192`)
const Z_ON_GROUND_TOLERANCE_CM: f32 = 50.0;
/// C: `CROSS_CAL_TAU_RANGEFINDER_S` (`src/main/flight/position_estimator.c:341`)
const CROSS_CAL_TAU_RANGEFINDER_S: f32 = 2.0;
/// C: `CROSS_CAL_TAU_GPS_S` (`src/main/flight/position_estimator.c:342`)
const CROSS_CAL_TAU_GPS_S: f32 = 200.0;

/// C: `ALTITUDE_SOURCE_DEFAULT` (`src/main/flight/position.h:28`)
const ALTITUDE_SOURCE_DEFAULT: u8 = 0;
/// C: `ALTITUDE_SOURCE_BARO_ONLY` (`src/main/flight/position.h:29`)
const ALTITUDE_SOURCE_BARO_ONLY: u8 = 1;
/// C: `ALTITUDE_SOURCE_GPS_ONLY` (`src/main/flight/position.h:30`)
const ALTITUDE_SOURCE_GPS_ONLY: u8 = 2;
/// C: `ALTITUDE_SOURCE_RANGEFINDER_PREFER` (`src/main/flight/position.h:31`)
const ALTITUDE_SOURCE_RANGEFINDER_PREFER: u8 = 3;
/// C: `ALTITUDE_SOURCE_RANGEFINDER_ONLY` (`src/main/flight/position.h:32`)
const ALTITUDE_SOURCE_RANGEFINDER_ONLY: u8 = 4;

/// C: `rangefinderFeedsZAltitude` (`src/main/flight/position_estimator.c:213`)
fn rangefinder_feeds_z_altitude(cfg: &PositionConfig) -> bool {
    let alt_source = cfg.altitude_source;
    alt_source != ALTITUDE_SOURCE_GPS_ONLY && alt_source != ALTITUDE_SOURCE_BARO_ONLY
}

/// C: `positionEstimatorGpsAltitudeAllowed` (`src/main/flight/position_estimator.c:223`)
fn gps_altitude_allowed(cfg: &PositionConfig) -> bool {
    let alt_source = cfg.altitude_source;
    alt_source == ALTITUDE_SOURCE_DEFAULT
        || alt_source == ALTITUDE_SOURCE_GPS_ONLY
        || alt_source == ALTITUDE_SOURCE_RANGEFINDER_PREFER
}

/// C: `zPositionInnovationDrivesVelocity` (`src/main/flight/position_estimator.c:254`).
/// `inp.gps` ist genau dann `Some`, wenn C `sensors(SENSOR_GPS) && STATE(GPS_FIX)` sieht.
/// GPS velned ist die einzige direkte Vertikalgeschwindigkeitsmessung; ohne sie müssen
/// die Positionsinnovationen auch die Geschwindigkeit treiben, und das für alle
/// Z-Quellen gemeinsam, nie jede für sich.
fn z_position_innovation_drives_velocity(inp: &NavInputs, cfg: &PositionConfig) -> bool {
    if gps_altitude_allowed(cfg) && inp.gps.is_some() {
        return false;
    }
    true
}

/// C: `zFrameMayBeRebased` (`src/main/flight/position_estimator.c:1028`)
fn z_frame_may_be_rebased(sh: &Shared) -> bool {
    !sh.in_mode(mode::ALT_HOLD | mode::POS_HOLD | mode::GPS_RESCUE | mode::AUTOPILOT)
}

/// Die Z-Einträge der Nullpunkt-Kalibrierung.
/// C: `sensorCalEntry_t` (`src/main/flight/position_estimator.c:344`) und `zCal`.
/// Den Zeiger `offsetPtr` braucht es hier nicht: Nur das Barometer wandert, GPS und
/// Abstandssensor sind Anker. Die kürzere Zeitkonstante der aktiven Anker gilt.
#[derive(Clone, Copy, Debug)]
struct ZCal {
    /// C: `zCal[CAL_Z_BARO].rawReading`
    baro_raw_reading: f32,
    /// C: `zCal[CAL_Z_BARO].active`
    baro_active: bool,
    /// C: `zCal[CAL_Z_GPS].anchorTauS`; `feedGPSMeasurements` skaliert ihn mit der
    /// GPS-Genauigkeit, `initZCalEntries` setzt ihn zurück.
    gps_anchor_tau_s: f32,
    /// C: `zCal[CAL_Z_GPS].active`
    gps_active: bool,
    /// C: `zCal[CAL_Z_RF].active`; seine Zeitkonstante ist fest
    /// `CROSS_CAL_TAU_RANGEFINDER_S`.
    rf_active: bool,
}

impl ZCal {
    /// C: `initZCalEntries` (`src/main/flight/position_estimator.c:488`)
    fn new() -> Self {
        Self {
            baro_raw_reading: 0.0,
            baro_active: false,
            gps_anchor_tau_s: CROSS_CAL_TAU_GPS_S,
            gps_active: false,
            rf_active: false,
        }
    }
}

/// Senkrechte Schätzung mit allen Nullpunkten und ihrem gegenseitigen Abgleich.
/// C: die `static`-Variablen für die Z-Achse in `src/main/flight/position_estimator.c`.
#[derive(Clone, Debug)]
pub struct Vertical {
    /// C: `kfUp`
    pub kf: Kalman,
    /// C: `estimate.isValidZ`. Im Abstandssensor-Nullpunkt der Wert vom vorherigen
    /// Durchlauf, wie in C.
    is_valid_z: bool,
    /// C: `estimate.trustZ`. `positionEstimatorResetZ` lässt ihn stehen, darum ein
    /// eigenes Feld statt einer Ableitung aus dem Filter.
    trust_z: f32,
    /// C: `lastZMeasurementUs`. 0 heißt „noch nie".
    // C-COMPAT: In C kein `Option`, der Wert 0 steht für „noch keine Messung".
    pub last_z_measurement_us: u32,
    /// C: `gpsAltOffsetCm`
    pub gps_alt_offset_cm: f32,
    /// C: `gpsAltOffsetSet`
    gps_alt_offset_set: bool,
    /// C: `baroAltOffsetCm`
    pub baro_alt_offset_cm: f32,
    /// C: `baroOffsetSet`
    baro_offset_set: bool,
    /// C: `baroDataAvailable`, `baroTimestampUs`, `baroHoldDurationUs`
    baro_hold: SampleHold,
    /// C: `baroStepGate`
    baro_step_gate: StepGate,
    /// C: `rangefinderAltOffsetCm`
    pub rangefinder_alt_offset_cm: f32,
    /// C: `rangefinderOffsetSet`
    rangefinder_offset_set: bool,
    /// C: `rangefinderDataAvailable`, `rangefinderTimestampUs`, `rangefinderHoldDurationUs`
    rangefinder_hold: SampleHold,
    /// C: `rangefinderStepGate`
    rangefinder_step_gate: StepGate,
    /// C: `groundEffectAglCm`, `groundEffectAglTimeUs`, `groundEffectAglValid`
    ground_effect: GroundEffect,
    /// C: `zCal`
    z_cal: ZCal,
}

impl Default for Vertical {
    /// C: der Teil für die Höhe in `positionEstimatorInit`, siehe [`Vertical::new`].
    fn default() -> Self {
        Self::new()
    }
}

impl Vertical {
    /// C: der Teil für die Höhe in `positionEstimatorInit`
    /// (`src/main/flight/position_estimator.c:509`). Löscht alles, einschließlich der
    /// Haltezeiten und `trustZ`.
    pub fn new() -> Self {
        Self {
            kf: Kalman::new(
                [0.0, 0.0, 0.0],
                [INITIAL_POS_VAR, INITIAL_VEL_VAR, INITIAL_ACCEL_VAR],
                Q_JERK_Z,
            ),
            is_valid_z: false,
            trust_z: 0.0,
            last_z_measurement_us: 0,
            gps_alt_offset_cm: 0.0,
            gps_alt_offset_set: false,
            baro_alt_offset_cm: 0.0,
            baro_offset_set: false,
            baro_hold: SampleHold::default(),
            baro_step_gate: StepGate::default(),
            rangefinder_alt_offset_cm: 0.0,
            rangefinder_offset_set: false,
            rangefinder_hold: SampleHold::default(),
            rangefinder_step_gate: StepGate::default(),
            ground_effect: GroundEffect::default(),
            z_cal: ZCal::new(),
        }
    }

    /// C: `positionEstimatorResetZ` (`src/main/flight/position_estimator.c:1481`).
    /// Lässt die Haltezeiten von Barometer und Abstandssensor und `trustZ` stehen, wie C.
    pub fn reset(&mut self) {
        self.kf = Kalman::new(
            [0.0, 0.0, 0.0],
            [INITIAL_POS_VAR, INITIAL_VEL_VAR, INITIAL_ACCEL_VAR],
            Q_JERK_Z,
        );
        self.is_valid_z = false;
        self.last_z_measurement_us = 0;
        self.gps_alt_offset_cm = 0.0;
        self.gps_alt_offset_set = false;
        // Jeder Nullpunkt wird gelöscht und definiert damit die relative Höhe seiner
        // Quelle neu, darum muss die Sprungsperre mitgehen: eine Referenz im alten
        // Rahmen würde die neue Höhe gegen einen Wert sperren, der nichts mehr bedeutet.
        self.baro_alt_offset_cm = 0.0;
        self.baro_offset_set = false;
        self.baro_step_gate = StepGate::default();
        self.rangefinder_alt_offset_cm = 0.0;
        self.rangefinder_offset_set = false;
        self.rangefinder_step_gate = StepGate::default();
        // Verworfen statt mitgenommen: während Z neu konvergiert, stellt das Barometer
        // die Höhe wieder her und darf nicht an einer alten Herabsetzung festgehalten
        // werden. Ein lebender Abstandssensor erneuert sie im nächsten Schritt anyway.
        self.ground_effect.forget();
        self.z_cal = ZCal::new();
    }

    /// Ein Durchlauf in der Reihenfolge von `positionEstimatorUpdate`: Beschleunigung,
    /// Vorhersage, GPS, Barometer, Abstandssensor, Abgleich, Gültigkeit.
    /// `gps_ready`: Antwort von `GpsHold::ready`, `false` ohne GPS.
    /// C: `positionEstimatorUpdate` (`src/main/flight/position_estimator.c:1303`), nur
    /// die Z-Achse.
    pub fn step(&mut self, inp: &NavInputs, gps_ready: bool, sh: &Shared, cfg: &PositionConfig) {
        let now_us = inp.now_us;
        // C: `HZ_TO_INTERVAL(TASK_POSITION_RATE_HZ)` = `1.0f / 100`.
        let dt = 1.0f32 / POSITION_RATE_HZ as f32;

        // Die Z-Achse läuft immer. Solange entschärft, wird Nullbeschleunigung gemessen,
        // damit die Kovarianz weiterläuft, ohne kleine Gravitationsreste zu integrieren.
        let accel_up = if sh.armed() { inp.accel.z } else { 0.0 };
        self.kf.update_acceleration(accel_up, R_ACCEL_Z);
        self.kf.predict(dt);

        self.feed_gps(inp, gps_ready, cfg);
        self.feed_baro(inp, cfg);
        self.feed_rangefinder(inp, sh, cfg);

        // Wandernden Nullpunkt gegen die Schätzung abgleichen, verankert an den Ankern.
        self.cross_calibrate(dt, sh);

        // Gültigkeit nach der letzten Messung, Vertrauen aus der Positionskovarianz.
        self.is_valid_z = self.last_z_measurement_us > 0
            && (now_us.wrapping_sub(self.last_z_measurement_us) as i32) < MEASUREMENT_TIMEOUT_US;
        self.trust_z = 1.0 / (1.0 + self.kf.position_variance() / 10000.0);
    }

    /// C: `estimate.isValidZ` (`src/main/flight/position_estimator.c:1396`)
    pub fn valid(&self) -> bool {
        self.is_valid_z
    }

    /// C: `estimate.trustZ` (`src/main/flight/position_estimator.c:1403`)
    pub fn trust(&self) -> f32 {
        self.trust_z
    }

    /// C: der Z-Teil von `feedGPSMeasurements`
    /// (`src/main/flight/position_estimator.c:826`). Die Haltezeit hat der Aufrufer
    /// schon ausgewertet (`gps_ready`); ohne GPS oder Fix hat er `false` übergeben.
    fn feed_gps(&mut self, inp: &NavInputs, gps_ready: bool, cfg: &PositionConfig) {
        if !gps_ready || !gps_altitude_allowed(cfg) {
            return;
        }
        let Some(gps) = inp.gps else {
            return;
        };
        let data = gps.data;
        if !self.gps_alt_offset_set {
            self.gps_alt_offset_cm = data.alt_cm as f32;
            self.gps_alt_offset_set = true;
        }
        let gps_vel_z_r_max = 10.0 * R_GPS_VEL_Z_BASE;
        let gps_vel_up_r = gps_accuracy_r(
            data.s_acc,
            GPS_VEL_ACCURACY_DENOM,
            R_GPS_VEL_Z_BASE,
            gps_vel_z_r_max,
        );
        let gps_alt_r_max = 10.0 * R_GPS_ALT_BASE;
        let gps_alt_r = gps_accuracy_r(
            data.v_acc,
            GPS_ALT_ACCURACY_DENOM,
            R_GPS_ALT_BASE,
            gps_alt_r_max,
        );
        let gps_velocity_up = -(data.velocity[2] as f32);
        // Erst wandeln, dann abziehen: C rechnet `int - float` als `(float)int - float`.
        let gps_relative_alt_cm = data.alt_cm as f32 - self.gps_alt_offset_cm;

        // Geschwindigkeit und Position immer aus der GPS-Innovation aktualisieren.
        self.kf
            .update_velocity_to_position(gps_velocity_up, gps_vel_up_r);
        self.kf.update_position(gps_relative_alt_cm, gps_alt_r);

        self.last_z_measurement_us = inp.now_us;
        // Barometer langsam an GPS angleichen, nur bei niedrigem prefer-baro-Wert.
        if cfg.altitude_prefer_baro < 50 {
            let gps_cross_cal_scale =
                constrainf(data.v_acc as f32 / GPS_ALT_ACCURACY_DENOM, 1.0, 10.0);
            self.z_cal.gps_anchor_tau_s = CROSS_CAL_TAU_GPS_S * gps_cross_cal_scale;
            self.z_cal.gps_active = true;
        }
    }

    /// C: `feedBaroMeasurements` (`src/main/flight/position_estimator.c:957`)
    fn feed_baro(&mut self, inp: &NavInputs, cfg: &PositionConfig) {
        let Some(baro) = inp.baro else {
            // C: `baroDataAvailable = false`
            self.baro_hold.lost();
            return;
        };
        let alt_source = cfg.altitude_source;
        if alt_source == ALTITUDE_SOURCE_GPS_ONLY || alt_source == ALTITUDE_SOURCE_RANGEFINDER_ONLY
        {
            return;
        }
        let baro_alt_cm = baro.altitude_cm;
        if !self.baro_hold.ready(inp.now_us, &baro.sample) {
            return;
        }
        if !self.baro_offset_set {
            // Einmal die Grundlinie fangen; solange entschärft, bleibt die relative
            // Höhe live.
            self.baro_alt_offset_cm = baro_alt_cm;
            self.baro_offset_set = true;
        }
        // R nach altitude_prefer_baro skalieren:
        // 100 = normales Vertrauen, 50 = 2x R, 20 = 5x R, 10 und darunter = 10x R.
        let baro_trust = constrainf(cfg.altitude_prefer_baro as f32 * 0.01, 0.1, 1.0);
        let mut baro_r = R_BARO_ALT / baro_trust;
        // Statischer Druck ist im Bodeneffekt keine Höhenmessung. Das refresht den
        // Bodeneffekt-Zwischenspeicher, solange das Barometer messbereit ist.
        let agl_cm = range_altitude(
            inp.range.as_ref(),
            cfg.rangefinder_max_range_cm as f32,
            RANGEFINDER_NEAR_FIELD_MIN_CM,
        );
        baro_r *=
            self.ground_effect
                .baro_r_scale(inp.now_us, agl_cm, rangefinder_feeds_z_altitude(cfg));
        let baro_relative_alt_cm = baro_alt_cm - self.baro_alt_offset_cm;

        let action = self
            .baro_step_gate
            .check(baro_relative_alt_cm, baro.sample.interval_us);
        if action == ZAction::Reject {
            // Keine Messung: sie frischt weder den Gültigkeits-Timeout noch den Abgleich an.
            return;
        }
        if action == ZAction::Full && z_position_innovation_drives_velocity(inp, cfg) {
            self.kf
                .update_position_to_velocity(baro_relative_alt_cm, baro_r);
        } else {
            self.kf.update_position(baro_relative_alt_cm, baro_r);
        }
        self.last_z_measurement_us = inp.now_us;
        self.z_cal.baro_raw_reading = baro_alt_cm;
        self.z_cal.baro_active = true;
    }

    /// C: `feedRangefinderMeasurements` (`src/main/flight/position_estimator.c:1056`)
    fn feed_rangefinder(&mut self, inp: &NavInputs, sh: &Shared, cfg: &PositionConfig) {
        let alt_source = cfg.altitude_source;
        let rangefinder_feeds_z = rangefinder_feeds_z_altitude(cfg);
        let Some(range) = inp.range.as_ref() else {
            // C: `rangefinderDataAvailable = false`
            self.rangefinder_hold.lost();
            return;
        };
        let Some(alt_cm) = range_altitude(
            Some(range),
            cfg.rangefinder_max_range_cm as f32,
            RANGEFINDER_NEAR_FIELD_MIN_CM,
        ) else {
            // C: auch ein Messwert außerhalb des Bereichs gilt als Ausfall.
            self.rangefinder_hold.lost();
            return;
        };
        if !self.rangefinder_hold.ready(inp.now_us, &range.sample) {
            return;
        }
        if !self.rangefinder_offset_set {
            // Der Abstandssensor misst Abstand zum Boden, nicht Höhe über dem Ursprung
            // des Schätzers; der Nullpunkt steht für die Bodenhöhe unter uns.
            //
            // Am Boden ist der Rohwert die Bodenfreiheit des Kopters und der Ursprung
            // derselbe Boden, also ist der Nullpunkt der Messwert selbst und die
            // relative Höhe startet korrekt bei null. „Am Boden" liest sich an der
            // Schätzung ab, nicht am Scharfschalter, weil ein Kopter geschärft am Boden
            // stehen kann: solange die Schätzung noch am Ursprung sagt, stimmen beide
            // Kandidaten innerhalb der Bodenfreiheit ohnehin überein.
            //
            // Ist die Schätzung vom Ursprung weg, taugt keiner der offensichtlichen
            // Werte. Den Rohwert dort zu nehmen, erklärt uns zurück zum Ursprung. An
            // der Schätzung zu verankern, erbt, was die Schätzung wert ist — und bis
            // der Abstandssensor einrastet, ist die einzige Z-Quelle meist das
            // Barometer, das beim Gasgeben durch Propwash ausschlägt.
            //
            // Darum gilt in der Luft: dem Abstandssensor über die Schätzung trauen —
            // Nullpunkt null, die relative Höhe ist direkt die Höhe über Grund.
            let estimate_at_origin = libm::fabsf(self.kf.position()) < Z_ON_GROUND_TOLERANCE_CM;
            if !sh.armed() || !self.is_valid_z || estimate_at_origin {
                self.rangefinder_alt_offset_cm = alt_cm;
            } else if rangefinder_feeds_z && z_frame_may_be_rebased(sh) {
                // Auf den AGL-Rahmen umbauen, statt eine Innovation den Zustand dorthin
                // zu ziehen; die differenzierte sich zu einer Phantomgeschwindigkeit.
                self.rangefinder_alt_offset_cm = 0.0;
                self.rebase_z_frame(alt_cm);
            } else {
                // Umbau abgelehnt: den Rahmen stehen lassen und die Differenz in den
                // Nullpunkt absorbieren — die Ideal-Nullpunkt-Form, die der Abgleich
                // ohnehin benutzt. Die erste Innovation ist null, und Höhehalten ist
                // relativ: ein Nullpunkt-Rahmen hält die physikalisch richtige Höhe.
                self.rangefinder_alt_offset_cm = alt_cm - self.kf.position();
            }
            self.rangefinder_offset_set = true;
        }
        let range_finder_altitude = alt_cm - self.rangefinder_alt_offset_cm;

        // C protokolliert den Wert hier, damit er auch unter einer Quelle sichtbar
        // bleibt, die ihn nicht fusioniert (DEBUG_SET entfällt).
        if !rangefinder_feeds_z {
            return;
        }
        // Der Abstandssensor rauscht wenig; bei bevorzugter Quelle noch weniger R.
        let mut rf_r = R_RANGEFINDER_ALT;
        if alt_source == ALTITUDE_SOURCE_RANGEFINDER_ONLY
            || alt_source == ALTITUDE_SOURCE_RANGEFINDER_PREFER
        {
            rf_r *= 0.25;
        }
        if alt_cm < RANGEFINDER_MIN_ALT_CM {
            // Nahfeld: herabgestuft statt verworfen. Hier ist das Barometer am
            // schlechtesten, ein rauschender Abstandssensor ist noch der beste Anker.
            rf_r *= RANGEFINDER_NEAR_FIELD_R_SCALE;
        }

        // Der Nullpunkt oben setzt die erste Referenz dieser Sperre, darum passiert
        // der erste Messwert immer. Die Sperre deckt das ab, was der Nullpunkt nicht
        // kann: verlorenes und über anderem Gelände wiedergefundenes Echo oder die
        // Rückkehr von außerhalb der Maximalreichweite.
        let action = self
            .rangefinder_step_gate
            .check(range_finder_altitude, range.sample.interval_us);
        if action == ZAction::Reject {
            return;
        }
        if action == ZAction::Full && z_position_innovation_drives_velocity(inp, cfg) {
            self.kf
                .update_position_to_velocity(range_finder_altitude, rf_r);
        } else {
            self.kf.update_position(range_finder_altitude, rf_r);
        }
        self.z_cal.rf_active = true;
        self.last_z_measurement_us = inp.now_us;
    }

    /// C: `rebaseZFrame` (`src/main/flight/position_estimator.c:1035`)
    fn rebase_z_frame(&mut self, new_position_cm: f32) {
        let delta_cm = new_position_cm - self.kf.position();
        self.kf.shift_position(delta_cm);
        // Die relative Höhe der anderen Z-Quellen ist (Rohwert - Nullpunkt); denselben
        // Betrag im Nullpunkt zu senken, trägt die Messung mit dem Rahmen mit und lässt
        // ihre Innovation unverändert. Ohne das würde das Barometer den Zustand
        // zurückziehen, bis der Abgleich nachkäme. Die Sprungsperre hält ihre Referenz
        // in relativen Werten, darum wandert sie mit der Messung.
        self.baro_alt_offset_cm -= delta_cm;
        self.baro_step_gate.last_accepted_cm += delta_cm;
        self.gps_alt_offset_cm -= delta_cm;
    }

    /// C: `crossCalibrateOffsets` (`src/main/flight/position_estimator.c:1278`) mit
    /// `zCal`. Der schnellste aktive Anker bestimmt die Rate: ein Abstandssensor im
    /// Bereich soll das Barometer mit seiner eigenen Rate nullen, auch wenn GPS
    /// gleichzeitig verankert.
    fn cross_calibrate(&mut self, dt: f32, sh: &Shared) {
        let mut tau_s = 0.0f32;
        // Reihe wie in C: Barometer (wandert, ist kein Anker), GPS, Abstandssensor.
        if self.z_cal.gps_active
            && self.z_cal.gps_anchor_tau_s > 0.0
            && (tau_s == 0.0 || self.z_cal.gps_anchor_tau_s < tau_s)
        {
            tau_s = self.z_cal.gps_anchor_tau_s;
        }
        if self.z_cal.rf_active
            && CROSS_CAL_TAU_RANGEFINDER_S > 0.0
            && (tau_s == 0.0 || CROSS_CAL_TAU_RANGEFINDER_S < tau_s)
        {
            tau_s = CROSS_CAL_TAU_RANGEFINDER_S;
        }
        let alpha = if tau_s > 0.0 {
            constrainf(dt / tau_s, 0.0, 1.0)
        } else {
            0.0
        };
        // Nur das Barometer wandert und hat einen Nullpunkt, der korrigiert wird.
        if alpha > 0.0 && sh.armed() && self.z_cal.baro_active {
            let ideal_offset = self.z_cal.baro_raw_reading - self.kf.position();
            self.baro_alt_offset_cm += alpha * (ideal_offset - self.baro_alt_offset_cm);
        }
        self.z_cal.baro_active = false;
        self.z_cal.gps_active = false;
        self.z_cal.rf_active = false;
    }
}
