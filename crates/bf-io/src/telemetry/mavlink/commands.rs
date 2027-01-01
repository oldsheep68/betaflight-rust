// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/mavlink.c
//! Befehle der Bodenstation (COMMAND_LONG und COMMAND_INT): Die Funktionen prüfen
//! den Befehl, bestimmen die Antwort und sagen dem Aufrufer, was zu tun ist. Sie
//! ändern selbst nichts; das Zerlegen der Nachrichten liegt in T-1628, das Ausführen
//! der Handlung beim Aufrufer.
//!
//! C kompiliert den Startpunkt-Befehl nur mit `USE_GPS` (mavlink.c:615); der Port
//! bildet diesen Zweig ab, weil die Zielsysteme ihn immer enthalten. Bewaffnen über
//! Funk ist wie im Release aus (`ENABLE_REMOTE_ARM` = 0, target/common_post.h:1062).

use super::{mav_mode, mav_result, Action};
use crate::data::{mode_box, state_flag, FlightData};

/// C: MAV_CMD_NAV_RETURN_TO_LAUNCH (lib/modules/mavlink/message_definitions/common.xml:1177)
const MAV_CMD_NAV_RETURN_TO_LAUNCH: u16 = 20;
/// C: MAV_CMD_DO_SET_MODE (lib/modules/mavlink/message_definitions/common.xml:1454)
const MAV_CMD_DO_SET_MODE: u16 = 176;
/// C: MAV_CMD_DO_SET_HOME (lib/modules/mavlink/message_definitions/common.xml:1484)
const MAV_CMD_DO_SET_HOME: u16 = 179;
/// C: MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN (lib/modules/mavlink/message_definitions/common.xml:1991)
const MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN: u16 = 246;
/// C: MAV_CMD_COMPONENT_ARM_DISARM (lib/modules/mavlink/message_definitions/common.xml:2060)
const MAV_CMD_COMPONENT_ARM_DISARM: u16 = 400;
/// C: MAV_MODE_FLAG_CUSTOM_MODE_ENABLED (lib/modules/mavlink/minimal/minimal.h:132)
const MAV_MODE_FLAG_CUSTOM_MODE_ENABLED: u32 = 1;

/// `None` bei NaN, unendlich, negativ oder über `max`.
/// C: src/main/telemetry/mavlink.c:412 (`cmdParamToUint32`)
pub fn param_to_u32(value: f32, max: u32) -> Option<u32> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    // C vergleicht in `double`: u32::MAX als f32 gerundet ist 2^32 und fällt so
    // über der Grenze durch, statt als u32::MAX durchzugehen.
    if f64::from(value) > f64::from(max) {
        return None;
    }
    // Der Wert liegt in 0..=max, die Umwandlung sättigt also nicht (C: `(uint32_t)f`).
    Some(value as u32)
}

/// Antwort aus [`mav_result`] und die Handlung für den Aufrufer.
/// `home`: Breite, Länge (Grad mal 10^7), Höhe in cm; `None`, wenn in C `coordsValid`
/// falsch ist. C: src/main/telemetry/mavlink.c:677 (`mavlinkExecCommand`)
pub fn execute(
    command: u16,
    param1: f32,
    param2: f32,
    home: Option<(i32, i32, i32)>,
    d: &FlightData,
) -> (u8, Option<Action>) {
    match command {
        MAV_CMD_COMPONENT_ARM_DISARM => arm_disarm(param1),
        MAV_CMD_DO_SET_MODE => set_mode(param1, param2),
        MAV_CMD_NAV_RETURN_TO_LAUNCH => return_to_launch(d),
        MAV_CMD_DO_SET_HOME => set_home(param1, home, d),
        MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN => reboot_shutdown(param1, d),
        _ => (mav_result::UNSUPPORTED, None),
    }
}

/// C: src/main/telemetry/mavlink.c:560 (`handleArmDisarm`)
fn arm_disarm(param1: f32) -> (u8, Option<Action>) {
    let Some(arm) = param_to_u32(param1, 1) else {
        return (mav_result::DENIED, None);
    };
    if arm == 0 {
        // Disarm is always honoured. C: disarm(DISARM_REASON_SERIAL_COMMAND)
        return (mav_result::ACCEPTED, Some(Action::Disarm));
    }
    // Remote arming is opt-in at compile time (ENABLE_REMOTE_ARM = 0).
    (mav_result::UNSUPPORTED, None)
}

/// C: src/main/telemetry/mavlink.c:589 (`handleSetMode`), Modusauflösung wie
/// src/main/telemetry/mavlink.c:523 (`applyMavCustomMode`)
fn set_mode(base_mode_f: f32, custom_mode_f: f32) -> (u8, Option<Action>) {
    let (Some(base_mode), Some(custom_mode)) = (
        param_to_u32(base_mode_f, 0xFF),
        param_to_u32(custom_mode_f, u32::from(mav_mode::COUNT - 1)),
    ) else {
        return (mav_result::DENIED, None);
    };
    // We only support selecting a Betaflight mode via custom_mode.
    if base_mode & MAV_MODE_FLAG_CUSTOM_MODE_ENABLED == 0 {
        return (mav_result::DENIED, None);
    }
    // Resolve the target box first: a rejected mode must leave any active
    // override (e.g. an in-progress GPS Rescue) untouched.
    let action = match custom_mode as u8 {
        mav_mode::ACRO => Action::ClearMode,
        mav_mode::ANGLE => Action::ForceMode(mode_box::ANGLE),
        mav_mode::HORIZON => Action::ForceMode(mode_box::HORIZON),
        mav_mode::ALT_HOLD => Action::ForceMode(mode_box::ALT_HOLD),
        mav_mode::POS_HOLD => Action::ForceMode(mode_box::POS_HOLD),
        mav_mode::AUTOPILOT => Action::ForceMode(mode_box::AUTOPILOT),
        mav_mode::RTL => Action::ForceMode(mode_box::GPS_RESCUE),
        // BF_MAV_MODE_FAILSAFE und alles andere wird abgelehnt.
        _ => return (mav_result::DENIED, None),
    };
    (mav_result::ACCEPTED, Some(action))
}

/// C: src/main/telemetry/mavlink.c:603 (`handleReturnToLaunch`)
fn return_to_launch(d: &FlightData) -> (u8, Option<Action>) {
    if !d.armed() {
        return (mav_result::TEMPORARILY_REJECTED, None);
    }
    (
        mav_result::ACCEPTED,
        Some(Action::ForceMode(mode_box::GPS_RESCUE)),
    )
}

/// C: src/main/telemetry/mavlink.c:613 (`handleSetHome`, Zweig mit `USE_GPS`)
fn set_home(
    use_current_f: f32,
    home: Option<(i32, i32, i32)>,
    d: &FlightData,
) -> (u8, Option<Action>) {
    let Some(use_current) = param_to_u32(use_current_f, 1) else {
        return (mav_result::DENIED, None);
    };
    if use_current != 0 {
        if !d.state(state_flag::GPS_FIX) {
            return (mav_result::TEMPORARILY_REJECTED, None);
        }
        // C: GPS_reset_home_position
        return (mav_result::ACCEPTED, Some(Action::HomeHere));
    }
    let Some((lat, lon, alt_cm)) = home else {
        // C: !coordsValid
        return (mav_result::DENIED, None);
    };
    if lat == 0 && lon == 0 {
        return (mav_result::DENIED, None);
    }
    // C: constrain(lat1e7, -900000000, 900000000) und dasselbe für die Länge.
    (
        mav_result::ACCEPTED,
        Some(Action::Home {
            lat: lat.clamp(-900_000_000, 900_000_000),
            lon: lon.clamp(-1_800_000_000, 1_800_000_000),
            alt_cm,
        }),
    )
}

/// C: src/main/telemetry/mavlink.c:647 (`handleRebootShutdown`)
fn reboot_shutdown(param1: f32, d: &FlightData) -> (u8, Option<Action>) {
    // Refuse to reboot while armed.
    if d.armed() {
        return (mav_result::TEMPORARILY_REJECTED, None);
    }
    let Some(action) = param_to_u32(param1, 3) else {
        return (mav_result::DENIED, None);
    };
    match action {
        // do nothing
        0 => (mav_result::ACCEPTED, None),
        // reboot autopilot
        1 => (
            mav_result::ACCEPTED,
            Some(Action::Reboot { bootloader: false }),
        ),
        // reboot autopilot and keep it in the bootloader
        3 => (
            mav_result::ACCEPTED,
            Some(Action::Reboot { bootloader: true }),
        ),
        _ => (mav_result::UNSUPPORTED, None),
    }
}
