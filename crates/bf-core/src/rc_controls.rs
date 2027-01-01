// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/rc_controls.c und src/main/fc/core.c
//! Gasstellung und Knüppelkombinationen am Boden: `calculateThrottleStatus`,
//! `calculateThrottlePercent` und `processRcStickPositions`.

use bf_config::gen_pg::{Flight3DConfig, RxConfig};
use bf_flight::shared::{
    disable, feature, mode, rc_us_span_to_norm, rc_us_to_norm, BoxId, DisarmReason, Shared,
    THROTTLE,
};

/// C: `THROTTLE_LOW` (`src/main/fc/rc_controls.h:36`)
pub const THROTTLE_LOW: u8 = 0;
/// C: `THROTTLE_HIGH` (`src/main/fc/rc_controls.h:37`)
pub const THROTTLE_HIGH: u8 = 1;

/// C: `ROL_LO` (`src/main/fc/rc_controls.h:44`)
pub const ROL_LO: u8 = 1 << (2 * bf_flight::shared::ROLL);
/// C: `ROL_CE` (`src/main/fc/rc_controls.h:45`)
pub const ROL_CE: u8 = 3 << (2 * bf_flight::shared::ROLL);
/// C: `ROL_HI` (`src/main/fc/rc_controls.h:46`)
pub const ROL_HI: u8 = 2 << (2 * bf_flight::shared::ROLL);
/// C: `PIT_LO` (`src/main/fc/rc_controls.h:47`)
pub const PIT_LO: u8 = 1 << (2 * bf_flight::shared::PITCH);
/// C: `PIT_CE` (`src/main/fc/rc_controls.h:48`)
pub const PIT_CE: u8 = 3 << (2 * bf_flight::shared::PITCH);
/// C: `PIT_HI` (`src/main/fc/rc_controls.h:49`)
pub const PIT_HI: u8 = 2 << (2 * bf_flight::shared::PITCH);
/// C: `YAW_LO` (`src/main/fc/rc_controls.h:50`)
pub const YAW_LO: u8 = 1 << (2 * bf_flight::shared::YAW);
/// C: `YAW_CE` (`src/main/fc/rc_controls.h:51`)
pub const YAW_CE: u8 = 3 << (2 * bf_flight::shared::YAW);
/// C: `YAW_HI` (`src/main/fc/rc_controls.h:52`)
pub const YAW_HI: u8 = 2 << (2 * bf_flight::shared::YAW);
/// C: `THR_LO` (`src/main/fc/rc_controls.h:53`)
pub const THR_LO: u8 = 1 << (2 * THROTTLE);
/// C: `THR_CE` (`src/main/fc/rc_controls.h:54`)
pub const THR_CE: u8 = 3 << (2 * THROTTLE);
/// C: `THR_HI` (`src/main/fc/rc_controls.h:55`)
pub const THR_HI: u8 = 2 << (2 * THROTTLE);
/// C: `THR_MASK` (`src/main/fc/rc_controls.h:56`)
pub const THR_MASK: u8 = 3 << (2 * THROTTLE);

/// C: `ARM_DELAY_MS` (`src/main/fc/rc_controls.c:139`)
pub const ARM_DELAY_MS: i16 = 500;
/// C: `STICK_DELAY_MS` (`src/main/fc/rc_controls.c:140`)
pub const STICK_DELAY_MS: i16 = 50;
/// C: `STICK_AUTOREPEAT_MS` (`src/main/fc/rc_controls.c:141`)
pub const STICK_AUTOREPEAT_MS: i16 = 250;

/// Knüppelkombinationen als Match-Konstanten (`rc_controls.c`).
const STICK_DISARM: u8 = THR_LO + YAW_LO + PIT_CE + ROL_CE;
const STICK_ARM: u8 = THR_LO + YAW_HI + PIT_CE + ROL_CE;
const STICK_GYRO_CAL: u8 = THR_LO + YAW_LO + PIT_LO + ROL_CE;
const STICK_INFLIGHT_ACC: u8 = THR_LO + YAW_LO + PIT_HI + ROL_HI;
const STICK_PID_PROFILE_0: u8 = THR_LO + YAW_LO + PIT_CE + ROL_LO;
const STICK_PID_PROFILE_1: u8 = THR_LO + YAW_LO + PIT_HI + ROL_CE;
const STICK_PID_PROFILE_2: u8 = THR_LO + YAW_LO + PIT_CE + ROL_HI;
const STICK_SAVE: u8 = THR_LO + YAW_LO + PIT_LO + ROL_HI;
const STICK_ACC_CAL: u8 = THR_HI + YAW_LO + PIT_LO + ROL_CE;
const STICK_MAG_CAL: u8 = THR_HI + YAW_HI + PIT_LO + ROL_CE;
const STICK_VTX_BAND_UP: u8 = THR_HI + YAW_LO + PIT_CE + ROL_HI;
const STICK_VTX_BAND_DOWN: u8 = THR_HI + YAW_LO + PIT_CE + ROL_LO;
const STICK_VTX_CHANNEL_UP: u8 = THR_HI + YAW_HI + PIT_CE + ROL_HI;
const STICK_VTX_CHANNEL_DOWN: u8 = THR_HI + YAW_HI + PIT_CE + ROL_LO;
const STICK_TRIM_PITCH_UP: u8 = THR_HI + YAW_CE + PIT_HI + ROL_CE;
const STICK_TRIM_PITCH_DOWN: u8 = THR_HI + YAW_CE + PIT_LO + ROL_CE;
const STICK_TRIM_ROLL_RIGHT: u8 = THR_HI + YAW_CE + PIT_CE + ROL_HI;
const STICK_TRIM_ROLL_LEFT: u8 = THR_HI + YAW_CE + PIT_CE + ROL_LO;
const STICK_CAM_ENTER: u8 = THR_CE + YAW_HI + PIT_CE + ROL_CE;
const STICK_CAM_LEFT: u8 = THR_CE + YAW_CE + PIT_CE + ROL_LO;
const STICK_CAM_UP: u8 = THR_CE + YAW_CE + PIT_HI + ROL_CE;
const STICK_CAM_RIGHT: u8 = THR_CE + YAW_CE + PIT_CE + ROL_HI;
const STICK_CAM_DOWN: u8 = THR_CE + YAW_CE + PIT_LO + ROL_CE;
const STICK_CAM_UP_LONG: u8 = THR_LO + YAW_CE + PIT_HI + ROL_CE;

/// C: `NORMALISED_RANGE_MIN` / `NORMALISED_RANGE_MAX` (`src/main/rx/rx.h:38-39`)
pub const NORMALISED_RANGE_MIN: f32 = -1.0;
pub const NORMALISED_RANGE_MAX: f32 = 1.0;

/// C: `CAMERA_CONTROL_KEY_*` (`src/main/drivers/camera_control.h:32-36`).
pub const CAMERA_KEY_ENTER: u8 = 0;
pub const CAMERA_KEY_LEFT: u8 = 1;
pub const CAMERA_KEY_UP: u8 = 2;
pub const CAMERA_KEY_RIGHT: u8 = 3;
pub const CAMERA_KEY_DOWN: u8 = 4;

/// C: `calculateThrottleStatus` (`src/main/fc/rc_controls.c:121`)
/// `true` entspricht `THROTTLE_LOW` (0); sonst `THROTTLE_HIGH` (1).
pub fn throttle_low(sh: &Shared, rx: &RxConfig, f3d: &Flight3DConfig) -> bool {
    let throttle = sh.rc_data.get(THROTTLE).copied().unwrap_or(0.0);
    let mincheck = rc_us_to_norm(f32::from(rx.mincheck));

    if sh.has_feature(feature::F3D) {
        if sh.box_active(BoxId::Box3d) || f3d.switched_mode3d != 0 {
            if throttle < mincheck {
                return true;
            }
        } else if (throttle - rc_us_to_norm(f32::from(rx.midrc))).abs()
            < rc_us_span_to_norm(f32::from(f3d.deadband3d_throttle))
        {
            return true;
        }
    } else if throttle < mincheck {
        return true;
    }

    false
}

/// C: `calculateThrottlePercent` (`src/main/fc/core.c:839`)
/// Negativ im 3D-Rückwärtsbetrieb. Die `f32`-zu-`i8`-Umwandlung
/// schneidet zur Null ab.
pub fn throttle_percent(sh: &Shared, rx: &RxConfig, f3d: &Flight3DConfig) -> i8 {
    let throttle = sh
        .rc_data
        .get(THROTTLE)
        .copied()
        .unwrap_or(0.0)
        .clamp(NORMALISED_RANGE_MIN, NORMALISED_RANGE_MAX);
    let mut fraction = 0.0;

    if sh.has_feature(feature::F3D) && !sh.box_active(BoxId::Box3d) && f3d.switched_mode3d == 0 {
        let midrc = rc_us_to_norm(f32::from(rx.midrc));
        let deadband = rc_us_span_to_norm(f32::from(f3d.deadband3d_throttle));
        if throttle > midrc + deadband {
            fraction = (throttle - midrc - deadband) / (NORMALISED_RANGE_MAX - midrc - deadband);
        } else if throttle < midrc - deadband {
            fraction = (throttle - midrc + deadband) / (midrc - deadband - NORMALISED_RANGE_MIN);
        }
    } else {
        let mincheck = rc_us_to_norm(f32::from(rx.mincheck));
        fraction = ((throttle - mincheck) / (NORMALISED_RANGE_MAX - mincheck)).clamp(0.0, 1.0);
        if sh.has_feature(feature::F3D) && sh.box_active(BoxId::Box3d) && f3d.switched_mode3d != 0 {
            fraction = -fraction; // 3D on a switch is active
        }
    }
    (fraction * 100.0) as i8
}

/// Befehl einer Knüppelkombination. Dashboard und `cdcDeviceIsMayBeActive`
/// entfallen; VTX- und Kamerabefehle werden nur gemeldet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickCommand {
    CalibrateGyro,
    InflightAccCalibration,
    PidProfile(u8),
    RateProfile(u8),
    Save,
    CalibrateAcc,
    CalibrateMag,
    Trim { roll: i8, pitch: i8 },
    SaveTrim,
    VtxBand(i8),
    VtxChannel(i8),
    CameraKey { key: u8, hold_ms: u16 },
    DisarmRepeatBeep,
}

/// Was die Auswertung vom Rest der Firmware braucht (T-925 setzt es um).
pub trait StickHost {
    /// C: `tryArm()`
    fn try_arm(&mut self, sh: &mut Shared);
    /// C: `isTryingToArm()`
    fn trying_to_arm(&self) -> bool;
    /// C: `resetTryingToArm()`
    fn reset_trying_to_arm(&mut self);
    /// C: `resetArmingDisabled()`
    fn reset_arming_disabled(&mut self);
    /// C: `disarm(reason)`
    fn disarm(&mut self, sh: &mut Shared, reason: DisarmReason);
    /// C: `failsafeIsReceivingRxData()`
    fn failsafe_receiving(&self) -> bool;
    /// Befehle der Knüppelkombinationen melden.
    fn command(&mut self, sh: &mut Shared, c: StickCommand);
}

/// Zustand von `processRcStickPositions` (`src/main/fc/rc_controls.c:149`).
pub struct Sticks {
    /// C: `isUsingSticksToArm`
    pub using_sticks_to_arm: bool,
    /// C: `disarmUserRequested`
    pub disarm_requested: bool,
    /// C: `rcDelayMs`
    rc_delay_ms: i16,
    /// C: `rcSticks`
    rc_sticks: u8,
    /// C: `rcDisarmTicks`
    rc_disarm_ticks: u8,
    /// C: `doNotRepeat`
    do_not_repeat: bool,
    /// C: `pendingApplyRollAndPitchTrimDeltaSave`
    pending_apply_roll_and_pitch_trim_delta_save: bool,
}

impl Sticks {
    pub fn new(using_sticks_to_arm: bool) -> Self {
        Self {
            using_sticks_to_arm,
            disarm_requested: false,
            rc_delay_ms: 0,
            rc_sticks: 0,
            rc_disarm_ticks: 0,
            do_not_repeat: false,
            pending_apply_roll_and_pitch_trim_delta_save: false,
        }
    }

    /// C: `repeatAfter(t)` (`src/main/fc/rc_controls.c:142`)
    fn repeat_after(&mut self, t: i16) {
        self.rc_delay_ms -= t;
        self.do_not_repeat = false;
    }

    /// C: `processRcStickPositions` (`src/main/fc/rc_controls.c:149`)
    /// `delta_us` = Abstand zum letzten Aufruf der Empfängeraufgabe
    /// (`getTaskDeltaTimeUs(TASK_SELF)`).
    pub fn process(
        &mut self,
        host: &mut impl StickHost,
        sh: &mut Shared,
        rx: &RxConfig,
        delta_us: i32,
        gyro_cal_on_first_arm: bool,
        profile_switch: bool,
    ) {
        // checking sticks positions
        let mincheck = rc_us_to_norm(f32::from(rx.mincheck));
        let maxcheck = rc_us_to_norm(f32::from(rx.maxcheck));
        let mut st_tmp: u8 = 0;
        for i in 0..4 {
            st_tmp >>= 2;
            if sh.rc_data.get(i).copied().unwrap_or(0.0) > mincheck {
                st_tmp |= 0x80; // check for MIN
            }
            if sh.rc_data.get(i).copied().unwrap_or(0.0) < maxcheck {
                st_tmp |= 0x40; // check for MAX
            }
        }
        if st_tmp == self.rc_sticks {
            let delta_ms = delta_us / 1000;
            if i32::from(self.rc_delay_ms) <= i32::from(i16::MAX) - delta_ms {
                self.rc_delay_ms = (i32::from(self.rc_delay_ms) + delta_ms) as i16;
            }
        } else {
            self.rc_delay_ms = 0;
            self.do_not_repeat = false;
        }
        self.rc_sticks = st_tmp;

        // perform actions
        if !self.using_sticks_to_arm {
            if sh.box_active(BoxId::Arm) {
                self.rc_disarm_ticks = 0;
                // Arming via ARM BOX
                host.try_arm(sh);
            } else {
                host.reset_trying_to_arm();
                // Disarming via ARM BOX
                self.disarm_requested = true;
                host.reset_arming_disabled();
                let box_failsafe_switch_is_on = sh.box_active(BoxId::Failsafe);
                if sh.armed() && (host.failsafe_receiving() || box_failsafe_switch_is_on) {
                    // in a true signal loss situation, allow disarm only once we regain
                    // validated RxData (failsafeIsReceivingRxData = true),
                    // to avoid potentially false disarm signals soon after link recover
                    // Note that BOXFAILSAFE will also drive failsafeIsReceivingRxData
                    // false (immediately at start or end)
                    // That's why we explicitly allow disarm here if BOXFAILSAFE switch
                    // is active
                    // Note that BOXGPSRESCUE mode does not trigger failsafe - we can
                    // always disarm in that mode
                    self.rc_disarm_ticks = self.rc_disarm_ticks.wrapping_add(1);
                    if self.rc_disarm_ticks > 3 {
                        // require three duplicate disarm values in a row before we disarm
                        host.disarm(sh, DisarmReason::Switch);
                    }
                }
            }
        } else if self.rc_sticks == STICK_DISARM {
            if self.rc_delay_ms >= ARM_DELAY_MS && !self.do_not_repeat {
                self.do_not_repeat = true;
                // Disarm on throttle down + yaw
                self.disarm_requested = true;
                host.reset_trying_to_arm();
                if sh.armed() {
                    host.disarm(sh, DisarmReason::Sticks);
                } else {
                    host.command(sh, StickCommand::DisarmRepeatBeep); // sound tone while stick held
                    self.repeat_after(STICK_AUTOREPEAT_MS); // disarm tone will repeat
                                                            // Unset the ARMING_DISABLED_RUNAWAY_TAKEOFF arming disabled flag
                                                            // that might have been set by a runaway pidSum detection
                                                            // auto-disarm. This forces the pilot to explicitly perform a
                                                            // disarm sequence (even though we're implicitly disarmed)
                                                            // before they're able to rearm
                                                            // `StickHost` hat keinen `unset`-Aufruf: die Flags liegen
                                                            // in `sh.arming_disabled` und werden hier direkt gelöscht.
                    sh.arming_disabled &= !(disable::RUNAWAY_TAKEOFF | disable::CRASH_DETECTED);
                }
            }
            return;
        } else if self.rc_sticks == STICK_ARM && !sh.box_active(BoxId::StickCommandDisable) {
            // disable stick arming if STICK COMMAND DISABLE SW is active
            if self.rc_delay_ms >= ARM_DELAY_MS && !self.do_not_repeat {
                self.do_not_repeat = true;
                if !sh.armed() {
                    // Arm via YAW
                    host.try_arm(sh);
                    if host.trying_to_arm()
                        || (sh.arming_disabled == disable::CALIBRATING && gyro_cal_on_first_arm)
                    {
                        self.do_not_repeat = false;
                    }
                } else {
                    host.reset_arming_disabled();
                }
            }
            return;
        } else {
            host.reset_trying_to_arm();
        }

        if sh.armed()
            || self.do_not_repeat
            || self.rc_delay_ms <= STICK_DELAY_MS
            || (sh.arming_disabled & (disable::RUNAWAY_TAKEOFF | disable::CRASH_DETECTED)) != 0
        {
            return;
        }
        self.do_not_repeat = true;

        if sh.box_active(BoxId::StickCommandDisable) {
            return;
        }
        // `cdcDeviceIsMayBeActive()` entfällt.

        // actions during not armed

        if self.rc_sticks == STICK_GYRO_CAL {
            // GYRO calibration
            host.command(sh, StickCommand::CalibrateGyro);
            // GPS_reset_home_position() und baroSetGroundLevel() entfallen.
            return;
        }

        if sh.has_feature(feature::INFLIGHT_ACC_CAL) && self.rc_sticks == STICK_INFLIGHT_ACC {
            // Inflight ACC Calibration
            host.command(sh, StickCommand::InflightAccCalibration);
            return;
        }

        // Change PID profile
        if profile_switch {
            match self.rc_sticks {
                STICK_PID_PROFILE_0 => {
                    // ROLL left -> PID profile 1
                    host.command(sh, StickCommand::PidProfile(0));
                    return;
                }
                STICK_PID_PROFILE_1 => {
                    // PITCH up -> PID profile 2
                    host.command(sh, StickCommand::PidProfile(1));
                    return;
                }
                STICK_PID_PROFILE_2 => {
                    // ROLL right -> PID profile 3
                    host.command(sh, StickCommand::PidProfile(2));
                    return;
                }
                _ => {}
            }
        }

        if self.rc_sticks == STICK_SAVE {
            host.command(sh, StickCommand::Save);
        }

        if self.rc_sticks == STICK_ACC_CAL {
            // Calibrating Acc
            host.command(sh, StickCommand::CalibrateAcc);
            return;
        }

        if self.rc_sticks == STICK_MAG_CAL {
            // Calibrating Mag
            host.command(sh, StickCommand::CalibrateMag);
            return;
        }

        if sh.in_mode(mode::ANGLE | mode::HORIZON) {
            // in ANGLE or HORIZON mode, so use sticks to apply accelerometer trims
            if self.pending_apply_roll_and_pitch_trim_delta_save
                && (self.rc_sticks & THR_MASK) != THR_HI
            {
                host.command(sh, StickCommand::SaveTrim);
                self.pending_apply_roll_and_pitch_trim_delta_save = false;
                return;
            }

            let trim = match self.rc_sticks {
                STICK_TRIM_PITCH_UP => Some((0, 1)),
                STICK_TRIM_PITCH_DOWN => Some((0, -1)),
                STICK_TRIM_ROLL_RIGHT => Some((1, 0)),
                STICK_TRIM_ROLL_LEFT => Some((-1, 0)),
                _ => None,
            };
            if let Some((roll, pitch)) = trim {
                host.command(sh, StickCommand::Trim { roll, pitch });
                self.pending_apply_roll_and_pitch_trim_delta_save = true;
                // `beeperConfirmationBeeps(1)` entfällt.
                self.repeat_after(STICK_AUTOREPEAT_MS);
                return;
            }
        } else if profile_switch {
            // in ACRO mode, so use sticks to change RATE profile
            match self.rc_sticks {
                STICK_TRIM_PITCH_UP => {
                    host.command(sh, StickCommand::RateProfile(0));
                    return;
                }
                STICK_TRIM_PITCH_DOWN => {
                    host.command(sh, StickCommand::RateProfile(1));
                    return;
                }
                STICK_TRIM_ROLL_RIGHT => {
                    host.command(sh, StickCommand::RateProfile(2));
                    return;
                }
                STICK_TRIM_ROLL_LEFT => {
                    host.command(sh, StickCommand::RateProfile(3));
                    return;
                }
                _ => {}
            }
        }

        // Dashboard entfällt.
        if self.rc_sticks == STICK_VTX_BAND_UP {
            host.command(sh, StickCommand::VtxBand(1));
        }
        if self.rc_sticks == STICK_VTX_BAND_DOWN {
            host.command(sh, StickCommand::VtxBand(-1));
        }
        if self.rc_sticks == STICK_VTX_CHANNEL_UP {
            host.command(sh, StickCommand::VtxChannel(1));
        }
        if self.rc_sticks == STICK_VTX_CHANNEL_DOWN {
            host.command(sh, StickCommand::VtxChannel(-1));
        }

        if self.rc_sticks == STICK_CAM_ENTER {
            host.command(
                sh,
                StickCommand::CameraKey {
                    key: CAMERA_KEY_ENTER,
                    hold_ms: 0,
                },
            );
            self.repeat_after(3 * STICK_DELAY_MS);
        } else if self.rc_sticks == STICK_CAM_LEFT {
            host.command(
                sh,
                StickCommand::CameraKey {
                    key: CAMERA_KEY_LEFT,
                    hold_ms: 0,
                },
            );
            self.repeat_after(3 * STICK_DELAY_MS);
        } else if self.rc_sticks == STICK_CAM_UP {
            host.command(
                sh,
                StickCommand::CameraKey {
                    key: CAMERA_KEY_UP,
                    hold_ms: 0,
                },
            );
            self.repeat_after(3 * STICK_DELAY_MS);
        } else if self.rc_sticks == STICK_CAM_RIGHT {
            host.command(
                sh,
                StickCommand::CameraKey {
                    key: CAMERA_KEY_RIGHT,
                    hold_ms: 0,
                },
            );
            self.repeat_after(3 * STICK_DELAY_MS);
        } else if self.rc_sticks == STICK_CAM_DOWN {
            host.command(
                sh,
                StickCommand::CameraKey {
                    key: CAMERA_KEY_DOWN,
                    hold_ms: 0,
                },
            );
            self.repeat_after(3 * STICK_DELAY_MS);
        } else if self.rc_sticks == STICK_CAM_UP_LONG {
            host.command(
                sh,
                StickCommand::CameraKey {
                    key: CAMERA_KEY_UP,
                    hold_ms: 2000,
                },
            );
        }
    }
}
