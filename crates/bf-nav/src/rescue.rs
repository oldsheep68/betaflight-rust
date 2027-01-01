// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/gps_rescue_multirotor.c
//! Der Ablauf von GPS Rescue: `gpsRescueUpdate` mit allen zehn Phasen —
//! steigen, drehen, heimfliegen, absteigen, landen, entschärfen.
//!
//! Ein Durchlauf entspricht genau einem Aufruf von `gpsRescueUpdate` mit
//! 100 Hz: Betriebsart ein/aus (`rescueStart`/`rescueStop`), dann
//! `sensorUpdate`, `checkGPSRescueIsAvailable`, `performSanityChecks` und
//! zuletzt der Phasen-Switch. Die Bausteine der einzelnen Phasen stehen in
//! [`crate::rescue_state`], die Überwachung in [`crate::rescue_checks`]; hier
//! steht nur die Reihenfolge, in der C sie aufruft.
//!
//! `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus,
//! `ENABLE_RESCUE_PLAN` ist 0: Es gilt dieser Regler, nicht der Flugplan.
//! `DEBUG_SET` entfällt. Die `static`-Variablen von `gpsRescueUpdate`
//! (`returnAltitudeLow`) und `performSanityChecks` behält [`GpsRescue`] als
//! Felder; der Aufrufer besitzt den Wert über den Durchlauf hinaus.
//! `setArmingDisabled(ARMING_DISABLED_ARM_SWITCH)` und `disarm()` aus
//! `rescueDisarmNow` führt der Aufrufer aus, wenn [`GpsRescue::update`]
//! `true` liefert; hier wird nur `state.disarm` gesetzt.

use bf_config::gen_pg::{AutopilotConfig, GpsRescueConfig};
use bf_flight::shared::mode;

use crate::ap_altitude::below_landing_altitude;
use crate::rescue_checks::Checks;
use crate::rescue_state::{Controls, Failure, Phase, Rescue, RescueInputs};

/// C: `GPS_RESCUE_ACCEPT_RADIUS` (`src/main/flight/gps_rescue_multirotor.c:128`)
const GPS_RESCUE_ACCEPT_RADIUS: f32 = 30.0;
/// C: `GPS_RESCUE_ALLOWED_YAW_RANGE` (`src/main/flight/gps_rescue_multirotor.c:129`)
const GPS_RESCUE_ALLOWED_YAW_RANGE: f32 = 30.0;
/// C: `FAILSAFE_PROCEDURE_GPS_RESCUE` (`src/main/flight/failsafe.h:72`)
const FAILSAFE_PROCEDURE_GPS_RESCUE: u8 = 2;

/// Zustand des GPS-Rescue-Ablaufs.
/// C: `rescueState` plus die funktionslokalen `static`-Variablen von
/// `gpsRescueUpdate` (`returnAltitudeLow`) und `performSanityChecks`.
#[derive(Clone, Copy, Debug)]
pub struct GpsRescue {
    /// C: `rescueState` (`src/main/flight/gps_rescue_multirotor.c:116`)
    pub state: Rescue,
    /// C: die `static`-Variablen von `performSanityChecks`
    /// (`src/main/flight/gps_rescue_multirotor.c:293`)
    pub checks: Checks,
    /// C: `static bool returnAltitudeLow = true` in `gpsRescueUpdate`
    /// (`src/main/flight/gps_rescue_multirotor.c:589`). Beginnt mit `true`
    /// und behält seinen Wert über die Durchläufe hinaus.
    return_altitude_low: bool,
}

impl GpsRescue {
    /// C: `gpsRescueInit` (`src/main/flight/gps_rescue_multirotor.c:138`) auf
    /// frisch genulltem `rescueState` und im Boot-Zustand der
    /// `static`-Variablen (alle 0, `oneSecondPassed` und `returnAltitudeLow`
    /// wahr).
    pub fn new(cfg: &GpsRescueConfig, ap: &AutopilotConfig) -> Self {
        Self {
            state: Rescue::new(cfg, ap),
            checks: Checks::new(),
            return_altitude_low: true,
        }
    }

    /// C: `gpsRescueUpdate` (`src/main/flight/gps_rescue_multirotor.c:580`),
    /// TASK_GPS_RESCUE mit 100 Hz. `true`: jetzt entschärfen (Grund
    /// Failsafe); der Aufrufer setzt dann auch `ARMING_DISABLED_ARM_SWITCH`.
    ///
    /// Wie in C wirkt ein Phasenwechsel erst im nächsten Durchlauf — außer
    /// `land()` beim Übergang vom Abstieg zur Landung, das C sofort aufruft.
    pub fn update(&mut self, inp: &RescueInputs, ctl: &mut Controls) -> bool {
        self.state.disarm = false;

        if !inp.sh.in_mode(mode::GPS_RESCUE) {
            // C: rescueStop (`src/main/flight/gps_rescue_multirotor.c:156`)
            self.state.stop(ctl.pos);
        } else if self.state.phase == Phase::Idle {
            // C: rescueStart (`src/main/flight/gps_rescue_multirotor.c:151`)
            self.state.phase = Phase::Initialize;
        }

        self.state.update_sensors(inp);
        self.state.update_available(inp);
        self.checks.run(&mut self.state, inp, ctl.pos);

        match self.state.phase {
            Phase::Idle => self.state.update_max_altitude(inp),
            Phase::Initialize => {
                if !inp.gps_fix_home {
                    self.state.failure = Failure::NoHomePoint;
                    // C-COMPAT: Ohne Startpunkt rechnet C in `Initialize` das
                    // Gas nicht neu; `updateAltitudeControl` steht dort im
                    // else-Zweig (`src/main/flight/gps_rescue_multirotor.c:603`).
                } else {
                    if self.state.sensor.distance_cm < GPS_RESCUE_ACCEPT_RADIUS
                        && below_landing_altitude(inp.alt.est, inp.alt.cfg)
                    {
                        self.state.phase = Phase::DoNothing;
                    } else {
                        self.state.init_values(inp, ctl);
                        self.return_altitude_low =
                            self.state.sensor.altitude_cm < self.state.intent.return_altitude_cm;
                        self.state.phase = Phase::AttainAlt;
                    }
                    // Wie in C auch im Zweig `DoNothing`, mit den alten
                    // Zielwerten (`src/main/flight/gps_rescue_multirotor.c:612`).
                    self.state.control_altitude(inp, ctl.alt);
                }
            }
            Phase::AttainAlt => {
                self.state.clear_velocity(ctl.pos);
                if self.return_altitude_low
                    == (self.state.sensor.altitude_cm < self.state.intent.return_altitude_cm)
                {
                    self.state.intent.target_altitude_vel = if self.return_altitude_low {
                        f32::from(inp.cfg.ascendRate)
                    } else {
                        -f32::from(inp.cfg.descendRate)
                    };
                } else {
                    self.state.intent.target_altitude_cm = self.state.intent.return_altitude_cm;
                    self.state.intent.target_altitude_vel = 0.0;
                    self.state.intent.seconds_failing = 0;
                    self.state.phase = if self.state.sensor.heading_ok {
                        Phase::Rotate
                    } else {
                        Phase::PitchForward
                    };
                }
                self.state.control_altitude(inp, ctl.alt);
            }
            Phase::PitchForward => {
                if !self.state.sensor.heading_ok {
                    self.state.clear_velocity(ctl.pos);
                    ctl.pos.set_pitch_forward(true);
                } else {
                    ctl.pos.set_pitch_forward(false);
                    // C: initPositionHold (`src/main/flight/autopilot_multirotor.c:592`)
                    ctl.pos.init_hold(inp.alt.est, inp.alt.cfg);
                    self.state.phase = Phase::Rotate;
                    self.state.intent.seconds_failing = 0;
                }
                self.state.control_altitude(inp, ctl.alt);
            }
            Phase::Rotate => {
                self.state.clear_velocity(ctl.pos);
                self.state.ramp_yaw();
                self.state.control_yaw(ctl.yaw);
                if libm::fabsf(self.state.sensor.error_angle_deg) < GPS_RESCUE_ALLOWED_YAW_RANGE {
                    if !self.state.descend_if_needed() {
                        self.state.phase = Phase::FlyHome;
                    }
                    self.state.intent.seconds_failing = 0;
                }
                self.state.control_altitude(inp, ctl.alt);
            }
            Phase::FlyHome => {
                self.state.ramp_speed();
                if !self.state.descend_if_needed() {
                    self.state.update_speed(inp.cfg);
                    self.state.control_velocity(ctl.pos);
                    self.state.control_yaw(ctl.yaw);
                }
                self.state.control_altitude(inp, ctl.alt);
            }
            Phase::Descent => {
                self.state.ramp_speed();
                self.state.update_speed(inp.cfg);
                self.state.control_velocity(ctl.pos);

                if self.state.intent.target_altitude_cm > self.state.intent.landing_altitude_cm {
                    self.state.descend(inp.cfg);
                    self.state.control_altitude(inp, ctl.alt);
                } else if self.state.sensor.distance_cm < GPS_RESCUE_ACCEPT_RADIUS {
                    self.state.phase = Phase::Landing;
                    self.state.intent.seconds_failing = 0;
                    // C ruft `land()` beim Übergang sofort auf
                    // (`src/main/flight/gps_rescue_multirotor.c:690`).
                    self.state.land(inp, ctl.alt);
                } else {
                    self.state.intent.target_altitude_vel = 0.0;
                    self.state.control_altitude(inp, ctl.alt);
                }
            }
            Phase::Landing => {
                self.state.clear_velocity(ctl.pos);
                self.state.land(inp, ctl.alt);
            }
            Phase::EmergDescent => {
                // C: `vector2Zero(&intent.targetVelocityEF)` und
                // `setTargetVelocity(..., true)` — nur die Zielgeschwindigkeit
                // 0 mit Abbruch, `target_speed` bleibt stehen
                // (`src/main/flight/gps_rescue_multirotor.c:695`).
                ctl.pos.set_target_velocity([0.0, 0.0], true);
                self.state.land(inp, ctl.alt);
            }
            Phase::DoNothing => {
                self.state.clear_velocity(ctl.pos);
                self.state.intent.target_altitude_vel = 0.0;
                // Höhenregelung ohne Änderung von Höhe oder Kurs,
                // Positionsregelung auf Zielgeschwindigkeit null.
                self.state.control_altitude(inp, ctl.alt);
            }
        }

        self.state.disarm
    }

    /// C: `gpsRescueIsAvailable` (`src/main/flight/gps_rescue_multirotor.c:740`)
    pub fn available(&self) -> bool {
        self.state.available
    }

    /// C: `gpsRescueIsHeadingOK` (`src/main/flight/gps_rescue_multirotor.c:745`)
    pub fn heading_ok(&self) -> bool {
        self.state.sensor.heading_ok
    }

    /// C: `gpsRescueIsOK` (`src/main/flight/gps_rescue_multirotor.c:749`)
    pub fn ok(&self) -> bool {
        self.state.ok
    }

    /// C: `gpsRescueGetMaxAltitudeCm` (`src/main/flight/gps_rescue_multirotor.c:728`)
    pub fn max_altitude_cm(&self) -> f32 {
        self.state.intent.max_altitude_cm
    }
}

/// C: `gpsRescueIsConfigured` (`src/main/flight/gps_rescue_multirotor.c:733`).
/// `box_present`: `isModeActivationConditionPresent(BOXGPSRESCUE)`.
pub fn configured(failsafe_procedure: u8, box_present: bool) -> bool {
    failsafe_procedure == FAILSAFE_PROCEDURE_GPS_RESCUE || box_present
}
