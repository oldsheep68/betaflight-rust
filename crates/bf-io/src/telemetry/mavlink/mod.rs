// SPDX-License-Identifier: GPL-3.0-or-later
//! MAVLink-Telemetrie. Den Rahmen packt und zerlegt `bf_common::mavlink`.
//!
//! Öffnen und Schliessen der Schnittstelle liegt beim Aufrufer. Wegpunkte (`mavlink_mission.c`) gibt es in den
//! Release-Targets nicht.

pub mod commands;
pub mod messages;
pub mod requests;
pub mod schedule;

use crate::data::FlightData;
use bf_config::gen_pg::TelemetryConfig;

/// Eigene Kennung. C: `MAVLINK_SYSTEM_ID`, `MAVLINK_COMPONENT_ID`
pub const SYSTEM_ID: u8 = 1;
pub const COMPONENT_ID: u8 = 1;

/// Was ein Durchgang der Telemetrie von aussen braucht.
pub struct MavInput<'a> {
    pub now_us: u32,
    pub now_ms: u32,
    pub data: &'a FlightData,
    pub cfg: &'a TelemetryConfig,
    /// C: `mixerConfig()->mixerMode`
    pub mixer_mode: u8,
    /// Uhrzeit in ms seit 1970, 0: unbekannt. C: `rtcGet`
    pub clock_ms: i64,
    /// Seriennummer des Chips. C: `U_ID_0`, `U_ID_1`, `U_ID_2`
    pub uid: [u32; 3],
}

/// Flugmodus im Feld `custom_mode`. C: `bfMavMode_e`
pub mod mav_mode {
    pub const ACRO: u8 = 0;
    pub const ANGLE: u8 = 1;
    pub const HORIZON: u8 = 2;
    pub const ALT_HOLD: u8 = 3;
    pub const POS_HOLD: u8 = 4;
    pub const AUTOPILOT: u8 = 5;
    pub const RTL: u8 = 6;
    pub const FAILSAFE: u8 = 7;
    pub const COUNT: u8 = 8;
}

/// Antwort auf einen Befehl. C: `MAV_RESULT_…`
pub mod mav_result {
    pub const ACCEPTED: u8 = 0;
    pub const TEMPORARILY_REJECTED: u8 = 1;
    pub const DENIED: u8 = 2;
    pub const UNSUPPORTED: u8 = 3;
}

/// Was der Aufrufer nach einem Befehl der Bodenstation tun muss.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// C: `disarm(DISARM_REASON_SERIAL_COMMAND)`
    Disarm,
    /// Kein Modus mehr erzwungen. C: `rcModeClearExternalOverrides`
    ClearMode,
    /// Nur diese Funktion aus [`crate::data::mode_box`] erzwingen; ersetzt die vorige.
    /// C: `rcModeClearExternalOverrides`, dann `rcModeSetExternalOverride`
    ForceMode(u8),
    /// Startpunkt auf die jetzige Position. C: `GPS_reset_home_position`
    HomeHere,
    /// Startpunkt setzen und als gültig melden. Grad mal 10^7, cm.
    Home { lat: i32, lon: i32, alt_cm: i32 },
    /// Neu starten, sobald die Antwort ganz gesendet ist. C: `mavlinkRebootPending`
    Reboot { bootloader: bool },
}
