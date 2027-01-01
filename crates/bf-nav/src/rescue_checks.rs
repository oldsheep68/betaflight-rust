// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/gps_rescue_multirotor.c
//! Überwachung von GPS Rescue (`performSanityChecks`): Sie bricht die Rettung
//! ab, wechselt in den Notabstieg oder entschärft nach der Landung.
//!
//! `DEBUG_SET` entfällt. `setArmingDisabled(ARMING_DISABLED_ARM_SWITCH)` und
//! `disarm(DISARM_REASON_FAILSAFE)` aus `rescueDisarmNow` macht der Aufrufer;
//! hier wird nur `r.disarm` gesetzt. `hardFailsafe` ist `!sh.rx_receiving`
//! (C: `!isRxReceivingSignal()`). `getAltitudeCm()` ist
//! `inp.filtered_altitude_cm`, `getAltitudeCmControl()` (in
//! `isBelowLandingAltitude`) die UP-Achse der Schätzung, `isAltitudeAvailable()`
//! ist `valid_z` der Schätzung.
//!
//! Die `static`-Variablen der C-Funktion behält [`Checks`] als Felder; der
//! Aufrufer besitzt den Wert über das Ende einer Rettung hinaus. Der
//! Sekundentakt läuft vor der Abfrage auf `Idle` weiter, wie in C.

use crate::ap_position::PositionControl;
use crate::input::UP;
use crate::rescue_state::{Failure, Phase, Rescue, RescueInputs};

/// C: `GPS_RESCUE_TOO_CLOSE_CM` (`src/main/flight/gps_rescue_multirotor.c:128`)
const GPS_RESCUE_TOO_CLOSE_CM: f32 = 500.0;

/// C: `GPS_MIN_SAT_COUNT` (`src/main/io/gps.h:39`)
const GPS_MIN_SAT_COUNT: u8 = 4;

/// C: `RESCUE_SANITY_ON` (`src/main/flight/gps_rescue_multirotor.h:32`)
const RESCUE_SANITY_ON: u8 = 1;
/// C: `RESCUE_SANITY_FS_ONLY` (`src/main/flight/gps_rescue_multirotor.h:33`)
const RESCUE_SANITY_FS_ONLY: u8 = 2;

/// Die `static`-Variablen von `performSanityChecks`
/// (`src/main/flight/gps_rescue_multirotor.c:293`). Wie in C bleiben sie über
/// den Aufruf und über das Ende einer Rettung hinaus stehen; `new()` ist der
/// Boot-Zustand (alles 0, `oneSecondPassed` wahr).
#[derive(Clone, Copy, Debug)]
pub struct Checks {
    /// C: `prevAltitudeCm`
    pub prev_altitude_cm: f32,
    /// C: `prevTargetAltitudeCm`
    pub prev_target_altitude_cm: f32,
    /// C: `previousDistanceToHomeCm`
    pub previous_distance_to_home_cm: f32,
    /// C: `secondsLowSats`
    pub seconds_low_sats: i8,
    /// C: `secondsDoingNothing`
    pub seconds_doing_nothing: i8,
    /// C: `secondsTooSlow`
    pub seconds_too_slow: i8,
    /// C: `lastSanityCheck`
    pub last_sanity_check: u32,
    /// C: `oneSecondPassed`
    pub one_second_passed: bool,
}

impl Default for Checks {
    fn default() -> Self {
        Self::new()
    }
}

/// C: `MAX(0, x)` (`src/main/common/maths.h:58`) auf `int8_t`.
fn max0(x: i8) -> i8 {
    if x < 0 {
        0
    } else {
        x
    }
}

/// C: `isBelowLandingAltitude` (`src/main/flight/autopilot_multirotor.c:1535`).
/// `getAltitudeCmControl()` ist die UP-Achse der Schätzung (unfiltered).
fn is_below_landing_altitude(inp: &RescueInputs) -> bool {
    inp.alt.est.position[UP] < 100.0 * f32::from(inp.alt.cfg.landingAltitudeM)
}

/// C: `rescueDisarmNow` (`src/main/flight/gps_rescue_multirotor.c:261`) ohne
/// `setArmingDisabled` und `disarm`: Die führt der Aufrufer aus, hier wird nur
/// `r.disarm` gesetzt.
fn disarm_now(r: &mut Rescue, pos: &mut PositionControl) {
    r.intent.seconds_failing = 0;
    r.stop(pos);
    r.disarm = true;
}

/// C: `rescueEmergDescent` (`src/main/flight/gps_rescue_multirotor.c:269`).
/// `isAltitudeAvailable()` ist `valid_z` der Schätzung
/// (C: `positionEstimatorIsValidZ()`, `src/main/flight/position.c:203`).
fn emerg_descent(r: &mut Rescue, inp: &RescueInputs, pos: &mut PositionControl) {
    if inp.alt.est.valid_z {
        if r.phase != Phase::EmergDescent {
            r.phase = Phase::EmergDescent;
            r.intent.seconds_failing = 0;
        }
        // same as RESCUE_DESCENT phase, but no XY control
        // if baro is available then emergency descent is possible even if the GPS module fails
    } else {
        disarm_now(r, pos);
    }
}

impl Checks {
    /// Boot-Zustand der `static`-Variablen in `performSanityChecks`
    /// (`src/main/flight/gps_rescue_multirotor.c:293`): alles 0, außer
    /// `oneSecondPassed` mit `true`.
    pub fn new() -> Self {
        Self {
            prev_altitude_cm: 0.0,
            prev_target_altitude_cm: 0.0,
            previous_distance_to_home_cm: 0.0,
            seconds_low_sats: 0,
            seconds_doing_nothing: 0,
            seconds_too_slow: 0,
            last_sanity_check: 0,
            one_second_passed: true,
        }
    }

    /// C: `performSanityChecks` (`src/main/flight/gps_rescue_multirotor.c:293`).
    /// Zeitvergleiche wie C `cmpTimeUs`: `a.wrapping_sub(b) as i32`.
    pub fn run(&mut self, r: &mut Rescue, inp: &RescueInputs, pos: &mut PositionControl) {
        let current_time_us = inp.alt.now_us;
        if !self.one_second_passed
            && (current_time_us.wrapping_sub(self.last_sanity_check) as i32) >= 1_000_000
        {
            self.one_second_passed = true;
        }

        if r.phase == Phase::Idle {
            r.failure = Failure::Healthy;
            return;
        }

        if r.phase == Phase::Initialize {
            if r.sensor.distance_cm < GPS_RESCUE_TOO_CLOSE_CM && is_below_landing_altitude(inp) {
                disarm_now(r, pos);
                return;
            }

            // Check home point fix ONLY during initialization pass
            r.failure = if inp.gps_fix_home {
                Failure::Healthy
            } else {
                Failure::NoHomePoint
            };

            self.prev_altitude_cm = inp.filtered_altitude_cm;
            self.prev_target_altitude_cm = r.intent.target_altitude_cm;
            self.previous_distance_to_home_cm = r.sensor.distance_cm;
            r.intent.seconds_failing = 0;
            self.seconds_low_sats = 0;
            self.seconds_doing_nothing = 0;
            self.seconds_too_slow = 0;
            r.ok = true;
        }

        if inp.crash_recovery {
            // C-COMPAT(F-096): Wie in C kehrt die Funktion nach dem Entschärfen
            // nicht zurück. Steht schon ein Fehler an, setzt `emerg_descent` die
            // Phase gleich wieder auf `EmergDescent`, `r.disarm` bleibt gesetzt
            // (Test `rescue_in_c_can_disarm`).
            disarm_now(r, pos);
        }

        let hard_failsafe = !inp.sh.rx_receiving;

        if r.failure == Failure::Healthy {
            r.ok = true;
        } else {
            r.ok = false;
            match inp.cfg.sanityChecks {
                RESCUE_SANITY_ON => emerg_descent(r, inp, pos),
                RESCUE_SANITY_FS_ONLY => {
                    if hard_failsafe {
                        emerg_descent(r, inp, pos);
                    }
                }
                _ => {
                    if !r.available && hard_failsafe {
                        emerg_descent(r, inp, pos);
                    }
                }
            }
            if r.phase == Phase::Idle {
                return;
            }
        }

        if !self.one_second_passed {
            return;
        }

        self.last_sanity_check = current_time_us;
        self.one_second_passed = false;

        if !r.sensor.gps_healthy {
            r.failure = Failure::GpsLost;
        }

        self.seconds_low_sats = self.seconds_low_sats.wrapping_add(
            if !inp.gps_fix || inp.num_sat < GPS_MIN_SAT_COUNT {
                1
            } else {
                -1
            },
        );
        self.seconds_low_sats = max0(self.seconds_low_sats);
        if self.seconds_low_sats >= 15 {
            r.failure = Failure::LowSats;
        }

        let measured_altitude_change = inp.filtered_altitude_cm - self.prev_altitude_cm;
        self.prev_altitude_cm = inp.filtered_altitude_cm;
        let target_altitude_change = r.intent.target_altitude_cm - self.prev_target_altitude_cm;
        self.prev_target_altitude_cm = r.intent.target_altitude_cm;

        let altitude_control_error = if target_altitude_change == 0.0 {
            libm::fabsf(measured_altitude_change)
        } else {
            measured_altitude_change / target_altitude_change
        };

        let velocity_to_home_cm_s = self.previous_distance_to_home_cm - r.sensor.distance_cm;
        self.previous_distance_to_home_cm = r.sensor.distance_cm;

        // Wie in C gilt der Zweig der Phase, die beim Erreichen des switch
        // steht; Wechselt der Notabstieg die Phase vorher, gilt in derselben
        // Sekunde schon der Zweig der neuen Phase.
        match r.phase {
            Phase::AttainAlt => {
                r.intent.seconds_failing = r
                    .intent
                    .seconds_failing
                    .wrapping_add(if altitude_control_error > 0.5 { -1 } else { 1 });
                r.intent.seconds_failing = max0(r.intent.seconds_failing);
                if r.intent.seconds_failing >= 10 {
                    r.intent.target_altitude_cm = inp.filtered_altitude_cm;
                    r.failure = Failure::Stalled;
                    r.intent.seconds_failing = 0;
                }
            }
            Phase::PitchForward => {
                // attempting to re-orient IMU by forcing pitch forward
                r.intent.seconds_failing = r.intent.seconds_failing.wrapping_add(1);
                if r.intent.seconds_failing >= 15 {
                    pos.set_pitch_forward(false); // give up after 15s
                    emerg_descent(r, inp, pos);
                    r.intent.seconds_failing = 0;
                }
            }
            Phase::Rotate => {
                r.intent.seconds_failing = r.intent.seconds_failing.wrapping_add(1);
                if r.intent.seconds_failing >= 10 {
                    if !r.descend_if_needed() {
                        r.phase = Phase::FlyHome;
                    }
                    r.intent.seconds_failing = 0;
                }
            }
            Phase::FlyHome => {
                r.intent.seconds_failing = r.intent.seconds_failing.wrapping_add(
                    if velocity_to_home_cm_s < 0.2 * r.intent.target_speed {
                        1
                    } else {
                        -1
                    },
                );
                r.intent.seconds_failing = max0(r.intent.seconds_failing);
                if r.intent.seconds_failing >= 20 {
                    r.intent.seconds_failing = 0;
                    r.failure = Failure::Flyaway;
                }
            }
            Phase::DoNothing => {
                self.seconds_doing_nothing = self.seconds_doing_nothing.wrapping_add(1);
                if self.seconds_doing_nothing >= 15 {
                    self.seconds_doing_nothing = 0;
                    r.phase = Phase::Descent;
                }
            }
            Phase::Descent => {
                // Monitor horizontal progress throughout descent, as for fly home
                self.seconds_too_slow = self.seconds_too_slow.wrapping_add(
                    if velocity_to_home_cm_s < 0.2 * r.intent.target_speed {
                        1
                    } else {
                        -1
                    },
                );
                self.seconds_too_slow = max0(self.seconds_too_slow);
                if self.seconds_too_slow >= 15 {
                    r.phase = Phase::Landing;
                    self.seconds_too_slow = 0;
                }
                // Monitor altitude progress
                if libm::fabsf(target_altitude_change) >= 1.0 {
                    r.intent.seconds_failing = r
                        .intent
                        .seconds_failing
                        .wrapping_add(if altitude_control_error > 0.5 { -1 } else { 1 });
                    r.intent.seconds_failing = max0(r.intent.seconds_failing);
                    if r.intent.seconds_failing >= 15 {
                        r.phase = Phase::Landing;
                        r.intent.seconds_failing = 0;
                    }
                }
            }
            Phase::Landing | Phase::EmergDescent => {
                if is_below_landing_altitude(inp) || hard_failsafe {
                    r.intent.seconds_failing = r
                        .intent
                        .seconds_failing
                        .wrapping_add(if altitude_control_error > 0.5 { -1 } else { 1 });
                    r.intent.seconds_failing = max0(r.intent.seconds_failing);
                    if r.intent.seconds_failing >= 15 {
                        disarm_now(r, pos);
                    }
                } else {
                    r.intent.seconds_failing = 0;
                }
            }
            _ => {}
        }
    }
}
