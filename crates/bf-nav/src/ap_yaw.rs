// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/autopilot_multirotor.c
//! Kurs halten und auf einen Kurs drehen: für Positions halten, MAG und GPS Rescue.
//!
//! Ein Durchlauf entspricht `updateYawControl`: P-Regler auf den Kursfehler mit
//! Anlauframpe (`apYawAttenuator`), Begrenzung auf `maxYawRate` und
//! Richtungswechsel über `yaw_control_reversed`. Der Pilot hat mit dem Gierknüppel
//! Vorrang vor dem Haltekurs; past er über die Deadband, wird der Kurs nachgeführt
//! statt einen Fehler aufzubauen, gegen den der Regler beim Loslassen ankämpfen müsste.
//!
//! `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus. Darum ist
//! `ap.navActive` immer `false` und entfallen die Zweige für `yawMode`
//! (`courseHeadingDeg`, `bearingToTargetDeg`), `apNavHeadingOverrideValid` und
//! `apYawRateLimitDps`. `AUTOPILOT_MODE` bleibt in den Abfragen stehen, auch wenn
//! die Betriebsart ohne Flugplan nie vorkommt. `DEBUG_SET` entfällt. Das Einsetzen
//! der Rate in den Sollwert (`rc.c`) gehört nicht hierher.

use bf_config::gen_pg::AutopilotConfig;
use bf_flight::shared::{mode, rc_us_span_to_norm, Shared, YAW};

/// C: `AP_YAW_P_SCALE` (`src/main/flight/autopilot_multirotor.c:153`)
const AP_YAW_P_SCALE: f32 = 0.06;
/// C: `AP_YAW_RAMP_TIME_S` (`src/main/flight/autopilot_multirotor.c:154`)
const AP_YAW_RAMP_TIME_S: f32 = 1.0;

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

/// C: `US_TO_INTERVAL` (`src/main/common/maths.h:75`)
fn us_to_interval(us: u32) -> f32 {
    us as f32 * 1e-6
}

/// Kursregler mit Haltekurs und Rescue-Ziel.
/// C: die `static`-Variablen für den Kurs in `src/main/flight/autopilot_multirotor.c`
/// (`:157`, `:162`, `:204-212`).
#[derive(Clone, Debug)]
pub struct YawControl {
    /// C: `yawKp`, aus `autopilotInit` (`src/main/flight/autopilot_multirotor.c:362`)
    yaw_kp: f32,
    /// C: `apExternalYawTargetDeg` (`src/main/flight/autopilot_multirotor.c:157`)
    external_target_deg: f32,
    /// C: `apYawRateDps` (`src/main/flight/autopilot_multirotor.c:204`)
    rate_dps: f32,
    /// C: `apYawActive` (`src/main/flight/autopilot_multirotor.c:205`)
    pub yaw_active: bool,
    /// C: `apYawAttenuator` (`src/main/flight/autopilot_multirotor.c:206`)
    attenuator: f32,
    /// C: `apYawHoldHeadingValid` (`src/main/flight/autopilot_multirotor.c:211`)
    pub hold_heading_valid: bool,
    /// C: `apYawHoldHeadingDeg` (`src/main/flight/autopilot_multirotor.c:212`)
    pub hold_heading_deg: f32,
}

impl YawControl {
    /// C: `yawKp` aus `autopilotInit` (`src/main/flight/autopilot_multirotor.c:362`).
    /// Wie `autopilotInit` in C über `disableYawControl` auch den Regler zurücksetzt,
    /// startet der Wert ohne Rate, Anlauf und gültigen Haltekurs. Das Rescue-Ziel und
    /// den gemerkten Winkel löscht C dort nicht; ein frischer Wert startet bei 0.
    pub fn new(cfg: &AutopilotConfig) -> Self {
        Self {
            yaw_kp: cfg.yawP as f32 * AP_YAW_P_SCALE,
            external_target_deg: 0.0,
            rate_dps: 0.0,
            yaw_active: false,
            attenuator: 0.0,
            hold_heading_valid: false,
            hold_heading_deg: 0.0,
        }
    }

    /// Zielkurs von GPS Rescue. C: `autopilotSetYawTarget`
    /// (`src/main/flight/autopilot_multirotor.c:514`)
    pub fn set_target(&mut self, heading_deg: f32) {
        self.external_target_deg = heading_deg;
    }

    /// C: `disableYawControl` (`src/main/flight/autopilot_multirotor.c:753`) und
    /// `autopilotDisableYawControl` (`:729`). Löscht Rate, Anlauf und den Haltekurs
    /// als gültige Größe; der Winkel selbst bleibt wie in C stehen, ebenso das
    /// Ziel von GPS Rescue.
    pub fn disable(&mut self) {
        self.yaw_active = false;
        self.attenuator = 0.0;
        self.rate_dps = 0.0;

        // Re-capture the hold heading on re-engagement rather than snapping back to a
        // heading the craft may have left long ago.
        self.hold_heading_valid = false;
    }

    /// Ein Regelschritt. `reversed`: `RcControlsConfig::yaw_control_reversed`,
    /// `heading_valid`: `imuIsHeadingValid()`.
    /// C: `updateYawControl` (`src/main/flight/autopilot_multirotor.c:808`)
    pub fn update(
        &mut self,
        dt: f32,
        sh: &Shared,
        cfg: &AutopilotConfig,
        reversed: bool,
        heading_valid: bool,
    ) {
        // Nothing holds a heading on the bench. disarm() clears ARMED but leaves the flight
        // mode flags alone, so POS_HOLD_MODE stays set until processRxModes() next runs and
        // this task can be scheduled in between; without this the controller would capture a
        // heading and offer a rate while disarmed. Standing down also drops the captured
        // heading, so arming re-captures rather than resuming an old one.
        if !sh.armed() {
            self.disable();
            return;
        }

        let rescue_yaw_active = sh.in_mode(mode::GPS_RESCUE);
        // `AUTOPILOT_MODE` bleibt in der Abfrage stehen, auch wenn die Betriebsart
        // ohne Flugplan nie vorkommt; `ap.navActive` ist dann immer `false`, darum
        // entfallen der Nav-Zweig und mit ihm `haveDesiredHeading` aus der Mission.
        let hold_yaw_active =
            sh.in_mode(mode::POS_HOLD) || sh.in_mode(mode::MAG) || sh.in_mode(mode::AUTOPILOT);

        if !rescue_yaw_active && !hold_yaw_active {
            self.disable();
            return;
        }

        // Every path below steers to a compass heading, so one the IMU trusts is a hard
        // requirement: a calibrated compass, or a GPS course it has gained confidence in.
        // Without it the controller would hold an arbitrary direction. Same requirement
        // GPS rescue applies.
        if !heading_valid {
            self.disable();
            return;
        }

        let heading_deg = f32::from(sh.attitude[YAW]) * 0.1;

        let desired_heading_deg = if rescue_yaw_active {
            // capture current heading when hold resumes
            self.hold_heading_valid = false;
            self.external_target_deg
        } else {
            // Heading hold. The pilot's yaw stick outranks the hold: past ap_stick_deadband
            // rc.c flies the stick instead of our rate, so track the heading rather than
            // accumulating an error to fight on release - the hold resumes wherever the
            // pilot leaves the nose.
            let sticks_moving =
                libm::fabsf(sh.rc_command[YAW]) >= rc_us_span_to_norm(cfg.stickDeadband as f32);

            if !self.hold_heading_valid || sticks_moving {
                self.hold_heading_deg = heading_deg;
                self.hold_heading_valid = true;
            }

            self.hold_heading_deg
        };

        // Every bearing source above is an atan2, which is signed; headings are a
        // compass quantity and every reader of one - the log, the OSD, a pilot -
        // expects the 0-360 the estimator reports. Normalise once, here, so the
        // target and the measurement can be compared as logged.
        let desired_heading_deg = libm::fmodf(desired_heading_deg + 360.0, 360.0);

        self.attenuator = libm::fminf(self.attenuator + dt / AP_YAW_RAMP_TIME_S, 1.0);

        // The yaw rate setpoint (and gyro) is CCW-positive while compass headings
        // are CW-positive, so the heading error enters the setpoint frame negated:
        // desired ahead of heading (a right turn) demands a negative rate.
        let mut error_deg = heading_deg - desired_heading_deg;
        error_deg = libm::fmodf(error_deg + 540.0, 360.0) - 180.0;

        let yaw_p = error_deg * self.yaw_kp;
        let mut yaw_rate_dps = yaw_p * self.attenuator;

        let max_rate_dps = cfg.maxYawRate as f32;
        yaw_rate_dps = constrainf(yaw_rate_dps, -max_rate_dps, max_rate_dps);

        // C: `GET_DIRECTION(rcControlsConfig()->yaw_control_reversed)`
        // (`src/main/common/axis.h:90`): −1 oder 1, als `f32` multipliziert.
        self.rate_dps = yaw_rate_dps * if reversed { -1.0 } else { 1.0 };
        self.yaw_active = true;
    }

    /// TASK_MAGHOLD: Kurs halten ohne Positionsregelung dahinter. `interval_us`
    /// kommt von `task_interval_us(…, 10_000)`; 10_000 µs ist `TASK_PERIOD_HZ(100)`
    /// mit `HEADING_HOLD_TASK_RATE_HZ` = 100 (`src/main/flight/autopilot_multirotor.h:84`).
    /// C: `updateHeadingHold` (`src/main/flight/autopilot_multirotor.c:942`)
    pub fn heading_hold(
        &mut self,
        interval_us: u32,
        sh: &Shared,
        cfg: &AutopilotConfig,
        reversed: bool,
        heading_valid: bool,
    ) {
        // positionControl() regelt den Kurs schon, wenn Positions halten oder eine
        // Rettung läuft; dann steht dieser Task zurück. Ein doppelter Aufruf von
        // updateYawControl() pro Zyklus würde Anlauframpe und Gyro-Dämpfung
        // verdoppeln.
        if sh.in_mode(mode::POS_HOLD) || sh.in_mode(mode::GPS_RESCUE) {
            return;
        }
        let dt = us_to_interval(interval_us);
        self.update(dt, sh, cfg, reversed, heading_valid);
    }

    /// Grad/s. C: `autopilotGetYawRate` (`src/main/flight/autopilot_multirotor.c:735`)
    pub fn rate(&self) -> f32 {
        self.rate_dps
    }

    /// C: `autopilotYawControlActive` (`src/main/flight/autopilot_multirotor.c:740`).
    /// `apYawActive` frisch ein 100-Hz-Task auf, die Rate wird aber je Empfängerframe
    /// gelesen und die Betriebsarten-Flags können dazwischen längst gelöscht sein.
    /// Ohne die erneute Prüfung würde der Regler bis zu eine Taskperiode nach dem
    /// Ausschalten noch aktiv aussehen und eine veraltete Rate einspeisen.
    pub fn active(&self, sh: &Shared) -> bool {
        self.yaw_active
            && (sh.in_mode(mode::AUTOPILOT)
                || sh.in_mode(mode::POS_HOLD)
                || sh.in_mode(mode::MAG)
                || sh.in_mode(mode::GPS_RESCUE))
    }
}
