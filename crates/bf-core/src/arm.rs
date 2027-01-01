// SPDX-License-Identifier: GPL-3.0-or-later
//! Scharfschalten, Entschärfen, Startkontrolle, Durchgehschutz.
//! Portiert aus Betaflight 2026.12.2, `src/main/fc/core.c`.
//!
//! Der Aufrufer ruft `ArmingStatus::update` zuerst. `try_arm` gibt nur die
//! Folgen in C-Reihenfolge aus. `gyroStartCalibration(true)` steht im C-Code
//! vor der Statusprüfung; der Aufrufer meldet es, `try_arm` sendet daher
//! `StartGyroCalibration` nicht. `isFixedWing()` gilt hier als falsch
//! (Oberflächenmodelle sind nicht portiert).

use bf_config::gen_pg::PidConfig;
use bf_flight::shared::{arming, disable, feature, mode, BoxId, DisarmReason, Shared};

/// C: `DSHOT_BEACON_GUARD_DELAY_US`
pub const DSHOT_BEACON_GUARD_DELAY_US: i32 = 1_200_000;
/// C: `BEEPER_DISARMING`
pub const BEEPER_DISARMING: u8 = 4;
/// C: `BEEPER_ARMING`
pub const BEEPER_ARMING: u8 = 5;
/// C: `RUNAWAY_TAKEOFF_PIDSUM_THRESHOLD`
pub const RUNAWAY_TAKEOFF_PIDSUM_THRESHOLD: f32 = 600.0;
/// C: `RUNAWAY_TAKEOFF_ACTIVATE_DELAY`
pub const RUNAWAY_TAKEOFF_ACTIVATE_DELAY: u32 = 75_000;
/// C: `RUNAWAY_TAKEOFF_DEACTIVATE_STICK_PERCENT`
pub const RUNAWAY_TAKEOFF_DEACTIVATE_STICK_PERCENT: f32 = 15.0;
/// C: `RUNAWAY_TAKEOFF_DEACTIVATE_PIDSUM_LIMIT`
pub const RUNAWAY_TAKEOFF_DEACTIVATE_PIDSUM_LIMIT: f32 = 100.0;
/// C: `RUNAWAY_TAKEOFF_GYRO_LIMIT_RP`
pub const RUNAWAY_TAKEOFF_GYRO_LIMIT_RP: f32 = 15.0;
/// C: `RUNAWAY_TAKEOFF_GYRO_LIMIT_YAW`
pub const RUNAWAY_TAKEOFF_GYRO_LIMIT_YAW: f32 = 50.0;
/// C: `RUNAWAY_TAKEOFF_HIGH_THROTTLE_PERCENT`
pub const RUNAWAY_TAKEOFF_HIGH_THROTTLE_PERCENT: u8 = 75;

/// Folgen von `tryArm()`/`disarm()`, in C-Reihenfolge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArmEvent {
    /// C: `setMotorSpinDirection(...)`, `reversed` = `DSHOT_CMD_SPIN_DIRECTION_REVERSED`.
    SpinDirection { reversed: bool },
    /// C: `dshotCommandWrite(..., DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE, ...)`.
    EnableEdt,
    /// C: `dshotCleanTelemetryData()`.
    CleanTelemetry,
    /// C: `mixerResetRpmLimiter()`.
    ResetRpmLimiter,
    /// C: `gyroStartCalibration(true)`. Wird vom Aufrufer gemeldet, nicht von `try_arm`.
    StartGyroCalibration,
    /// C: `imuQuaternionHeadfreeOffsetSet()`.
    HeadfreeOffset,
    /// C: `beeper(mode)`.
    Beep(u8),
    /// C: `beeperWarningBeeps(reason)`.
    WarningBeeps(u8),
}

/// C: `launchControlState_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchState {
    /// C: `LAUNCH_CONTROL_DISABLED`
    Disabled,
    /// C: `LAUNCH_CONTROL_ACTIVE`
    Active,
    /// C: `LAUNCH_CONTROL_TRIGGERED`
    Triggered,
}

/// C: `tryingToArm` (`ARMING_DELAYED_*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TryingToArm {
    /// C: `ARMING_DELAYED_DISARMED`
    Disarmed,
    /// C: `ARMING_DELAYED_NORMAL`
    Normal,
    /// C: `ARMING_DELAYED_CRASHFLIP`
    Crashflip,
    /// C: `ARMING_DELAYED_LAUNCH_CONTROL`
    LaunchControl,
}

/// Eingaben von `tryArm()`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ArmInputs {
    /// C: `micros()`.
    pub now_us: u32,
    /// C: `isMotorProtocolDshot()`.
    pub dshot: bool,
    /// C: `useDshotTelemetry`.
    pub dshot_telemetry: bool,
    /// C: `motorConfig()->dev.useDshotEdt`.
    pub edt: bool,
    /// C: `getLastDshotBeaconCommandTimeUs()`.
    pub last_beacon_us: u32,
    /// C: `armingConfig()->gyro_cal_on_first_arm`. Meldet der Aufrufer vor der Statusprüfung.
    pub gyro_cal_on_first_arm: bool,
    /// C: `armingConfig()->auto_disarm_delay`.
    pub auto_disarm_delay_s: u8,
    /// C: `isUsingSticksForArming()`.
    pub using_sticks: bool,
    /// C: `isModeActivationConditionPresent(BOXPREARM)`.
    pub prearm_present: bool,
    /// C: `isFirstArmingGyroCalibrationRunning()`.
    pub first_arm_cal_running: bool,
}

/// Zustand von `tryArm()`/`disarm()` und der Runaway-Schutz.
#[derive(Clone, Debug)]
pub struct ArmControl {
    /// C: `launchControlState`.
    pub launch: LaunchState,
    /// C: `disarmAt`.
    pub disarm_at_us: u32,
    /// C: `lastDisarmTimeUs`.
    pub last_disarm_us: u32,
    /// C: `tryingToArm`.
    pub trying: TryingToArm,
    /// C: `lastArmingDisabledReason`.
    pub last_disabled_reason: i32,
    /// C: `runawayTakeoffDeactivateUs`.
    pub runaway_deactivate_us: u32,
    /// C: `runawayTakeoffAccumulatedUs`.
    pub runaway_accumulated_us: u32,
    /// C: `runawayTakeoffTriggerUs`.
    pub runaway_trigger_us: u32,
    /// C: `runawayTakeoffCheckDisabled`.
    pub runaway_check_disabled: bool,
    /// C: `runawayTakeoffTemporarilyDisabled`.
    pub runaway_temporarily_disabled: bool,
}

impl Default for ArmControl {
    fn default() -> Self {
        Self::new()
    }
}

impl ArmControl {
    /// C: Anfangswerte der statischen Variablen in `core.c`.
    pub fn new() -> Self {
        Self {
            launch: LaunchState::Disabled,
            disarm_at_us: 0,
            last_disarm_us: 0,
            trying: TryingToArm::Disarmed,
            last_disabled_reason: 0,
            runaway_deactivate_us: 0,
            runaway_accumulated_us: 0,
            runaway_trigger_us: 0,
            runaway_check_disabled: false,
            runaway_temporarily_disabled: false,
        }
    }

    /// C: `canUseLaunchControl()`. `isFixedWing()` gilt hier als falsch.
    fn can_use_launch_control(sh: &Shared, using_sticks: bool) -> bool {
        !using_sticks
            && sh.box_active(BoxId::LaunchControl)
            && (!sh.has_feature(feature::MOTOR_STOP) || sh.airmode)
            && !sh.has_feature(feature::F3D)
            && sh.flight_mode == 0
    }

    /// C: `isTryingToArm()`.
    pub fn trying_to_arm(&self) -> bool {
        self.trying != TryingToArm::Disarmed
    }

    /// C: `resetTryingToArm()`.
    pub fn reset_trying(&mut self) {
        self.trying = TryingToArm::Disarmed;
    }

    /// C: `resetArmingDisabled()` (`lastArmingDisabledReason = 0`).
    pub fn reset_reason(&mut self) {
        self.last_disabled_reason = 0;
    }

    /// C: `tryArm()`. Die Aufrufer hat `updateArmingStatus()` bereits ausgeführt.
    pub fn try_arm(&mut self, sh: &mut Shared, i: &ArmInputs, emit: &mut dyn FnMut(ArmEvent)) {
        if sh.arming_disabled == 0 {
            if sh.armed() {
                return;
            }
            let current_time_us = i.now_us;

            // C: `cmpTimeUs(currentTimeUs, getLastDshotBeaconCommandTimeUs())`
            // Die Beacon-Guard steht im C-Code unter `USE_DSHOT`, aber vor der
            // Protokollprüfung.
            let beacon_time_diff = (current_time_us.wrapping_sub(i.last_beacon_us)) as i32;
            if (0..DSHOT_BEACON_GUARD_DELAY_US).contains(&beacon_time_diff) {
                if self.trying == TryingToArm::Disarmed {
                    if Self::can_use_launch_control(sh, i.using_sticks) {
                        self.trying = TryingToArm::LaunchControl;
                    } else {
                        self.trying = TryingToArm::Normal;
                    }
                }
                return;
            }

            if i.dshot {
                if !sh.has_feature(feature::ESC_SENSOR) && i.dshot_telemetry {
                    emit(ArmEvent::CleanTelemetry);
                    if i.edt {
                        emit(ArmEvent::EnableEdt);
                    }
                }

                // C: `crashFlipModeActive = IS_RC_MODE_ACTIVE(BOXCRASHFLIP)`
                sh.crash_flip = sh.box_active(BoxId::CrashFlip);
                if !sh.has_feature(feature::F3D) {
                    emit(ArmEvent::SpinDirection {
                        reversed: sh.crash_flip,
                    });
                }
            }

            if !sh.crash_flip
                && (Self::can_use_launch_control(sh, i.using_sticks)
                    || self.trying == TryingToArm::LaunchControl)
                && self.launch == LaunchState::Disabled
            {
                self.launch = LaunchState::Active;
            }
            sh.launch_control = self.launch == LaunchState::Active;

            emit(ArmEvent::ResetRpmLimiter);
            // C: `launchWingArm()` — latched einmal hier, keine Folge.
            sh.arming_flags |= arming::ARMED;
            self.reset_trying();

            if i.prearm_present {
                sh.arming_flags |= arming::WAS_ARMED_WITH_PREARM;
            }
            emit(ArmEvent::HeadfreeOffset);

            // C: `disarmAt = currentTimeUs + armingConfig()->auto_disarm_delay * 1000 * 1000`
            self.disarm_at_us =
                current_time_us.wrapping_add((i.auto_disarm_delay_s as u32) * 1000 * 1000);
            self.reset_reason();
            emit(ArmEvent::Beep(BEEPER_ARMING));

            self.runaway_deactivate_us = 0;
            self.runaway_accumulated_us = 0;
            self.runaway_trigger_us = 0;
        } else {
            self.reset_trying();
            if !i.first_arm_cal_running {
                // C: `ffs(getArmingDisableFlags())` — niedrigstes gesetztes Bit, ab 1, sonst 0.
                let reason = if sh.arming_disabled == 0 {
                    0
                } else {
                    sh.arming_disabled.trailing_zeros() as i32 + 1
                };
                if self.last_disabled_reason != reason {
                    self.last_disabled_reason = reason;
                    emit(ArmEvent::WarningBeeps(reason as u8));
                }
            }
        }
    }

    /// C: der Teil von `disarm()` nach `Shared::disarm`: Drehrichtung und Ton.
    /// Wird jeden Durchlauf aufgerufen, nimmt `sh.disarm_event`.
    pub fn after_disarm(
        &mut self,
        sh: &mut Shared,
        now_us: u32,
        dshot: bool,
        emit: &mut dyn FnMut(ArmEvent),
    ) {
        if sh.disarm_event.is_none() {
            return;
        }
        self.last_disarm_us = now_us;
        sh.disarm_event = None;
        if dshot && !sh.has_feature(feature::F3D) {
            emit(ArmEvent::SpinDirection { reversed: false });
        }
        if sh.arming_disabled & (disable::RUNAWAY_TAKEOFF | disable::CRASH_DETECTED) == 0 {
            emit(ArmEvent::Beep(BEEPER_DISARMING));
        }
    }

    /// C: `runawayTakeoffTemporaryDisable(disableFlag)`.
    pub fn set_runaway_disabled(&mut self, off: bool) {
        self.runaway_temporarily_disabled = off;
    }

    /// C: der Runaway-Deaktivierungsabschnitt von `processRx()`.
    /// Liefert den Zustand von `runawayTakeoffCheckDisabled` danach.
    pub fn runaway_deactivate(
        &mut self,
        sh: &Shared,
        cfg: &PidConfig,
        now_us: u32,
        throttle_percent: u8,
        throttle_active: bool,
    ) -> bool {
        if !(sh.armed()
            && cfg.runaway_takeoff_prevention != 0
            && !self.runaway_check_disabled
            && !sh.crash_flip
            && !self.runaway_temporarily_disabled)
        {
            return self.runaway_check_disabled;
        }

        let mut in_stable_flight = false;
        if !sh.has_feature(feature::MOTOR_STOP) || sh.airmode || throttle_active {
            let low_throttle_limit = cfg.runaway_takeoff_deactivate_throttle;
            // C: `constrain(lowThrottleLimit * 2, lowThrottleLimit * 2, RUNAWAY_TAKEOFF_HIGH_THROTTLE_PERCENT)`
            let mid_throttle_limit = ((low_throttle_limit as i32 * 2)
                .min(RUNAWAY_TAKEOFF_HIGH_THROTTLE_PERCENT as i32))
                as u8;
            let sticks_active = sh
                .rc_deflection_abs
                .iter()
                .any(|v| *v * 100.0 >= RUNAWAY_TAKEOFF_DEACTIVATE_STICK_PERCENT);
            if ((throttle_percent >= low_throttle_limit && sticks_active)
                || throttle_percent >= mid_throttle_limit)
                && sh
                    .pid
                    .iter()
                    .all(|p| p.sum.abs() < RUNAWAY_TAKEOFF_DEACTIVATE_PIDSUM_LIMIT)
            {
                in_stable_flight = true;
                if self.runaway_deactivate_us == 0 {
                    self.runaway_deactivate_us = now_us;
                }
            }
        }

        if in_stable_flight {
            if self.runaway_deactivate_us == 0 {
                self.runaway_deactivate_us = now_us;
            }
            let mut deactivate_delay = cfg.runaway_takeoff_deactivate_delay;
            if throttle_percent >= RUNAWAY_TAKEOFF_HIGH_THROTTLE_PERCENT {
                deactivate_delay /= 2;
            }
            // C: `(cmpTimeUs(currentTimeUs, runawayTakeoffDeactivateUs) + runawayTakeoffAccumulatedUs) > deactivateDelay * 1000`
            let cmp = (now_us.wrapping_sub(self.runaway_deactivate_us)) as i32;
            let total = (cmp as u32).wrapping_add(self.runaway_accumulated_us);
            if total > (deactivate_delay as u32) * 1000 {
                self.runaway_check_disabled = true;
            }
        } else {
            if self.runaway_deactivate_us != 0 {
                let cmp = (now_us.wrapping_sub(self.runaway_deactivate_us)) as i32;
                self.runaway_accumulated_us = self.runaway_accumulated_us.wrapping_add(cmp as u32);
            }
            self.runaway_deactivate_us = 0;
        }
        self.runaway_check_disabled
    }

    /// C: der Runaway-Abschnitt von `subTaskPidController()`.
    /// Liefert `true`, wenn dieser Aufruf entschärft hat.
    pub fn runaway_check(
        &mut self,
        sh: &mut Shared,
        cfg: &PidConfig,
        now_us: u32,
        throttle_low: bool,
    ) -> bool {
        if !(sh.armed()
            && cfg.runaway_takeoff_prevention != 0
            && !self.runaway_check_disabled
            && !sh.crash_flip
            && !self.runaway_temporarily_disabled
            && !sh.in_mode(mode::GPS_RESCUE)
            && (!sh.has_feature(feature::MOTOR_STOP) || sh.airmode || !throttle_low))
        {
            self.runaway_trigger_us = 0;
            return false;
        }

        let pid_over = sh
            .pid
            .iter()
            .any(|p| p.sum.abs() >= RUNAWAY_TAKEOFF_PIDSUM_THRESHOLD);
        // C: `gyroAbsRateDps(FD_PITCH) > RUNAWAY_TAKEOFF_GYRO_LIMIT_RP || ...`
        // Reihenfolge: Roll, Pitch, Yaw.
        let gyro_over = sh.gyro[0].abs() > RUNAWAY_TAKEOFF_GYRO_LIMIT_RP
            || sh.gyro[1].abs() > RUNAWAY_TAKEOFF_GYRO_LIMIT_RP
            || sh.gyro[2].abs() > RUNAWAY_TAKEOFF_GYRO_LIMIT_YAW;
        if pid_over && gyro_over {
            if self.runaway_trigger_us == 0 {
                self.runaway_trigger_us = now_us.wrapping_add(RUNAWAY_TAKEOFF_ACTIVATE_DELAY);
            } else if now_us > self.runaway_trigger_us {
                sh.set_arming_disabled(disable::RUNAWAY_TAKEOFF, true);
                sh.disarm(DisarmReason::RunawayTakeoff);
                return true;
            }
        } else {
            self.runaway_trigger_us = 0;
        }
        false
    }

    /// C: der Launch-Control-Abschnitt von `processRx()`. Schreibt `sh.launch_control`.
    /// `pidResetIterm()` beim Auslösen übernimmt der Aufrufer (T-925).
    pub fn launch_update(
        &mut self,
        sh: &mut Shared,
        throttle_percent: u8,
        trigger_percent: u8,
        allow_reset: bool,
    ) {
        if sh.armed() {
            if self.launch == LaunchState::Active && throttle_percent > trigger_percent {
                self.launch = LaunchState::Triggered;
            }
        } else if self.launch == LaunchState::Triggered {
            if allow_reset && !sh.box_active(BoxId::LaunchControl) {
                self.launch = LaunchState::Disabled;
            }
        } else {
            self.launch = LaunchState::Disabled;
        }
        // Regler und Mischer lesen `isLaunchControlActive()` aus `sh`.
        sh.launch_control = self.launch == LaunchState::Active;
    }
}
