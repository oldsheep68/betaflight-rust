// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/core.c
//! Bedingungen für das Scharfschalten: `updateArmingStatus` setzt die
//! Sperren in `shared::disable`. Die Reihenfolge der Prüfungen ist die
//! des C-Codes; `ignoreGyro` und `ignoreThrottle` lesen die Sperren,
//! die bis dahin gesammelt wurden. GPS Rescue ist im F405 verbaut,
//! aber noch nicht portiert: `gpsRescueIsConfigured()` gilt hier als
//! falsch, die Sperren `GPS` und `RESC` werden nicht angerührt.
//! Barometer- und Magnetometer-Kalibrierung gilt als erledigt.

use crate::rc_controls::throttle_low;
use crate::rc_modes::{is_present, Conditions};
use bf_config::gen_pg::{ArmingConfig, Flight3DConfig, RxConfig};
use bf_flight::shared::{arming, disable, feature, sensor, BoxId, DisarmReason, Shared};

/// C: `src/main/fc/core.c:257` (`isCalibrating`).
/// Barometer (`USE_BARO`) und Magnetometer (`USE_MAG`) werden in dieser
/// Aufgabe als kalibriert behandelt.
fn is_calibrating(sh: &Shared, inp: &ArmingInputs) -> bool {
    (sh.has_sensor(sensor::GYRO) && inp.gyro_calibrating)
        || (sh.has_sensor(sensor::ACC) && inp.acc_calibrating)
}

/// C: `src/main/fc/core.c:302` (`accNeedsCalibration`).
/// Nur mit Beschleunigungssensor. Die `USE_WING`-Fälle (`BOXLAUNCH`)
/// und `USE_OSD` sind hier nicht portiert bzw. über `osd_needs_acc`
/// und `failsafe_gps_rescue` aus den Eingaben.
fn acc_needs_calibration(sh: &Shared, inp: &ArmingInputs) -> bool {
    if !sh.has_sensor(sensor::ACC) {
        return false;
    }
    if inp.acc_calibrated {
        return false;
    }
    if is_present(inp.conditions, BoxId::Angle as u8)
        || is_present(inp.conditions, BoxId::Horizon as u8)
        || is_present(inp.conditions, BoxId::AltHold as u8)
        || is_present(inp.conditions, BoxId::PosHold as u8)
        || is_present(inp.conditions, BoxId::GpsRescue as u8)
        || is_present(inp.conditions, BoxId::CamStab as u8)
        || is_present(inp.conditions, BoxId::Calib as u8)
        || is_present(inp.conditions, BoxId::AcroTrainer as u8)
    {
        return true;
    }
    if is_present(inp.conditions, BoxId::LaunchControl as u8) && inp.launch_angle_limit != 0 {
        return true;
    }
    if sh.has_feature(feature::OSD) && inp.osd_needs_acc {
        return true;
    }
    if inp.failsafe_gps_rescue {
        return true;
    }
    false
}

/// Eingaben, die `updateArmingStatus` aus dem Rest des Systems holt.
/// Booleans sind die rohen C-Funktionsergebnisse; Sensor- und
/// Feature-Prüfungen stehen in der Portierung.
pub struct ArmingInputs<'a> {
    pub conditions: &'a Conditions,
    pub arming: &'a ArmingConfig,
    pub rx: &'a RxConfig,
    pub flight3d: &'a Flight3DConfig,
    pub now_ms: u32,                   // C: `millis()`
    pub grace_s: u8,                   // C: `systemConfig()->powerOnArmingGraceTime`
    pub dshot: bool,                   // C: `isMotorProtocolDshot()`
    pub dshot_ready: bool,             // C: `dshotStreamingCommandsAreEnabled()`
    pub dshot_telemetry_missing: bool, // C: `useDshotTelemetry && !isDshotTelemetryActive()`
    pub bitbang_error: bool, // C: `isDshotBitbangActive(&motorConfig()->dev) && dshotBitbangGetStatus() != DSHOT_BITBANG_STATUS_OK`
    pub motor_protocol_ok: bool, // C: `isMotorProtocolEnabled()`
    pub upright: bool,       // C: `isUpright()`
    pub gyro_calibrating: bool, // C: `!gyroIsCalibrationComplete()`
    pub acc_calibrating: bool, // C: `!accIsCalibrationComplete()`
    pub acc_calibrated: bool, // C: `accHasBeenCalibrated()`
    pub launch_angle_limit: u8, // C: `currentPidProfile()->launchControlAngleLimit`
    pub osd_needs_acc: bool, // C: `osdNeedsAccelerometer()`
    pub failsafe_gps_rescue: bool, // C: `failsafeConfig()->failsafe_procedure == FAILSAFE_PROCEDURE_GPS_RESCUE`
    pub using_sticks: bool,        // C: `isUsingSticksForArming()`
    pub user_disarm_requested: bool, // C: `wasLastDisarmUserRequested()`
}

/// C: `static bool hadRx` in `updateArmingStatus` (`src/main/fc/core.c:402`).
#[derive(Default)]
pub struct ArmingStatus {
    pub had_rx: bool,
}

/// C: `src/main/fc/core.c:381` (`updateArmingStatus`), der Teil, der
/// ausserhalb von `Shared` wirkt.
#[derive(Default, Debug, PartialEq)]
pub struct ArmingActions {
    pub crash_flip_reverted: CrashFlipRevert,
    pub clear_user_disarm: bool,
    pub warn_led: bool,
}

/// C: `setMotorSpinDirection` / `disarm` im Crashflip-Rückweg
/// (`src/main/fc/core.c:388`).
#[derive(Default, Debug, PartialEq)]
pub enum CrashFlipRevert {
    #[default]
    No,
    Disarmed,
    SpinNormal,
}

impl ArmingStatus {
    /// C: `src/main/fc/core.c:381` (`updateArmingStatus`).
    /// `crashflip_auto_rearm` ist C: `mixerConfig()->crashflip_auto_rearm`.
    pub fn update(
        &mut self,
        sh: &mut Shared,
        inp: &ArmingInputs,
        crashflip_auto_rearm: bool,
    ) -> ArmingActions {
        let mut actions = ArmingActions::default();

        if sh.armed() {
            // Only when armed, and crashFlip was active, and the crashflip switch is off
            if sh.crash_flip && !sh.box_active(BoxId::CrashFlip) {
                if !crashflip_auto_rearm {
                    // manual crashflip revert, force disarm and set the armingDisable flag to prevent re-arming.
                    // Note: use the disable flag rather than disarming through a switch or sticks, so the flag can
                    // only be cleared by turning the crashflip switch on again (or by a new manual disarm)
                    sh.set_arming_disabled(disable::CRASHFLIP, true);
                    // In disarmed mode we set the disable flag to prevent re-arming; in armed mode we disarm
                    actions.clear_user_disarm = true;
                    sh.disarm(DisarmReason::CrashFlip);
                    actions.crash_flip_reverted = CrashFlipRevert::Disarmed;
                } else {
                    // if auto-rearm is enabled, then we don't need to disarm, just reset the motor direction
                    // and re-arm automatically when the crashflip switch is turned back on
                    sh.crash_flip = false;
                    actions.crash_flip_reverted = CrashFlipRevert::SpinNormal;
                }
            }
            return actions;
        }

        // If in grace time, disallow arming. Grace time is set when the flight controller is first powered on,
        // and may be disabled by setting the value to zero. DShot protocols take a moment to initialise, so we
        // also require the DShot streaming commands to be enabled before the grace time expires.
        let mut grace_time_elapsed = sh.arming_disabled & disable::BOOT_GRACE_TIME != 0
            && inp.now_ms >= u32::from(inp.grace_s) * 1000;
        if inp.dshot {
            grace_time_elapsed &= !inp.dshot || inp.dshot_ready;
        }
        if grace_time_elapsed {
            sh.set_arming_disabled(disable::BOOT_GRACE_TIME, false);
        }

        if !inp.using_sticks {
            // Prevent arming if we lose Rx signal, then regain it with the arm switch on
            let have_rx = sh.rx_receiving;
            let just_got_rx_back = !self.had_rx && have_rx;
            if just_got_rx_back && sh.box_active(BoxId::Arm) {
                sh.set_arming_disabled(disable::NOT_DISARMED, true);
            } else if have_rx && !sh.box_active(BoxId::Arm) {
                sh.set_arming_disabled(disable::NOT_DISARMED, false);
            }
            self.had_rx = have_rx;
        }

        if sh.arming_disabled & disable::CRASHFLIP != 0 && inp.user_disarm_requested {
            // if there has been a new manual user disarm since the last time its flag was cleared, eg since the crashflip switch was reverted in manual mode
            sh.set_arming_disabled(disable::CRASHFLIP, false);
            // clear the armingDisabled block to permit re-arming
        }

        if sh.box_active(BoxId::Failsafe) {
            sh.set_arming_disabled(disable::BOXFAILSAFE, true);
        } else {
            sh.set_arming_disabled(disable::BOXFAILSAFE, false);
        }

        // `altHoldSelected` / `holdFollowsLaunch` sind ohne `USE_WING`
        // (`src/main/fc/core.c:160`): nur `BOXALTHOLD` sperrt.
        if sh.box_active(BoxId::AltHold) {
            sh.set_arming_disabled(disable::ALTHOLD, true);
        } else {
            sh.set_arming_disabled(disable::ALTHOLD, false);
        }

        if sh.box_active(BoxId::PosHold) {
            sh.set_arming_disabled(disable::POSHOLD, true);
        } else {
            sh.set_arming_disabled(disable::POSHOLD, false);
        }

        // `autopilotSelected` (`src/main/fc/core.c:229`) und
        // `missionKeepsWithoutFix` (`src/main/fc/core.c:246`): ohne
        // `USE_WING` ist `BOXAUTOPILOT` das einzige Kriterium.
        if sh.box_active(BoxId::Autopilot) {
            sh.set_arming_disabled(disable::AUTOPILOT, true);
        } else {
            sh.set_arming_disabled(disable::AUTOPILOT, false);
        }

        if !throttle_low(sh, inp.rx, inp.flight3d) {
            sh.set_arming_disabled(disable::THROTTLE, true);
        } else {
            sh.set_arming_disabled(disable::THROTTLE, false);
        }

        if !inp.upright && !sh.box_active(BoxId::CrashFlip) {
            sh.set_arming_disabled(disable::ANGLE, true);
        } else {
            sh.set_arming_disabled(disable::ANGLE, false);
        }

        // ARMING_DISABLED_LOAD (timer timeout): Hardware-Teil, hier
        // bewusst nicht portiert (`src/main/fc/core.c:464`).

        if is_calibrating(sh, inp) {
            sh.set_arming_disabled(disable::CALIBRATING, true);
        } else {
            sh.set_arming_disabled(disable::CALIBRATING, false);
        }

        if is_present(inp.conditions, BoxId::Prearm as u8) {
            if sh.box_active(BoxId::Prearm)
                && (sh.arming_flags & arming::WAS_ARMED_WITH_PREARM == 0
                    || inp.arming.prearm_allow_rearm != 0)
            {
                sh.set_arming_disabled(disable::NOPREARM, false);
            } else {
                sh.set_arming_disabled(disable::NOPREARM, true);
            }
        }

        // GPS Rescue: `gpsRescueIsConfigured()` gilt hier als falsch
        // (`src/main/fc/core.c:486`). Die Sperren `GPS` und `RESC`
        // bleiben unberührt.

        // If Dshot Telemetry is enabled and any motor isn't providing telemetry, then disable arming
        if inp.dshot_telemetry_missing {
            sh.set_arming_disabled(disable::DSHOT_TELEM, true);
        } else {
            sh.set_arming_disabled(disable::DSHOT_TELEM, false);
        }

        if inp.bitbang_error {
            sh.set_arming_disabled(disable::DSHOT_BITBANG, true);
        } else {
            sh.set_arming_disabled(disable::DSHOT_BITBANG, false);
        }

        if sh.box_active(BoxId::Paralyze) {
            sh.set_arming_disabled(disable::PARALYZE, true);
        }

        if acc_needs_calibration(sh, inp) {
            sh.set_arming_disabled(disable::ACC_CALIBRATION, true);
        } else {
            sh.set_arming_disabled(disable::ACC_CALIBRATION, false);
        }

        if !inp.motor_protocol_ok {
            sh.set_arming_disabled(disable::MOTOR_PROTOCOL, true);
        }

        if !inp.using_sticks {
            if !sh.box_active(BoxId::Arm) {
                // `USE_RUNAWAY_TAKEOFF` ist im Testziel nicht gesetzt;
                // die Sperre wird hier wie im C-Code gelöscht.
                sh.set_arming_disabled(disable::RUNAWAY_TAKEOFF, false);
                sh.set_arming_disabled(disable::CRASH_DETECTED, false);
            }

            // Ignore ARMING_DISABLED_CALIBRATING if we are going to calibrate gyro on first arm
            let ignore_gyro = inp.arming.gyro_cal_on_first_arm != 0
                && sh.arming_disabled & !(disable::ARM_SWITCH | disable::CALIBRATING) == 0;

            // Ignore ARMING_DISABLED_THROTTLE (once arm switch is on) if we are in 3D mode
            let ignore_throttle = sh.has_feature(feature::F3D)
                && !sh.box_active(BoxId::Box3d)
                && inp.flight3d.switched_mode3d == 0
                && sh.arming_disabled & !(disable::ARM_SWITCH | disable::THROTTLE) == 0;

            // If arming is disabled and the ARM switch is on
            if sh.arming_disabled != 0
                && !ignore_gyro
                && !ignore_throttle
                && sh.box_active(BoxId::Arm)
            {
                sh.set_arming_disabled(disable::ARM_SWITCH, true);
            } else if !sh.box_active(BoxId::Arm) {
                sh.set_arming_disabled(disable::ARM_SWITCH, false);
            }
        }

        // If arming is disabled, flash the warning LED
        actions.warn_led = sh.arming_disabled != 0;
        actions
    }
}
