// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pid.c

//! Schutzfunktionen des Reglers: Absturz erkennen und abfangen
//! (`detectAndSetCrashRecovery`, `handleCrashRecovery`), Aufsetzen erkennen
//! (`disarmOnImpact`) und Startkontrolle (`applyLaunchControl`).
//! `inCrashRecoveryMode` und `crashDetectedAtUs` liegen in [`CrashState`]
//! (Zustand des Aufrufers), nicht in `PidRuntime`.

use crate::pid_init::PidRuntime;
use crate::shared::{disable, mode, sensor, DisarmReason, Shared, PITCH, ROLL, YAW};
use bf_common::maths::scale_rangef;

/// C: `pidCrashRecovery_e`, src/main/flight/pid.h:162
pub mod crash_recovery {
    pub const OFF: u8 = 0;
    pub const ON: u8 = 1;
    pub const BEEP: u8 = 2;
    pub const DISARM: u8 = 3;
}

/// C: `LAUNCH_CONTROL_MODE_*`, src/main/fc/core.h:38
pub mod launch_control_mode {
    pub const NORMAL: u8 = 0;
    pub const PITCHONLY: u8 = 1;
    pub const FULL: u8 = 2;
}

/// C: src/main/flight/pid.c:1023
pub const LAUNCH_CONTROL_MAX_RATE: f32 = 100.0;
/// C: src/main/flight/pid.c:1024
pub const LAUNCH_CONTROL_MIN_RATE: f32 = 5.0;
/// C: src/main/flight/pid.c:1025
pub const LAUNCH_CONTROL_ANGLE_WINDOW: f32 = 10.0;

/// C: src/main/common/maths.h:185 (constrainf)
fn constrainf(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// C: `pidRuntime.inCrashRecoveryMode`/`crashDetectedAtUs` und der
/// `BEEP_ON`/`BEEP_OFF`-Zustand (`systemBeep(true/false)`).
#[derive(Default)]
pub struct CrashState {
    /// C: `pidRuntime.inCrashRecoveryMode`
    pub active: bool,
    /// C: `pidRuntime.crashDetectedAtUs`
    pub detected_at_us: u32,
    /// C: `BEEP_ON`/`BEEP_OFF`
    pub beep: bool,
}

impl CrashState {
    /// C: src/main/flight/pid.c:796 (detectAndSetCrashRecovery)
    /// `mode` = `pidCrashRecovery_e`; `delta` = D-Term-Änderung,
    /// `error_rate` = Sollwert - Gyro.
    #[allow(clippy::too_many_arguments)]
    pub fn detect(
        &mut self,
        rt: &PidRuntime,
        sh: &mut Shared,
        mode: u8,
        axis: usize,
        now_us: u32,
        delta: f32,
        error_rate: f32,
    ) {
        // C: pid.c:802 — GPS Rescue erkennt einen Absturz auch bei crash_recovery == OFF;
        // ein Gyro-Überlauf schaltet die Erkennung ab (zu schwerwiegend zum Regeln).
        if (mode != crash_recovery::OFF || sh.in_mode(mode::GPS_RESCUE)) && !sh.gyro_overflow {
            if sh.armed() {
                // C: pid.c:804-807
                if sh.motor_mix_range >= 1.0
                    && !self.active
                    && delta.abs() > rt.crash_dterm_threshold
                    && error_rate.abs() > rt.crash_gyro_threshold
                    && sh.setpoint[axis].abs() < rt.crash_setpoint_threshold
                {
                    if mode == crash_recovery::DISARM {
                        // C: pid.c:809-810 — mit ausgelöstem DISARM sofort im selben
                        // Takt entschärft; danach sieht der Mischer !armed().
                        sh.set_arming_disabled(disable::CRASH_DETECTED, true);
                        sh.disarm(DisarmReason::CrashProtection);
                    } else {
                        self.active = true;
                        self.detected_at_us = now_us;
                    }
                }
                // C: pid.c:816-819 — während der Verzögerung abbrechen, sobald der
                // Fehler wieder klein ist oder der Sollwert wieder groß.
                if self.active
                    && (now_us.wrapping_sub(self.detected_at_us) as i32) < rt.crash_time_delay_us
                    && (error_rate.abs() < rt.crash_gyro_threshold
                        || sh.setpoint[axis].abs() > rt.crash_setpoint_threshold)
                {
                    self.active = false;
                    self.beep = false; // BEEP_OFF
                }
            } else if self.active {
                // C: pid.c:821-824 — nicht scharf: Recovery beenden.
                self.active = false;
                self.beep = false; // BEEP_OFF
            }
        }
    }

    /// C: src/main/flight/pid.c:754 (handleCrashRecovery)
    /// `trim` = `angleTrim->raw` [Roll, Nick] in 0,1°; die C-Aufrufstelle (pid.c:1442)
    /// übergibt `gyro.gyroADCf[axis]` als `gyroRate`, also `sh.gyro[axis]`.
    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &mut self,
        rt: &PidRuntime,
        sh: &mut Shared,
        mode: u8,
        trim: [i16; 2],
        axis: usize,
        now_us: u32,
        setpoint: &mut f32,
        error_rate: &mut f32,
    ) {
        // C: pid.c:758
        if self.active && (now_us.wrapping_sub(self.detected_at_us) as i32) > rt.crash_time_delay_us
        {
            if mode == crash_recovery::BEEP {
                self.beep = true; // BEEP_ON (pid.c:760)
            }
            if axis == YAW {
                // C: pid.c:763
                *error_rate = constrainf(*error_rate, -rt.crash_limit_yaw, rt.crash_limit_yaw);
            } else if sh.has_sensor(sensor::ACC) {
                // C: pid.c:768-770 — errorAngle ist die Abweichung von der Waagerechten
                let diff = sh.attitude[axis] as i32 - trim[axis] as i32;
                let error_angle = -(diff as f32) / 10.0;
                *setpoint = error_angle * rt.angle_gain;
                *error_rate = *setpoint - sh.gyro[axis];
            }
            // C: pid.c:773-775 — I-Anteil zurücksetzen: der angesammelte Fehler vor
            // dem Absturz ist sinnlos, Windup während der Recovery kann extrem sein.
            sh.pid[axis].i = 0.0;
            // C: pid.c:776-781 — Zeitlimit überschritten oder der Kopter liegt ruhig da
            if (now_us.wrapping_sub(self.detected_at_us) as i32) > rt.crash_time_limit_us
                || (sh.motor_mix_range < 1.0
                    && sh.gyro[ROLL].abs() < rt.crash_recovery_rate
                    && sh.gyro[PITCH].abs() < rt.crash_recovery_rate
                    && sh.gyro[YAW].abs() < rt.crash_recovery_rate)
            {
                if sh.has_sensor(sensor::ACC) {
                    // C: pid.c:783-786 — ist der Kopter fast waagerecht?
                    if (sh.attitude[ROLL] as i32 - trim[ROLL] as i32).abs()
                        < rt.crash_recovery_angle_deci_degrees
                        && (sh.attitude[PITCH] as i32 - trim[PITCH] as i32).abs()
                            < rt.crash_recovery_angle_deci_degrees
                    {
                        self.active = false;
                        self.beep = false; // BEEP_OFF
                    }
                } else {
                    // C: pid.c:789-790 — ohne Beschleunigungssensor keine Lagerei.
                    self.active = false;
                    self.beep = false; // BEEP_OFF
                }
            }
        }
    }
}

/// C: src/main/flight/pid.c:994 (disarmOnImpact), Zweig ohne Autopilot.
/// `threshold` = `pidRuntime.landingDisarmThreshold`.
pub fn disarm_on_impact(sh: &mut Shared, threshold: f32) {
    // M3: Der Autopilot-Zweig ist nicht portiert (Autopilot-Landung nicht im Umfang):
    // C prüft `autoLanding || FLIGHT_MODE(ALT_HOLD_MODE | GPS_RESCUE_MODE)` (pid.c:996)
    // mit `isBelowLandingAltitude()` und Empfindlichkeit 1.5 (pid.c:1009).
    // Hier gilt `autopilotOwnsThrottle == false`: zentrierte Knüppel und Gas unter 5 %.
    // C: pid.c:998-1005
    if sh.throttle_raised && sh.max_rc_deflection_abs < 0.05 && sh.rc_throttle < 0.05 {
        // C: pid.c:1009-1011 — lowAltitudeSensitivity = 1.0, weil autoLanding == false
        let low_altitude_sensitivity = 1.0f32;
        if sh.jerk_magnitude * low_altitude_sensitivity > threshold {
            // C: pid.c:1013-1014
            sh.set_arming_disabled(disable::ARM_SWITCH, true); // NB: need a better message
            sh.disarm(DisarmReason::Landing);
        }
    }
}

/// C: src/main/flight/pid.c:1030 (applyLaunchControl)
/// `trim_pitch` = `angleTrim->raw[FD_PITCH]`; die Winkelbegrenzung gilt nur für Nick.
pub fn launch_control_rate(rt: &PidRuntime, sh: &Shared, axis: usize, trim_pitch: i16) -> f32 {
    let mut ret = 0.0f32;
    // C: pid.c:1037-1039 — nur über den Knüppel skaliert, max. 100 °/s bei 50 % Ausschlag
    if axis == PITCH || rt.launch_control_mode != launch_control_mode::PITCHONLY {
        let stick_deflection = constrainf(sh.rc_deflection[axis], -0.5, 0.5);
        ret = LAUNCH_CONTROL_MAX_RATE * stick_deflection * 2.0;
    }
    // C: pid.c:1044-1056 (#if defined(USE_ACC)). Der Compile-Zweig ist über den
    // Laufzeitwert abgedeckt: ohne ACC-Sensor setzt pidInit
    // pidRuntime.launchControlAngleLimit auf 0 (pid_init.c:512-514), dann ist
    // der Zweig inert.
    if axis == PITCH && rt.launch_control_angle_limit > 0 && ret > 0.0 {
        let limit = rt.launch_control_angle_limit as f32;
        // C: pid.c:1046
        let current_angle = ((sh.attitude[PITCH] as i32 - trim_pitch as i32) as f32) / 10.0;
        if current_angle >= limit {
            // C: pid.c:1047-1048
            ret = 0.0;
        } else {
            // C: pid.c:1051-1053 — in den letzten 10° von der Eingangsrate auf 5 °/s skalieren
            let angle_delta = limit - current_angle;
            if angle_delta <= LAUNCH_CONTROL_ANGLE_WINDOW {
                ret = scale_rangef(
                    angle_delta,
                    0.0,
                    LAUNCH_CONTROL_ANGLE_WINDOW,
                    LAUNCH_CONTROL_MIN_RATE,
                    ret,
                );
            }
        }
    }
    ret
}
