// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/gps_rescue_multirotor.c
//! Zustand von GPS Rescue und die Bausteine des Ablaufs: Entfernung und Kurs
//! nach Hause, Rückkehrhöhe, Geschwindigkeit, Sinkrate.
//!
//! Ein Durchlauf entspricht den einzelnen `static`-Funktionen des C-Moduls,
//! aufgerufen in der Reihenfolge von `gpsRescueUpdate`. Der Phasenwechsel
//! selbst und die Abbrüche (`performSanityChecks`) gehören nicht hierher
//! (T-1564, T-1562); dafür trägt [`RescueInputs`] schon die Eingaben, die
//! jene Aufgaben lesen (`filtered_altitude_cm`, `gps_fix`, `num_sat`,
//! `crash_recovery`).
//!
//! `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `ENABLE_RESCUE_PLAN`
//! ist 0: Es gilt dieser Regler, nicht der Flugplan. `DEBUG_SET` entfällt.
//! `newGpsData`, `currentSpeedCmS` und `currentVelocityV` aus `rescueSensorData_s`
//! sind nur Anzeige und entfallen; `targetVelocityEF` aus `rescueIntent_s` wird
//! in C bei jedem Schreibzugriff neu gerechnet oder genullt und hier als lokale
//! Größe an den Positionsregler gereicht.

use bf_common::maths::scale_rangef;
use bf_common::vector::Vector2;
use bf_config::gen_pg::{AutopilotConfig, GpsRescueConfig};
use bf_flight::shared::{Shared, YAW};

use crate::ap_altitude::{AltInputs, AltitudeControl, LandingProfile};
use crate::ap_position::PositionControl;
use crate::ap_yaw::YawControl;
use crate::input::{EAST, NORTH, UP};

/// C: `GPS_RESCUE_ACCEPT_RADIUS` (`src/main/flight/gps_rescue_multirotor.c:128`)
const GPS_RESCUE_ACCEPT_RADIUS: f32 = 30.0;
/// C: `MAX_XY_ACCELERATION` (`src/main/flight/gps_rescue_multirotor.c:131`)
const MAX_XY_ACCELERATION: f32 = 500.0;
/// C: `GPS_RESCUE_DESCENT_RATE_MIN` (`src/main/flight/gps_rescue_multirotor.c:132`)
const GPS_RESCUE_DESCENT_RATE_MIN: f32 = 0.6;
/// C: `GPS_RESCUE_DESCENT_RATE_MAX` (`src/main/flight/gps_rescue_multirotor.c:133`)
const GPS_RESCUE_DESCENT_RATE_MAX: f32 = 3.0;
/// C: `GPS_RESCUE_APPROACH_DECEL_CMSS` (`src/main/flight/gps_rescue_multirotor.c:134`)
const GPS_RESCUE_APPROACH_DECEL_CMSS: f32 = 150.0;

/// C: `gpsRescueTaskIntervalSeconds` (`src/main/flight/gps_rescue_multirotor.c:135`),
/// `HZ_TO_INTERVAL(TASK_GPS_RESCUE_RATE_HZ)` mit 100 Hz.
const GPS_RESCUE_TASK_INTERVAL_S: f32 = 1.0 / 100.0;
/// C: `HZ_TO_INTERVAL_US(TASK_GPS_RESCUE_RATE_HZ)` = 10 000 µs, fest.
const GPS_RESCUE_TASK_INTERVAL_US: u32 = 10_000;

/// C: `GPS_RESCUE_ALT_MODE_FIXED` (`src/main/pg/gps_rescue.h:49`)
const ALT_MODE_FIXED: u8 = 1;
/// C: `GPS_RESCUE_ALT_MODE_CURRENT` (`src/main/pg/gps_rescue.h:50`)
const ALT_MODE_CURRENT: u8 = 2;

/// C: `rescuePhase_e` (`src/main/flight/gps_rescue_multirotor.c:58`)
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle = 0,
    Initialize,
    AttainAlt,
    PitchForward,
    Rotate,
    FlyHome,
    Descent,
    Landing,
    EmergDescent,
    DoNothing,
}

/// C: `rescueFailureState_e` (`src/main/flight/gps_rescue_multirotor.c:70`)
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Failure {
    #[default]
    Healthy = 0,
    Flyaway,
    GpsLost,
    LowSats,
    CrashflipDetected,
    Stalled,
    TooClose,
    NoHomePoint,
    NoAltitude,
    NoHeading,
}

/// Eingaben eines Durchlaufs, 100 Hz.
#[derive(Clone, Copy)]
pub struct RescueInputs<'a> {
    pub alt: AltInputs<'a>,
    pub sh: &'a Shared,
    pub cfg: &'a GpsRescueConfig,
    /// `Position::altitude_cm()`. C: `getAltitudeCm()` (geglättet). Die
    /// Funktionen hier lesen sie nicht: Die Reglerhöhe ist in C
    /// `getAltitudeCmControl()` und in Rust die UP-Achse von `alt.est`.
    /// Das geglättete Maß brauchen die Sanity-Checks (T-1562).
    pub filtered_altitude_cm: f32,
    /// C: `gpsIsHealthy()`, `imuIsHeadingValid()`, `STATE(GPS_FIX)`,
    /// `STATE(GPS_FIX_HOME)`, `gpsSol.numSat`
    pub gps_healthy: bool,
    pub heading_valid: bool,
    pub gps_fix: bool,
    pub gps_fix_home: bool,
    pub num_sat: u8,
    /// C: `crashRecoveryModeActive()`
    pub crash_recovery: bool,
    /// C: `gpsConfig()->gps_set_home_point_once`
    pub home_point_once: bool,
}

/// Die Regler, die GPS Rescue bedient.
pub struct Controls<'a> {
    pub alt: &'a mut AltitudeControl,
    pub pos: &'a mut PositionControl,
    pub yaw: &'a mut YawControl,
}

/// C: `rescueSensorData_s` ohne `newGpsData` und `currentSpeedCmS` (nur Anzeige);
/// `currentVelocityV` entfällt mit ihnen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sensor {
    pub gps_healthy: bool,
    pub heading_ok: bool,
    pub xy_available: bool,
    pub heading_deg: f32,
    pub error_angle_deg: f32,
    pub distance_cm: f32,
    /// Ost, Nord
    pub position: [f32; 2],
    pub altitude_cm: f32,
}

/// C: `rescueIntent_s` ohne `targetVelocityEF` (wird bei jedem Zugriff neu
/// gerechnet oder genullt, siehe Modulkopf).
#[derive(Clone, Copy, Debug, Default)]
pub struct Intent {
    pub max_altitude_cm: f32,
    pub return_altitude_cm: f32,
    pub target_altitude_cm: f32,
    pub target_altitude_vel: f32,
    pub descent_distance_cm: f32,
    pub seconds_failing: i8,
    pub landing_altitude_cm: f32,
    pub yaw_attenuator: f32,
    pub target_heading_deg: f32,
    pub xy_start_ramp_gain: f32,
    pub xy_start_ramp: f32,
    pub target_speed: f32,
    pub initial_climb_cm: f32,
}

/// C: `rescueState_s` (`src/main/flight/gps_rescue_multirotor.c:116`)
#[derive(Clone, Copy, Debug)]
pub struct Rescue {
    pub phase: Phase,
    pub failure: Failure,
    pub sensor: Sensor,
    pub intent: Intent,
    /// C: `isAvailable`, `isOK`
    pub available: bool,
    pub ok: bool,
    /// In diesem Durchlauf wurde entschärft; der Aufrufer führt es aus
    pub disarm: bool,
}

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

/// C: `vector2Norm` (`src/main/common/vector.c:83`) auf einem EF-Paar (Ost, Nord).
fn vector2_norm(v: [f32; 2]) -> f32 {
    Vector2 {
        x: v[EAST],
        y: v[NORTH],
    }
    .norm()
}

/// C: `DECIDEGREES_TO_DEGREES` (`src/main/common/maths.h:42`):
/// `(angle) / 10` ist in C eine Ganzzahldivision (`angle` ist `int16_t`),
/// erst das Ergebnis wird zu `float` gewandelt. // C-COMPAT
fn decidegrees_to_degrees(angle: i16) -> f32 {
    f32::from(angle / 10)
}

/// C: `RADIANS_TO_DEGREES` (`src/main/common/maths.h:45`): `x / RAD` mit
/// `RAD = M_PIf / 180.0f`. Als Literal, bitgleich zu `M_PIf / 180.0f`
/// (wie in `bf-io/src/gps/home.rs`). Bewusst Division, nicht `x * 57.2957795`:
/// C rechnet eine Division (`divss`), und die Multiplikation mit dem
/// gerundeten Kehrwert ist durch die doppelte Rundung nicht bitgleich.
#[allow(clippy::excessive_precision)] // Literal wie in C, bitgleich zu `M_PIf / 180.0f`
fn radians_to_degrees(x: f32) -> f32 {
    x / 0.0174532925
}

impl Rescue {
    /// C: `gpsRescueInit` (`src/main/flight/gps_rescue_multirotor.c:138`) auf
    /// frisch genulltem `rescueState` (Boot). Wie in C bleiben alle anderen
    /// Felder unangetastet; ein frischer Wert startet bei 0 beziehungsweise
    /// `Idle`/`Healthy`. `available`, `ok` und `heading_ok` startet C auf `true`.
    pub fn new(cfg: &GpsRescueConfig, ap: &AutopilotConfig) -> Self {
        Self {
            phase: Phase::Idle,
            failure: Failure::Healthy,
            sensor: Sensor {
                heading_ok: true,
                ..Sensor::default()
            },
            intent: Intent {
                initial_climb_cm: f32::from(cfg.initialClimbM) * 100.0,
                descent_distance_cm: f32::from(cfg.descentDistanceM) * 100.0,
                xy_start_ramp_gain: if cfg.groundSpeedCmS > 0 {
                    MAX_XY_ACCELERATION / f32::from(cfg.groundSpeedCmS)
                } else {
                    0.0
                },
                landing_altitude_cm: 100.0 * f32::from(ap.landingAltitudeM),
                ..Intent::default()
            },
            available: true,
            ok: true,
            disarm: false,
        }
    }

    /// C: `sensorUpdate` (`src/main/flight/gps_rescue_multirotor.c:176`).
    /// Die Höhe ist `getAltitudeCmControl()`, in Rust die UP-Achse der
    /// Schätzung (siehe `crate::estimator::Position`). Ist `valid_xy` falsch,
    /// bleibt die letzte Position stehen; Entfernung und Kurs werden trotzdem
    /// neu gerechnet. Der Zielkurs bleibt innerhalb von 30 cm unverändert.
    pub fn update_sensors(&mut self, inp: &RescueInputs) {
        let est = inp.alt.est;
        self.sensor.heading_ok = inp.heading_valid;
        self.sensor.gps_healthy = inp.gps_healthy;
        self.sensor.altitude_cm = est.position[UP];
        self.sensor.xy_available = est.valid_xy;
        if est.valid_xy {
            self.sensor.position = [est.position[EAST], est.position[NORTH]];
        }
        self.sensor.distance_cm = vector2_norm(self.sensor.position);
        self.sensor.heading_deg = decidegrees_to_degrees(inp.sh.attitude[YAW]);
        if self.sensor.distance_cm > GPS_RESCUE_ACCEPT_RADIUS {
            let mut target_heading_deg = radians_to_degrees(libm::atan2f(
                -self.sensor.position[EAST],
                -self.sensor.position[NORTH],
            ));
            if target_heading_deg < 0.0 {
                target_heading_deg += 360.0;
            }
            self.intent.target_heading_deg = target_heading_deg;
        }
        let mut error_angle_deg = self.sensor.heading_deg - self.intent.target_heading_deg;
        error_angle_deg = libm::fmodf(error_angle_deg + 540.0, 360.0) - 180.0;
        self.sensor.error_angle_deg = error_angle_deg;
    }

    /// C: `checkGPSRescueIsAvailable`
    /// (`src/main/flight/gps_rescue_multirotor.c:572`). `isAltitudeAvailable()`
    /// ist `positionEstimatorIsValidZ()`, also `valid_z` der Schätzung.
    pub fn update_available(&mut self, inp: &RescueInputs) {
        self.available = inp.gps_fix_home
            && self.sensor.gps_healthy
            && self.sensor.heading_ok
            && inp.alt.est.valid_z
            && self.sensor.xy_available;
    }

    /// C: `updateMaxAltitude` (`src/main/flight/gps_rescue_multirotor.c:163`).
    /// Nach `disarm` gilt der Kopter als entschärft, auch wenn `sh` noch
    /// scharfschaltet: Der Aufrufer führt das Entschärfen erst nach dem
    /// Durchlauf aus, in C löscht `disarm()` das Flag sofort.
    pub fn update_max_altitude(&mut self, inp: &RescueInputs) {
        // While disarmed, force maxAltitude to zero, unless set_home_point_once
        // is true, when maxAlt is only reset on a power cycle
        let armed = inp.sh.armed() && !self.disarm;
        if !armed && !inp.home_point_once {
            self.intent.max_altitude_cm = 0.0;
            return;
        }
        // Otherwise store maxAltitude for this armed period
        self.intent.max_altitude_cm =
            libm::fmaxf(self.sensor.altitude_cm, self.intent.max_altitude_cm);
        self.intent.target_altitude_cm = self.sensor.altitude_cm;
    }

    /// C: `rescueStop` (`src/main/flight/gps_rescue_multirotor.c:156`)
    pub fn stop(&mut self, pos: &mut PositionControl) {
        self.phase = Phase::Idle;
        pos.set_pitch_forward(false);
    }

    /// C: `initRescueValues` (`src/main/flight/gps_rescue_multirotor.c:539`)
    pub fn init_values(&mut self, inp: &RescueInputs, ctl: &mut Controls) {
        let cfg = inp.cfg;
        if self.sensor.distance_cm < f32::from(cfg.minStartDistM) * 100.0 {
            // 7.5m high for close-range headroom
            self.intent.return_altitude_cm = libm::fmaxf(
                750.0,
                self.sensor.altitude_cm + self.intent.initial_climb_cm,
            );
        } else {
            match cfg.altitudeMode {
                ALT_MODE_FIXED => {
                    self.intent.return_altitude_cm = f32::from(cfg.returnAltitudeM) * 100.0;
                }
                ALT_MODE_CURRENT => {
                    self.intent.return_altitude_cm = libm::fmaxf(
                        self.intent.initial_climb_cm,
                        self.sensor.altitude_cm + self.intent.initial_climb_cm,
                    );
                }
                // GPS_RESCUE_ALT_MODE_MAX und jeder andere Wert
                _ => {
                    self.intent.return_altitude_cm =
                        self.intent.max_altitude_cm + self.intent.initial_climb_cm;
                }
            }
            // Return altitude must be at least 1m above landing altitude
            self.intent.return_altitude_cm = libm::fmaxf(
                self.intent.return_altitude_cm,
                self.intent.landing_altitude_cm + 100.0,
            );
        }
        // Initial target altitude is current filtered altitude
        self.intent.target_altitude_cm = self.sensor.altitude_cm;
        ctl.yaw
            .set_target(decidegrees_to_degrees(inp.sh.attitude[YAW]));
        self.intent.target_altitude_vel = 0.0;
        // For a smooth start to the yaw
        self.intent.yaw_attenuator = 0.0;
        // For a smooth start to gaining velocity
        self.intent.xy_start_ramp = 0.0;
        self.clear_velocity(ctl.pos);
        // Initialise altitude in autopilot multirotor
        ctl.alt.reset();
    }

    /// C: `descendIfNeeded` (`src/main/flight/gps_rescue_multirotor.c:283`)
    pub fn descend_if_needed(&mut self) -> bool {
        if self.sensor.distance_cm < self.intent.descent_distance_cm {
            self.phase = Phase::Descent;
            self.intent.seconds_failing = 0;
            return true;
        }
        false
    }

    /// C: `updateYawStartupAttenuator`
    /// (`src/main/flight/gps_rescue_multirotor.c:214`)
    pub fn ramp_yaw(&mut self) {
        self.intent.yaw_attenuator =
            libm::fminf(self.intent.yaw_attenuator + GPS_RESCUE_TASK_INTERVAL_S, 1.0);
    }

    /// C: `updateVelocityStartupAttenuator`
    /// (`src/main/flight/gps_rescue_multirotor.c:221`)
    pub fn ramp_speed(&mut self) {
        self.intent.xy_start_ramp = libm::fminf(
            self.intent.xy_start_ramp + GPS_RESCUE_TASK_INTERVAL_S * self.intent.xy_start_ramp_gain,
            1.0,
        );
    }

    /// C: `controlYaw` (`src/main/flight/gps_rescue_multirotor.c:228`)
    pub fn control_yaw(&self, yaw: &mut YawControl) {
        let target_heading_deg =
            self.sensor.heading_deg - self.sensor.error_angle_deg * self.intent.yaw_attenuator;
        yaw.set_target(target_heading_deg);
    }

    /// C: `controlVelocity` (`src/main/flight/gps_rescue_multirotor.c:236`).
    /// Rechnet mit `-scale` je Achse; unter 1 cm Entfernung 0 (in C, um eine
    /// Division durch 0 zu vermeiden).
    pub fn control_velocity(&self, pos: &mut PositionControl) {
        let target_velocity = if self.sensor.distance_cm > 1.0 {
            let scale = self.intent.target_speed / self.sensor.distance_cm;
            let neg_scale = -scale;
            [
                self.sensor.position[EAST] * neg_scale,
                self.sensor.position[NORTH] * neg_scale,
            ]
        } else {
            [0.0, 0.0]
        };
        pos.set_target_velocity(target_velocity, false);
    }

    /// C: `clearTargetVelocity` (`src/main/flight/gps_rescue_multirotor.c:248`)
    pub fn clear_velocity(&mut self, pos: &mut PositionControl) {
        self.intent.target_speed = 0.0;
        pos.set_target_velocity([0.0, 0.0], false);
    }

    /// C: `updateTargetSpeed` (`src/main/flight/gps_rescue_multirotor.c:527`)
    pub fn update_speed(&mut self, cfg: &GpsRescueConfig) {
        let distance_cm = self.sensor.distance_cm;
        let decel_cm_ss = GPS_RESCUE_APPROACH_DECEL_CMSS;
        let knee_cm = decel_cm_ss;
        let approach_speed_cm_s = if distance_cm <= knee_cm {
            distance_cm
        } else {
            libm::sqrtf(2.0 * decel_cm_ss * distance_cm - decel_cm_ss * knee_cm)
        };
        self.intent.target_speed = libm::fminf(f32::from(cfg.groundSpeedCmS), approach_speed_cm_s)
            * self.intent.xy_start_ramp;
    }

    /// C: `updateAltitudeControl` mit `controlAltitude`
    /// (`src/main/flight/gps_rescue_multirotor.c:499` und `:255`)
    pub fn control_altitude(&mut self, inp: &RescueInputs, alt: &mut AltitudeControl) {
        self.intent.target_altitude_cm +=
            self.intent.target_altitude_vel * GPS_RESCUE_TASK_INTERVAL_S;
        let vz_lim = 3.0
            * libm::fmaxf(
                f32::from(inp.cfg.ascendRate),
                f32::from(inp.cfg.descendRate),
            );
        alt.control(
            &inp.alt,
            self.intent.target_altitude_cm,
            GPS_RESCUE_TASK_INTERVAL_US,
            self.intent.target_altitude_vel,
            vz_lim,
        );
    }

    /// C: `descend` mit `setDescentRateCmS`
    /// (`src/main/flight/gps_rescue_multirotor.c:506` und `:488`)
    pub fn descend(&mut self, cfg: &GpsRescueConfig) {
        self.intent.target_altitude_vel =
            -set_descent_rate_cm_s(self.intent.target_altitude_cm, cfg);
    }

    /// C: `land` (`src/main/flight/gps_rescue_multirotor.c:512`)
    pub fn land(&mut self, inp: &RescueInputs, alt: &mut AltitudeControl) {
        let descend_rate_cm_s = f32::from(inp.cfg.descendRate);
        let profile = LandingProfile {
            touchdown_cm_s: GPS_RESCUE_DESCENT_RATE_MIN * descend_rate_cm_s,
            max_cm_s: GPS_RESCUE_DESCENT_RATE_MAX * descend_rate_cm_s,
        };
        alt.land(
            &inp.alt,
            &profile,
            self.intent.target_altitude_cm,
            GPS_RESCUE_TASK_INTERVAL_US,
        );
        self.intent.target_altitude_cm = alt.landing_target_cm();
    }
}

/// C: `setDescentRateCmS` (`src/main/flight/gps_rescue_multirotor.c:488`),
/// dieselbe Methode wie der Flugplan-Modus.
fn set_descent_rate_cm_s(altitude_cm: f32, cfg: &GpsRescueConfig) -> f32 {
    let descend_rate_cm_s = f32::from(cfg.descendRate);
    scale_rangef(
        constrainf(altitude_cm, 1000.0, 5000.0),
        1000.0,
        5000.0,
        GPS_RESCUE_DESCENT_RATE_MIN * descend_rate_cm_s,
        GPS_RESCUE_DESCENT_RATE_MAX * descend_rate_cm_s,
    )
}
