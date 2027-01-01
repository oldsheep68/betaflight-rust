// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/mixer.c
//! Mischer-Hauptfunktion `mixTable`: aus den Reglerausgängen (`pidData[].Sum`)
//! und dem Gas entstehen die Motorwerte eines Takts. Die C-Globalen `motor`,
//! `motor_disarmed`, `mixerThrottle` und die Funktions-statics von
//! `updateDynLpfCutoffs`, `applyRpmLimiter` und `applyCrashFlipModeToMotors`
//! werden hier als [`Mixer`] getragen; `throttle`/`motorOutput*` liegen in
//! [`Throttle`], `mixerRuntime` in [`MixerRuntime`], `motorMixRange` und die
//! übrigen Eingaben in [`Shared`], die Regler-filter in [`Pid`].
//! Servos und die Ausgabe an die Regler sind nicht enthalten. Autopilot-Gas
//! (Höhenhaltung, GPS Rescue, `autopilotStopsMotor`) entfällt bis M3.

use crate::mixer_adjust::{adjust, apply_mix, throttle_limit, MixCtx, RpmLimiter};
use crate::mixer_crashflip::CrashFlip;
use crate::mixer_init::MixerRuntime;
use crate::mixer_throttle::Throttle;
use crate::pid::Pid;
use crate::pid_crash::launch_control_mode;
use crate::pid_parts::{compensate_thrust_linearization, dyn_lpf_dterm_update};
use crate::shared::{feature, mode, rc_us_to_norm, Shared, PITCH, ROLL, THROTTLE, YAW};
use bf_config::gen_pg::{ControlRateProfiles, Flight3DConfig, MixerConfig, PidProfiles, RxConfig};

/// C: `PID_MIXER_SCALING` (`src/main/flight/pid.h:35`)
const PID_MIXER_SCALING: f32 = 1000.0;
/// C: `PIDSUM_LIMIT_MAX` (`src/main/flight/pid.h:40`)
const PIDSUM_LIMIT_MAX: u16 = 1000;
/// C: `DYN_LPF_THROTTLE_STEPS` (`src/main/flight/mixer.c:71`)
const DYN_LPF_THROTTLE_STEPS: f32 = 100.0;
/// C: `DYN_LPF_THROTTLE_UPDATE_DELAY_US` (`src/main/flight/mixer.c:72`)
const DYN_LPF_THROTTLE_UPDATE_DELAY_US: i32 = 5000;
/// C: `THROTTLE_LIMIT_TYPE_OFF` (`src/main/fc/controlrate_profile.h:43`)
const THROTTLE_LIMIT_TYPE_OFF: u8 = 0;
/// C: Standard von `motorConfig()->maxthrottle` (`src/main/pg/motor.c:93`)
const DEFAULT_MAXTHROTTLE: u16 = 2000;

/// C: `constrainf` (`src/main/common/maths.h:185`)
fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: `-currentPidProfile->pidSumLimit` (`src/main/flight/mixer.c:721`).
/// Die Negation passiert in C im Ganzzahlbereich (`int`), erst danach wird
/// nach `float` gewandelt — 0 wird so zu `+0.0`, nicht zu `-0.0`.
fn neg_sum_limit(limit: u16) -> f32 {
    (-i32::from(limit)) as f32
}

/// Eingaben eines Takts, die weder aus [`Shared`] noch aus dem Zustand des
/// [`Mixer`] kommen: die Konfigurationsgruppen, die C über `mixerConfig()`,
/// `flight3DConfig()`, `currentControlRateProfile`, `currentPidProfile` und
/// `rxConfig()` liest, sowie `kv` und `battery_voltage`
/// (`motorEstimateMaxRpm`), `dshot` (`isMotorProtocolDshot()`),
/// `dshot_telemetry` (`useDshotTelemetry`) und `cos_tilt`
/// (`getCosTiltAngle()`).
pub struct MixInput<'a> {
    pub mixer: &'a MixerConfig,
    pub flight3d: &'a Flight3DConfig,
    pub rates: &'a ControlRateProfiles,
    pub profile: &'a PidProfiles,
    pub rx: &'a RxConfig,
    pub kv: u16,
    pub dshot: bool,
    pub dshot_telemetry: bool,
    pub battery_voltage: u16,
    pub cos_tilt: f32,
}

/// Mischer mit dem in C `static` gehaltenen Zustand von `mixTable` und seinen
/// Hilfunktionen. Der Aufrufer besitzt ihn; C initialisiert diese Variablen
/// mit Null (BSS), ebenso `new` — ausser `motor`/`motor_disarmed` (Disarm-Wert,
/// wie `mixerResetDisarmedMotors`) und `dynLpfPreviousQuantizedThrottle` (-1).
pub struct Mixer {
    /// C: `mixerRuntime`
    pub rt: MixerRuntime,
    /// C: `throttle`, `rcThrottle`, `motorOutputMin`, `motorRangeMin`,
    /// `motorRangeMax`, `motorOutputRange`, `motorOutputMixSign` und die
    /// Funktions-statics von `calculateThrottleAndCurrentMotorEndpoints`
    pub thr: Throttle,
    /// C: `motor` (`src/main/flight/mixer.c:89`)
    pub motor: [f32; 8],
    /// C: `motor_disarmed` (`src/main/flight/mixer.c:89`)
    pub motor_disarmed: [f32; 8],
    /// C: `mixerThrottle` (`mixerGetThrottle`, `src/main/flight/mixer.c:887`)
    pub throttle_out: f32,
    /// C: `motorConfig()->maxthrottle`. `mixTable` braucht den Wert über
    /// `areMotorsSaturated()` im Drehzahlbegrenzer; der Aufrufer stellt ihn
    /// aus der Motor-Konfiguration ein (Standard 2000).
    pub maxthrottle: u16,
    /// C: Statics und Globale von `applyCrashFlipModeToMotors`
    /// (`src/main/flight/mixer.c:290-413`)
    pub crash: CrashFlip,
    /// C: `prevError` in `applyRpmLimiter` (`src/main/flight/mixer.c:419`)
    pub rpm: RpmLimiter,
    /// C: `lastDynLpfUpdateUs` in `updateDynLpfCutoffs` (`src/main/flight/mixer.c:549`)
    pub dyn_lpf_last_update_us: u32,
    /// C: `updateHoldoff` in `updateDynLpfCutoffs` (`src/main/flight/mixer.c:550`)
    pub dyn_lpf_holdoff: bool,
    /// C: `dynLpfPreviousQuantizedThrottle` in `updateDynLpfCutoffs`
    /// (`src/main/flight/mixer.c:551`), Startwert -1
    pub dyn_lpf_prev_quantized: i32,
}

impl Mixer {
    /// `motor` und `motor_disarmed` starten auf dem Disarm-Wert
    /// (`mixerResetDisarmedMotors`, `src/main/flight/mixer_init.c:505`).
    pub fn new(rt: MixerRuntime) -> Self {
        let disarm = rt.ends.disarm;
        Self {
            rt,
            thr: Throttle::new(),
            motor: [disarm; 8],
            motor_disarmed: [disarm; 8],
            throttle_out: 0.0,
            maxthrottle: DEFAULT_MAXTHROTTLE,
            crash: CrashFlip::new(),
            rpm: RpmLimiter::new(),
            dyn_lpf_last_update_us: 0,
            dyn_lpf_holdoff: false,
            dyn_lpf_prev_quantized: -1,
        }
    }

    /// C: `mixTable` (`src/main/flight/mixer.c:693`).
    /// Liest `sh.pid[].sum`, `sh.rc_command`, `sh.rc_data[THROTTLE]` u. a.,
    /// schreibt `self.motor`, `sh.motor_mix_range`, `self.throttle_out` sowie
    /// über `pid` `tpaFactor`/`antiGravityThrottleD`. `Some(gas)` bedeutet:
    /// Die dynamischen Filter wurden nachgestellt, der Aufrufer reicht `gas`
    /// an `dynLpfGyroUpdate` weiter (das D-Filter übernimmt `run` selbst über
    /// `dyn_lpf_dterm_update`).
    pub fn run(
        &mut self,
        sh: &mut Shared,
        pid: &mut Pid,
        inp: &MixInput,
        now_us: u32,
    ) -> Option<f32> {
        let launch_control_active = sh.launch_control;
        let airmode_enabled = sh.airmode || launch_control_active;

        // Gas muss vor dem Mischen bekannt sein
        // (C: calculateThrottleAndCurrentMotorEndpoints, mixer.c:696)
        self.thr.update(
            &mut self.rt,
            sh,
            inp.flight3d,
            inp.rx.midrc,
            inp.rx.mincheck,
            inp.dshot,
            now_us,
        );

        // When crash flip mode controls the motors, mixing is complete.
        // Do not send throttle to the anti-gravity filter here. This is intentional.
        // The filter output keeps the value that it had when crash flip started.
        // Usually this value is very small after throttle cut and disarm.
        // When crash flip stops, the value continues to decrease.
        // If the filter gets throttle here, a throttle movement during crash flip
        // can increase P and I immediately before take-off (see #15910).
        if self.crash.apply(
            &self.rt,
            &self.thr,
            sh,
            inp.mixer,
            inp.cos_tilt,
            &mut self.motor,
        ) {
            return None;
        }

        // Startkontrolle PITCHONLY mischt mit der Launch-Tabelle (C: mixer.c:704-708)
        let launch_mix = launch_control_active
            && inp.profile.launchControlMode == launch_control_mode::PITCHONLY;

        // PID-Summen begrenzen und skalieren (C: mixer.c:720-737)
        let sum_limit = inp.profile.pidSumLimit;
        let scaled_roll = constrainf(
            sh.pid[ROLL].sum,
            neg_sum_limit(sum_limit),
            f32::from(sum_limit),
        ) / PID_MIXER_SCALING;
        let scaled_pitch = constrainf(
            sh.pid[PITCH].sum,
            neg_sum_limit(sum_limit),
            f32::from(sum_limit),
        ) / PID_MIXER_SCALING;
        // Im Yaw-Spin auf das Maximum stellen, damit die Motorautorität nicht begrenzt wird
        let yaw_limit = if sh.yaw_spin {
            PIDSUM_LIMIT_MAX
        } else {
            inp.profile.pidSumLimitYaw
        };
        let mut scaled_yaw = constrainf(
            sh.pid[YAW].sum,
            neg_sum_limit(yaw_limit),
            f32::from(yaw_limit),
        ) / PID_MIXER_SCALING;
        if inp.mixer.yaw_motors_reversed == 0 {
            scaled_yaw = -scaled_yaw;
        }

        // Gaslimit skalieren oder clippen (C: mixer.c:739-742)
        if inp.rates.throttle_limit_type != THROTTLE_LIMIT_TYPE_OFF {
            self.thr.throttle =
                throttle_limit(inp.rates, inp.mixer.rpm_limit != 0, self.thr.throttle);
        }

        // Anti-Gravity und TPA bekommen das skalierte Gas ohne Dyn-Idle-Anteil
        pid.parts
            .update_anti_gravity(&mut pid.rt, self.thr.throttle);
        pid.parts.update_tpa(&pid.rt, self.thr.throttle);

        // Dynamische Filter sauber halten, ohne unnötige dynamische Änderungen
        // (C: updateDynLpfCutoffs, mixer.c:547-567)
        let mut dyn_lpf_gas = None;
        if self.dyn_lpf_holdoff
            && (now_us.wrapping_sub(self.dyn_lpf_last_update_us) as i32)
                >= DYN_LPF_THROTTLE_UPDATE_DELAY_US
        {
            self.dyn_lpf_holdoff = false;
        }
        if !self.dyn_lpf_holdoff {
            // Quantisieren, damit die Filter nicht bei jeder Gasänderung nachgestellt werden
            let quantized = libm::rintf(self.thr.throttle * DYN_LPF_THROTTLE_STEPS) as i32;
            if quantized != self.dyn_lpf_prev_quantized {
                // Zurückskalieren, damit die Filterstufen reproduzierbar bleiben
                let gas = quantized as f32 / DYN_LPF_THROTTLE_STEPS;
                dyn_lpf_dterm_update(&mut pid.rt, gas);
                self.dyn_lpf_prev_quantized = quantized;
                self.dyn_lpf_last_update_us = now_us;
                self.dyn_lpf_holdoff = true;
                dyn_lpf_gas = Some(gas);
            }
        }

        // Gas-Boost, wenn sich das Gas schnell bewegt (C: mixer.c:770-775)
        if pid.rt.throttle_boost > 0.0 {
            let throttle_hpf = self.thr.throttle - pid.rt.throttle_lpf.apply(self.thr.throttle);
            self.thr.throttle = constrainf(
                self.thr.throttle + pid.rt.throttle_boost * throttle_hpf,
                0.0,
                1.0,
            );
        }

        // Blackbox-Gas: mit Skalierung und Boost, aber ohne TL-Kompensation,
        // Dyn-Idle oder Airmode (C: mixer.c:777)
        self.throttle_out = self.thr.throttle;

        // Dyn-Idle: 1 % Mindestgas, wenn der Stick auf Null steht (C: mixer.c:779-782)
        if self.rt.dyn_idle_min_rps > 0.0 {
            // C: MAX(throttle, 0.01f)
            self.thr.throttle = if self.thr.throttle > 0.01 {
                self.thr.throttle
            } else {
                0.01
            };
        }

        // Schublinearisierung: Gas reduzieren, um den zusätzlichen
        // Motorausgang auszugleichen (C: mixer.c:784-787)
        self.thr.throttle = compensate_thrust_linearization(&pid.rt, self.thr.throttle);

        // Drehzahlgrenze (C: mixer.c:789-792)
        if inp.mixer.rpm_limit != 0 && inp.dshot_telemetry && sh.armed() {
            let saturated = self.motors_saturated(self.maxthrottle);
            let mut ctx = MixCtx {
                rt: &mut self.rt,
                thr: &mut self.thr,
                sh: &mut *sh,
            };
            self.rpm.apply(
                &mut ctx,
                inp.rx.maxcheck,
                inp.kv,
                inp.battery_voltage,
                saturated,
                pid.rt.dt,
            );
        }

        // Gewünschte Ausgabe aus Roll/Nick/Gier (C: mixer.c:795-806)
        let active = if launch_mix {
            &self.rt.launch
        } else {
            &self.rt.current
        };
        let mut mix = [0.0f32; 8];
        let mut mix_max = 0.0f32;
        let mut mix_min = 0.0f32;
        for i in 0..self.rt.motor_count {
            let (Some(m), Some(slot)) = (active.get(i), mix.get_mut(i)) else {
                break;
            };
            let v = scaled_roll * m.roll + scaled_pitch * m.pitch + scaled_yaw * m.yaw;
            if v > mix_max {
                mix_max = v;
            } else if v < mix_min {
                mix_min = v;
            }
            *slot = v;
        }

        // Die folgenden festen Gaswerte erscheinen nicht im Blackbox-Log
        // Yaw-Spin: 50 % Gas geben ohne Airmode die maximale Autorität (C: mixer.c:809-813)
        if sh.yaw_spin && !airmode_enabled {
            self.thr.throttle = 0.5;
        }

        // Startkontrolle: Gas bleibt auf Minimum, bis der Pilot auslöst (C: mixer.c:816-819)
        if launch_control_active {
            self.thr.throttle = 0.0;
        }

        // M3: Höhenhaltung und GPS Rescue entfallen (kein Autopilot-Gas).

        sh.motor_mix_range = mix_max - mix_min;

        // Verteilung je nach `mixer_type` (C: mixer.c:846-862)
        {
            let mut ctx = MixCtx {
                rt: &mut self.rt,
                thr: &mut self.thr,
                sh: &mut *sh,
            };
            adjust(
                &mut ctx,
                inp.mixer.mixer_type,
                &mut mix,
                mix_min,
                mix_max,
                airmode_enabled,
            );
        }

        // M3: `autopilotStopsMotor()` entfällt (kein Autopilot).
        // MOTOR_STOP prüft den Rohkanal gegen `mincheck`; während GPS Rescue,
        // Höhen- oder Positionshaltung und Startkontrolle ist er aus (C: mixer.c:864-873)
        let motor_stop = sh.has_feature(feature::MOTOR_STOP)
            && sh.armed()
            && !self.rt.feature3d_enabled
            && !airmode_enabled
            && !sh.in_mode(mode::GPS_RESCUE | mode::ALT_HOLD | mode::POS_HOLD | mode::LAUNCH)
            && sh.rc_data[THROTTLE] < rc_us_to_norm(f32::from(inp.rx.mincheck));
        if motor_stop {
            self.stop();
        } else {
            // Mix auf die Motor-Endpunkte anwenden (C: mixer.c:874-877)
            let thrust = crate::mixer_adjust::PidRuntime {
                thrust_linearization: pid.rt.thrust_linearization,
            };
            let ctx = MixCtx {
                rt: &mut self.rt,
                thr: &mut self.thr,
                sh: &mut *sh,
            };
            apply_mix(
                &ctx,
                &thrust,
                inp.dshot,
                launch_mix,
                &mix,
                &self.motor_disarmed,
                &mut self.motor,
            );
        }

        dyn_lpf_gas
    }

    /// C: `areMotorsRunning` (`src/main/flight/mixer_init.c:298`).
    /// Scharfgeschaltet gilt immer als laufend, sonst läuft ein Motor, dessen
    /// Disarm-Wert von `disarmMotorOutput` abweicht.
    pub fn motors_running(&self, sh: &Shared) -> bool {
        if sh.armed() {
            return true;
        }
        for i in 0..self.rt.motor_count {
            if let Some(d) = self.motor_disarmed.get(i) {
                if *d != self.rt.ends.disarm {
                    return true;
                }
            }
        }
        false
    }

    /// C: `areMotorsSaturated` (`src/main/flight/mixer_init.c:314`).
    /// `maxthrottle` ist `motorConfig()->maxthrottle`.
    pub fn motors_saturated(&self, maxthrottle: u16) -> bool {
        for i in 0..self.rt.motor_count {
            if let Some(m) = self.motor.get(i) {
                if *m >= f32::from(maxthrottle) {
                    return true;
                }
            }
        }
        false
    }

    /// C: `applyMotorStop` (`src/main/flight/mixer.c:535`) bzw. `stopMotors`
    /// (`src/main/flight/mixer.c:112`), ohne `writeMotors`/`delay` — die
    /// Ausgabe an die Regler ist nicht im Umfang. Alle Motoren auf Disarm.
    pub fn stop(&mut self) {
        for i in 0..self.rt.motor_count {
            if let Some(m) = self.motor.get_mut(i) {
                *m = self.rt.ends.disarm;
            }
        }
    }
}
