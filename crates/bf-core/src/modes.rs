// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/core.c
//! Verarbeitung eines Empfängerpakets, Teil 2: `processRxModes` aus `core.c`.
//! Automatisches Entschärfen, Knüppelkombinationen, ANGLE/HORIZON, Headfree,
//! Passthru und die Zusatzfunktionen. GPS Rescue, Höhen- und Positionshaltung,
//! Autopilot und Start für Flächen bleiben aus (M3).
//!
//! `isFixedWing()` wird hier — wie T-930 für Headfree verlangt — über den
//! Mischer-Modus aus der Konfiguration geprüft; `arm.rs` und `rx_process.rs`
//! nehmen ihn noch als falsch an (Oberflächenmodelle sind nicht portiert).
//! Das ist eine bewusste Inkonsistenz, die ein späterer Task auflösen muss.

use bf_config::gen_pg::{
    ArmingConfig, Flight3DConfig, MixerConfig, ModeActivationConditions, RxConfig, SystemConfig,
};
use bf_config::pg::Config;
use bf_flight::shared::{arming, feature, mode, sensor, BoxId, DisarmReason, Shared};

use crate::rc_controls::{throttle_low, StickHost, Sticks};
use crate::rc_modes::{Conditions, Modes, MAX_MODE_ACTIVATION_CONDITION_COUNT};

/// C: `BEEPER_ARMED` (`src/main/io/beeper.h`)
pub const BEEPER_ARMED: u8 = 16;
/// C: `BEEPER_CRASHFLIP_MODE` (`src/main/io/beeper.h`)
pub const BEEPER_CRASHFLIP_MODE: u8 = 20;

/// C: `MIXER_FLYING_WING` (`src/main/flight/mixer.h:47`)
pub const MIXER_FLYING_WING: u8 = 8;
/// C: `MIXER_AIRPLANE` (`src/main/flight/mixer.h:53`)
pub const MIXER_AIRPLANE: u8 = 14;
/// C: `MIXER_CUSTOM_AIRPLANE` (`src/main/flight/mixer.h:63`),
/// zählt bei `isFixedWing()` mit (`mixer_init.c:518`), nicht aber beim
/// Headfree-Verbot in `processRxModes`.
pub const MIXER_CUSTOM_AIRPLANE: u8 = 24;

/// Einflüsse der Betriebsarten auf den Rest
#[derive(Debug, Default, PartialEq)]
pub struct ModeResult {
    /// C: `rescheduleTask(TASK_ATTITUDE, TASK_PERIOD_HZ(acc.sampleRateHz / imu_process_denom))`:
    /// die Lageberechnung läuft mit der vollen Rate statt mit 100 Hz.
    pub attitude_fast: bool,
    /// C: `imuQuaternionHeadfreeOffsetSet()` ist dran (BOXHEADADJ). Der Aufrufer
    /// setzt die Bezugsrichtung und piept bei Erfolg `BEEPER_RX_SET`.
    pub headfree_offset: bool,
    /// C: `beeperSilence()` wurde aufgerufen; `sh.beeper` bleibt davon unberührt.
    pub silence_beeper: bool,
    /// C: `pidSetAntiGravityState(IS_RC_MODE_ACTIVE(BOXANTIGRAVITY) || featureIsEnabled(FEATURE_ANTI_GRAVITY))`.
    pub anti_gravity: bool,
}

/// Zustand von `processRxModes` (`src/main/fc/core.c:1025`).
pub struct ModeProcess {
    /// C: `static bool armedBeeperOn` in `processRxModes`.
    armed_beeper_on: bool,
}

impl ModeProcess {
    pub fn new() -> Self {
        Self {
            armed_beeper_on: false,
        }
    }

    /// C: `armedBeeperOn` aus `processRxModes`, für Diagnose und Tests.
    pub fn armed_beeper_on(&self) -> bool {
        self.armed_beeper_on
    }

    /// C: `processRxModes` (`src/main/fc/core.c:1025`).
    /// `sticks` läuft zwischen dem automatischen Entschärfen und `modes.update`, wie in C.
    /// `disarm_at_us` ist C `disarmAt`; es gehört dem Aufrufer (`ArmControl`).
    /// `delta_us` ist der Abstand zum letzten Aufruf der Empfängeraufgabe
    /// (`getTaskDeltaTimeUs(TASK_SELF)`).
    #[allow(clippy::too_many_arguments)]
    pub fn run<H: StickHost>(
        &mut self,
        sh: &mut Shared,
        cfg: &Config,
        now_us: u32,
        delta_us: i32,
        sticks: &mut Sticks,
        modes: &mut Modes,
        host: &mut H,
        disarm_at_us: &mut u32,
    ) -> ModeResult {
        let rx_cfg = cfg.get::<RxConfig>();
        let f3d_cfg = cfg.get::<Flight3DConfig>();
        let arming_cfg = cfg.get::<ArmingConfig>();
        let system_cfg = cfg.get::<SystemConfig>();
        let mixer_cfg = cfg.get::<MixerConfig>();

        let mut result = ModeResult::default();

        // C: `const throttleStatus_e throttleStatus = calculateThrottleStatus();`
        // `true` entspricht `THROTTLE_LOW`.
        let throttle_is_low = throttle_low(sh, rx_cfg, f3d_cfg);

        // When armed and motors aren't spinning, do beeps and then disarm
        // board after delay so users without buzzer won't lose fingers.
        // mixTable constrains motor commands, so checking  throttleStatus is enough
        // C: `const timeUs_t autoDisarmDelayUs = armingConfig()->auto_disarm_delay * 1e6f;`
        let auto_disarm_delay_us = (f32::from(arming_cfg.auto_disarm_delay) * 1e6f32) as u32;
        // C: `!isFixedWing()` (`mixer_init.c:532` über `mixerModeIsFixedWing`).
        let fixed_wing = matches!(
            mixer_cfg.mixerMode,
            MIXER_FLYING_WING | MIXER_AIRPLANE | MIXER_CUSTOM_AIRPLANE
        );
        // C-Bedingung zusätzlich: `!FLIGHT_MODE(GPS_RESCUE_MODE)` (disable
        // auto-disarm when GPS Rescue is active) sowie
        // `!flightPlanNavIsRescuePlanActive()` und
        // `!flightPlanNavIsRescueDescentActive()` — der Flugplan ist nicht
        // portiert (M3), in C sind beide hier falsch.
        if sh.armed()
            && sh.has_feature(feature::MOTOR_STOP) // enable auto-disarm if motor_stop is enabled
            && !fixed_wing
            && !sh.has_feature(feature::F3D)
            && !sh.airmode
            && !sh.in_mode(mode::GPS_RESCUE)
        {
            if sticks.using_sticks_to_arm {
                if throttle_is_low {
                    // C-FIX(F-126): Zeitvergleich über die Differenz
                    if auto_disarm_delay_us > 0 && now_us.wrapping_sub(*disarm_at_us) as i32 > 0 {
                        // auto-disarm configured and delay is over
                        host.disarm(sh, DisarmReason::ThrottleTimeout);
                        self.armed_beeper_on = false;
                    } else {
                        // still armed; do warning beeps while armed
                        sh.beeper = BEEPER_ARMED;
                        self.armed_beeper_on = true;
                    }
                } else {
                    // throttle is not low - extend disarm time
                    *disarm_at_us = now_us.wrapping_add(auto_disarm_delay_us);

                    if self.armed_beeper_on {
                        result.silence_beeper = true;
                        self.armed_beeper_on = false;
                    }
                }
            } else {
                // arming is via AUX switch; beep while throttle low
                if throttle_is_low {
                    sh.beeper = BEEPER_ARMED;
                    self.armed_beeper_on = true;
                } else if self.armed_beeper_on {
                    result.silence_beeper = true;
                    self.armed_beeper_on = false;
                }
            }
        } else {
            // extend auto-disarm timer
            *disarm_at_us = now_us.wrapping_add(auto_disarm_delay_us);
        }

        // C: `if (!(IS_RC_MODE_ACTIVE(BOXPARALYZE) && !ARMING_FLAG(ARMED)) && !cmsInMenu)`
        // — CMS ist nicht portiert, der `cmsInMenu`-Teil entfällt.
        if !sh.box_active(BoxId::Paralyze) || sh.armed() {
            sticks.process(
                host,
                sh,
                rx_cfg,
                delta_us,
                arming_cfg.gyro_cal_on_first_arm != 0,
                system_cfg.enableStickProfileSwitch != 0,
            );
        }

        // C: `if (featureIsEnabled(FEATURE_INFLIGHT_ACC_CAL)) updateInflightCalibrationState();`
        // Entfällt hier: Der Zustand der Inflight-Kalibrierung (`AccInflightCalibration*`)
        // gehört zur ACC-Kalibrierung, nicht zu den Betriebsarten.

        // C: `updateActivatedModes()`
        let mut conditions: Conditions = [ModeActivationConditions {
            modeId: 0,
            auxChannelIndex: 0,
            range_startStep: 0,
            range_endStep: 0,
            modeLogic: 0,
            linkedTo: 0,
        }; MAX_MODE_ACTIVATION_CONDITION_COUNT];
        for (i, slot) in conditions.iter_mut().enumerate() {
            *slot = *cfg.get_at::<ModeActivationConditions>(i);
        }
        modes.update(now_us, sh, &conditions);

        // C: `if (crashFlipModeActive) beeper(BEEPER_CRASHFLIP_MODE);` (USE_DSHOT)
        if sh.crash_flip {
            sh.beeper = BEEPER_CRASHFLIP_MODE;
        }

        // C: `processRcAdjustments(currentControlRateProfile)` — Verstellung im Flug entfällt hier.
        // C: Telemetrie-Umschaltung (`FEATURE_TELEMETRY`, geteilter Port) entfällt hier.
        // C: VTX: `vtxUpdateActivatedChannel()` macht `Fc::vtx_inputs`; `handleVTXControlButton()` entfällt.

        // C: ANGLE-Block (`core.c:1104`). C liest hier auch `ALT_HOLD_MODE` und
        // `POS_HOLD_MODE` mit (im Vergleichsziel einkompiliert); `LAUNCH_MODE`
        // steht unter `USE_WING && USE_LAUNCH_WING` und ist dort auskompiliert.
        // Die Modi bleiben hier aus (M3).
        let mut can_use_horizon = true;
        if (sh.box_active(BoxId::Angle)
            || sh.failsafe_active
            || sh.in_mode(mode::ALT_HOLD | mode::POS_HOLD))
            && sh.has_sensor(sensor::ACC)
        {
            // bumpless transfer to Level mode
            can_use_horizon = false;

            sh.set_mode(mode::ANGLE, true);
        } else {
            sh.set_mode(mode::ANGLE, false); // failsafe support
        }

        // M3: GPS Rescue (`core.c:1127`), Flugplan/Autopilot (`core.c:1142`),
        // Start für Flächen (`core.c:1233`), Höhenhaltung (`core.c:1269`) und
        // Positionshaltung (`core.c:1298`): die Betriebsarten bleiben aus.

        // C: HORIZON-Block (`core.c:1322`)
        if sh.box_active(BoxId::Horizon) && can_use_horizon && sh.has_sensor(sensor::ACC) {
            sh.set_mode(mode::ANGLE, false);
            sh.set_mode(mode::HORIZON, true);
        } else {
            sh.set_mode(mode::HORIZON, false);
        }

        // C: CHIRP-Block — `USE_CHIRP` ist im Ziel nicht definiert, er entfällt.

        // C: `if (FLIGHT_MODE(ANGLE_MODE | ALT_HOLD_MODE | POS_HOLD_MODE | HORIZON_MODE))`
        // volle Rate der Lageberechnung, sonst 100 Hz (`rescheduleTask(TASK_ATTITUDE, ...)`).
        // `LED1_ON`/`LED1_OFF` entfallen (Hardware).
        result.attitude_fast =
            sh.in_mode(mode::ANGLE | mode::ALT_HOLD | mode::POS_HOLD | mode::HORIZON);

        // C: `if (!IS_RC_MODE_ACTIVE(BOXPREARM) && ARMING_FLAG(WAS_ARMED_WITH_PREARM))`
        if !sh.box_active(BoxId::Prearm) && sh.arming_flags & arming::WAS_ARMED_WITH_PREARM != 0 {
            sh.arming_flags &= !arming::WAS_ARMED_WITH_PREARM;
        }

        // C: HEADFREE/HEADADJ (`core.c:1353`, `USE_ACC || USE_MAG`)
        if sh.has_sensor(sensor::ACC | sensor::MAG) {
            if sh.box_active(BoxId::HeadFree) && !sh.in_mode(mode::GPS_RESCUE) {
                sh.set_mode(mode::HEADFREE, true);
            } else {
                sh.set_mode(mode::HEADFREE, false);
            }
            if sh.box_active(BoxId::HeadAdj) && !sh.in_mode(mode::GPS_RESCUE) {
                // C: `if (imuQuaternionHeadfreeOffsetSet()) beeper(BEEPER_RX_SET);`
                // — das Setzen der Bezugsrichtung und der Piep obliegen dem Aufrufer.
                result.headfree_offset = true;
            }
        }

        // C: PASSTHRU (`core.c:1371`)
        sh.set_mode(mode::PASSTHRU, sh.box_active(BoxId::Passthru));

        // C: `if (mixerConfig()->mixerMode == MIXER_FLYING_WING || mixerConfig()->mixerMode == MIXER_AIRPLANE)`
        if matches!(mixer_cfg.mixerMode, MIXER_FLYING_WING | MIXER_AIRPLANE) {
            sh.set_mode(mode::HEADFREE, false);
        }

        // C: Akro-Trainer (`pidSetAcroTrainerState(IS_RC_MODE_ACTIVE(BOXACROTRAINER) && sensors(SENSOR_ACC))`)
        // hat kein Feld in `ModeResult` und entfällt hier.

        // C: `pidSetAntiGravityState(IS_RC_MODE_ACTIVE(BOXANTIGRAVITY) || featureIsEnabled(FEATURE_ANTI_GRAVITY))`
        result.anti_gravity =
            sh.box_active(BoxId::AntiGravity) || sh.has_feature(feature::ANTI_GRAVITY);

        result
    }
}

impl Default for ModeProcess {
    fn default() -> Self {
        Self::new()
    }
}
