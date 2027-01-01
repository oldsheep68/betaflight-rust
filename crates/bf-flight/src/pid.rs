// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pid.c
//! Regler-Hauptfunktion `pidController`: setzt die Bausteine (Lage, TPA,
//! Anti-Gravity, I-Term-Behandlung, Crash-Erkennung, Startkontrolle, D-Max)
//! zusammen und schreibt je Achse P, I, D, F und die Summe nach
//! [`Shared::pid`].
//!
//! Nicht portiert (im C-Original per `#ifdef` abgetrennt oder ausser Scope):
//! `calculateSpaValues`/`applySpa`/`getSterm` (USE_WING), `wingAdjustSetpoint`
//! (USE_WING), Chirp (USE_CHIRP) und Acro-Trainer (USE_ACRO_TRAINER);
//! `pidData[axis].S` ist daher immer 0. Der Autopilot-Zweig von
//! `disarmOnImpact` bleibt wie in [`crate::pid_crash`] ausgespart.

use crate::pid_crash::{disarm_on_impact, launch_control_mode, launch_control_rate, CrashState};
use crate::pid_init::{PidRuntime, ANTIGRAVITY_KI};
use crate::pid_level::{horizon_strength, level};
use crate::pid_parts::{iterm_relax, rotate_iterm, tpa_for, PidParts, Term};
use crate::shared::{mode, Shared, PITCH, ROLL, YAW};
use bf_common::maths::{cos_approx, RAD};
use bf_config::gen_pg::PidProfiles;

/// C: src/main/flight/pid.c:115
pub const CRASH_RECOVERY_DETECTION_DELAY_US: i32 = 1_000_000;
/// C: src/main/flight/pid.c:117
pub const LAUNCH_CONTROL_YAW_ITERM_LIMIT: i32 = 50;

/// C: src/main/flight/pid.c:70 (`levelMode_e`)
pub const LEVEL_MODE_OFF: u8 = 0;
/// C: src/main/flight/pid.c:71
pub const LEVEL_MODE_R: u8 = 1;
/// C: src/main/flight/pid.c:72
pub const LEVEL_MODE_RP: u8 = 2;

/// C: src/main/common/maths.h:185 (`constrainf`)
fn constrainf(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// Regler mit dem in C `static` gehaltenen Zustand von `pidController`.
/// Der Aufrufer besitzt ihn; C initialisiert diese Variablen mit Null (BSS),
/// ebenso `new`.
pub struct Pid {
    /// C: `pidRuntime` (Initialisierung: `pidInit`)
    pub rt: PidRuntime,
    /// Bausteine mit eigenem `static`-Zustand (TPA, Anti-Gravity, …)
    pub parts: PidParts,
    /// Crash-Recovery-Zustand (`pidRuntime.inCrashRecoveryMode` u. a.)
    pub crash: CrashState,
    /// C: `previousGyroRateDterm` in `pidController`
    previous_gyro_rate_dterm: [f32; 3],
    /// C: `levelModeStartTimeUs` in `pidController`
    level_mode_start_time_us: u32,
    /// C: `crashRecoveryGuardActive` in `pidController`
    crash_recovery_guard_active: bool,
    /// C: `prevLevelMode` in `pidController`
    prev_level_mode: bool,
    /// C: `prevExternalAngleRequest` in `pidController`
    prev_external_angle_request: bool,
}

impl Pid {
    /// C: src/main/flight/pid_init.c:390 (`pidInit`); die Funktions-
    /// `static`-Variablen von `pidController` sind BSS-null.
    pub fn new(p: &PidProfiles, looptime_us: u32, has_acc: bool, serialrx_provider: u8) -> Self {
        Self {
            rt: PidRuntime::new(p, looptime_us, has_acc, serialrx_provider),
            parts: PidParts::new(),
            crash: CrashState::default(),
            previous_gyro_rate_dterm: [0.0; 3],
            level_mode_start_time_us: 0,
            crash_recovery_guard_active: false,
            prev_level_mode: false,
            prev_external_angle_request: false,
        }
    }

    /// C: src/main/flight/pid.c:314 (`pidStabilisationState`)
    pub fn set_stabilisation(&mut self, on: bool) {
        self.rt.pid_stabilisation_enabled = on;
    }

    /// C: src/main/flight/pid.c:1676 (`pidSetAntiGravityState`)
    pub fn set_anti_gravity(&mut self, on: bool) {
        if on != self.rt.anti_gravity_enabled {
            // reset the accelerator on state changes
            self.rt.iterm_accelerator = 0.0;
        }
        self.rt.anti_gravity_enabled = on;
    }

    /// C: src/main/flight/pid.c:1735 (`pidSetItermReset`)
    pub fn set_iterm_reset(&mut self, on: bool) {
        self.rt.zero_throttle_iterm_reset = on;
    }

    /// C: src/main/flight/pid.c:1160 (`pidController`)
    /// Liest `sh.gyro`, `sh.setpoint`, `sh.feedforward` u. a., schreibt
    /// `sh.pid`. `trim` = `accelerometerConfig()->accelerometerTrims`
    /// [Roll, Nick] in 0,1°.
    pub fn run(&mut self, sh: &mut Shared, p: &PidProfiles, trim: [i16; 2], now_us: u32) {
        let yaw_spin_active = sh.yaw_spin;
        let launch_control_active = sh.launch_control;

        let (level_mode, horizon_level_strength) = self.level_mode(sh, now_us);

        // Anti Gravity (C: pid.c:1227-1240). Der skalierte Wert liegt in einer
        // lokalen Variable; nur `pidUpdateAntiGravityThrottleFilter` schreibt
        // einen neuen Filterwert (siehe #15910 im C-Kommentar).
        let mut anti_gravity_throttle_d = 0.0f32;
        if self.rt.anti_gravity_enabled {
            anti_gravity_throttle_d =
                self.rt.anti_gravity_throttle_d * self.rt.anti_gravity_gain as f32;
            // used later to increase pTerm and iTerm
            self.rt.iterm_accelerator = anti_gravity_throttle_d * ANTIGRAVITY_KI;
        } else {
            // Clear the value. If anti-gravity is enabled again during crash
            // flip, it then starts from zero.
            self.rt.anti_gravity_throttle_d = 0.0;
            self.rt.iterm_accelerator = 0.0;
        }

        // Gyro für den D-Anteil vorfiltern (C: pid.c:1242-1263)
        let mut gyro_rate_dterm = [0.0f32; 3];
        for (axis, slot) in gyro_rate_dterm.iter_mut().enumerate() {
            let mut g = sh.gyro[axis];
            if self.rt.dterm_notch_enabled {
                g = self.rt.dterm_notch[axis].apply(g);
            }
            g = self.rt.dterm_lowpass[axis].apply(g);
            g = self.rt.dterm_lowpass2[axis].apply(g);
            *slot = g;
        }

        rotate_iterm(&self.rt, sh);

        // C: pid.c:1265-1269 — ohne Autopilot ist `autoLanding` immer false,
        // der Zweig `else if (autoLanding)` entfällt daher.
        if self.rt.use_ez_disarm {
            disarm_on_impact(sh, self.rt.landing_disarm_threshold);
        }

        // C stellt den Yaw-P-Filter nur ein, wenn `yawLowpassHz != 0`
        // (pid_init.c: pidRuntime.ptermYawLowpassApplyFn).
        let yaw_lowpass_on = p.yaw_lowpass_hz != 0;

        // ----------PID controller---------- (C: pid.c:1359-1637)
        for (axis, &gyro_dterm) in gyro_rate_dterm.iter().enumerate() {
            let mut current_pid_setpoint = self.axis_setpoint(
                sh,
                p,
                trim,
                axis,
                level_mode,
                horizon_level_strength,
                launch_control_active,
                yaw_spin_active,
            );

            // -----calculate error rate
            let gyro_rate = sh.gyro[axis]; // Process variable from gyro output in deg/sec
            let mut error_rate = current_pid_setpoint - gyro_rate; // r - y
            self.crash.handle(
                &self.rt,
                sh,
                p.crash_recovery,
                trim,
                axis,
                now_us,
                &mut current_pid_setpoint,
                &mut error_rate,
            );

            let previous_iterm = sh.pid[axis].i;
            let mut iterm_error_rate = error_rate;
            if !launch_control_active && !self.crash.active {
                iterm_error_rate = iterm_relax(
                    &mut self.rt,
                    sh,
                    axis,
                    previous_iterm,
                    gyro_rate,
                    error_rate,
                    current_pid_setpoint,
                );
                error_rate = current_pid_setpoint - gyro_rate;
            }

            // -----calculate P component
            let mut p_term = self.rt.gains[axis].kp
                * error_rate
                * tpa_for(p.tpa_mode, self.parts.tpa_factor, Term::P);
            if axis == YAW && yaw_lowpass_on {
                p_term = self.rt.pterm_yaw_lowpass.apply(p_term);
            }
            sh.pid[axis].p = p_term;

            // -----calculate I component
            let mut ki = self.rt.gains[axis].ki;
            let mut iterm_limit = self.rt.iterm_limit; // windup fraction of pidSumLimit
            if launch_control_active {
                // if launch control is active override the iterm gains
                ki = self.rt.launch_control_ki;
            } else if axis == YAW {
                // yaw iTerm has its own limit based on pidSumLimitYaw
                iterm_limit = self.rt.iterm_limit_yaw;
                self.rt.iterm_accelerator = 0.0; // no antigravity on yaw iTerm
            }
            let i_term_change = (ki + self.rt.iterm_accelerator) * self.rt.dt * iterm_error_rate;
            sh.pid[axis].i = constrainf(previous_iterm + i_term_change, -iterm_limit, iterm_limit);

            // -----calculate D component (liefert auch `pidSetpointDelta` für F)
            let pid_setpoint_delta = self.d_term(
                sh,
                p,
                axis,
                current_pid_setpoint,
                gyro_dterm,
                error_rate,
                now_us,
                launch_control_active,
            );

            // -----calculate feedforward component
            // no feedforward in launch control
            let feedforward_gain = if launch_control_active {
                0.0
            } else {
                self.rt.gains[axis].kf
            };
            sh.pid[axis].f = feedforward_gain * pid_setpoint_delta;

            // Handle yaw spin recovery - zero the setpoint on yaw to aid in
            // recovery. It's not necessary to zero the set points for R/P
            // because the PIDs will be zeroed below.
            if yaw_spin_active {
                sh.pid[axis].i = 0.0; // in yaw spin always disable I
                if axis <= PITCH {
                    // zero PIDs on pitch and roll leaving yaw P to correct spin
                    sh.pid[axis].p = 0.0;
                    sh.pid[axis].d = 0.0;
                    sh.pid[axis].f = 0.0;
                    sh.pid[axis].s = 0.0;
                }
            }

            self.launch_limits(sh, launch_control_active);

            // Add P boost from antiGravity when sticks are close to zero
            if axis != YAW {
                let mut ag_setpoint_attenuator = current_pid_setpoint.abs() / 50.0;
                // attenuate effect if turning more than 50 deg/s, half at 100 deg/s
                // C: MAX-Makro
                ag_setpoint_attenuator = if ag_setpoint_attenuator > 1.0 {
                    ag_setpoint_attenuator
                } else {
                    1.0
                };
                let anti_gravity_p_boost = 1.0
                    + (anti_gravity_throttle_d / ag_setpoint_attenuator)
                        * self.rt.anti_gravity_p_gain;
                sh.pid[axis].p *= anti_gravity_p_boost;
            }

            // C: `pidData[axis].S = getSterm(...)` liefert ohne USE_WING 0.0f
            sh.pid[axis].s = 0.0;
            // calculating the PID sum
            sh.pid[axis].sum =
                sh.pid[axis].p + sh.pid[axis].i + sh.pid[axis].d + sh.pid[axis].f + sh.pid[axis].s;
        }

        // Disable PID control if at zero throttle or if gyro overflow detected
        if !self.rt.pid_stabilisation_enabled || sh.gyro_overflow {
            for axis in 0..3 {
                sh.pid[axis].p = 0.0;
                sh.pid[axis].i = 0.0;
                sh.pid[axis].d = 0.0;
                sh.pid[axis].f = 0.0;
                sh.pid[axis].s = 0.0;
                sh.pid[axis].sum = 0.0;
            }
        } else if self.rt.zero_throttle_iterm_reset {
            // C: `pidResetIterm`
            for axis in 0..3 {
                sh.pid[axis].i = 0.0;
            }
        }
    }

    /// C: src/main/flight/pid.c:1180-1222 — Level-Modus und die Sperre der
    /// Crash-Erkennung nach dem Eintritt in einen Lageregelmodus. Die C-
    /// Funktions-`static`-Variablen liegen in [`Pid`]. Der externe
    /// Winkelwunsch kennt im Ziel-Build (SITL mit `USE_ALTITUDE_HOLD` und
    /// `USE_POSITION_HOLD`) GPS Rescue, Alt Hold und Pos Hold; der Wing-Zweig
    /// (`USE_LAUNCH_WING`) fehlt.
    fn level_mode(&mut self, sh: &Shared, now_us: u32) -> (u8, f32) {
        let is_external_angle_request =
            sh.in_mode(mode::GPS_RESCUE | mode::ALT_HOLD | mode::POS_HOLD);
        let is_level_mode =
            sh.in_mode(mode::ANGLE | mode::HORIZON | mode::GPS_RESCUE | mode::LAUNCH);
        let mut horizon_level_strength = 0.0f32;
        let level_mode;
        if is_level_mode {
            level_mode = if self.rt.level_race_mode && !is_external_angle_request {
                LEVEL_MODE_R
            } else {
                LEVEL_MODE_RP
            };

            // Guard crash recovery for a short time after entering a
            // self-level mode, or whenever GPS Rescue etc. takes over.
            if !self.prev_level_mode
                || (is_external_angle_request && !self.prev_external_angle_request)
            {
                self.level_mode_start_time_us = now_us;
                self.crash_recovery_guard_active = true;
            } else if self.crash_recovery_guard_active
                && (now_us.wrapping_sub(self.level_mode_start_time_us) as i32)
                    > CRASH_RECOVERY_DETECTION_DELAY_US
            {
                self.crash_recovery_guard_active = false;
            }

            // Calc horizonLevelStrength if needed
            if sh.in_mode(mode::HORIZON) {
                horizon_level_strength = horizon_strength(&mut self.rt, sh);
            }
        } else {
            level_mode = LEVEL_MODE_OFF;
            self.crash_recovery_guard_active = false;
        }

        self.prev_level_mode = is_level_mode;
        self.prev_external_angle_request = is_external_angle_request;
        (level_mode, horizon_level_strength)
    }

    /// C: src/main/flight/pid.c:1374-1437 — Sollwert je Achse: Beschleunigungs-
    /// grenze, Lageregelung (`pidLevel`) bzw. Gier-Erdentreferenz,
    /// Startkontrolle und Yaw-Spin. Setzt `rt.axis_in_angle_mode`,
    /// `rt.angle_yaw_setpoint` und (über `level`) `rt.angle_target`.
    #[allow(clippy::too_many_arguments)]
    fn axis_setpoint(
        &mut self,
        sh: &Shared,
        p: &PidProfiles,
        trim: [i16; 2],
        axis: usize,
        level_mode: u8,
        horizon_level_strength: f32,
        launch_control_active: bool,
        yaw_spin_active: bool,
    ) -> f32 {
        let mut current_pid_setpoint = sh.setpoint[axis];
        if self.rt.max_velocity[axis] != 0.0 {
            current_pid_setpoint =
                self.parts
                    .acceleration_limit(&self.rt, axis, current_pid_setpoint);
        }
        // Yaw control is GYRO based, direct sticks control is applied to rate
        // PID. When Race Mode is active PITCH control is also GYRO based in
        // level or horizon mode.
        self.rt.axis_in_angle_mode[axis] = false;
        if axis < YAW {
            if level_mode == LEVEL_MODE_RP || (level_mode == LEVEL_MODE_R && axis == ROLL) {
                self.rt.axis_in_angle_mode[axis] = true;
                current_pid_setpoint = level(
                    &mut self.rt,
                    sh,
                    p.angle_limit,
                    axis,
                    trim,
                    current_pid_setpoint,
                    horizon_level_strength,
                );
            }
        } else if level_mode == LEVEL_MODE_RP {
            // if earth referencing is requested, attenuate yaw axis setpoint
            // when pitched or rolled
            let earth_ref_gain = if sh.in_mode(mode::GPS_RESCUE) {
                1.0
            } else {
                self.rt.angle_earth_ref
            };
            if earth_ref_gain != 0.0 {
                self.rt.angle_yaw_setpoint = current_pid_setpoint;
                let mut max_angle_target_abs = earth_ref_gain
                    * libm::fmaxf(
                        self.rt.angle_target[ROLL].abs(),
                        self.rt.angle_target[PITCH].abs(),
                    );
                // reduce compensation whenever Horizon uses less levelling
                max_angle_target_abs = if sh.in_mode(mode::HORIZON) {
                    max_angle_target_abs * horizon_level_strength
                } else {
                    max_angle_target_abs
                };
                current_pid_setpoint *= cos_approx(max_angle_target_abs * RAD);
            }
        }

        if launch_control_active {
            current_pid_setpoint = launch_control_rate(&self.rt, sh, axis, trim[PITCH]);
        }

        // Handle yaw spin recovery - zero the setpoint on yaw to aid in
        // recovery.
        if axis == YAW && yaw_spin_active {
            current_pid_setpoint = 0.0;
        }
        current_pid_setpoint
    }

    /// C: src/main/flight/pid.c:1495-1567 — D-Anteil je Achse inklusive
    /// D-Max und Crash-Erkennung. Liefert `pidSetpointDelta` (für den
    /// F-Anteil); `previousGyroRateDterm` wird auch bei abgeschaltetem D
    /// fortgeschrieben.
    #[allow(clippy::too_many_arguments)]
    fn d_term(
        &mut self,
        sh: &mut Shared,
        p: &PidProfiles,
        axis: usize,
        current_pid_setpoint: f32,
        gyro_rate_dterm: f32,
        error_rate: f32,
        now_us: u32,
        launch_control_active: bool,
    ) -> f32 {
        let pid_setpoint_delta = if sh.in_mode(mode::ANGLE) && self.rt.axis_in_angle_mode[axis] {
            // this axis is fully under self-levelling control; a simple
            // setpoint delta would re-introduce RC steps
            0.0
        } else {
            // the axis is operating as a normal acro axis
            sh.feedforward[axis]
        };
        // this is the value sent to blackbox, and used for D-max setpoint
        self.rt.previous_pid_setpoint[axis] = current_pid_setpoint;

        // disable D if launch control is active
        if self.rt.gains[axis].kd > 0.0 && !launch_control_active {
            // Divide rate change by dT to get differential (ie dr/dt).
            // dT is fixed and calculated from the target PID loop time.
            let delta =
                -(gyro_rate_dterm - self.previous_gyro_rate_dterm[axis]) * self.rt.pid_frequency;
            let mut pre_tpa_d = self.rt.gains[axis].kd * delta;

            if !self.crash_recovery_guard_active {
                self.crash.detect(
                    &self.rt,
                    sh,
                    p.crash_recovery,
                    axis,
                    now_us,
                    delta,
                    error_rate,
                );
            }

            let mut d_max_multiplier = 1.0f32;
            if self.rt.d_max_percent[axis] > 1.0 {
                let d_max_gyro_factor =
                    self.rt.d_max_range[axis].apply(delta).abs() * self.rt.d_max_gyro_gain;
                let d_max_setpoint_factor = pid_setpoint_delta.abs() * self.rt.d_max_setpoint_gain;
                let d_max_boost = libm::fmaxf(d_max_gyro_factor, d_max_setpoint_factor);
                // dMaxBoost starts at zero, and by 1.0 we get Dmax, but it can exceed 1.
                d_max_multiplier += (self.rt.d_max_percent[axis] - 1.0) * d_max_boost;
                d_max_multiplier = self.rt.d_max_lowpass[axis].apply(d_max_multiplier);
                // limit the gain to the fraction that DMax is greater than Min
                // C: MIN-Makro
                d_max_multiplier = if d_max_multiplier < self.rt.d_max_percent[axis] {
                    d_max_multiplier
                } else {
                    self.rt.d_max_percent[axis]
                };
            }

            // Apply the gain that increases D towards Dmax
            pre_tpa_d *= d_max_multiplier;
            sh.pid[axis].d = pre_tpa_d * tpa_for(p.tpa_mode, self.parts.tpa_factor, Term::D);
        } else {
            sh.pid[axis].d = 0.0;
        }

        self.previous_gyro_rate_dterm[axis] = gyro_rate_dterm;
        pid_setpoint_delta
    }

    /// C: src/main/flight/pid.c:1596-1613 — Startkontroll-Grenzen für P/I.
    /// Läuft je Achse im Hauptloop und schreibt feste Achsen; die Aufrufe bei
    /// Roll und Nick prägen den I-Vorwert der Gier-Achse im selben Takt.
    fn launch_limits(&mut self, sh: &mut Shared, launch_control_active: bool) {
        if !launch_control_active {
            return;
        }
        // if not using FULL mode then disable I accumulation on yaw as
        // yaw has a tendency to windup. Otherwise limit yaw iterm accumulation.
        // C: `const int launchControlYawItermLimit`; die Negation passiert im
        // Ganzzahlbereich, erst danach konvertiert C zu `float` (0 wird +0.0f).
        let yaw_iterm_limit: i32 = if self.rt.launch_control_mode == launch_control_mode::FULL {
            LAUNCH_CONTROL_YAW_ITERM_LIMIT
        } else {
            0
        };
        sh.pid[YAW].i = constrainf(
            sh.pid[YAW].i,
            (-yaw_iterm_limit) as f32,
            yaw_iterm_limit as f32,
        );

        // for pitch-only mode we disable everything except pitch P/I
        if self.rt.launch_control_mode == launch_control_mode::PITCHONLY {
            sh.pid[ROLL].p = 0.0;
            sh.pid[ROLL].i = 0.0;
            sh.pid[YAW].p = 0.0;
            // don't let I go negative (pitch backwards) as front motors are
            // limited in the mixer; C: MAX(0.0f, I)
            sh.pid[PITCH].i = if 0.0 > sh.pid[PITCH].i {
                0.0
            } else {
                sh.pid[PITCH].i
            };
        }
    }
}
