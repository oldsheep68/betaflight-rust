// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/pid.c, src/main/flight/pid.h,
// src/main/sensors/gyro.c, src/main/common/maths.c
//! Einzelne Bausteine des Reglers: TPA, Anti-Gravity, I-Term-Behandlung und
//! dynamisches D-Filter. Den in C `static` gehaltenen Zustand besitzt der
//! Aufrufer (`PidParts`); die übrigen Laufzeitdaten liegen in `PidRuntime`.
//!
//! Ohne `USE_ADVANCED_TPA` und `USE_WING` bleibt beim TPA nur der klassische
//! Zweig; `USE_WING` liefert zudem kein `TERM_S` und kein Gier-TPA.

use crate::pid_init::{AxisFilter, PidRuntime};
use crate::shared::{mode, Shared, YAW};
use bf_common::filter::{pt1_filter_gain, pt2_filter_gain, pt3_filter_gain};
use bf_common::maths::RAD;

/// C: src/main/flight/pid.h:118 (`tpaMode_e`), ohne `USE_WING`.
pub const TPA_MODE_PD: u8 = 0;
/// C: src/main/flight/pid.h:119
pub const TPA_MODE_D: u8 = 1;

/// C: src/main/flight/pid.h:177 (`itermRelax_e`)
pub const ITERM_RELAX_OFF: u8 = 0;
/// C: src/main/flight/pid.h:178
pub const ITERM_RELAX_RP: u8 = 1;
/// C: src/main/flight/pid.h:179
pub const ITERM_RELAX_RPY: u8 = 2;
/// C: src/main/flight/pid.h:180
pub const ITERM_RELAX_RP_INC: u8 = 3;
/// C: src/main/flight/pid.h:181
pub const ITERM_RELAX_RPY_INC: u8 = 4;

/// C: src/main/flight/pid.h:186 (`itermRelaxType_e`)
pub const ITERM_RELAX_GYRO: u8 = 0;
/// C: src/main/flight/pid.h:187
pub const ITERM_RELAX_SETPOINT: u8 = 1;

/// C: src/main/flight/pid.h:62
pub const ITERM_RELAX_SETPOINT_THRESHOLD: f32 = 40.0;

/// C: src/main/sensors/gyro.h:139 (`DYN_LPF`)
pub const DYN_LPF_NONE: u8 = 0;
/// C: src/main/sensors/gyro.h:140
pub const DYN_LPF_PT1: u8 = 1;
/// C: src/main/sensors/gyro.h:141
pub const DYN_LPF_SVF: u8 = 2;
/// C: src/main/sensors/gyro.h:142
pub const DYN_LPF_PT2: u8 = 3;
/// C: src/main/sensors/gyro.h:143
pub const DYN_LPF_PT3: u8 = 4;

/// C: src/main/common/maths.h:185 (`constrainf`)
/// NaN bleibt wie in C unbehandelt: beide Vergleiche sind falsch, `amt` wird
/// zurückgegeben.
fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: src/main/common/maths.c:199 (`fapplyDeadband`)
fn fapply_deadband(value: f32, deadband: f32) -> f32 {
    if value.abs() < deadband {
        return 0.0;
    }
    if value >= 0.0 {
        value - deadband
    } else {
        value + deadband
    }
}

/// C: src/main/sensors/gyro.c:666 (`dynThrottle`)
fn dyn_throttle(throttle: f32) -> f32 {
    throttle * (1.0 - (throttle * throttle) / 3.0) * 1.5
}

/// Regler-Zustand, den C in Funktions-`static`-Variablen hält. Der Aufrufer
/// besitzt ihn; C initialisiert diese Variablen mit Null (BSS), ebenso `new`.
#[derive(Debug, Default)]
pub struct PidParts {
    /// C: `pidRuntime.tpaFactor`, geschrieben von `pidUpdateTpaFactor`. Da
    /// `update_tpa` `rt` unveränderlich bekommt, liegt das Ergebnis hier.
    pub tpa_factor: f32,
    /// C: `pidRuntime.antiGravityThrottleD`; `update_anti_gravity` schreibt
    /// zusätzlich in `PidRuntime`.
    pub anti_gravity_throttle_d: f32,
    /// C: `isTpaLowFaded` in `getTpaFactorClassic` (pid.c:444).
    is_tpa_low_faded: bool,
    /// C: `previousThrottle` in `pidUpdateAntiGravityThrottleFilter` (pid.c:514).
    previous_throttle: f32,
    /// C: `previousSetpoint` in `accelerationLimit` (pid.c:904).
    previous_setpoint: [f32; 3],
}

impl PidParts {
    pub fn new() -> Self {
        Self::default()
    }

    /// C: src/main/flight/pid.c:459 (`pidUpdateTpaFactor`), ohne
    /// `USE_ADVANCED_TPA` und `USE_WING` nur der klassische Zweig. C speichert
    /// das Ergebnis in `pidRuntime.tpaFactor`, hier in `self.tpa_factor`.
    pub fn update_tpa(&mut self, rt: &PidRuntime, throttle: f32) {
        let throttle = constrainf(throttle, 0.0, 1.0);
        self.tpa_factor = self.tpa_factor_classic(rt, throttle);
    }

    /// C: src/main/flight/pid.c:442 (`getTpaFactorClassic`); das `static bool
    /// isTpaLowFaded` ist `self.is_tpa_low_faded`.
    fn tpa_factor_classic(&mut self, rt: &PidRuntime, tpa_argument: f32) -> f32 {
        let past_low_breakpoint =
            tpa_argument >= rt.tpa_low_breakpoint || rt.tpa_low_breakpoint <= 0.01;
        // C initialisiert `tpaRate` mit 0.0 und überschreibt es in beiden Zweigen.
        let tpa_rate = if past_low_breakpoint || self.is_tpa_low_faded {
            let rate = rt.tpa_multiplier * libm::fmaxf(tpa_argument - rt.tpa_breakpoint, 0.0);
            if !rt.tpa_low_always && !self.is_tpa_low_faded {
                self.is_tpa_low_faded = true;
            }
            rate
        } else {
            rt.tpa_low_multiplier * (rt.tpa_low_breakpoint - tpa_argument)
        };
        1.0 - tpa_rate
    }

    /// C: src/main/flight/pid.c:512 (`pidUpdateAntiGravityThrottleFilter`); das
    /// `static float previousThrottle` ist `self.previous_throttle`.
    pub fn update_anti_gravity(&mut self, rt: &mut PidRuntime, throttle: f32) {
        let throttle_inv = 1.0 - throttle;
        let mut derivative = (throttle - self.previous_throttle).abs() * rt.pid_frequency;
        derivative *= throttle_inv * throttle_inv;
        // allgemein den niedrigen Gasbereich betonen
        if throttle > self.previous_throttle {
            // bei steigendem Gas noch stärker auf den niedrigen Bereich fokussieren
            derivative *= throttle_inv * 0.5;
        }
        self.previous_throttle = throttle;
        derivative = rt.anti_gravity_lpf.apply(derivative);
        // der niedrigere Grenzwert unterdrückt Spitzen relativ zu Tälern und
        // verlängert die Wirkung; PT2-Glättung der Gasableitung
        rt.anti_gravity_throttle_d = derivative;
        self.anti_gravity_throttle_d = derivative;
    }

    /// C: src/main/flight/pid.c:903 (`accelerationLimit`); das `static float
    /// previousSetpoint[XYZ_AXIS_COUNT]` ist `self.previous_setpoint`.
    /// `axis` außerhalb 0..3 wäre in C undefiniert und liefert hier den
    /// unveränderten Setpoint.
    pub fn acceleration_limit(&mut self, rt: &PidRuntime, axis: usize, setpoint: f32) -> f32 {
        let (Some(&previous), Some(&max_velocity)) =
            (self.previous_setpoint.get(axis), rt.max_velocity.get(axis))
        else {
            return setpoint;
        };
        let current_velocity = setpoint - previous;
        let setpoint = if current_velocity.abs() > max_velocity {
            if current_velocity > 0.0 {
                previous + max_velocity
            } else {
                previous - max_velocity
            }
        } else {
            setpoint
        };
        if let Some(slot) = self.previous_setpoint.get_mut(axis) {
            *slot = setpoint;
        }
        setpoint
    }
}

/// C: src/main/flight/pid.c:929 (`rotateItermAndAxisError`). Der doppelte
/// `if (pidRuntime.itermRotation)` im C-Original ist innerlich immer wahr und
/// wird hier zu einer Prüfung zusammengefasst (siehe Bericht, C-Fund).
pub fn rotate_iterm(rt: &PidRuntime, sh: &mut Shared) {
    if rt.iterm_rotation {
        let gyro_to_angle = rt.dt * RAD;
        let mut rotation = [0.0; 3];
        for (i, r) in rotation.iter_mut().enumerate() {
            *r = sh.gyro[i] * gyro_to_angle;
        }
        let mut v = [0.0; 3];
        for (i, slot) in v.iter_mut().enumerate() {
            *slot = sh.pid[i].i;
        }
        rotate_vector(&mut v, &rotation);
        for (i, slot) in v.iter().enumerate() {
            sh.pid[i].i = *slot;
        }
    }
}

/// C: src/main/flight/pid.c:916 (`rotateVector`)
/// v um den Rotationsvektor `rotation` drehen; Rotation in Radiant, alle
/// Elemente müssen klein sein. `v` wird während der Schleife überschrieben.
fn rotate_vector(v: &mut [f32; 3], rotation: &[f32; 3]) {
    for (i, &r) in rotation.iter().enumerate() {
        let i_1 = (i + 1) % 3;
        let i_2 = (i + 2) % 3;
        let new_v = v[i_1] + v[i_2] * r;
        v[i_2] -= v[i_1] * r;
        v[i_1] = new_v;
    }
}

/// C: src/main/flight/pid.c:951 (`applyItermRelax`); liefert den neuen
/// `itermErrorRate`. `pt1FilterApply(windupLpf)` läuft auch, wenn `itermRelax`
/// aus ist. `axis` außerhalb 0..3 wäre in C undefiniert und lässt den
/// Fehlerwert unverändert.
pub fn iterm_relax(
    rt: &mut PidRuntime,
    sh: &Shared,
    axis: usize,
    iterm: f32,
    gyro_rate: f32,
    error_rate: f32,
    setpoint: f32,
) -> f32 {
    let Some(lpf) = rt.windup_lpf.get_mut(axis) else {
        return error_rate;
    };
    let setpoint_lpf = lpf.apply(setpoint);
    let setpoint_hpf = (setpoint - setpoint_lpf).abs();
    let mut error_rate = error_rate;
    if rt.iterm_relax != ITERM_RELAX_OFF
        && (axis < YAW
            || rt.iterm_relax == ITERM_RELAX_RPY
            || rt.iterm_relax == ITERM_RELAX_RPY_INC)
    {
        let mut iterm_relax_threshold = ITERM_RELAX_SETPOINT_THRESHOLD;
        if sh.in_mode(mode::ANGLE) {
            iterm_relax_threshold *= 0.2;
        }
        // C: MAX(0, 1 - setpointHpf / threshold) ist `(0 > x) ? 0 : x`;
        // so bleibt auch das NaN-Verhalten erhalten.
        let relax = 1.0 - setpoint_hpf / iterm_relax_threshold;
        let iterm_relax_factor = if relax < 0.0 { 0.0 } else { relax };
        let is_decreasing_i =
            (iterm > 0.0 && error_rate < 0.0) || (iterm < 0.0 && error_rate > 0.0);
        if rt.iterm_relax >= ITERM_RELAX_RP_INC && is_decreasing_i {
            // nichts tun, den vorberechneten itermErrorRate verwenden
        } else if rt.iterm_relax_type == ITERM_RELAX_SETPOINT {
            error_rate *= iterm_relax_factor;
        } else if rt.iterm_relax_type == ITERM_RELAX_GYRO {
            error_rate = fapply_deadband(setpoint_lpf - gyro_rate, setpoint_hpf);
        } else {
            error_rate = 0.0;
        }
    }
    error_rate
}

/// C: src/main/flight/pid.c:556 (`pidApplyThrustLinearization`)
pub fn apply_thrust_linearization(rt: &PidRuntime, motor: f32) -> f32 {
    let e = rt.thrust_linearization;
    let inv = 1.0 - motor;
    motor * (1.0 + e * inv * (1.0 + e * (inv - motor)))
}

/// C: src/main/flight/pid.c:570 (`pidCompensateThrustLinearization`)
pub fn compensate_thrust_linearization(rt: &PidRuntime, throttle: f32) -> f32 {
    if rt.thrust_linearization != 0.0 {
        let e = rt.thrust_linearization;
        throttle * (1.0 - e * (1.0 - throttle))
    } else {
        throttle
    }
}

/// C: src/main/flight/pid.h:126 (`term_e`), ohne `USE_WING` nur P und D.
#[derive(Clone, Copy, PartialEq)]
pub enum Term {
    P,
    D,
}

/// C: src/main/flight/pid.c:1065 (`getTpaFactor`) mit `isTpaActive`
/// (pid.c:277), ohne `USE_WING`: `axis` entfällt. `factor` ist
/// `pidRuntime.tpaFactor`. Wie in C gilt für `Term::D` der Faktor immer, für
/// `Term::P` nur bei aktivem TPA.
pub fn tpa_for(tpa_mode: u8, factor: f32, term: Term) -> f32 {
    let tpa_active = match tpa_mode {
        TPA_MODE_PD => matches!(term, Term::P | Term::D),
        TPA_MODE_D => matches!(term, Term::D),
        _ => false,
    };
    match term {
        Term::P => {
            if tpa_active {
                factor
            } else {
                1.0
            }
        }
        Term::D => factor,
    }
}

/// C: src/main/flight/pid.c:1728 (`dynLpfCutoffFreq`)
/// `max - min` ist in C `int` und kann negativ sein.
pub fn dyn_lpf_cutoff(throttle: f32, min: u16, max: u16, expo: u8) -> f32 {
    let expof = expo as f32 / 10.0;
    let curve = throttle * (1.0 - throttle) * expof + throttle;
    (max as i32 - min as i32) as f32 * curve + min as f32
}

/// C: src/main/flight/pid.c:1691 (`dynLpfDTermUpdate`). Die C-Union
/// `dtermLowpass` ist in Rust ein `AxisFilter`; nur der zur Laufzeit passenden
/// Variante wird aktualisiert. Ist die Union in C nicht initialisiert
/// (`nullFilterApply`, z. B. SVF oberhalb der Nyquistfrequenz), enthält
/// `AxisFilter::None` keinen Zustand und bleibt unverändert — die Filter-
/// Koeffizienten sind dann für das Filtern ohnehin unwirksam.
pub fn dyn_lpf_dterm_update(rt: &mut PidRuntime, throttle: f32) {
    if rt.dyn_lpf_filter == DYN_LPF_NONE {
        return;
    }
    let dt = rt.dt;
    let cutoff_freq = if rt.dyn_lpf_curve_expo > 0 {
        dyn_lpf_cutoff(
            throttle,
            rt.dyn_lpf_min,
            rt.dyn_lpf_max,
            rt.dyn_lpf_curve_expo,
        )
    } else {
        libm::fmaxf(
            dyn_throttle(throttle) * rt.dyn_lpf_max as f32,
            rt.dyn_lpf_min as f32,
        )
    };
    match rt.dyn_lpf_filter {
        DYN_LPF_PT1 => {
            let k = pt1_filter_gain(cutoff_freq, dt);
            for f in rt.dterm_lowpass.iter_mut() {
                if let AxisFilter::Pt1(p) = f {
                    p.set_k(k);
                }
            }
        }
        DYN_LPF_SVF => {
            // auf unter die Nyquistfrequenz begrenzen (C: MIN-Makro)
            let nyquist = 0.475 / dt;
            let cutoff = if cutoff_freq < nyquist {
                cutoff_freq
            } else {
                nyquist
            };
            for f in rt.dterm_lowpass.iter_mut() {
                if let AxisFilter::Svf(s) = f {
                    s.update(cutoff, dt);
                }
            }
        }
        DYN_LPF_PT2 => {
            let k = pt2_filter_gain(cutoff_freq, dt);
            for f in rt.dterm_lowpass.iter_mut() {
                if let AxisFilter::Pt2(p) = f {
                    p.set_k(k);
                }
            }
        }
        DYN_LPF_PT3 => {
            let k = pt3_filter_gain(cutoff_freq, dt);
            for f in rt.dterm_lowpass.iter_mut() {
                if let AxisFilter::Pt3(p) = f {
                    p.set_k(k);
                }
            }
        }
        _ => {}
    }
}
