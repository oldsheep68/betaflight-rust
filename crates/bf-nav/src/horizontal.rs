// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/position_estimator.c
//! Waagrechte Positionsschätzung: Ost und Nord aus GPS und optischem Fluss,
//! mit dem GPS-Ursprung als Nullpunkt.
//!
//! Ein Durchlauf entspricht dem XY-Anteil von `positionEstimatorUpdate`: Bedarf
//! prüfen (`positionEstimatorWantXYFusion`), Beschleunigung und Vorhersage oder
//! Verwerfen, dann die Messungen in der Reihenfolge GPS, optischer Fluss und
//! zuletzt Gültigkeit und Vertrauen. Die Höhe gehört nicht hierher (T-1544).
//!
//! `USE_GPS`, `USE_RANGEFINDER`, `USE_OPTICALFLOW` und `USE_POSITION_HOLD` sind auf
//! allen Boards an, `USE_WING` und `USE_FLIGHT_PLAN` aus; die `#ifdef`-Zweige dafür
//! entfallen.

use bf_common::maths::{cos_approx, sin_approx};
use bf_config::gen_pg::{PosHoldConfig, PositionConfig};
use bf_flight::shared::{mode, Shared, PITCH, ROLL, YAW};
use bf_io::gps::home::{distance_2d, Location};

use crate::gates::{gps_accuracy_r, optical_flow_r, range_altitude, FlowHold};
use crate::input::{GpsInput, NavInputs, POSITION_RATE_HZ};
use crate::kalman::Kalman;

/// C: `Q_JERK_XY` (`src/main/flight/position_estimator.c:102`)
const Q_JERK_XY: f32 = 1500.0;
/// C: `R_ACCEL_XY` (`src/main/flight/position_estimator.c:103`)
const R_ACCEL_XY: f32 = 1500.0;
/// C: `R_GPS_VEL_BASE` (`src/main/flight/position_estimator.c:104`)
const R_GPS_VEL_BASE: f32 = 200.0;
/// C: `R_GPS_POS_BASE` (`src/main/flight/position_estimator.c:105`)
const R_GPS_POS_BASE: f32 = 160.0;
/// C: `GPS_VEL_ACCURACY_DENOM` (`src/main/flight/position_estimator.c:115`)
const GPS_VEL_ACCURACY_DENOM: f32 = 300.0;
/// C: `GPS_POS_XY_ACCURACY_DENOM` (`src/main/flight/position_estimator.c:116`)
const GPS_POS_XY_ACCURACY_DENOM: f32 = 1000.0;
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

/// C: `POSHOLD_SOURCE_GPS_ONLY` (`src/main/pg/pos_hold_multirotor.h:32`)
const POSHOLD_SOURCE_GPS_ONLY: u8 = 1;
/// C: `POSHOLD_SOURCE_OPTICALFLOW_ONLY` (`src/main/pg/pos_hold_multirotor.h:33`)
const POSHOLD_SOURCE_OPTICALFLOW_ONLY: u8 = 2;

/// C: `DECIDEGREES_TO_RADIANS` (`src/main/common/maths.h:43`)
#[allow(clippy::excessive_precision)] // Literal wie in C
fn decidegrees_to_radians(angle: i16) -> f32 {
    angle as f32 / 10.0 * 0.0174532925
}

/// C: `gpsSol.llh` aus einer GPS-Lösung.
fn gps_location(gps: &GpsInput) -> Location {
    Location {
        lat: gps.data.lat,
        lon: gps.data.lon,
        alt_cm: gps.data.alt_cm,
    }
}

/// C: `positionEstimatorWantXYFusion` (`src/main/flight/position_estimator.c:269`).
/// `inp.gps` ist genau dann `Some`, wenn C `sensors(SENSOR_GPS) && STATE(GPS_FIX)`
/// sieht; `inp.flow` und `inp.range` sind `Some` genau bei gesundem Sensor.
fn want_xy_fusion(inp: &NavInputs, sh: &Shared, hold: &PosHoldConfig) -> bool {
    if !sh.armed() {
        return false;
    }
    if sh.in_mode(mode::POS_HOLD | mode::GPS_RESCUE) {
        return true;
    }
    if inp.gps.is_some() && hold.positionSource != POSHOLD_SOURCE_OPTICALFLOW_ONLY {
        return true;
    }
    if inp.flow.is_some() && inp.range.is_some() && hold.positionSource != POSHOLD_SOURCE_GPS_ONLY {
        return true;
    }
    false
}

/// Waagrechte Schätzung für Ost und Nord mit dem GPS-Ursprung als Nullpunkt.
/// C: die `static`-Variablen für die XY-Achsen in
/// `src/main/flight/position_estimator.c`.
#[derive(Clone, Debug)]
pub struct Horizontal {
    /// C: `kfEast`
    pub east: Kalman,
    /// C: `kfNorth`
    pub north: Kalman,
    /// C: `xyEnabled`
    pub xy_enabled: bool,
    /// C: `estimate.isValidXY`
    is_valid_xy: bool,
    /// C: `estimate.trustXY`. `positionEstimatorResetXY` und
    /// `positionEstimatorEnableXY` lassen ihn stehen, darum ein eigenes Feld statt
    /// einer Ableitung aus dem Filter.
    trust_xy: f32,
    /// C: `lastXYMeasurementUs`. 0 heißt „noch nie".
    // C-COMPAT: In C kein `Option`, der Wert 0 steht für „noch keine Messung".
    pub last_xy_measurement_us: u32,
    /// C: `armLocationGps`
    pub arm_location_gps: Location,
    /// C: `gpsArmLocationSet`
    pub gps_arm_location_set: bool,
    /// C: `opticalFlowDataAvailable`, `opticalFlowTimestampUs`,
    /// `opticalFlowHoldDurationUs`
    flow_hold: FlowHold,
}

impl Default for Horizontal {
    /// C: der Teil für Ost und Nord in `positionEstimatorInit`, siehe [`Horizontal::new`].
    fn default() -> Self {
        Self::new()
    }
}

impl Horizontal {
    /// C: der Teil für Ost und Nord in `positionEstimatorInit`
    /// (`src/main/flight/position_estimator.c:509`). Löscht alles, einschließlich der
    /// Haltezeit des optischen Flusses und `trustXY`.
    pub fn new() -> Self {
        Self {
            east: Kalman::new(
                [0.0, 0.0, 0.0],
                [INITIAL_POS_VAR, INITIAL_VEL_VAR, INITIAL_ACCEL_VAR],
                Q_JERK_XY,
            ),
            north: Kalman::new(
                [0.0, 0.0, 0.0],
                [INITIAL_POS_VAR, INITIAL_VEL_VAR, INITIAL_ACCEL_VAR],
                Q_JERK_XY,
            ),
            xy_enabled: false,
            is_valid_xy: false,
            trust_xy: 0.0,
            last_xy_measurement_us: 0,
            arm_location_gps: Location::default(),
            gps_arm_location_set: false,
            flow_hold: FlowHold::default(),
        }
    }

    /// C: `positionEstimatorEnableXY` (`src/main/flight/position_estimator.c:594`).
    /// `gps` ist `Some`, wenn C `sensors(SENSOR_GPS) && STATE(GPS_FIX)` sieht.
    pub fn enable(&mut self, on: bool, gps: Option<&GpsInput>) {
        if on && !self.xy_enabled {
            self.reset_filter_state();
            self.last_xy_measurement_us = 0;
            // Clear before recapture: a stale origin from a prior XY session must
            // not survive into a new one, otherwise the late-capture path (see
            // positionEstimatorUpdate) will skip and we'd target waypoints
            // against the previous flight's baseline.
            self.gps_arm_location_set = false;
            if let Some(g) = gps {
                self.arm_location_gps = gps_location(g);
                self.gps_arm_location_set = true;
            }
        }
        self.xy_enabled = on;
    }

    /// C: `positionEstimatorResetXY` (`src/main/flight/position_estimator.c:1516`).
    /// Setzt im Gegensatz zum Verwerfen nach [`Horizontal::step`] auch den Ursprung
    /// neu. `gps` ist `Some`, wenn C `sensors(SENSOR_GPS) && STATE(GPS_FIX)` sieht.
    pub fn reset(&mut self, gps: Option<&GpsInput>) {
        self.reset_filter_state();
        self.last_xy_measurement_us = 0;
        self.gps_arm_location_set = false;
        if let Some(g) = gps {
            self.arm_location_gps = gps_location(g);
            self.gps_arm_location_set = true;
        }
    }

    /// Verwirft den Filterzustand, ohne den GPS-Ursprung anzufassen. Der Ursprung
    /// ist das, gegen das GPS Rescue und Wegpunkt-Navigation Heimat messen, und hat
    /// eine eigene Bedeutung, die der Verlust des Bodenkontakts nicht umdefinieren
    /// darf — siehe [`Horizontal::reset`] für das volle Zurücksetzen, das ihn
    /// verschiebt.
    /// C: `resetXYFilterState` (`src/main/flight/position_estimator.c:573`)
    fn reset_filter_state(&mut self) {
        self.east = Kalman::new(
            [0.0, 0.0, 0.0],
            [INITIAL_POS_VAR, INITIAL_VEL_VAR, INITIAL_ACCEL_VAR],
            Q_JERK_XY,
        );
        self.north = Kalman::new(
            [0.0, 0.0, 0.0],
            [INITIAL_POS_VAR, INITIAL_VEL_VAR, INITIAL_ACCEL_VAR],
            Q_JERK_XY,
        );
        self.is_valid_xy = false;
    }

    /// C: `xyMeasurementsStale` (`src/main/flight/position_estimator.c:588`)
    fn xy_measurements_stale(&self, now_us: u32) -> bool {
        self.last_xy_measurement_us == 0
            || (now_us.wrapping_sub(self.last_xy_measurement_us) as i32) >= MEASUREMENT_TIMEOUT_US
    }

    /// Ein Durchlauf in der Reihenfolge von `positionEstimatorUpdate`: Bedarf prüfen
    /// (`positionEstimatorWantXYFusion`), Beschleunigung und Vorhersage oder
    /// Verwerfen, GPS, optischer Fluss, Gültigkeit und Vertrauen. Nur die XY-Achsen.
    /// `gps_ready`: Antwort von `GpsHold::ready`; ohne GPS oder Fix ruft der Aufrufer
    /// zusätzlich `GpsHold::lost` (C setzt `gpsDataAvailable = false`) und übergibt
    /// `false`.
    /// C: `positionEstimatorUpdate` (`src/main/flight/position_estimator.c:1303`)
    pub fn step(
        &mut self,
        inp: &NavInputs,
        gps_ready: bool,
        sh: &Shared,
        pos: &PositionConfig,
        hold: &PosHoldConfig,
    ) {
        let now_us = inp.now_us;
        // C: `HZ_TO_INTERVAL(TASK_POSITION_RATE_HZ)` = `1.0f / 100`.
        let dt = 1.0f32 / POSITION_RATE_HZ as f32;

        let want_xy = want_xy_fusion(inp, sh, hold);
        if want_xy != self.xy_enabled {
            self.enable(want_xy, inp.gps.as_ref());
        }

        // XY-Achsen: nur wenn ein Verbraucher aktiv ist
        if self.xy_enabled && sh.armed() {
            if self.xy_measurements_stale(now_us) {
                // Nichts hat den waagrechten Zustand länger als die Zeitüberschreitung
                // verankert, das macht ihn wertlos statt nur alt: Ohne Messung von
                // Position oder Geschwindigkeit sind beide ein offenes doppeltes
                // Integral des Beschleunigungsmesserfehlers. Darum bleibt er
                // verworfen, statt fortgeschrieben zu werden.
                //
                // Ihn bei der Wiedererlangung abzugleichen reicht nicht, weil der
                // optische Fluss allein Geschwindigkeit misst und die
                // Geschwindigkeitsverstärkung Pvv / (Pvv + R) ist. Pvv wächst nur bis
                // zur Größenordnung des Fluss-R, darum bewegt das erste Sample die
                // Geschwindigkeit etwa halbwegs und lässt den Rest dem Regler zum
                // Ausfliegen. Über einen 22-s-Flussausfall protokolliert waren das
                // mehrere m/s Phantomgeschwindigkeit, und weil der D-Anteil des
                // Positionsreglers direkt auf der Geschwindigkeitsschätzung arbeitet,
                // befahl das erste Sample nach Rückkehr des Abstandssensors in
                // Reichweite eine Bremsung mit maximaler Neigung gegen eine Bewegung,
                // die nicht stattfand.
                //
                // Verworfen hier statt in `positionEstimatorResetXY`, damit der
                // GPS-Ursprung überlebt: Heimat darf sich nicht bewegen, weil wir den
                // Boden aus den Augen verloren haben.
                self.reset_filter_state();
            } else {
                self.east.update_acceleration(inp.accel.x, R_ACCEL_XY);
                self.north.update_acceleration(inp.accel.y, R_ACCEL_XY);
                self.east.predict(dt);
                self.north.predict(dt);
            }
        }

        self.feed_gps(inp, gps_ready, hold);
        self.feed_flow(inp, sh, pos, hold);

        // Gültigkeit nach der letzten Messung
        self.is_valid_xy = self.xy_enabled
            && self.last_xy_measurement_us > 0
            && (now_us.wrapping_sub(self.last_xy_measurement_us) as i32) < MEASUREMENT_TIMEOUT_US;

        // Vertrauen aus der Positionskovarianz (niedrigere Varianz = höheres Vertrauen)
        let xy_var = (self.east.position_variance() + self.north.position_variance()) * 0.5;
        self.trust_xy = 1.0 / (1.0 + xy_var / 10000.0);
    }

    /// C: `estimate.isValidXY` (`src/main/flight/position_estimator.c:1392`)
    pub fn valid(&self) -> bool {
        self.is_valid_xy
    }

    /// C: `estimate.trustXY` (`src/main/flight/position_estimator.c:1402`)
    pub fn trust(&self) -> f32 {
        self.trust_xy
    }

    /// Ort des Nullpunkts. C: `positionEstimatorGetGpsOrigin`
    /// (`src/main/flight/position_estimator.c:1529`)
    pub fn origin(&self) -> Option<Location> {
        self.gps_arm_location_set.then_some(self.arm_location_gps)
    }

    /// C: der XY-Teil von `feedGPSMeasurements`
    /// (`src/main/flight/position_estimator.c:775`). Die Haltezeit hat der Aufrufer
    /// schon ausgewertet (`gps_ready`); ohne GPS oder Fix hat er `false` übergeben
    /// und `GpsHold::lost` gerufen, wie C `gpsDataAvailable = false` setzt.
    fn feed_gps(&mut self, inp: &NavInputs, gps_ready: bool, hold: &PosHoldConfig) {
        let Some(gps) = inp.gps.as_ref() else {
            return;
        };
        if !gps_ready {
            return;
        }
        let gps_xy_allowed = hold.positionSource != POSHOLD_SOURCE_OPTICALFLOW_ONLY;

        // Späte Erfassung: der Fix kam nach dem Scharfschalten.
        if self.xy_enabled && !self.gps_arm_location_set && gps_xy_allowed {
            self.arm_location_gps = gps_location(gps);
            self.gps_arm_location_set = true;
        }

        if self.xy_enabled && gps_xy_allowed && self.gps_arm_location_set {
            let dist = distance_2d(gps.cos_lat, &self.arm_location_gps, &gps_location(gps));

            let r_gps_pos_max = 10.0 * R_GPS_POS_BASE;
            let r_gps_pos = gps_accuracy_r(
                gps.data.h_acc,
                GPS_POS_XY_ACCURACY_DENOM,
                R_GPS_POS_BASE,
                r_gps_pos_max,
            );

            // GPS-Geschwindigkeit (NED aus UBX) -> ENU
            let r_gps_vel_max = 10.0 * R_GPS_VEL_BASE;
            let r_gps_vel = gps_accuracy_r(
                gps.data.s_acc,
                GPS_VEL_ACCURACY_DENOM,
                R_GPS_VEL_BASE,
                r_gps_vel_max,
            );

            self.east
                .update_velocity_to_position(gps.data.velocity[1] as f32, r_gps_vel);
            self.north
                .update_velocity_to_position(gps.data.velocity[0] as f32, r_gps_vel);

            self.east.update_position(dist.x, r_gps_pos);
            self.north.update_position(dist.y, r_gps_pos);

            self.last_xy_measurement_us = inp.now_us;
        }
    }

    /// C: `feedOpticalFlowMeasurements`
    /// (`src/main/flight/position_estimator.c:1165`)
    fn feed_flow(
        &mut self,
        inp: &NavInputs,
        sh: &Shared,
        pos: &PositionConfig,
        hold: &PosHoldConfig,
    ) {
        // Ohne aktive Schätzung kehrt C schon hier zurück.
        if !self.xy_enabled {
            return;
        }
        let Some(flow) = inp.flow.as_ref() else {
            // C: `opticalFlowDataAvailable = false`
            self.flow_hold.lost();
            return;
        };
        if hold.positionSource == POSHOLD_SOURCE_GPS_ONLY {
            return;
        }
        // Höchstabstand: das Kleinere aus `rangefinder_max_range_cm` und
        // `opticalflowMaxRange`.
        let max_range_cm =
            if (pos.rangefinder_max_range_cm as f32) < hold.opticalflowMaxRange as f32 {
                pos.rangefinder_max_range_cm as f32
            } else {
                hold.opticalflowMaxRange as f32
            };
        // Nominelles Minimum, nicht die Nahfeld-Untergrenze des Z-Pfads: der Fluss
        // wird mit dieser Höhe skaliert, ein Nahfeld-Höhenfehler landete direkt in
        // der waagrechten Geschwindigkeit.
        let Some(altitude_cm) =
            range_altitude(inp.range.as_ref(), max_range_cm, RANGEFINDER_MIN_ALT_CM)
        else {
            return;
        };
        // Erst die Güte prüfen, dann die Haltezeit, dann die Achsen: bei gesperrter
        // Quelle, zu kleiner Güte oder ohne Abstand bleibt die Haltezeit unverändert.
        let Some(flow_r) = optical_flow_r(flow.quality, hold.opticalflowQualityMin) else {
            return; // Güte zu klein
        };
        // Nach ReadyForFusion gerufen, damit ihre Buchführung weiterläuft: dieses
        // Sample wird verworfen, nicht zurückgestellt.
        if !self.flow_hold.ready(inp.now_us, flow) {
            return;
        }
        // Beide Körperachsen werden gebraucht, auch für eine Erdachse, weil das Paar
        // über den Kurs nach ENU gedreht wird. Eine Achse, die die Drehkompensation
        // nicht auflösen konnte, kostet das ganze Sample; auf der Beschleunigung
        // weiterzufahren für ein Intervall ist besser, als eine Rate zu fusionieren,
        // die nichts misst.
        if !flow.valid[0] || !flow.valid[1] {
            return;
        }

        // Flussraten (rad/s) in Geschwindigkeit (cm/s) im Körperrahmen, skaliert mit
        // der Höhe des Abstandssensors. Die X-Achse des Sensors misst Bewegung nach
        // rechts, die Y-Achse nach vorn.
        let flow_right = flow.rates[0] * altitude_cm;
        let flow_forward = flow.rates[1] * altitude_cm;

        // In die waagrechte Ebene projizieren, indem der neigungsbedingte Anteil
        // entfernt wird.
        let cos_pitch = cos_approx(decidegrees_to_radians(sh.attitude[PITCH]));
        let cos_roll = cos_approx(decidegrees_to_radians(sh.attitude[ROLL]));
        let vel_right = flow_right * cos_roll;
        let vel_forward = flow_forward * cos_pitch;

        // Vom Kursrahmen des Körpers in das ENU-Erdsystem drehen.
        let yaw_rad = decidegrees_to_radians(sh.attitude[YAW]);
        let cos_yaw = cos_approx(yaw_rad);
        let sin_yaw = sin_approx(yaw_rad);
        let vel_east = vel_forward * sin_yaw - vel_right * cos_yaw;
        let vel_north = vel_forward * cos_yaw + vel_right * sin_yaw;

        // Der optische Fluss misst die Geschwindigkeit, die das Gerät bei der
        // Aufnahme des Bildes hatte, also `gyroDelayUs` früher. Würde man ihn als
        // heutige Geschwindigkeit fusionieren, zöge man die Schätzung bei jeder
        // Beschleunigung um die Geschwindigungsänderung über dieses Fenster zurück.
        //
        // Vorgeholt mit der eigenen Beschleunigung des Filters: über so ein kurzes
        // Fenster ist sie nahe genug konstant, dass a*dt für das Integral steht, und
        // der Zustand ist glatter als die rohe IMU-Beschleunigung. Das ist eine
        // Korrektur der Messung, kein Vorgriff auf die Ausgabe — die Innovation
        // vergleicht jetzt Gleiches mit Gleichem, und die Kalman-Verstärkung
        // entscheidet weiter, wie viel sie glaubt. Ein Treiber, der gyroDelayUs
        // nicht setzt, bekommt null und damit die unkompensierte Messung.
        //
        // Sicher gegen Rückkopplung: `update_velocity_to_position` hat keine
        // Verstärkung auf den Beschleunigungszustand, der allein von der IMU
        // getrieben wird; der hier benutzte Term kann sich durch das Update, das er
        // speist, nicht verstärken.
        let flow_delay_s = flow.gyro_delay_us as f32 * 1e-6f32;
        let vel_east_now = vel_east + self.east.acceleration() * flow_delay_s;
        let vel_north_now = vel_north + self.north.acceleration() * flow_delay_s;

        self.east.update_velocity_to_position(vel_east_now, flow_r);
        self.north
            .update_velocity_to_position(vel_north_now, flow_r);

        self.last_xy_measurement_us = inp.now_us;
    }
}
