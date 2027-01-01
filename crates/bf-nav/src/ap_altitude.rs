// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/autopilot_multirotor.{c,h}
//! Gas für eine Zielhöhe und die Landung mit fallender Sinkrate.
//!
//! Ein Durchlauf entspricht `runAltitudeControl`: PID auf den Höhenfehler mit
//! reduziertem I-Anteil bei großen Fehlern, D-Verstärkung bei hoher
//! Steigrate, Schwebegas-Offset, Neigungskompensation und Begrenzung auf den
//! Gasweg. Die Landung (`autopilotLand`) senkt die Zielhöhe mit einer von der
//! Höhe abhängigen Sinkrate und reicht sie durch denselben Regler.
//!
//! `USE_WING` und `USE_FLIGHT_PLAN` sind auf allen Boards aus; die `#ifdef`-Zweige
//! dafür und `DEBUG_SET` entfallen. Position und Gierwinkel des Autopiloten
//! gehören nicht hierher (T-1552, T-1554).

use bf_common::maths::scale_rangef;
use bf_config::gen_pg::AutopilotConfig;

use crate::input::{Estimate, UP};

/// C: `ALTITUDE_P_SCALE` (`src/main/flight/autopilot_multirotor.c:112`)
const ALTITUDE_P_SCALE: f32 = 0.018;
/// C: `ALTITUDE_I_SCALE` (`src/main/flight/autopilot_multirotor.c:113`)
const ALTITUDE_I_SCALE: f32 = 0.005;
/// C: `ALTITUDE_D_SCALE` (`src/main/flight/autopilot_multirotor.c:114`)
const ALTITUDE_D_SCALE: f32 = 0.03;
/// C: `ALTITUDE_A_SCALE` (`src/main/flight/autopilot_multirotor.c:115`)
const ALTITUDE_A_SCALE: f32 = 0.006;
/// C: `ALTITUDE_F_SCALE` (`src/main/flight/autopilot_multirotor.c:116`)
const ALTITUDE_F_SCALE: f32 = 0.02;
/// C: `ALTITUDE_VEL_CMD_MAX_DEFAULT_CM_S` (`src/main/flight/autopilot_multirotor.c:117`)
const ALTITUDE_VEL_CMD_MAX_DEFAULT_CM_S: f32 = 1500.0;
/// C: `ALTITUDE_I_LIMIT` (`src/main/flight/autopilot_multirotor.c:118`)
const ALTITUDE_I_LIMIT: f32 = 150.0;

/// C: `AP_HOVER_THROTTLE_CAPTURE_MIN` (`src/main/flight/autopilot_multirotor.c:170`)
const AP_HOVER_THROTTLE_CAPTURE_MIN: u16 = 1100;
/// C: `AP_HOVER_THROTTLE_CAPTURE_MAX` (`src/main/flight/autopilot_multirotor.c:171`)
const AP_HOVER_THROTTLE_CAPTURE_MAX: u16 = 1700;
/// C: `AP_HOVER_THROTTLE_DEFAULT` (`src/main/flight/autopilot_multirotor.h:30`)
const AP_HOVER_THROTTLE_DEFAULT: u16 = 1275;

/// C: `AP_TASK_INTERVAL_MIN_DIVIDER` (`src/main/flight/autopilot_multirotor.c:289`)
const AP_TASK_INTERVAL_MIN_DIVIDER: u32 = 4;
/// C: `AP_TASK_INTERVAL_MAX_MULTIPLIER` (`src/main/flight/autopilot_multirotor.c:290`)
const AP_TASK_INTERVAL_MAX_MULTIPLIER: u32 = 4;

/// C: `LANDING_PROFILE_LOW_CM` (`src/main/flight/autopilot_multirotor.c:1540`)
const LANDING_PROFILE_LOW_CM: f32 = 1000.0;
/// C: `LANDING_PROFILE_HIGH_CM` (`src/main/flight/autopilot_multirotor.c:1541`)
const LANDING_PROFILE_HIGH_CM: f32 = 5000.0;
/// C: `LANDING_REQUEST_TIMEOUT_US` (`src/main/flight/autopilot_multirotor.c:1542`)
const LANDING_REQUEST_TIMEOUT_US: i32 = 100_000;

/// C: `PWM_RANGE_MIN` (`src/main/rx/rx.h:33`)
const PWM_RANGE_MIN: i32 = 1000;
/// C: `PWM_RANGE_MAX` (`src/main/rx/rx.h:34`)
const PWM_RANGE_MAX: i32 = 2000;
/// C: `PWM_RANGE` (`src/main/rx/rx.h:35`)
const PWM_RANGE: i32 = PWM_RANGE_MAX - PWM_RANGE_MIN;

/// C: `constrainf` (`src/main/common/maths.h:185`). Wie in C, nicht `f32::clamp`:
/// Bei `low > high` liefert C `low` für `amt < low` und sonst `high`; das kann
/// bei Werten aus der Einstellung vorkommen.
fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: `constrain` (`src/main/common/maths.h:175`), ganzzahlig, wie [`constrainf`].
fn constrain_i32(amt: i32, low: i32, high: i32) -> i32 {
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

/// C: `rcThrottleToUs` (`src/main/rx/rx.h:121`)
fn rc_throttle_to_us(throttle: f32) -> f32 {
    PWM_RANGE_MIN as f32 + throttle * PWM_RANGE as f32
}

/// Gemessener Abstand der Aufrufe, begrenzt auf ein Viertel bis das Vierfache
/// der Nennzeit. 0 oder negativ ergibt die Nennzeit (noch keine Messung).
/// C: `autopilotTaskIntervalUs` (`src/main/flight/autopilot_multirotor.c:292`)
pub fn task_interval_us(measured_us: i32, nominal_us: u32) -> u32 {
    let mut interval_us = measured_us;
    if interval_us <= 0 {
        interval_us = nominal_us as i32;
    }
    constrain_i32(
        interval_us,
        (nominal_us / AP_TASK_INTERVAL_MIN_DIVIDER) as i32,
        nominal_us.wrapping_mul(AP_TASK_INTERVAL_MAX_MULTIPLIER) as i32,
    ) as u32
}

/// Sinkraten der Landung. C: `landingProfile_t`
/// (`src/main/flight/autopilot_multirotor.h:58`)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LandingProfile {
    /// Sinkrate am unteren Ende des Profils und darunter. C: `touchdownRateCmS`
    pub touchdown_cm_s: f32,
    /// Sinkrate am oberen Ende und darüber. C: `maxRateCmS`
    pub max_cm_s: f32,
}

/// Eingaben eines Durchlaufs.
#[derive(Clone, Copy)]
pub struct AltInputs<'a> {
    pub now_us: u32,
    /// Höhe, Steigrate und Beschleunigung: Achse `UP`
    pub est: &'a Estimate,
    /// C: `getCosTiltAngle()`
    pub cos_tilt: f32,
    pub cfg: &'a AutopilotConfig,
    /// C: `rxConfig()->mincheck`
    pub mincheck: u16,
}

/// Landung: Zielhöhe, letzter Auftrag und ob einer läuft.
/// C: `landing` (`src/main/flight/autopilot_multirotor.c:172`)
#[derive(Clone, Copy, Debug, Default)]
struct Landing {
    /// C: `landing.targetAltitudeCm`
    target_altitude_cm: f32,
    /// C: `landing.lastRequestUs`
    last_request_us: u32,
    /// C: `landing.requested`
    requested: bool,
}

/// Höhenregler mit Schwebegas und Landung.
/// C: die `static`-Variablen für die Höhe in `src/main/flight/autopilot_multirotor.c`.
#[derive(Clone, Debug)]
pub struct AltitudeControl {
    /// C: `altitudeKp`, aus `autopilotInit` (`src/main/flight/autopilot_multirotor.c:357`)
    altitude_kp: f32,
    /// C: `altitudeKi` (`src/main/flight/autopilot_multirotor.c:358`)
    altitude_ki: f32,
    /// C: `altitudeKd` (`src/main/flight/autopilot_multirotor.c:359`)
    altitude_kd: f32,
    /// C: `altitudeKa` (`src/main/flight/autopilot_multirotor.c:360`)
    altitude_ka: f32,
    /// C: `altitudeKf` (`src/main/flight/autopilot_multirotor.c:361`)
    altitude_kf: f32,
    /// C: `altHoldCapturedHoverPwm` (`src/main/flight/autopilot_multirotor.c:173`)
    pub captured_hover_pwm: u16,
    /// C: `landing`
    landing: Landing,
    /// C: `altitudeI` (`src/main/flight/autopilot_multirotor.c:178`)
    pub altitude_i: f32,
    /// C: `throttleOut` (`src/main/flight/autopilot_multirotor.c:179`)
    throttle_out: f32,
}

impl AltitudeControl {
    /// C: der Teil für die Höhe in `autopilotInit`
    /// (`src/main/flight/autopilot_multirotor.c:349`). Rechnet die Verstärkungen
    /// aus der Einstellung aus und merkt sie sich; spätere Änderungen der
    /// Einstellung wirken erst nach dem Neustart. `hoverThrottle`, `throttleMin`,
    /// `throttleMax` und `landingAltitudeM` liest C dagegen bei jedem Aufruf.
    pub fn new(cfg: &AutopilotConfig) -> Self {
        Self {
            altitude_kp: cfg.altitudeP as f32 * ALTITUDE_P_SCALE,
            altitude_ki: cfg.altitudeI as f32 * ALTITUDE_I_SCALE,
            altitude_kd: cfg.altitudeD as f32 * ALTITUDE_D_SCALE,
            altitude_ka: cfg.altitudeA as f32 * ALTITUDE_A_SCALE,
            altitude_kf: cfg.altitudeF as f32 * ALTITUDE_F_SCALE,
            captured_hover_pwm: 0,
            landing: Landing::default(),
            altitude_i: 0.0,
            throttle_out: 0.0,
        }
    }

    /// C: `resetAltitudeControl` (`src/main/flight/autopilot_multirotor.c:387`)
    pub fn reset(&mut self) {
        self.landing.requested = false;
        self.altitude_i = 0.0;
        self.throttle_out = 0.0;
    }

    /// C: `autopilotGetEffectiveHoverThrottlePwm`
    /// (`src/main/flight/autopilot_multirotor.c:394`)
    pub fn hover_pwm(&self, cfg: &AutopilotConfig) -> u16 {
        if cfg.hoverThrottle != 0 {
            return cfg.hoverThrottle;
        }
        if self.captured_hover_pwm != 0 {
            return self.captured_hover_pwm;
        }
        AP_HOVER_THROTTLE_DEFAULT
    }

    /// C: `autopilotCaptureHoverThrottleForAltHold`
    /// (`src/main/flight/autopilot_multirotor.c:406`).
    /// `throttle`: `rcCommand[THROTTLE]`.
    pub fn capture_hover(&mut self, cfg: &AutopilotConfig, throttle: f32) {
        if cfg.hoverThrottle != 0 {
            self.captured_hover_pwm = 0;
            return;
        }
        let us = constrainf(
            rc_throttle_to_us(throttle),
            AP_HOVER_THROTTLE_CAPTURE_MIN as f32,
            AP_HOVER_THROTTLE_CAPTURE_MAX as f32,
        );
        self.captured_hover_pwm = libm::rintf(us) as i32 as u16;
    }

    /// C: `autopilotClearAltHoldHoverThrottle`
    /// (`src/main/flight/autopilot_multirotor.c:415`)
    pub fn clear_hover(&mut self) {
        self.captured_hover_pwm = 0;
    }

    /// C: `altitudeControl` (`src/main/flight/autopilot_multirotor.c:490`).
    /// Beendet eine laufende Landung.
    pub fn control(
        &mut self,
        inp: &AltInputs,
        target_cm: f32,
        interval_us: u32,
        target_velocity: f32,
        velocity_limit: f32,
    ) {
        self.landing.requested = false;
        self.run(inp, target_cm, interval_us, target_velocity, velocity_limit);
    }

    /// C: `autopilotLand` (`src/main/flight/autopilot_multirotor.c:1565`).
    /// Läuft keine Landung (Pause, `control` dazwischen, Timeout), startet sie
    /// neu von `start_cm`; sonst führt jeder Aufruf die begonnene fort.
    pub fn land(
        &mut self,
        inp: &AltInputs,
        profile: &LandingProfile,
        start_cm: f32,
        interval_us: u32,
    ) {
        if !self.is_landing(inp.now_us) {
            self.landing.target_altitude_cm = start_cm;
        }
        self.landing.requested = true;
        self.landing.last_request_us = inp.now_us;

        let rate_cm_s = landing_descent_rate_cm_s(profile, self.landing.target_altitude_cm);
        self.landing.target_altitude_cm -= rate_cm_s * us_to_interval(interval_us);
        self.run(
            inp,
            self.landing.target_altitude_cm,
            interval_us,
            -rate_cm_s,
            profile.max_cm_s,
        );
    }

    /// C: `autopilotIsLanding` (`src/main/flight/autopilot_multirotor.c:1551`).
    /// Frischt den Auftrag auf: älter als `LANDING_REQUEST_TIMEOUT_US` verwirft
    /// ihn, wie in C auch ohne neuen Aufruf.
    pub fn is_landing(&mut self, now_us: u32) -> bool {
        if self.landing.requested {
            // C: `cmpTimeUs(micros(), landing.lastRequestUs)`
            let request_age_us = now_us.wrapping_sub(self.landing.last_request_us) as i32;
            self.landing.requested = (0..LANDING_REQUEST_TIMEOUT_US).contains(&request_age_us);
        }
        self.landing.requested
    }

    /// C: `autopilotLandingTargetAltitudeCm`
    /// (`src/main/flight/autopilot_multirotor.c:1560`)
    pub fn landing_target_cm(&self) -> f32 {
        self.landing.target_altitude_cm
    }

    /// 0 bis 1. C: `getAutopilotThrottle`
    /// (`src/main/flight/autopilot_multirotor.c:1578`)
    pub fn throttle(&self) -> f32 {
        self.throttle_out
    }

    /// C: `runAltitudeControl` (`src/main/flight/autopilot_multirotor.c:420`)
    fn run(
        &mut self,
        inp: &AltInputs,
        target_altitude_cm: f32,
        task_interval_us: u32,
        target_altitude_vel_cm_s: f32,
        vel_limit_cm_s: f32,
    ) {
        let cfg = inp.cfg;
        let task_interval_s = us_to_interval(task_interval_us);
        // PID-Regler auf den Höhenfehler
        let current_altitude_cm = inp.est.position[UP];
        let vertical_acceleration = inp.est.acceleration[UP];
        let vertical_velocity = inp.est.velocity[UP];
        let altitude_error_cm = target_altitude_cm - current_altitude_cm;
        // Nicht zu viel iTerm bei großen Überschwingern aufbauen (>2m Fehler)
        let iterm_relax = if libm::fabsf(altitude_error_cm) < 200.0 {
            1.0
        } else {
            0.1
        };
        self.altitude_i += altitude_error_cm * self.altitude_ki * iterm_relax * task_interval_s;
        self.altitude_i = constrainf(self.altitude_i, -ALTITUDE_I_LIMIT, ALTITUDE_I_LIMIT);
        let vel_max = if vel_limit_cm_s > 1.0 {
            vel_limit_cm_s
        } else {
            ALTITUDE_VEL_CMD_MAX_DEFAULT_CM_S
        };
        // P wird von D entgegengewirkt, darum stellt sich der Steigflug dort ein,
        // wo P + D = 0 ist, also bei errorCm * Kp / Kd. P auf den Beitrag zu
        // begrenzen, den D bei velMax leistet, macht diesen Punkt genau velMax —
        // ohne das hätte die Geschwindigkeitsgrenze keine Autorität über den
        // Steigflug. Ist D aus, gibt es nichts, gegen das P anlaufen könnte:
        // dann bleibt P unangetastet.
        let mut altitude_p = altitude_error_cm * self.altitude_kp;
        if self.altitude_kd > 0.0 {
            let altitude_p_limit = vel_max * self.altitude_kd;
            altitude_p = constrainf(altitude_p, -altitude_p_limit, altitude_p_limit);
        }
        let target_vertical_velocity = constrainf(target_altitude_vel_cm_s, -vel_max, vel_max);
        let mut d_boost = 1.0f32;
        let boost_threshold = 500.0f32; // 5m/s
        let abs_vertical_velocity = libm::fabsf(vertical_velocity);
        if abs_vertical_velocity > boost_threshold {
            let ratio = abs_vertical_velocity / boost_threshold;
            d_boost = (3.0 * ratio - 2.0) / ratio; // 1 bei 5m/s, 2 bei 10m/s...
        }
        let altitude_d = -vertical_velocity * self.altitude_kd * d_boost;
        let altitude_a = -vertical_acceleration * self.altitude_ka;
        let altitude_f = target_vertical_velocity * self.altitude_kf;

        let hover_offset = self.hover_pwm(cfg) as f32 - PWM_RANGE_MIN as f32;

        let mut throttle_offset =
            altitude_p + self.altitude_i + altitude_d + altitude_a + altitude_f + hover_offset;

        // Neigungskompensation und Begrenzung
        let tilt_multiplier = 1.0 / libm::fmaxf(inp.cos_tilt, 0.5);
        throttle_offset *= tilt_multiplier;

        let mut new_throttle = PWM_RANGE_MIN as f32 + throttle_offset;
        new_throttle = constrainf(new_throttle, cfg.throttleMin as f32, cfg.throttleMax as f32);

        // C: `MAX(rxConfig()->mincheck, PWM_RANGE_MIN)`, ganzzahlig verglichen
        let src_from = i32::from(inp.mincheck).max(PWM_RANGE_MIN) as f32;
        self.throttle_out = scale_rangef(new_throttle, src_from, PWM_RANGE_MAX as f32, 0.0, 1.0);
        self.throttle_out = constrainf(self.throttle_out, 0.0, 1.0);
    }
}

/// C: `landingDescentRateCmS` (`src/main/flight/autopilot_multirotor.c:1544`)
fn landing_descent_rate_cm_s(profile: &LandingProfile, altitude_cm: f32) -> f32 {
    scale_rangef(
        constrainf(altitude_cm, LANDING_PROFILE_LOW_CM, LANDING_PROFILE_HIGH_CM),
        LANDING_PROFILE_LOW_CM,
        LANDING_PROFILE_HIGH_CM,
        profile.touchdown_cm_s,
        profile.max_cm_s,
    )
}

/// C: `isBelowLandingAltitude` (`src/main/flight/autopilot_multirotor.c:1535`)
pub fn below_landing_altitude(est: &Estimate, cfg: &AutopilotConfig) -> bool {
    est.position[UP] < 100.0 * cfg.landingAltitudeM as f32
}
