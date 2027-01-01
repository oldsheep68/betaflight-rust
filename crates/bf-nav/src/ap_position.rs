// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/autopilot_multirotor.c
//! Position halten und bremsen: aus Position und Geschwindigkeit die Neigung.
//!
//! Ein Durchlauf entspricht `positionControl`: ein einheitliches abstandsbasiertes
//! PIDAF-Gesetz für alle Betriebsarten. Die Art wählt `xySelectMode` aus den vier
//! verbleibenden Modi — ohne Flugplan ist `ap.navActive` immer `false`:
//! SETTLED_HOLD (Punkt halten, gegen Wind integrieren), BRAKING (auf einen
//! erfassten Punkt abbremsen), STICK_VELOCITY (Knüppelgeschwindigkeit fliegen,
//! virtueller Abstand aus dem Geschwindigkeitsfehler) und RESCUE_VELOCITY (GPS
//! Rescue folgen, der Zielpunkt wandert mit). Der Zaun (`sanityCheckDistance`)
//! schützt vor einer davonlaufenden Schätzung: kurze Ausreisser halten den alten
//! Winkel, dauerhafte lösen ein einmaliges Neu-Ankern aus, danach waagrecht und
//! Fehler. Bremsen endet durch Stillstand, durch Umkehr der Geschwindigkeit oder
//! nach `BRAKING_TIMEOUT_S`.
//!
//! Entfallen ohne Flugplan: alle Nav-Zweige, `seedFeedforward`, `buildupClamped`,
//! `forceLevelPark`, `apStatusFlags` und `DEBUG_SET`. `previousVelocity` schreibt
//! C nur und liest es nie, darum fehlt es hier. Den Gierregler führt der Aufrufer
//! als [`YawControl`]; [`PositionControl::update`] ruft ihn wie C `updateYawControl`
//! auf und stellt ihn auf den Fehlerpfaden wie C `disableYawControl` ab.

use bf_common::filter::{pt3_filter_gain, Pt3Filter};
use bf_common::vector::Vector2;
use bf_config::gen_pg::AutopilotConfig;
use bf_flight::shared::{mode, Shared, PITCH, ROLL, YAW};

use crate::ap_yaw::YawControl;
use crate::input::{Estimate, EAST, NORTH};

/// C: `XY_DISTANCE_SCALE` (`src/main/flight/autopilot_multirotor.c:125`)
const XY_DISTANCE_SCALE: f32 = 0.004;
/// C: `XY_DISTANCE_I_SCALE` (`src/main/flight/autopilot_multirotor.c:126`)
const XY_DISTANCE_I_SCALE: f32 = 0.00017;
/// C: `XY_VELOCITY_SCALE` (`src/main/flight/autopilot_multirotor.c:127`)
const XY_VELOCITY_SCALE: f32 = 0.01;
/// C: `XY_ACCEL_SCALE` (`src/main/flight/autopilot_multirotor.c:128`)
const XY_ACCEL_SCALE: f32 = 0.0015;
/// C: `XY_F_SCALE` (`src/main/flight/autopilot_multirotor.c:129`)
const XY_F_SCALE: f32 = 0.0001;
/// C: `XY_DRAG_SCALE` (`src/main/flight/autopilot_multirotor.c:130`)
const XY_DRAG_SCALE: f32 = 0.0002;
/// C: `BRAKING_EXIT_SPEED_MIN` (`src/main/flight/autopilot_multirotor.c:131`)
const BRAKING_EXIT_SPEED_MIN: f32 = 1.0;
/// C: `BRAKING_TIMEOUT_S` (`src/main/flight/autopilot_multirotor.c:132`)
const BRAKING_TIMEOUT_S: f32 = 1.2;
/// C: `SANITY_CHECK_DISTANCE` (`src/main/flight/autopilot_multirotor.c:134`)
const SANITY_CHECK_DISTANCE: f32 = 2000.0;
/// C: `SANITY_VIOLATION_LATCH_S` (`src/main/flight/autopilot_multirotor.c:140`)
const SANITY_VIOLATION_LATCH_S: f32 = 1.0;
/// C: `SANITY_RETRY_REPLENISH_S` (`src/main/flight/autopilot_multirotor.c:144`)
const SANITY_RETRY_REPLENISH_S: f32 = 10.0;
/// C: `ERROR_DISTANCE_LIMIT` (`src/main/flight/autopilot_multirotor.c:145`)
const ERROR_DISTANCE_LIMIT: f32 = 2000.0;
/// C: `POSITION_I_LIMIT` (`src/main/flight/autopilot_multirotor.c:151`)
const POSITION_I_LIMIT: f32 = 2000.0;
/// C: `POSHOLD_TASK_RATE_HZ` (`src/main/flight/autopilot_multirotor.c:106`)
const POSHOLD_TASK_RATE_HZ: f32 = 100.0;
/// C: `pitchForwardOverride` reicht 35 Grad durch (`src/main/flight/autopilot_multirotor.c:528`)
const PITCH_FORWARD_DEG: f32 = 35.0;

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

/// C: `MIN`-Makro (`src/main/common/maths.h:51`): `_a < _b ? _a : _b`, auch bei NaN.
fn c_min(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}

/// C: `MAX`-Makro (`src/main/common/maths.h:58`): `_a > _b ? _a : _b`, auch bei NaN.
fn c_max(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

/// C: `US_TO_INTERVAL` (`src/main/common/maths.h:75`)
fn us_to_interval(us: u32) -> f32 {
    us as f32 * 1e-6
}

/// C: `DECIDEGREES_TO_RADIANS` (`src/main/common/maths.h:43`)
#[allow(clippy::excessive_precision)] // Literal wie in C
fn decidegrees_to_radians(angle: i16) -> f32 {
    angle as f32 / 10.0 * 0.0174532925
}

/// C: `vector2Norm` (`src/main/common/vector.c:83`) auf einem EF-Paar (Ost, Nord).
fn vector2_norm(v: [f32; 2]) -> f32 {
    Vector2 {
        x: v[EAST],
        y: v[NORTH],
    }
    .norm()
}

/// C: `posPidLpfGain` (`src/main/flight/autopilot_multirotor.c:305`)
fn pos_pid_lpf_gain(cfg: &AutopilotConfig, dt_s: f32) -> f32 {
    // Default 30 ist 3 Hz, Bereich 1 bis 5 Hz
    let cutoff_hz = libm::fmaxf(cfg.positionCutoff as f32 * 0.1, 0.1);
    pt3_filter_gain(cutoff_hz, dt_s)
}

/// C: `calculateSanityCheckDistance` (`src/main/flight/autopilot_multirotor.c:554`)
fn calculate_sanity_check_distance(est: &Estimate) -> f32 {
    let speed_cm_s = vector2_norm([est.velocity[EAST], est.velocity[NORTH]]);
    // 20-m-Untergrenze, skaliert über 10 m/s hinaus
    libm::fmaxf(SANITY_CHECK_DISTANCE, speed_cm_s * 2.0)
}

/// C: `xyAnchorMode_e` (`src/main/flight/autopilot_multirotor.c:217`)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Anchor {
    /// Virtueller Abstandsfehler, aus dem Geschwindigkeitsfehler integriert
    Off,
    /// Realer Abstandsfehler: targetPosition - currentPosition
    Hold,
}

/// C: `xyIntegralPolicy_e` (`src/main/flight/autopilot_multirotor.c:221`).
/// `I_ZERO` fehlt: es setzen nur die Nav-Modi, die ohne Flugplan entfallen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum IPolicy {
    /// Abstandsfehler integrieren (settled hold, hält gegen Wind)
    Accumulate,
    /// Integral behalten, nicht aufsummieren (Knüppel aktiv, Bremsen)
    Freeze,
}

/// C: `xyControlMode_e` (`src/main/flight/autopilot_multirotor.c:228`), ohne die Nav-Arten.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    SettledHold,
    Braking,
    StickVelocity,
    RescueVelocity,
}

/// C: `xyStepResult_e` (`src/main/flight/autopilot_multirotor.c:240`)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Continue,
    HoldPrevious,
    FenceTripped,
}

/// Eingaben eines Durchlaufs.
#[derive(Clone, Copy)]
pub struct PosInputs<'a> {
    pub est: &'a Estimate,
    pub sh: &'a Shared,
    pub cfg: &'a AutopilotConfig,
    /// `task_interval_us(…, 10_000)`
    pub interval_us: u32,
    /// für `YawControl::update`
    pub yaw_reversed: bool,
    pub heading_valid: bool,
}

/// Positionsregler der Ebene: Halten, Bremsen, Knüppel, Rescue.
/// C: die `static`-Variablen für die Ebene in `src/main/flight/autopilot_multirotor.c`
/// (`:185-202`, `:248-281`, `:303`) und `autopilotAngle` (`:275`).
#[derive(Clone, Debug)]
pub struct PositionControl {
    /// C: `xyPid.Kp`, aus `autopilotInit` (`src/main/flight/autopilot_multirotor.c:363`)
    kp: f32,
    /// C: `xyPid.Ki` (`:364`)
    ki: f32,
    /// C: `xyPid.Kd` (`:365`)
    kd: f32,
    /// C: `xyPid.Ka` (`:366`)
    ka: f32,
    /// C: `xyPid.Kf` (`:367`)
    kf: f32,
    /// C: `xyKDrag` (`:368`): unter D bleiben, damit die Dämpfung nie kippt
    k_drag: f32,
    /// C: `ap.maxAngle`, aus `autopilotInit` (`:352`)
    max_angle: f32,
    /// C: `targetPosition` (`:185`)
    target_position: [f32; 2],
    /// C: `targetVelocity` (`:186`)
    target_velocity: [f32; 2],
    /// C: `previousTargetVelocity` (`:187`)
    previous_target_velocity: [f32; 2],
    /// C: `posHoldStartPosition` (`:188`)
    pos_hold_start_position: [f32; 2],
    /// C: `distanceError` (`:189`)
    distance_error: [f32; 2],
    /// C: `distanceErrorIntegral` (`:191`)
    distance_error_integral: [f32; 2],
    /// C: `posNoisyPidsLpf` (`:194`): glättet F, den rauschendsten Term
    pos_noisy_pids_lpf: [Pt3Filter; 2],
    /// C: `posLpfDtS` (`:303`): Intervall, für das die F-Filterverstärkung steht
    pos_lpf_dt_s: f32,
    /// C: `isPositionHeld` (`:196`). `resetPositionControl` löscht es in C nicht;
    /// ohne Flugplan wird es nach dem ersten Durchlauf nie wieder falsch.
    is_position_held: bool,
    /// C: `abortNavRequested` (`:198`)
    abort_nav_requested: bool,
    /// C: `headingRecovery` (`:199`)
    heading_recovery: bool,
    /// C: `headingRecoveryPitchDeg` (`:200`)
    heading_recovery_pitch_deg: f32,
    /// C: `wasAngleSaturated` (`:202`)
    was_angle_saturated: bool,
    /// C: `ap.sanityCheckDistance` (`:249`)
    sanity_check_distance: f32,
    /// C: `ap.sanityViolationS` (`:250`)
    sanity_violation_s: f32,
    /// C: `ap.violationFreeS` (`:251`)
    violation_free_s: f32,
    /// C: `ap.sanityRetryUsed` (`:252`): ein automatisches Neu-Ankern je gesundem Abschnitt
    sanity_retry_used: bool,
    /// C: `ap.sticksActive` (`:253`)
    sticks_active: bool,
    /// C: `ap.wasSticksActive` (`:254`)
    was_sticks_active: bool,
    /// C: `ap.speedXY` (`:256`): horizontale Grundgeschwindigkeit dieses Durchlaufs
    speed_xy: f32,
    /// C: `ap.speedTrendCmS` (`:257`): ~0,5-s-Tiefpass von speedXY
    speed_trend_cm_s: f32,
    /// C: `ap.speedSlowing` (`:258`)
    speed_slowing: bool,
    /// C: `ap.isPosHoldBraking` (`:259`)
    is_pos_hold_braking: bool,
    /// C: `ap.brakingTimeS` (`:260`)
    braking_time_s: f32,
    /// C: `ap.brakingEntryDirection` (`:261`): Geschwindigkeitsrichtung beim Bremsenbeginn
    braking_entry_direction: [f32; 2],
    /// C: `ap.brakingExitSpeed` (`:262`)
    braking_exit_speed: f32,
    /// C: `autopilotAngle` (`:275`): Roll, Nick in Grad
    angle: [f32; 2],
}

impl PositionControl {
    /// C: der Teil für die Ebene in `autopilotInit`
    /// (`src/main/flight/autopilot_multirotor.c:349`). Rechnet die Verstärkungen
    /// aus der Einstellung aus und initialisiert die F-Filter wie `initPidLpfs`
    /// (`:318`) auf die Nennzeit; spätere Änderungen der Einstellung wirken erst
    /// nach dem Neustart. `stopThreshold`, `maxVelocity` und `positionCutoff`
    /// liest C dagegen bei jedem Aufruf live.
    pub fn new(cfg: &AutopilotConfig) -> Self {
        let kd = cfg.positionD as f32 * XY_VELOCITY_SCALE;
        let pos_lpf_dt_s = 1.0 / POSHOLD_TASK_RATE_HZ;
        let k = pos_pid_lpf_gain(cfg, pos_lpf_dt_s);
        Self {
            kp: cfg.positionP as f32 * XY_DISTANCE_SCALE,
            ki: cfg.positionI as f32 * XY_DISTANCE_I_SCALE,
            kd,
            ka: cfg.positionA as f32 * XY_ACCEL_SCALE,
            kf: cfg.positionF as f32 * XY_F_SCALE,
            k_drag: libm::fminf(cfg.velocityDragCoeff as f32 * XY_DRAG_SCALE, 0.5 * kd),
            max_angle: cfg.maxAngle as f32,
            target_position: [0.0; 2],
            target_velocity: [0.0; 2],
            previous_target_velocity: [0.0; 2],
            pos_hold_start_position: [0.0; 2],
            distance_error: [0.0; 2],
            distance_error_integral: [0.0; 2],
            pos_noisy_pids_lpf: [Pt3Filter::new(k), Pt3Filter::new(k)],
            pos_lpf_dt_s,
            is_position_held: false,
            abort_nav_requested: false,
            heading_recovery: false,
            heading_recovery_pitch_deg: 0.0,
            was_angle_saturated: false,
            sanity_check_distance: SANITY_CHECK_DISTANCE,
            sanity_violation_s: 0.0,
            violation_free_s: 0.0,
            sanity_retry_used: false,
            sticks_active: false,
            was_sticks_active: false,
            speed_xy: 0.0,
            speed_trend_cm_s: 0.0,
            speed_slowing: false,
            is_pos_hold_braking: false,
            braking_time_s: 0.0,
            braking_entry_direction: [0.0; 2],
            braking_exit_speed: 0.0,
            angle: [0.0; 2],
        }
    }

    /// Beginn. Der Aufrufer hat vorher `positionEstimatorEnableXY(true)` erledigt
    /// (war die Schätzung aus, steht sie danach auf 0) und ruft danach
    /// `YawControl::disable`. C: `resetPositionControl`
    /// (`src/main/flight/autopilot_multirotor.c:626`), ohne `positionNavReset`
    /// (entfällt ohne Flugplan) und die Anzeige-Flags. Wie in C bleiben das
    /// Integral der F-Filter, `isPositionHeld`, der Winkel und der
    /// Geschwindigkeitstrend stehen; `init_hold` setzt das Bremsen.
    pub fn reset(&mut self, est: &Estimate, cfg: &AutopilotConfig) {
        self.abort_nav_requested = false;
        self.heading_recovery = false;
        self.sticks_active = false;
        self.was_sticks_active = false;
        self.was_angle_saturated = false;
        self.sanity_check_distance = calculate_sanity_check_distance(est);
        self.sanity_violation_s = 0.0;
        self.violation_free_s = 0.0;
        self.sanity_retry_used = false;
        self.init_hold(est, cfg);
        self.distance_error_integral = [0.0; 2];
    }

    /// C: `initPositionHold` (`src/main/flight/autopilot_multirotor.c:592`).
    /// Löscht das Integral nicht, um seine Wind-Gegenwehr zwischen kurzen
    /// Knüppeleingaben zu behalten; setzt `targetVelocity` und
    /// `previousTargetVelocity` auf 0 und aktiviert das Bremsen.
    pub fn init_hold(&mut self, est: &Estimate, cfg: &AutopilotConfig) {
        self.update_position_hold_target(est);
        self.distance_error = [0.0; 2];
        self.set_braking_mode(est, cfg);
        self.target_velocity = [0.0; 2];
        self.previous_target_velocity = [0.0; 2];
    }

    /// C: `positionControlReanchor` (`src/main/flight/autopilot_multirotor.c:608`).
    /// Ankern an der aktuellen Position über den normalen Brems-Einstieg.
    pub fn reanchor(&mut self, est: &Estimate, cfg: &AutopilotConfig) {
        self.init_hold(est, cfg);
        self.sanity_check_distance = calculate_sanity_check_distance(est);
        self.sanity_violation_s = 0.0;
        self.violation_free_s = 0.0;
    }

    /// C: `setSticksActiveStatus` (`src/main/flight/autopilot_multirotor.c:503`)
    pub fn set_sticks_active(&mut self, on: bool) {
        self.sticks_active = on;
    }

    /// Ost, Nord in cm/s. `abort`: Regler meldet Fehler.
    /// C: `setTargetVelocity` (`src/main/flight/autopilot_multirotor.c:508`)
    pub fn set_target_velocity(&mut self, ef: [f32; 2], abort: bool) {
        self.abort_nav_requested = abort;
        self.target_velocity = ef;
    }

    /// C: `pitchForwardOverride` (`src/main/flight/autopilot_multirotor.c:528`)
    /// über `autopilotHeadingRecovery` (`:522`): Nase nach vorn mit 35 Grad Nick.
    pub fn set_pitch_forward(&mut self, on: bool) {
        self.heading_recovery = on;
        self.heading_recovery_pitch_deg = PITCH_FORWARD_DEG;
    }

    /// C: `isHeadingRecoveryActive` (`src/main/flight/autopilot_multirotor.c:533`)
    pub fn pitch_forward(&self) -> bool {
        self.heading_recovery
    }

    /// Ein Regelschritt. `false`: kann nicht halten.
    /// C: `positionControl` (`src/main/flight/autopilot_multirotor.c:1225`).
    /// Ohne Flugplan ist `ap.navActive` immer `false`; die Nav-Zweige,
    /// `seedFeedforward`, `buildupClamped`, `forceLevelPark` und `apStatusFlags`
    /// entfallen.
    pub fn update(&mut self, inp: &PosInputs, yaw: &mut YawControl) -> bool {
        let est = inp.est;
        let sh = inp.sh;
        let cfg = inp.cfg;
        let dt = us_to_interval(inp.interval_us);
        self.update_pid_lpf_gains(cfg, dt);

        if !est.valid_xy {
            yaw.disable();
            return false;
        }
        if self.abort_nav_requested {
            yaw.disable();
            self.handle_failure();
            return false;
        }
        if self.heading_recovery {
            // Kurs-/Mag-Fehler: Positions halten würde auf den verdächtigen Kurs
            // leanen und seitwärts fliegen, darum auf Angle-Mode-Selbstnivellierung
            // mit voreingestelltem Nick zurückfallen.
            yaw.disable();
            self.angle = [0.0, self.heading_recovery_pitch_deg];
            return true;
        }

        let current_position = [est.position[EAST], est.position[NORTH]];
        let velocity = [est.velocity[EAST], est.velocity[NORTH]];

        // Horizontale Grundgeschwindigkeit und ihr ~0,5-s-Trend, benutzt vom
        // Brems-Stoppdetektor und vom Zaun in der Bremsphase. "Slowing" ist
        // Geschwindigkeit unter dem eigenen Mittel (bevor es die neue Probe
        // aufnimmt): Bremsphysik gegen Flyaway.
        self.speed_xy = vector2_norm(velocity);
        self.speed_slowing = self.speed_xy < self.speed_trend_cm_s - 20.0;
        self.speed_trend_cm_s += (dt / (0.5 + dt)) * (self.speed_xy - self.speed_trend_cm_s);

        // C: `xyProcessTransitions` (`src/main/flight/autopilot_multirotor.c:953`),
        // ohne den Nav-Zweig.
        if !self.is_position_held {
            self.init_hold(est, cfg);
            self.sanity_check_distance = calculate_sanity_check_distance(est);
            self.is_position_held = true;
        }
        if self.sticks_active {
            if !self.was_sticks_active {
                self.distance_error = [0.0; 2];
                self.sanity_check_distance = calculate_sanity_check_distance(est);
                self.is_pos_hold_braking = false; // Pilot kommandiert, nicht bremsen
            }
        } else if self.was_sticks_active {
            // Knüppel gerade losgelassen: aktuellen Punkt erfassen und je nach
            // getragener Geschwindigkeit bremsen.
            self.update_position_hold_target(est);
            self.sanity_check_distance = calculate_sanity_check_distance(est);
            self.set_braking_mode(est, cfg);
        }

        // C: `xySelectMode` (`src/main/flight/autopilot_multirotor.c:983`), ohne Nav.
        let mode = if sh.in_mode(mode::GPS_RESCUE) {
            Mode::RescueVelocity
        } else if self.sticks_active {
            Mode::StickVelocity
        } else if self.is_pos_hold_braking {
            Mode::Braking
        } else {
            Mode::SettledHold
        };

        let (anchor, i_policy, step) = match mode {
            Mode::RescueVelocity => self.xy_rescue_velocity_update(dt),
            Mode::StickVelocity => self.xy_stick_velocity_update(&current_position, sh, cfg),
            Mode::Braking => self.xy_braking_update(dt, &current_position, &velocity, sh, cfg),
            Mode::SettledHold => self.xy_settled_hold_update(dt, &current_position, sh),
        };

        match step {
            // Kurzer Ausreisser: vorherigen Befehl halten, Winkel und Gierregler
            // bleiben unverändert, `wasSticksActive` auch.
            Step::HoldPrevious => return true,
            Step::FenceTripped => return self.sanity_violation_expired(est, cfg, yaw),
            Step::Continue => {}
        }

        yaw.update(dt, sh, cfg, inp.yaw_reversed, inp.heading_valid);

        self.was_sticks_active = self.sticks_active;

        let anchor_off = anchor == Anchor::Off;

        // Ein einheitliches abstandsbasiertes PIDAF-Gesetz. Die Modusunterschiede
        // stehen schon in anchor / i_policy (oben gesetzt); die Rechnung darunter ist
        // für Positions halten, Nav und Rescue dieselbe.
        let mut pid_p = [0.0; 2];
        let mut pid_i = [0.0; 2];
        let mut pid_d = [0.0; 2];
        let mut pid_a = [0.0; 2];
        let mut pid_f = [0.0; 2];
        for axis in 0..2 {
            let velocity_error = self.target_velocity[axis] - velocity[axis];
            // Aus der Kalman-Beschleunigungsschätzung von Beschleunigungssensor
            // und Ableitung der anderen Geschwindigkeitsquellen
            let acceleration = -est.acceleration[axis];

            // Abstandsfehler: real (Positionsanker) oder virtuell (Integral des
            // Geschwindigkeitsfehlers). Das virtuelle Integral trägt die
            // Reiseneigung und wächst nur gegen die Sättigungs-Anti-Windup.
            if anchor_off {
                let windup_ok =
                    !self.was_angle_saturated || (velocity_error * self.distance_error[axis]) < 0.0;
                if windup_ok {
                    self.distance_error[axis] += velocity_error * dt;
                }
            } else {
                self.distance_error[axis] = self.target_position[axis] - current_position[axis];
            }
            self.distance_error[axis] = constrainf(
                self.distance_error[axis],
                -ERROR_DISTANCE_LIMIT,
                ERROR_DISTANCE_LIMIT,
            );

            // Integral des Abstandsfehlers nach der Integral-Strategie.
            match i_policy {
                IPolicy::Accumulate => {
                    self.distance_error_integral[axis] += self.distance_error[axis] * dt;
                }
                IPolicy::Freeze => {}
            }
            self.distance_error_integral[axis] = constrainf(
                self.distance_error_integral[axis],
                -POSITION_I_LIMIT,
                POSITION_I_LIMIT,
            );

            // Feedforward-Treiber: die Änderungsrate der Zielgeschwindigkeit, pro
            // Durchlauf durch das echte Taskintervall geteilt.
            let target_vel_delta =
                (self.target_velocity[axis] - self.previous_target_velocity[axis]) / dt;
            self.previous_target_velocity[axis] = self.target_velocity[axis];

            // Geschwindigkeits-skalierte Dämpfungsverstärkung, ~2x bei 20 m/s.
            // Wirkt auf D und auf den passenden Kd-Term in F, damit das Paar bei
            // der Zielgeschwindigkeit weiter aufhebt.
            let brake_boost = 1.0 + libm::fabsf(velocity[axis]) * 0.0005;

            pid_p[axis] = self.distance_error[axis] * self.kp;
            pid_i[axis] = self.distance_error_integral[axis] * self.ki;
            // Dämpfung, minus Drag bei Geschwindigkeit
            pid_d[axis] = -velocity[axis] * self.kd * brake_boost + velocity[axis] * self.k_drag;
            pid_a[axis] = acceleration * self.ka;
            // F: Kd auf der Zielgeschwindigkeit balanciert D, damit das Paar bei
            // der Zielgeschwindigkeit aufhebt; Kf auf dem Delta ist die
            // einstellbare Beschleunigungs-Vorsteuerung.
            pid_f[axis] =
                self.target_velocity[axis] * self.kd * brake_boost + target_vel_delta * self.kf;
        }

        // Kombinieren: nur F wird geglättet, als rauschendster Term; P, I, D und
        // A laufen außerhalb des Filters. D auf roher gemessener Geschwindigkeit,
        // A auf der rohen Kalman-Beschleunigung.
        let mut pid_sum = [0.0; 2];
        for axis in 0..2 {
            let smoothed_f = self.pos_noisy_pids_lpf[axis].apply(pid_f[axis]);
            pid_sum[axis] = pid_p[axis] + pid_i[axis] + pid_d[axis] + pid_a[axis] + smoothed_f;
        }

        // Drehung aus dem Erd- ins Körperframe
        let heading_rad = decidegrees_to_radians(sh.attitude[YAW]);
        let heading_v = Vector2 {
            x: libm::sinf(heading_rad),
            y: libm::cosf(heading_rad),
        };
        let pid_sum_v = Vector2 {
            x: pid_sum[EAST],
            y: pid_sum[NORTH],
        };
        // angleV ist nach AI_ROLL/AI_PITCH indiziert: x = Roll, y = Nick.
        let angle_pitch = heading_v.dot(&pid_sum_v);
        let angle_roll = heading_v.cross(&pid_sum_v);
        let mut angle_v = Vector2 {
            x: angle_roll,
            y: angle_pitch,
        };

        let max_angle = self.max_angle;
        let mag = angle_v.norm();
        self.was_angle_saturated = mag > max_angle;
        if mag > max_angle && mag > 0.001 {
            angle_v = angle_v.scale(max_angle / mag);
        }

        self.angle = [-angle_v.x, angle_v.y];
        true
    }

    /// Roll, Nick in Grad. C: `autopilotAngle`
    /// (`src/main/flight/autopilot_multirotor.c:275`)
    pub fn angle(&self) -> [f32; 2] {
        self.angle
    }

    /// Bei ausgefallenen Sensoren waagrecht stellen. C: der Sensors-not-ok-Zweig
    /// in `updatePosHold` (`src/main/flight/pos_hold_multirotor.c:153`).
    pub fn level(&mut self) {
        self.angle = [0.0; 2];
    }

    /// C: `updatePositionHoldTarget` (`src/main/flight/autopilot_multirotor.c:496`)
    fn update_position_hold_target(&mut self, est: &Estimate) {
        let current = [est.position[EAST], est.position[NORTH]];
        self.target_position = current;
        self.pos_hold_start_position = current;
    }

    /// C: `setBrakingMode` (`src/main/flight/autopilot_multirotor.c:570`).
    /// Bremsen nur beim schnellen Start abfangen.
    fn set_braking_mode(&mut self, est: &Estimate, cfg: &AutopilotConfig) {
        let velocity = [est.velocity[EAST], est.velocity[NORTH]];
        let speed_xy = vector2_norm(velocity);

        self.is_pos_hold_braking = true;
        self.braking_time_s = 0.0;

        self.braking_exit_speed = c_max(
            BRAKING_EXIT_SPEED_MIN,
            speed_xy * cfg.stopThreshold as f32 * 0.01,
        );

        if speed_xy > BRAKING_EXIT_SPEED_MIN {
            self.braking_entry_direction[NORTH] = velocity[NORTH] / speed_xy;
            self.braking_entry_direction[EAST] = velocity[EAST] / speed_xy;
        } else {
            self.braking_entry_direction = [0.0; 2];
        }
    }

    /// C: `updatePidLpfGains` (`src/main/flight/autopilot_multirotor.c:331`).
    /// Der F-Filter schreitet einmal pro Durchlauf, darum folgt seine Verstärkung
    /// dem echten Taskintervall; nur bei über 5 % Abweichung nachstellen, ohne
    /// die Filterzustände zurückzusetzen.
    fn update_pid_lpf_gains(&mut self, cfg: &AutopilotConfig, dt_s: f32) {
        if dt_s <= 0.0 || libm::fabsf(dt_s - self.pos_lpf_dt_s) < 0.05 * self.pos_lpf_dt_s {
            return;
        }
        self.pos_lpf_dt_s = dt_s;
        let k = pos_pid_lpf_gain(cfg, dt_s);
        for filter in &mut self.pos_noisy_pids_lpf {
            filter.set_k(k);
        }
    }

    /// C: `sticksSetTargetVelocity` (`src/main/flight/autopilot_multirotor.c:705`).
    /// Knüppel wird Zielgeschwindigkeit (voller Knüppel auf maxVelocity), aus dem
    /// Körper- ins Erd-Frame gedreht.
    fn sticks_set_target_velocity(&mut self, sh: &Shared, cfg: &AutopilotConfig) {
        // Die Raten können zwischen Flügen wechseln, darum pro Durchlauf skalieren
        let velocity_gain_pitch = cfg.maxVelocity as f32 / sh.max_rc_rate[PITCH];
        let velocity_gain_roll = cfg.maxVelocity as f32 / sh.max_rc_rate[ROLL];

        let stick_pitch = sh.setpoint[PITCH] * velocity_gain_pitch;
        let stick_roll = sh.setpoint[ROLL] * velocity_gain_roll;

        let heading_rad = decidegrees_to_radians(sh.attitude[YAW]);
        let cos_yaw = libm::cosf(heading_rad);
        let sin_yaw = libm::sinf(heading_rad);
        self.target_velocity[NORTH] = (stick_pitch * cos_yaw) - (stick_roll * sin_yaw);
        self.target_velocity[EAST] = (stick_pitch * sin_yaw) + (stick_roll * cos_yaw);
    }

    /// C: `xyStickVelocityUpdate` (`src/main/flight/autopilot_multirotor.c:1106`)
    fn xy_stick_velocity_update(
        &mut self,
        current_position: &[f32; 2],
        sh: &Shared,
        cfg: &AutopilotConfig,
    ) -> (Anchor, IPolicy, Step) {
        self.sticks_set_target_velocity(sh, cfg);
        // Pilot darf weit fliegen; Zaun mit dem Kopter mitführen
        self.pos_hold_start_position = *current_position;
        // Kommandierte Geschwindigkeit über den virtuellen Abstandsfehler fliegen
        (Anchor::Off, IPolicy::Freeze, Step::Continue)
    }

    /// C: `xyRescueVelocityUpdate` (`src/main/flight/autopilot_multirotor.c:1115`)
    fn xy_rescue_velocity_update(&mut self, dt: f32) -> (Anchor, IPolicy, Step) {
        self.target_position[EAST] += self.target_velocity[EAST] * dt;
        self.target_position[NORTH] += self.target_velocity[NORTH] * dt;

        self.pos_hold_start_position = self.target_position;
        (Anchor::Hold, IPolicy::Accumulate, Step::Continue)
    }

    /// C: `xyBrakingUpdate` (`src/main/flight/autopilot_multirotor.c:1126`).
    /// Bremsen: Anker halten mit zum Kopter gezogenem Ziel, Integral eingefroren,
    /// D verstärkt (im Regler). Ende durch Stillstand, den Timeout oder eine
    /// Umkehr des Geschwindigkeitsvektors (Überschwingen über den Fangpunkt).
    fn xy_braking_update(
        &mut self,
        dt: f32,
        current_position: &[f32; 2],
        velocity: &[f32; 2],
        sh: &Shared,
        cfg: &AutopilotConfig,
    ) -> (Anchor, IPolicy, Step) {
        self.braking_time_s = c_min(self.braking_time_s + dt, BRAKING_TIMEOUT_S);
        let anchor = Anchor::Hold;
        let i_policy = IPolicy::Freeze;
        // Knüppel sind in der Deadband, aber der RC-geglättete Sollwert hat noch
        // einen Schwanz; weiter verfolgen, damit Zielgeschwindigkeit und F-Term
        // weich auf null gehen statt zu springen.
        self.sticks_set_target_velocity(sh, cfg);
        self.target_position = *current_position;
        let velocity_along_entry_direction = (velocity[NORTH]
            * self.braking_entry_direction[NORTH])
            + (velocity[EAST] * self.braking_entry_direction[EAST]);
        let stopped = self.speed_xy < self.braking_exit_speed; // beide Achsen zusammen
        let reversed = velocity_along_entry_direction < 0.0; // vorherrschende Achse
        let timed_out = self.braking_time_s >= BRAKING_TIMEOUT_S;
        if stopped || timed_out || reversed {
            // Gestoppten Punkt als Halteziel erfassen. C: `updatePositionHoldTarget`,
            // das denselben Schätzwert liest wie `current_position`.
            self.target_position = *current_position;
            self.pos_hold_start_position = *current_position;
            self.is_pos_hold_braking = false;
            self.braking_time_s = 0.0;
            return (anchor, i_policy, Step::Continue);
        }
        // Der Zaun watches auch die Bremse. Solange der Kopter wirklich langsamer
        // wird, ist wachsende Distanz Bremsphysik und der Zaun läuft knapp voraus;
        // jenseits des Zauns und NICHT langsamer läuft dieselbe Verletzungsuhr wie
        // beim settled hold.
        let brake_delta_v = [
            self.pos_hold_start_position[EAST] - current_position[EAST],
            self.pos_hold_start_position[NORTH] - current_position[NORTH],
        ];
        let brake_distance = vector2_norm(brake_delta_v);
        if brake_distance > self.sanity_check_distance {
            if self.speed_slowing {
                self.sanity_check_distance = brake_distance + 2.0 * self.speed_xy;
                self.sanity_violation_s = 0.0;
            } else {
                self.violation_free_s = 0.0;
                self.sanity_violation_s += dt;
                if self.sanity_violation_s > SANITY_VIOLATION_LATCH_S {
                    return (anchor, i_policy, Step::FenceTripped);
                }
            }
        } else {
            self.sanity_violation_s = 0.0;
        }
        (anchor, i_policy, Step::Continue)
    }

    /// C: `xySettledHoldUpdate` (`src/main/flight/autopilot_multirotor.c:1184`).
    /// Settled hold: reale Positionsverriegelung, gegen Wind integrieren.
    /// Gestuft, nicht sofort: ein einzelner schlechter Fix darf das Halten nicht
    /// kippen — der vorherige Befehl bleibt stehen, während ein kurzer Ausreisser
    /// vorbeizieht. Nur ein dauerhafter fails, und der erste verdient ein
    /// automatisches Neu-Ankern an der aktuellen Stelle.
    fn xy_settled_hold_update(
        &mut self,
        dt: f32,
        current_position: &[f32; 2],
        sh: &Shared,
    ) -> (Anchor, IPolicy, Step) {
        let anchor = Anchor::Hold;
        let i_policy = IPolicy::Accumulate;
        // GPS Rescue gibt seine eigene Zielgeschwindigkeit vor; sonst Position bei
        // Geschwindigkeit null halten. Der Rescue-Modus wählt oben einen eigenen
        // Modus, darum ist der Fall hier nie aktiv; wie in C steht die Abfrage da.
        if !sh.in_mode(mode::GPS_RESCUE) {
            self.target_velocity = [0.0; 2];
        }
        // Schutz gegen eine davonlaufende Positionsschätzung.
        let delta_pos_v = [
            self.pos_hold_start_position[EAST] - current_position[EAST],
            self.pos_hold_start_position[NORTH] - current_position[NORTH],
        ];
        if vector2_norm(delta_pos_v) > self.sanity_check_distance {
            self.violation_free_s = 0.0;
            self.sanity_violation_s += dt;
            if self.sanity_violation_s > SANITY_VIOLATION_LATCH_S {
                return (anchor, i_policy, Step::FenceTripped);
            }
            // Kurzer Ausreisser: vorherigen Befehl halten
            return (anchor, i_policy, Step::HoldPrevious);
        }
        self.sanity_violation_s = 0.0;
        self.violation_free_s += dt;
        if self.violation_free_s > SANITY_RETRY_REPLENISH_S {
            self.sanity_retry_used = false;
        }
        (anchor, i_policy, Step::Continue)
    }

    /// C: `sanityViolationExpired` (`src/main/flight/autopilot_multirotor.c:685`).
    /// Eine Zaunverletzung hat das Persistenzfenster überlebt: das einmalige
    /// Retry ausgeben, wenn verfügbar (neu ankern und weiter), sonst waagrecht
    /// und Fehler.
    fn sanity_violation_expired(
        &mut self,
        est: &Estimate,
        cfg: &AutopilotConfig,
        yaw: &mut YawControl,
    ) -> bool {
        if !self.sanity_retry_used {
            self.sanity_retry_used = true;
            self.reanchor(est, cfg);
            return true;
        }
        yaw.disable();
        self.angle = [0.0; 2];
        self.handle_failure();
        false
    }

    /// C: `handlepositionControlFailure`
    /// (`src/main/flight/autopilot_multirotor.c:660`), ohne die Anzeige-Flags.
    fn handle_failure(&mut self) {
        self.distance_error = [0.0; 2];
        self.distance_error_integral = [0.0; 2];
    }
}
