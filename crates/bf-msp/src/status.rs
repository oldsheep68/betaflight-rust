// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::MotorConfig;
use bf_config::pg::{self, Config};

use crate::encoder::MspResult;

/// C: src/main/msp/msp_protocol.h:100 (`MSP_NAME`)
pub const MSP_NAME: u16 = 10;

/// C: src/main/msp/msp_protocol.h:104 (`MSP_BATTERY_CONFIG`)
pub const MSP_BATTERY_CONFIG: u16 = 32;

/// C: src/main/msp/msp_protocol.h:108 (`MSP_FEATURE_CONFIG`)
pub const MSP_FEATURE_CONFIG: u16 = 36;

/// C: src/main/msp/msp_protocol.h:140 (`MSP_DATAFLASH_SUMMARY`)
pub const MSP_DATAFLASH_SUMMARY: u16 = 70;

/// C: src/main/msp/msp_protocol.h:147 (`MSP_SDCARD_SUMMARY`)
pub const MSP_SDCARD_SUMMARY: u16 = 79;

/// C: src/main/msp/msp_protocol.h:148 (`MSP_BLACKBOX_CONFIG`)
pub const MSP_BLACKBOX_CONFIG: u16 = 80;

/// C: src/main/msp/msp_protocol.h:169 (`MSP_SET_ARMING_DISABLED`)
pub const MSP_SET_ARMING_DISABLED: u16 = 99;

/// C: src/main/msp/msp_protocol.h:172 (`MSP_STATUS`)
pub const MSP_STATUS: u16 = 101;

/// C: src/main/msp/msp_protocol.h:181 (`MSP_ANALOG`)
pub const MSP_ANALOG: u16 = 110;

/// C: src/main/msp/msp_protocol.h:184 (`MSP_BOXNAMES`)
pub const MSP_BOXNAMES: u16 = 116;
/// C: src/main/msp/msp_protocol.h (`MSP_BOXIDS`)
pub const MSP_BOXIDS: u16 = 119;

/// C: src/main/msp/msp_protocol.h:197 (`MSP_BATTERY_STATE`)
pub const MSP_BATTERY_STATE: u16 = 130;

/// C: src/main/msp/msp_protocol.h:217 (`MSP_STATUS_EX`)
pub const MSP_STATUS_EX: u16 = 150;

/// C: src/main/msp/msp_protocol.h:273 (`MSP_SET_RTC`)
pub const MSP_SET_RTC: u16 = 246;

/// C: src/main/msp/msp_protocol_v2_betaflight.h:44 (`MSP2_GET_TEXT`)
pub const MSP2_GET_TEXT: u16 = 12294;

/// C: src/main/target/common_pre.h:377 (`PID_PROFILE_COUNT`)
const PID_PROFILE_COUNT: u8 = 4;

/// C: src/main/target/common_pre.h:379 (`CONTROL_RATE_PROFILE_COUNT`)
const CONTROL_RATE_PROFILE_COUNT: u8 = 4;

/// C: src/main/target/common_pre.h:381 (`BATTERY_PROFILE_COUNT`)
const BATTERY_PROFILE_COUNT: u8 = 3;

/// C: src/main/scheduler/scheduler.h:33 (`LOAD_PERCENTAGE_ONE`)
const LOAD_PERCENTAGE_ONE: u16 = 100;

/// C: src/main/fc/runtime_config.h:75 (`ARMING_DISABLE_FLAGS_COUNT`):
/// `LOG2(ARMING_DISABLED_ARM_SWITCH) + 1` mit `ARMING_DISABLED_ARM_SWITCH`
/// als `1 << 29`.
const ARMING_DISABLE_FLAGS_COUNT: u8 = 30;

/// C: src/main/sensors/battery.h:106 (`BATTERY_INIT`): Anfangszustand,
/// solange keine Spannung gemessen wurde.
const BATTERY_INIT: u8 = 4;

/// C: src/main/msp/msp_protocol_v2_betaflight.h:46 (`MSP2TEXT_PILOT_NAME`)
const MSP2TEXT_PILOT_NAME: u8 = 1;

/// C: src/main/msp/msp_protocol_v2_betaflight.h:47 (`MSP2TEXT_CRAFT_NAME`)
const MSP2TEXT_CRAFT_NAME: u8 = 2;

/// C: src/main/msp/msp_protocol_v2_betaflight.h:48 (`MSP2TEXT_PID_PROFILE_NAME`)
const MSP2TEXT_PID_PROFILE_NAME: u8 = 3;

/// C: src/main/msp/msp_protocol_v2_betaflight.h:49 (`MSP2TEXT_RATE_PROFILE_NAME`)
const MSP2TEXT_RATE_PROFILE_NAME: u8 = 4;

/// C: src/main/msp/msp_protocol_v2_betaflight.h:50 (`MSP2TEXT_BUILDKEY`)
const MSP2TEXT_BUILDKEY: u8 = 5;

/// C: src/main/msp/msp_protocol_v2_betaflight.h:51 (`MSP2TEXT_RELEASENAME`)
const MSP2TEXT_RELEASENAME: u8 = 6;

/// C: src/main/msp/msp_protocol_v2_betaflight.h:54 (`MSP2TEXT_BATTERY_PROFILE_NAME`)
const MSP2TEXT_BATTERY_PROFILE_NAME: u8 = 11;

// PGNs der in dieser Datei benutzten Parametergruppen.
// C: `PG_*` in den jeweiligen `pg`/`PG_DECLARE` Fundstellen.
const PG_PID_PROFILES: u16 = 14;
const PG_CONTROL_RATE_PROFILES: u16 = 12;
const PG_BATTERY_PROFILES: u16 = 561;
const PG_BATTERY_CONFIG: u16 = 11;
const PG_SYSTEM_CONFIG: u16 = 18;
const PG_FEATURE_CONFIG: u16 = 19;
const PG_MIXER_CONFIG: u16 = 20;
const PG_PINIOBOX_CONFIG: u16 = 530;
const PG_MODE_ACTIVATION_CONFIG: u16 = 553;

/// C: src/main/msp/msp.c:1195 (`MSP_STATUS`/`MSP_STATUS_EX`).
/// Laufzeitwerte, die im Ruhezustand von M1 (ohne Sensoren und
/// Flugfunktionen) ehrlich gemeldet werden: `sensors` 0,
/// `cpu_temp_c` 0 und `arming_disable_flags` ungleich 0
/// (der Aufrufer muss einen Sperrgrund liefern).
#[derive(Clone, Debug)]
pub struct Status<'a> {
    pub cycle_time_us: u16,
    pub i2c_errors: u16,
    pub sensors: u16,
    pub load_percent: u16,
    pub arming_disable_flags: u32,
    pub reboot_required: bool,
    pub cpu_temp_c: i16,
    /// Zustand je Box-ID (Bit i = Box i). C: `getBoxIdState`
    pub box_states: u64,
    pub craft_name: &'a [u8],
    pub pilot_name: &'a [u8],
}

/// C: src/main/msp/msp.c:4157 (`MSP_SET_ARMING_DISABLED`).
/// `SetArmingDisabled` meldet den vom Aufrufer durchzufuehrenden
/// Zustand: `true`, wenn die Nachricht das Armieren sperrt.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    None,
    SetArmingDisabled {
        disable: bool,
        /// C: `runawayTakeoffTemporaryDisable`
        runaway_off: bool,
    },
}

/// C: src/main/msp/msp.c:1195
/// `u8` aus einer Parametergruppe; unbekannte PGN oder Position
/// ausserhalb ergibt 0, wie `Config::u8_at`.
fn pg_u8(cfg: &Config, pgn: u16, off: usize) -> u8 {
    match pg::find(pgn) {
        Some(idx) => cfg.u8_at(idx, off),
        None => 0,
    }
}

/// C: src/main/msp/msp.c:990
/// `u16` little-endian aus einer Parametergruppe.
fn pg_u16(cfg: &Config, pgn: u16, off: usize) -> u16 {
    match pg::find(pgn) {
        Some(idx) => cfg.u16_at(idx, off),
        None => 0,
    }
}

/// C: src/main/msp/msp.c:870
/// `u32` little-endian aus einer Parametergruppe.
fn pg_u32(cfg: &Config, pgn: u16, off: usize) -> u32 {
    match pg::find(pgn) {
        Some(idx) => cfg.u32_at(idx, off),
        None => 0,
    }
}

/// C: src/main/config/feature.h:47 (`features_e`)
/// `true`, wenn das Feature-Bit in `featureConfig()->enabledFeatures` gesetzt ist.
fn feature_enabled(cfg: &Config, mask: u32) -> bool {
    pg_u32(cfg, PG_FEATURE_CONFIG, 0) & mask != 0
}

/// C: src/main/config/config.c:138 (`getCurrentPidProfileIndex`)
fn current_pid_profile_index(cfg: &Config) -> u8 {
    pg_u8(cfg, PG_SYSTEM_CONFIG, 0)
}

/// C: src/main/config/config.c:148 (`getCurrentControlRateProfileIndex`)
fn current_rate_profile_index(cfg: &Config) -> u8 {
    pg_u8(cfg, PG_SYSTEM_CONFIG, 1)
}

/// C: src/main/config/config.c:154 (`getCurrentBatteryProfileIndex`)
fn current_battery_profile_index(cfg: &Config) -> u8 {
    pg_u8(cfg, PG_SYSTEM_CONFIG, 16)
}

/// C: src/main/msp/msp.c:2770 (`MSP2_GET_TEXT`): Profilname
/// (9 Byte, an der ersten Null endet) des aktiven Profils.
fn profile_name(cfg: &Config, pgn: u16, elem_size: usize, name_off: usize, index: usize) -> &[u8] {
    let Some(idx) = pg::find(pgn) else {
        return &[];
    };
    let start = index.saturating_mul(elem_size).saturating_add(name_off);
    let Some(slice) = cfg.bytes(idx).get(start..start.saturating_add(9)) else {
        return &[];
    };
    let end = slice.iter().position(|b| *b == 0).unwrap_or(slice.len());
    match slice.get(..end) {
        Some(trimmed) => trimmed,
        None => &[],
    }
}

/// C: src/main/msp/msp_box.c:49 (`boxes`): Box-Nummer, Name und
/// permanente ID, aufsteigend nach Box-Nummer sortiert.
/// `CHECKBOX_ITEM_COUNT` ist 51 (`src/main/fc/rc_modes.h:88`).
pub const BOXES: &[(u8, &str, u8)] = &[
    (0, "ARM", 0),
    (1, "ANGLE", 1),
    (2, "HORIZON", 2),
    (3, "MAG", 5),
    (4, "ALTHOLD", 3),
    (5, "HEADFREE", 6),
    (6, "CHIRP", 55),
    (7, "PASSTHRU", 12),
    (8, "FAILSAFE", 27),
    (9, "POS HOLD", 11),
    (10, "GPS RESCUE", 46),
    (11, "AUTOPILOT", 56),
    (12, "ANTI GRAVITY", 4),
    (13, "HEADADJ", 7),
    (14, "CAMSTAB", 8),
    (15, "BEEPER", 13),
    (16, "LEDLOW", 15),
    (17, "CALIB", 17),
    (18, "OSD DISABLE", 19),
    (19, "TELEMETRY", 20),
    (20, "SERVO1", 23),
    (21, "SERVO2", 24),
    (22, "SERVO3", 25),
    (23, "BLACKBOX", 26),
    (24, "AIR MODE", 28),
    (25, "3D DISABLE", 29),
    (26, "FPV ANGLE MIX", 30),
    (27, "BLACKBOX ERASE", 31),
    (28, "CAMERA CONTROL 1", 32),
    (29, "CAMERA CONTROL 2", 33),
    (30, "CAMERA CONTROL 3", 34),
    (31, "FLIP OVER AFTER CRASH", 35),
    (32, "PREARM", 36),
    (33, "GPS BEEP SATELLITE COUNT", 37),
    (34, "VTX PIT MODE", 39),
    (35, "PARALYZE", 45),
    (36, "USER1", 40),
    (37, "USER2", 41),
    (38, "USER3", 42),
    (39, "USER4", 43),
    (40, "PID AUDIO", 44),
    (41, "ACRO TRAINER", 47),
    (42, "VTX CONTROL DISABLE", 48),
    (43, "LAUNCH CONTROL", 49),
    (44, "MSP OVERRIDE", 50),
    (45, "STICK COMMANDS DISABLE", 51),
    (46, "BEEPER MUTE", 52),
    (47, "READY", 53),
    (48, "LAP TIMER RESET", 54),
    (49, "WP CAPTURE", 57),
    (50, "LAUNCH", 58),
];

/// C: src/main/msp/msp_box.c:184 (`serializeBoxReply`): Box-Nummer
/// in der aktiven Menge aufnehmen.
fn mark(active: &mut [bool; 51], id: u8) {
    if let Some(slot) = active.get_mut(id as usize) {
        *slot = true;
    }
}

/// C: src/main/msp/msp_box.c:202 (`initActiveBoxIds`).
/// Nur die aus `cfg` und `st` ableitbaren Teilmengen: unbedingt
/// aktivierte Boxen, Feature- und Sensor-Abhaengigkeiten sowie
/// Mixer- und PinioBox-Abhaengigkeiten. Boxen, deren C-Bedingung
/// eine Compile-Zeit-Option (`USE_GPS`, `USE_BLACKBOX`,
/// `USE_SERVOS` usw.) voraussetzt, bleiben in M1
/// aus; die `MSP_BOXNAMES`-Laenge weicht daher vom SITL-Wert ab.
fn active_boxes(cfg: &Config, st: &Status) -> [bool; 51] {
    let mut active = [false; 51];
    // Unbedingt aktiv, wie in `initActiveBoxIds`.
    mark(&mut active, 0); // BOXARM
    mark(&mut active, 32); // BOXPREARM
    mark(&mut active, 8); // BOXFAILSAFE
    mark(&mut active, 15); // BOXBEEPERON
    mark(&mut active, 18); // BOXOSD
    mark(&mut active, 35); // BOXPARALYZE
    mark(&mut active, 45); // BOXSTICKCOMMANDDISABLE
    mark(&mut active, 46); // BOXBEEPERMUTE
    mark(&mut active, 47); // BOXREADY
    mark(&mut active, 43); // BOXLAUNCHCONTROL
                           // C: msp_box.c:341, mit `USE_VTX_SMARTAUDIO`/`_TRAMP` immer
    mark(&mut active, 34); // BOXVTXPITMODE
    mark(&mut active, 42); // BOXVTXCONTROLDISABLE
                           // C: `checkMotorProtocolEnabled` (motor.c:209): DSHOT150 bis PROSHOT1000
    if matches!(cfg.get::<MotorConfig>().dev_motorProtocol, 5..=8) {
        mark(&mut active, 31); // BOXCRASHFLIP
    }

    if !feature_enabled(cfg, 1 << 22) {
        mark(&mut active, 24); // BOXAIRMODE, wenn FEATURE_AIRMODE fehlt
    }
    if !feature_enabled(cfg, 1 << 28) {
        for profile in 0..PID_PROFILE_COUNT as usize {
            if pg_u8(cfg, PG_PID_PROFILES, profile * 234 + 58) != 0 {
                // `anti_gravity_gain != ANTI_GRAVITY_GAIN_OFF` (0)
                mark(&mut active, 12); // BOXANTIGRAVITY
                break;
            }
        }
    }
    if st.sensors & 0x0001 != 0 {
        // `sensors(SENSOR_ACC)` in der gepackten `sensors`-Wortform
        // von `MSP_STATUS` (`msp.c:1204`).
        mark(&mut active, 1); // BOXANGLE
        mark(&mut active, 2); // BOXHORIZON
        mark(&mut active, 5); // BOXHEADFREE
        mark(&mut active, 13); // BOXHEADADJ
        mark(&mut active, 26); // BOXFPVANGLEMIX
        if feature_enabled(cfg, 1 << 2) {
            mark(&mut active, 17); // BOXCALIB, FEATURE_INFLIGHT_ACC_CAL
        }
    }
    if st.sensors & 0x0004 != 0 {
        mark(&mut active, 3); // BOXMAG
    }
    if feature_enabled(cfg, 1 << 12) {
        mark(&mut active, 25); // BOX3D, FEATURE_3D
    }
    if feature_enabled(cfg, 1 << 5) {
        mark(&mut active, 14); // BOXCAMSTAB, FEATURE_SERVO_TILT
    }
    match pg_u8(cfg, PG_MIXER_CONFIG, 0) {
        8 | 14 | 24 => mark(&mut active, 7), // MIXER_FLYING_WING,
        // MIXER_AIRPLANE, MIXER_CUSTOM_AIRPLANE: BOXPASSTHRU
        _ => {}
    }
    if pg_u8(cfg, PG_MIXER_CONFIG, 0) == 24 {
        mark(&mut active, 20); // BOXSERVO1
        mark(&mut active, 21); // BOXSERVO2
        mark(&mut active, 22); // BOXSERVO3
    }
    if let Some(idx) = pg::find(PG_PINIOBOX_CONFIG) {
        for permanent_id in cfg.bytes(idx).iter().take(4) {
            match *permanent_id {
                40 => mark(&mut active, 36), // BOXUSER1
                41 => mark(&mut active, 37), // BOXUSER2
                42 => mark(&mut active, 38), // BOXUSER3
                43 => mark(&mut active, 39), // BOXUSER4
                _ => {}
            }
        }
    }
    active
}

/// C: src/main/msp/msp_box.c:144 (`serializeBoxNameFn`): benutzer-
/// definierter Name fuer `BOXUSER1`..`BOXUSER4`, falls vorhanden
/// (`modeActivationConfig()->box_user_names[n]`, 16 Byte).
fn user_box_name(cfg: &Config, box_id: u8) -> Option<&[u8]> {
    if !(36..=39).contains(&box_id) {
        return None;
    }
    let idx = pg::find(PG_MODE_ACTIVATION_CONFIG)?;
    let start = (box_id - 36) as usize * 16;
    let slice = cfg.bytes(idx).get(start..start + 16)?;
    if slice.first().copied().unwrap_or(0) == 0 {
        return None;
    }
    let end = slice.iter().position(|b| *b == 0).unwrap_or(slice.len());
    match slice.get(..end) {
        Some(name) if !name.is_empty() => Some(name),
        _ => None,
    }
}

/// C: src/main/msp/msp.c:1195 (`MSP_STATUS_EX` / `MSP_STATUS`).
fn status_reply(w: &mut Writer, st: &Status, cfg: &Config, is_ex: bool) {
    w.u16(st.cycle_time_us);
    w.u16(st.i2c_errors);
    w.u16(st.sensors);
    // C: `packFlightModeFlags` (`msp_box.c:428`): Bit j gehört zur j-ten aktiven Box.
    let (mut modes, mut flag_bits) = (0u64, 0);
    for (id, _) in active_boxes(cfg, st).iter().enumerate().filter(|b| *b.1) {
        modes |= (st.box_states >> id & 1) << flag_bits;
        flag_bits += 1;
    }
    let modes = modes.to_le_bytes();
    w.data(&modes[..4]);
    w.u8(current_pid_profile_index(cfg));
    w.u16(st.load_percent.clamp(0, LOAD_PERCENTAGE_ONE));
    if is_ex {
        w.u8(PID_PROFILE_COUNT);
        w.u8(current_rate_profile_index(cfg));
    } else {
        w.u16(0); // Gyro-Zykluszeit
    }
    // `byteCount = constrain((flagBits - 32 + 7) / 8, 0, 15)`:
    // `flagBits` ist die Anzahl aktiver Boxen, höchstens 51.
    let byte_count = ((flag_bits - 32 + 7) / 8).clamp(0, 4);
    w.u8(byte_count as u8);
    w.data(modes.get(4..4 + byte_count as usize).unwrap_or_default());
    w.u8(ARMING_DISABLE_FLAGS_COUNT);
    w.u32(st.arming_disable_flags);
    w.u8(if st.reboot_required { 1 } else { 0 });
    // C schreibt `getCoreTemperatureCelsius()` als `u16`; ohne ADC
    // liefert der Aufrufer 0.
    w.u16(st.cpu_temp_c as u16);
    w.u8(CONTROL_RATE_PROFILE_COUNT);
    w.u8(BATTERY_PROFILE_COUNT);
    w.u8(current_battery_profile_index(cfg));
}

/// C: src/main/msp/msp.c:850 (`MSP_ANALOG`).
/// Ohne Batterie und Empfaenger: 0 V, 0 mAh, 0 RSSI, 0 A, 0 V.
fn analog_reply(w: &mut Writer) {
    w.u8(0);
    w.u16(0);
    w.u16(0);
    w.u16(0);
    w.u16(0);
}

/// C: src/main/msp/msp.c:882 (`MSP_BATTERY_STATE`).
/// Ohne Batterie: 0 Zellen, 0 V, 0 mAh, 0 A, Zustand `BATTERY_INIT`.
fn battery_state_reply(w: &mut Writer, cfg: &Config) {
    let profile = current_battery_profile_index(cfg) as usize;
    w.u8(0); // Zellen
    w.u16(pg_u16(cfg, PG_BATTERY_PROFILES, profile * 22 + 8)); // batteryCapacity
    w.u8(0); // legacy voltage
    w.u16(0); // mAh drawn
    w.u16(0); // amperage
    w.u8(BATTERY_INIT);
    w.u16(0); // battery voltage
}

/// C: src/main/msp/msp.c:990 (`MSP_BATTERY_CONFIG`).
fn battery_config_reply(w: &mut Writer, cfg: &Config) {
    let profile = current_battery_profile_index(cfg) as usize;
    let base = profile * 22;
    // `(vbat*cellvoltage + 5) / 10`, dann `u8`-Abbild wie `sbufWriteU8`.
    w.u8(((pg_u16(cfg, PG_BATTERY_PROFILES, base + 2) + 5) / 10) as u8); // vbatmin
    w.u8(((pg_u16(cfg, PG_BATTERY_PROFILES, base) + 5) / 10) as u8); // vbatmax
    w.u8(((pg_u16(cfg, PG_BATTERY_PROFILES, base + 4) + 5) / 10) as u8); // vbatwarning
    w.u16(pg_u16(cfg, PG_BATTERY_PROFILES, base + 8)); // batteryCapacity
    w.u8(pg_u8(cfg, PG_BATTERY_CONFIG, 3)); // voltageMeterSource
    w.u8(pg_u8(cfg, PG_BATTERY_CONFIG, 4)); // currentMeterSource
    w.u16(pg_u16(cfg, PG_BATTERY_PROFILES, base + 2));
    w.u16(pg_u16(cfg, PG_BATTERY_PROFILES, base));
    w.u16(pg_u16(cfg, PG_BATTERY_PROFILES, base + 4));
}

/// C: src/main/msp/msp.c:2524 (`MSP_BOXNAMES`).
/// Seite ueber `serializeBoxReply`: je Seite hoechstens 32 aktive Boxen,
/// Name gefolgt von `;`. Passt ein Name nicht in den Ausgabepuffer,
/// wird die Seite wie im C-Code abgebrochen.
fn boxnames_reply(w: &mut Writer, req: &mut Reader, cfg: &Config, st: &Status) {
    let page = if req.remaining() > 0 {
        req.u8() as usize
    } else {
        0
    };
    let active = active_boxes(cfg, st);
    let mut box_idx = 0usize;
    for (id, default_name, _) in BOXES {
        if active.get(*id as usize).copied().unwrap_or(false) {
            let in_page = box_idx >= page * 32 && box_idx < page * 32 + 32;
            if in_page {
                let name: &[u8] = match user_box_name(cfg, *id) {
                    Some(custom) => custom,
                    None => default_name.as_bytes(),
                };
                if w.free() < name.len() + 1 {
                    return;
                }
                w.data(name);
                w.u8(b';');
            }
            box_idx += 1;
        }
    }
}

/// C: src/main/msp/msp.c:2530 (`MSP_BOXIDS`): bleibende Nummern der aktiven Boxen, je Seite höchstens 32.
fn boxids_reply(w: &mut Writer, req: &mut Reader, cfg: &Config, st: &Status) {
    let page = if req.remaining() > 0 {
        usize::from(req.u8())
    } else {
        0
    };
    let active = active_boxes(cfg, st);
    let ids = BOXES
        .iter()
        .filter(|(id, ..)| active.get(*id as usize).copied().unwrap_or(false));
    for (.., permanent_id) in ids.skip(page * 32).take(32) {
        w.u8(*permanent_id);
    }
}

/// C: src/main/msp/msp.c:1901 (`MSP_DATAFLASH_SUMMARY`).
/// Ohne `USE_FLASHFS`: `serializeDataflashSummaryReply` schreibt
/// `0, 0, 0, 0` (nicht unterstuetzt).
fn dataflash_summary_reply(w: &mut Writer) {
    w.u8(0);
    w.u32(0);
    w.u32(0);
    w.u32(0);
}

/// C: src/main/msp/msp.c:1927 (`MSP_SDCARD_SUMMARY`).
/// Ohne `USE_SDCARD`: `serializeSDCardSummaryReply` schreibt
/// `0, 0, 0, 0, 0` (nicht unterstuetzt).
fn sdcard_summary_reply(w: &mut Writer) {
    w.u8(0);
    w.u8(0);
    w.u8(0);
    w.u32(0);
    w.u32(0);
}

/// C: src/main/msp/msp.c:1905 (`MSP_BLACKBOX_CONFIG`).
/// Ohne `USE_BLACKBOX`: alle elf Felder 0 (nicht unterstuetzt).
fn blackbox_config_reply(w: &mut Writer) {
    w.u8(0);
    w.u8(0);
    w.u8(0);
    w.u8(0);
    w.u16(0);
    w.u8(0);
    w.u32(0);
}

/// C: src/main/msp/msp.c:2770 (`MSP2_GET_TEXT`).
/// `buildKey` und `releaseName` sind im Standardbau `NULL`
/// (`build/version.c`), daher `MSP_RESULT_ERROR` wie im C-Code.
/// Die Profilnamen kommen aus den (in M1 unbesetzten) Profilgruppen.
fn get_text_reply(
    w: &mut Writer,
    req: &mut Reader,
    cfg: &Config,
    st: &Status,
) -> Option<MspResult> {
    let text_type = if req.remaining() > 0 { req.u8() } else { 0 };
    let text: &[u8] = match text_type {
        MSP2TEXT_PILOT_NAME => st.pilot_name,
        MSP2TEXT_CRAFT_NAME => st.craft_name,
        MSP2TEXT_PID_PROFILE_NAME => profile_name(
            cfg,
            PG_PID_PROFILES,
            234,
            113,
            current_pid_profile_index(cfg) as usize,
        ),
        MSP2TEXT_RATE_PROFILE_NAME => profile_name(
            cfg,
            PG_CONTROL_RATE_PROFILES,
            32,
            20,
            current_rate_profile_index(cfg) as usize,
        ),
        MSP2TEXT_BATTERY_PROFILE_NAME => profile_name(
            cfg,
            PG_BATTERY_PROFILES,
            22,
            12,
            current_battery_profile_index(cfg) as usize,
        ),
        MSP2TEXT_BUILDKEY | MSP2TEXT_RELEASENAME => return Some(MspResult::Error),
        _ => return Some(MspResult::Error),
    };
    w.u8(text_type);
    w.pstring(text);
    Some(MspResult::Ack)
}

/// C: src/main/msp/msp.c:4157 (`MSP_SET_ARMING_DISABLED`).
/// Erstes Byte: Befehl (0 = freigeben, sonst sperren). Zweites
/// Byte, falls vorhanden: `disableRunawayTakeoff`; ohne
/// `USE_RUNAWAY_TAKEOFF` wird es im C-Code gelesen und ignoriert.
fn set_arming_disabled_reply(req: &mut Reader) -> Action {
    let command = req.u8();
    let runaway_off = req.remaining() > 0 && req.u8() != 0;
    Action::SetArmingDisabled {
        disable: command != 0,
        runaway_off,
    }
}

/// C: src/main/msp/msp.c:4488 (`MSP_SET_RTC`).
/// Sekunden (`u32`) und Millisekunden (`u16`) lesen; ohne RTC
/// in M1 bleibt die Antwort `Ack`.
fn set_rtc_reply(req: &mut Reader) {
    let _secs = req.u32();
    let _millis = req.u16();
}

/// C: src/main/msp/msp.c:850 (`MSP_ANALOG`) bis `src/main/msp/msp.c:4488`
/// (`MSP_SET_RTC`). `None` fuer nicht in diesem Modul beantwortete
/// Befehle. Lese-Antworten ergeben `(Ack, None)`.
pub fn reply(
    cmd: u16,
    req: &mut Reader,
    st: &Status,
    cfg: &Config,
    w: &mut Writer,
) -> Option<(MspResult, Action)> {
    match cmd {
        MSP_STATUS => {
            status_reply(w, st, cfg, false);
            Some((MspResult::Ack, Action::None))
        }
        MSP_STATUS_EX => {
            status_reply(w, st, cfg, true);
            Some((MspResult::Ack, Action::None))
        }
        MSP_ANALOG => {
            analog_reply(w);
            Some((MspResult::Ack, Action::None))
        }
        MSP_BATTERY_STATE => {
            battery_state_reply(w, cfg);
            Some((MspResult::Ack, Action::None))
        }
        MSP_BATTERY_CONFIG => {
            battery_config_reply(w, cfg);
            Some((MspResult::Ack, Action::None))
        }
        MSP_FEATURE_CONFIG => {
            w.u32(pg_u32(cfg, PG_FEATURE_CONFIG, 0));
            Some((MspResult::Ack, Action::None))
        }
        MSP_NAME => {
            // `sbufWriteString`: nur die Zeichen, ohne Laengenbyte.
            w.data(st.craft_name);
            Some((MspResult::Ack, Action::None))
        }
        MSP_BOXNAMES => {
            boxnames_reply(w, req, cfg, st);
            Some((MspResult::Ack, Action::None))
        }
        MSP_BOXIDS => {
            boxids_reply(w, req, cfg, st);
            Some((MspResult::Ack, Action::None))
        }
        MSP_BLACKBOX_CONFIG => {
            blackbox_config_reply(w);
            Some((MspResult::Ack, Action::None))
        }
        MSP_DATAFLASH_SUMMARY => {
            dataflash_summary_reply(w);
            Some((MspResult::Ack, Action::None))
        }
        MSP_SDCARD_SUMMARY => {
            sdcard_summary_reply(w);
            Some((MspResult::Ack, Action::None))
        }
        MSP2_GET_TEXT => get_text_reply(w, req, cfg, st).map(|result| (result, Action::None)),
        MSP_SET_ARMING_DISABLED => Some((MspResult::Ack, set_arming_disabled_reply(req))),
        MSP_SET_RTC => {
            set_rtc_reply(req);
            Some((MspResult::Ack, Action::None))
        }
        _ => None,
    }
}
