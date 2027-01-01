// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/alt_hold_multirotor.c
//! Höhe halten: beim Einschalten die Höhe merken, mit dem Gasknüppel
//! verschieben, im Failsafe landen.
//!
//! Ein Durchlauf entspricht `updateAltHold`: zuerst die Betriebsart ein- und
//! ausschalten (`altHoldProcessTransitions`), dann — solange sie aktiv ist —
//! `altHoldUpdate`. Das fliegt bei Failsafe-Landung die Landung des
//! [`AltitudeControl`], lässt den Piloten die Zielhöhe innerhalb einer Leine
//! von einer Sekunde Steigrate verschieben und füttert sonst den Höhenregler
//! mit Zielhöhe, Zielsteigrate und Begrenzung.
//!
//! `USE_WING` und `USE_FLIGHT_PLAN` sind auf allen Boards aus; die Zweige
//! dafür entfallen ebenso wie `DEBUG_SET`. Ohne Flugplan ist auch
//! `positionNavHasActiveTarget()` immer false, darum entfällt der Nav-Zweig
//! in `altHoldUpdate`. Ein Notabstieg (`altHoldSetEmergencyDescent`) wird
//! hier nicht beauftragt, `emergencyDescentRateCmS` bleibt 0; das Setzen
//! gehört zur GPS-Rettung. Den Regler führt der Aufrufer als
//! [`AltitudeControl`]. Die UP-Achse der Schätzung ist zu jedem Zeitpunkt
//! bitgleich mit `getAltitudeCmControl()` aus `position.c`.

use bf_common::maths::scale_rangef;
use bf_config::gen_pg::AltHoldConfig;
use bf_flight::shared::{mode, rc_us_to_throttle, Shared, THROTTLE};

use crate::ap_altitude::{AltInputs, AltitudeControl, LandingProfile};
use crate::input::{Estimate, UP};

/// C: `ALTHOLD_TASK_RATE_HZ` (`src/main/flight/alt_hold_multirotor.h:27`)
const ALTHOLD_TASK_RATE_HZ: u32 = 100;

/// C: `TASK_PERIOD_HZ` (`src/main/scheduler/scheduler.h:27`)
const fn task_period_hz(hz: u32) -> u32 {
    1_000_000 / hz
}

/// C: `ALTHOLD_FALLBACK_PERIOD_US` (`src/main/flight/alt_hold_multirotor.c:51`)
const ALTHOLD_FALLBACK_PERIOD_US: i32 = (2 * task_period_hz(ALTHOLD_TASK_RATE_HZ)) as i32;

/// C: `US_TO_INTERVAL` (`src/main/common/maths.h:75`)
fn us_to_interval(us: u32) -> f32 {
    us as f32 * 1e-6
}

/// Eingaben eines Durchlaufs: alles, was `updateAltHold` in C aus globalen
/// Variablen liest.
#[derive(Clone, Copy)]
pub struct AltHoldInputs<'a> {
    /// Uhr, Schätzung, Neigung und Autopilot-Einstellung für den Regler.
    pub alt: AltInputs<'a>,
    /// C: `flightModeFlags`, `rcCommand[THROTTLE]`, `failsafeIsActive()`
    pub sh: &'a Shared,
    /// C: `altHoldConfig()`. `climbRate` liest C bei jedem Durchlauf live,
    /// `deadband` und `maxClimbRate` stehen in [`AltHold`].
    pub cfg: &'a AltHoldConfig,
    /// C: `calculateThrottleStatus() == THROTTLE_LOW`
    /// (`src/main/fc/rc_controls.c:121`)
    pub throttle_low: bool,
    /// C: `failsafePhase() == FAILSAFE_LANDING`
    /// (`src/main/flight/failsafe.c:142`, `src/main/flight/failsafe.h:55`)
    pub failsafe_landing: bool,
    /// C: `autopilotTaskIntervalUs(TASK_PERIOD_HZ(ALTHOLD_TASK_RATE_HZ))`,
    /// also `task_interval_us(…, 10_000)` aus [`crate::ap_altitude`].
    pub interval_us: u32,
}

/// Zustand des Höhe-Haltens. C: `altHold`
/// (`src/main/flight/alt_hold_multirotor.c:63`), Aufbau wie `altHoldState_t`
/// (`:53`).
#[derive(Clone, Debug)]
pub struct AltHold {
    /// C: `isActive`
    is_active: bool,
    /// C: `targetAltitudeCm`
    target_altitude_cm: f32,
    /// C: `maxClimbRate`
    max_climb_rate: f32,
    /// C: `targetVelocity`
    target_velocity: f32,
    /// C: `deadband`
    deadband: f32,
    /// C: `allowStickAdjustment`
    allow_stick_adjustment: bool,
    /// C: `emergencyDescentRateCmS`. Bleibt hier 0: Beauftragen darf einen
    /// Notabstieg nur die GPS-Rettung (`altHoldSetEmergencyDescent`, `:73`),
    /// die eine eigene Aufgabe ist.
    emergency_descent_rate_cm_s: f32,
}

impl AltHold {
    /// C: `altHoldInit` (`src/main/flight/alt_hold_multirotor.c:85`) mit
    /// `altHoldReset` (`:78`). `deadband`, `allowStickAdjustment` und
    /// `maxClimbRate` merkt sich C hier aus der Einstellung — 50 im CLI
    /// bedeutet 500 cm/s —; `climbRate` liest es in [`AltHold::update`]
    /// dagegen bei jedem Durchlauf live.
    ///
    /// `altHoldReset` ruft in C auch `resetAltitudeControl` auf und setzt die
    /// Zielhöhe auf `getAltitudeCmControl()`, in Rust die UP-Achse der
    /// Schätzung. Den zurückgesetzten Regler stellt der Aufrufer mit einem
    /// frisch angelegten [`AltitudeControl`].
    pub fn new(cfg: &AltHoldConfig, est: &Estimate) -> Self {
        Self {
            is_active: false,
            target_altitude_cm: est.position[UP],
            max_climb_rate: f32::from(cfg.climbRate) * 10.0,
            target_velocity: 0.0,
            deadband: f32::from(cfg.deadband) / 100.0,
            allow_stick_adjustment: cfg.deadband != 0,
            emergency_descent_rate_cm_s: 0.0,
        }
    }

    /// C: `altHoldUpdateCheck` (`src/main/flight/alt_hold_multirotor.c:206`).
    /// `updated` ist das Ergebnis von `Position::take_update(Consumer::AltHold)`
    /// aus [`crate::estimator`]; läuft kein Schätzer, fällt der Task auf
    /// periodische Ablaufsteuerung zurück, sobald seit dem letzten Lauf
    /// [`ALTHOLD_FALLBACK_PERIOD_US`] vergangen sind.
    pub fn due(updated: bool, since_last_us: i32) -> bool {
        updated || since_last_us >= ALTHOLD_FALLBACK_PERIOD_US
    }

    /// C: `updateAltHold` (`src/main/flight/alt_hold_multirotor.c:218`)
    pub fn update(&mut self, inp: &AltHoldInputs, ctl: &mut AltitudeControl) {
        self.process_transitions(inp, ctl);
        if self.is_active {
            self.update_active(inp, ctl);
        }
    }

    /// C: `isAltHoldActive` (`src/main/flight/alt_hold_multirotor.c:230`)
    pub fn active(&self) -> bool {
        self.is_active
    }

    /// C: `altHold.targetAltitudeCm`
    /// (`src/main/flight/alt_hold_multirotor.c:63`)
    pub fn target_cm(&self) -> f32 {
        self.target_altitude_cm
    }

    /// C: `altHoldProcessTransitions`
    /// (`src/main/flight/alt_hold_multirotor.c:94`)
    fn process_transitions(&mut self, inp: &AltHoldInputs, ctl: &mut AltitudeControl) {
        if inp.sh.flight_mode & mode::ALT_HOLD != 0 {
            if !self.is_active {
                // Reihenfolge wie in C: Regler zurücksetzen, Zielhöhe, dann
                // Schwebegas merken.
                self.reset(inp, ctl);
                ctl.capture_hover(inp.alt.cfg, inp.sh.rc_command[THROTTLE]);
                self.is_active = true;
            }
        } else {
            if self.is_active {
                // Gas-Ausgabe beim Verlassen zurücksetzen (C-Kommentar).
                ctl.reset();
                ctl.clear_hover();
            }
            self.is_active = false;
        }
    }

    /// C: `altHoldReset` (`src/main/flight/alt_hold_multirotor.c:78`)
    fn reset(&mut self, inp: &AltHoldInputs, ctl: &mut AltitudeControl) {
        ctl.reset();
        self.target_altitude_cm = inp.alt.est.position[UP];
        self.target_velocity = 0.0;
    }

    /// C: `altHoldUpdate` (`src/main/flight/alt_hold_multirotor.c:167`).
    /// Ereignisgesteuert: Das Intervall ist das des Schätzers, nicht die
    /// Nennzeit des Tasks (C-Kommentar zu `updateAltHold`).
    fn update_active(&mut self, inp: &AltHoldInputs, ctl: &mut AltitudeControl) {
        let interval_us = inp.interval_us;
        let landing_rate_cm_s = self.landing_rate_cm_s(inp);
        if landing_rate_cm_s > 0.0 {
            let profile = LandingProfile {
                touchdown_cm_s: landing_rate_cm_s,
                max_cm_s: landing_rate_cm_s,
            };
            ctl.land(&inp.alt, &profile, self.target_altitude_cm, interval_us);
            self.target_altitude_cm = ctl.landing_target_cm();
            self.target_velocity = 0.0;
            return;
        }

        // C liest `altHoldConfig()->climbRate` hier live, nicht den in
        // [`AltHold::new`] gemerkten Wert.
        if inp.cfg.climbRate != 0 {
            self.update_target_altitude(inp, ctl, interval_us);
        }

        let target_altitude_cm = self.target_altitude_cm;
        let target_velocity = self.target_velocity;
        let vel_limit_cm_s = self.max_climb_rate;
        // Ein fliegendes Nav-Ziel (`positionNavHasActiveTarget()`) gibt es
        // ohne Flugplan nicht; der Zweig entfällt.
        ctl.control(
            &inp.alt,
            target_altitude_cm,
            interval_us,
            target_velocity,
            vel_limit_cm_s,
        );
    }

    /// C: `altHoldLandingRateCmS` (`src/main/flight/alt_hold_multirotor.c:153`).
    /// `flightPlanNavIsLanding()` ist ohne Flugplan immer false.
    fn landing_rate_cm_s(&self, inp: &AltHoldInputs) -> f32 {
        if self.emergency_descent_rate_cm_s > 0.0 {
            return self.emergency_descent_rate_cm_s;
        }
        if inp.failsafe_landing {
            return self.max_climb_rate;
        }
        0.0
    }

    /// C: `altHoldUpdateTargetAltitude`
    /// (`src/main/flight/alt_hold_multirotor.c:111`)
    fn update_target_altitude(
        &mut self,
        inp: &AltHoldInputs,
        ctl: &AltitudeControl,
        interval_us: u32,
    ) {
        // Der Pilot darf die Zielhöhe mit dem Gas verschieben, aber nur
        // - ausserhalb des Totbands, und
        // - nicht bei Gas null, und
        // - nicht bei auf null konfiguriertem Totband
        // (C-Kommentar zu `altHoldUpdateTargetAltitude`).
        let mut stick_factor = 0.0f32;
        if self.allow_stick_adjustment && !inp.sh.failsafe_active && !inp.throttle_low {
            let rc_throttle = inp.sh.rc_command[THROTTLE];
            let hover_throttle = rc_us_to_throttle(f32::from(ctl.hover_pwm(inp.alt.cfg)));
            let low_threshold = hover_throttle - self.deadband * hover_throttle;
            let high_threshold = hover_throttle + self.deadband * (1.0 - hover_throttle);

            if rc_throttle < low_threshold {
                stick_factor = scale_rangef(rc_throttle, 0.0, low_threshold, -1.0, 0.0);
            } else if rc_throttle > high_threshold {
                stick_factor = scale_rangef(rc_throttle, high_threshold, 1.0, 0.0, 1.0);
            }
        }
        // StickFactor ist ein Vervielfacher von maxClimbRate nach Gasposition:
        // null bei Gas null und innerhalb des Totbands, darunter negativ bis
        // -1 (voller Sinkflug), knapp über Gas null erreicht; oberhalb der
        // oberen Totbandgrenze steigt er von 0 bis 1 bei vollem Gas. Schnelle
        // Übergänge laufen als kurze Spitze durch den Sinkflugbereich
        // (C-Kommentar).
        let max_climb_rate = self.max_climb_rate;
        self.target_velocity = stick_factor * max_climb_rate;
        // Verhindert, dass der Pilot die Zielhöhe so weit von der aktuellen
        // Höhe weg bewegt, dass ein vergleichbares Ziel in angemessener Zeit
        // schwer zurückzugewinnen wäre: Sie darf sich höchstens an einen Ort
        // bewegen, der in 1 s mit maxClimbRate erreichbar ist (C-Kommentar).
        // C multipliziert die Schranke hier mit `1.0f` (Sekunden); das ist
        // bitgleich und entfällt.
        if libm::fabsf(inp.alt.est.position[UP] - self.target_altitude_cm) < max_climb_rate {
            self.target_altitude_cm += self.target_velocity * us_to_interval(interval_us);
        }
    }
}
