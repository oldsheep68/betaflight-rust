// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Name, Anschlüsse, Aufzeichnung, Akkuprofile, Texte

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{
    BatteryProfiles, BlackboxConfig, ControlRateProfiles, GpsConfig, MspConfig, OsdConfig,
    PidConfig, PidProfiles, PilotConfig, SystemConfig, TelemetryConfig,
};
use bf_config::pg::Config;

use super::{lookup, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h:101 (`MSP_SET_NAME`)
pub const MSP_SET_NAME: u16 = 11;
/// C: msp_protocol.h:126 (`MSP_CF_SERIAL_CONFIG`)
pub const MSP_CF_SERIAL_CONFIG: u16 = 54;
/// C: msp_protocol.h:149 (`MSP_SET_BLACKBOX_CONFIG`)
pub const MSP_SET_BLACKBOX_CONFIG: u16 = 81;
/// C: msp_protocol_v2_common.h:21 (`MSP2_COMMON_SERIAL_CONFIG`)
pub const MSP2_COMMON_SERIAL_CONFIG: u16 = 0x1009;
/// C: msp_protocol_v2_betaflight.h:28 (`MSP2_SET_TEXT`)
pub const MSP2_SET_TEXT: u16 = 0x3007;
/// C: msp_protocol_v2_betaflight.h:35 (`MSP2_BATTERY_PROFILE`)
pub const MSP2_BATTERY_PROFILE: u16 = 0x300E;
/// C: msp_protocol_v2_betaflight.h:36 (`MSP2_SET_BATTERY_PROFILE`)
pub const MSP2_SET_BATTERY_PROFILE: u16 = 0x300F;

/// C: msp_protocol_v2_betaflight.h:46 (`MSP2TEXT_PILOT_NAME`)
const MSP2TEXT_PILOT_NAME: u8 = 1;
/// C: msp_protocol_v2_betaflight.h:47 (`MSP2TEXT_CRAFT_NAME`)
const MSP2TEXT_CRAFT_NAME: u8 = 2;
/// C: msp_protocol_v2_betaflight.h:48 (`MSP2TEXT_PID_PROFILE_NAME`)
const MSP2TEXT_PID_PROFILE_NAME: u8 = 3;
/// C: msp_protocol_v2_betaflight.h:49 (`MSP2TEXT_RATE_PROFILE_NAME`)
const MSP2TEXT_RATE_PROFILE_NAME: u8 = 4;
/// C: msp_protocol_v2_betaflight.h:52 (`MSP2TEXT_CUSTOM_MSG_0`)
const MSP2TEXT_CUSTOM_MSG_0: u8 = 7;
/// C: msp_protocol_v2_betaflight.h:52 (`MSP2TEXT_CUSTOM_MSG_0 + 3`, letzte eigene Nachricht)
const MSP2TEXT_CUSTOM_MSG_END: u8 = MSP2TEXT_CUSTOM_MSG_0 + 3;
/// C: msp_protocol_v2_betaflight.h:54 (`MSP2TEXT_BATTERY_PROFILE_NAME`)
const MSP2TEXT_BATTERY_PROFILE_NAME: u8 = 11;

/// C: serial_feature_map.h:94 (`SERIAL_BAUD_MSP`)
const SERIAL_BAUD_MSP: u8 = 0;
/// C: serial_feature_map.h:95 (`SERIAL_BAUD_GPS`)
const SERIAL_BAUD_GPS: u8 = 1;
/// C: serial_feature_map.h:96 (`SERIAL_BAUD_TELEMETRY`)
const SERIAL_BAUD_TELEMETRY: u8 = 2;
/// C: serial_feature_map.h:97 (`SERIAL_BAUD_BLACKBOX`)
const SERIAL_BAUD_BLACKBOX: u8 = 3;
/// C: serial_feature_map.h:98 (`SERIAL_BAUD_CLASS_COUNT`)
const SERIAL_BAUD_CLASS_COUNT: u8 = 4;

/// C: serial.h:62 (`BAUD_AUTO`)
const BAUD_AUTO: u8 = 0;
/// C: serial.h:66 (`BAUD_57600`)
const BAUD_57600: u8 = 4;
/// C: serial.h:67 (`BAUD_115200`)
const BAUD_115200: u8 = 5;
/// C: serial.h:86 (`SERIAL_PORT_NONE`)
const SERIAL_PORT_NONE: i8 = -1;
/// C: msp_serial.h:31 (`MAX_MSP_PORT_COUNT`)
const MAX_MSP_PORT_COUNT: usize = 3;
/// C: telemetry.h:106 (`MAX_TELEMETRY_PROVIDERS`, so viele Provider wie die Gruppe Felder hat)
const MAX_TELEMETRY_PROVIDERS: usize = 3;

/// C: common_pre.h:381 (`BATTERY_PROFILE_COUNT`)
const BATTERY_PROFILE_COUNT: u8 = 3;
/// C: battery.h:33 (`VBAT_CELL_VOTAGE_RANGE_MIN`)
const VBAT_CELL_VOLTAGE_RANGE_MIN: u16 = 100;
/// C: battery.h:34 (`VBAT_CELL_VOTAGE_RANGE_MAX`)
const VBAT_CELL_VOLTAGE_RANGE_MAX: u16 = 500;
/// C: battery.h:36 (`BATTERY_FORCE_CELL_COUNT_MAX`)
const BATTERY_FORCE_CELL_COUNT_MAX: u8 = 24;
/// C: battery.h:37 (`BATTERY_CONSUMPTION_WARNING_PERCENT_MAX`)
const BATTERY_CONSUMPTION_WARNING_PERCENT_MAX: u8 = 100;
/// C: battery.h:50 (`MAX_BATTERY_PROFILE_NAME_LENGTH`)
const MAX_BATTERY_PROFILE_NAME_LENGTH: usize = 8;

/// C: blackbox.h:64 (`BLACKBOX_SAMPLE_RATE_MAX`)
const BLACKBOX_SAMPLE_RATE_MAX: u8 = 4;

/// C: pilot.h:26 (`MAX_NAME_LENGTH`)
const MAX_NAME_LENGTH: usize = 16;
/// C: pilot.h:27 (`OSD_CUSTOM_MSG_COUNT`)
const OSD_CUSTOM_MSG_COUNT: usize = 4;
/// C: `sizeof(profileName) - 1` bei PID- und Rate-Profil (`profileName` ist `[u8; 9]`)
const PROFILE_NAME_SPACE: usize = 8;

/// C: `mspProcessOutCommand` (msp.c:1810, 1825 und 2825)
pub fn reply(
    cmd: u16,
    r: &mut Reader,
    live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        MSP_CF_SERIAL_CONFIG => {
            // C: msp.c:1811: je verfügbarem Anschluss Nummer, Funktionsmaske 0, Baudraten
            for &port in live.ports {
                w.u8(port as u8);
                w.u16(0);
                write_port_baud_rates(w, cfg, port);
            }
        }
        MSP2_COMMON_SERIAL_CONFIG => {
            // C: msp.c:1826: Anzahl, dann je Anschluss Nummer, 0, Baudraten
            w.u8(live.ports.len() as u8);
            for &port in live.ports {
                w.u8(port as u8);
                w.u32(0);
                write_port_baud_rates(w, cfg, port);
            }
        }
        MSP2_BATTERY_PROFILE => {
            // C: msp.c:2826: Profil aus dem Parameter oder dem aktiven Profil
            let index = if r.remaining() > 0 {
                r.u8()
            } else {
                cfg.get::<SystemConfig>().activeBatteryProfile
            };
            if index >= BATTERY_PROFILE_COUNT {
                return Some(MspResult::Error);
            }
            let profile = cfg.get_at::<BatteryProfiles>(usize::from(index));
            w.u8(index);
            w.u16(profile.vbatmincellvoltage);
            w.u16(profile.vbatmaxcellvoltage);
            w.u16(profile.vbatwarningcellvoltage);
            w.u16(profile.vbatfullcellvoltage);
            w.u16(profile.batteryCapacity);
            w.u8(profile.forceBatteryCellCount);
            w.u8(profile.consumptionWarningPercentage);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand` (msp.c:3857, 4479, 4570 und 4640)
pub fn set(cmd: u16, r: &mut Reader, live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_NAME => Some(set_name(r, cfg)),
        MSP_SET_BLACKBOX_CONFIG => Some(set_blackbox(r, live, cfg)),
        MSP2_SET_TEXT => Some(set_text(r, cfg)),
        MSP2_SET_BATTERY_PROFILE => Some(set_battery_profile(r, cfg)),
        _ => None,
    }
}

/// C: `MSP_SET_NAME` (msp.c:4479): Namen löschen, dann höchstens `MAX_NAME_LENGTH`
/// Zeichen übernehmen; `dataSize` ist die Nachrichtenlänge zu Beginn.
fn set_name(r: &mut Reader, cfg: &mut Config) -> MspResult {
    let data_size = r.remaining();
    let pilot = cfg.get_mut::<PilotConfig>();
    pilot.craftName.fill(0);
    let len = data_size.min(MAX_NAME_LENGTH);
    if let Some(dst) = pilot.craftName.get_mut(..len) {
        r.data(dst);
    }
    MspResult::Ack
}

/// C: `MSP_SET_BLACKBOX_CONFIG` (msp.c:3857): Gerät, Sample-Rate und Feldmaske.
/// Fehlen `p_ratio` oder `sample_rate` in der Nachricht, rechnet C sie aus den
/// Laufzeitwerten der Aufzeichnung (`blackboxCalculatePDenom`/`SampleRate`).
fn set_blackbox(r: &mut Reader, live: &Live, cfg: &mut Config) -> MspResult {
    // `blackboxMayEditConfig` (blackbox.c:488) ist hier immer wahr: Die Aufzeichnung
    // läuft nicht (Zustand <= BLACKBOX_STATE_STOPPED), kein Befehl startet sie.
    let looptime = target_pid_looptime(live, cfg);
    let blackbox = cfg.get_mut::<BlackboxConfig>();
    blackbox.device = lookup(r, 12); // blackbox_device (TABLE_BLACKBOX_DEVICE)
    let rate_num = u32::from(r.u8()); // früher rate_num
    let rate_denom = u32::from(r.u8()); // früher rate_denom
    let p_ratio = if r.remaining() >= 2 {
        r.u16()
    } else if rate_num == 0 || rate_denom == 0 {
        // C: `blackboxCalculatePDenom` (blackbox.c:2350): unbrauchbare alte Rate
        0
    } else {
        (u32::from(blackbox_i_interval(looptime)) * rate_num / rate_denom) as u16
    };
    blackbox.sample_rate = if r.remaining() >= 1 {
        r.u8().min(BLACKBOX_SAMPLE_RATE_MAX)
    } else {
        // C: `blackboxCalculateSampleRate` (blackbox.c:2374)
        calculate_sample_rate(looptime, p_ratio)
    };
    // Ab MSP API 1.45
    if r.remaining() >= 4 {
        blackbox.fields_disabled_mask = r.u32();
    }
    MspResult::Ack
}

/// C: `MSP2_SET_TEXT` (msp.c:4570): Textart wählen, Länge begrenzen, Abschluss-Null
/// setzen und die Zeichen lesen. Unbekannte Arten ergeben `MSP_RESULT_ERROR`.
fn set_text(r: &mut Reader, cfg: &mut Config) -> MspResult {
    let text_type = r.u8();
    // C: msp.c:4576: Ziel und Platz je Textart
    let (target, space): (&mut [u8], usize) = match text_type {
        MSP2TEXT_PILOT_NAME => {
            let pilot = cfg.get_mut::<PilotConfig>();
            (pilot.pilotName.as_mut_slice(), MAX_NAME_LENGTH)
        }
        MSP2TEXT_CRAFT_NAME => {
            let pilot = cfg.get_mut::<PilotConfig>();
            (pilot.craftName.as_mut_slice(), MAX_NAME_LENGTH)
        }
        MSP2TEXT_PID_PROFILE_NAME => {
            // C: `currentPidProfile`, beim Start auf `pidProfileIndex` gesetzt (config.c:145)
            let index = usize::from(cfg.get::<SystemConfig>().pidProfileIndex);
            let profile = cfg.get_at_mut::<PidProfiles>(index);
            (profile.profileName.as_mut_slice(), PROFILE_NAME_SPACE)
        }
        MSP2TEXT_RATE_PROFILE_NAME => {
            // C: `currentControlRateProfile`, beim Start auf `activeRateProfile` gesetzt
            // (controlrate_profile.c:80)
            let index = usize::from(cfg.get::<SystemConfig>().activeRateProfile);
            let profile = cfg.get_at_mut::<ControlRateProfiles>(index);
            (profile.profileName.as_mut_slice(), PROFILE_NAME_SPACE)
        }
        MSP2TEXT_BATTERY_PROFILE_NAME => {
            let index = usize::from(cfg.get::<SystemConfig>().activeBatteryProfile);
            let profile = cfg.get_at_mut::<BatteryProfiles>(index);
            (
                profile.profileName.as_mut_slice(),
                MAX_BATTERY_PROFILE_NAME_LENGTH,
            )
        }
        MSP2TEXT_CUSTOM_MSG_0..=MSP2TEXT_CUSTOM_MSG_END => {
            let msg = usize::from(text_type - MSP2TEXT_CUSTOM_MSG_0);
            if msg >= OSD_CUSTOM_MSG_COUNT {
                return MspResult::Error;
            }
            let pilot = cfg.get_mut::<PilotConfig>();
            let start = msg * (MAX_NAME_LENGTH + 1);
            match pilot.message.get_mut(start..start + MAX_NAME_LENGTH + 1) {
                Some(slot) => (slot, MAX_NAME_LENGTH),
                None => return MspResult::Error,
            }
        }
        _ => return MspResult::Error,
    };
    // C: msp.c:4622: Länge begrenzen, Abschluss-Null vor dem Lesen setzen
    let len = space.min(usize::from(r.u8()));
    if let Some(slot) = target.get_mut(len) {
        *slot = 0;
    }
    if let Some(dst) = target.get_mut(..len) {
        r.data(dst);
    }
    MspResult::Ack
}

/// C: `MSP2_SET_BATTERY_PROFILE` (msp.c:4640): erst Größe, Index und Werte prüfen,
/// dann das Profil übernehmen; vor den Prüfungen wird nichts geschrieben.
fn set_battery_profile(r: &mut Reader, cfg: &mut Config) -> MspResult {
    // C: msp.c:4642: 1 + 5*2 + 2 Bytes erwartet
    if r.remaining() < 13 {
        return MspResult::Error;
    }
    let index = r.u8();
    if index >= BATTERY_PROFILE_COUNT {
        return MspResult::Error;
    }
    let min = r.u16();
    let max = r.u16();
    let warn = r.u16();
    let full = r.u16();
    let capacity = r.u16();
    let force = r.u8();
    let consumption = r.u8();
    if min < VBAT_CELL_VOLTAGE_RANGE_MIN
        || max > VBAT_CELL_VOLTAGE_RANGE_MAX
        || min > warn
        || warn > full
        || full > max
    {
        return MspResult::Error;
    }
    if force > BATTERY_FORCE_CELL_COUNT_MAX || consumption > BATTERY_CONSUMPTION_WARNING_PERCENT_MAX
    {
        return MspResult::Error;
    }
    let profile = cfg.get_at_mut::<BatteryProfiles>(usize::from(index));
    profile.vbatmincellvoltage = min;
    profile.vbatmaxcellvoltage = max;
    profile.vbatwarningcellvoltage = warn;
    profile.vbatfullcellvoltage = full;
    profile.batteryCapacity = capacity;
    profile.forceBatteryCellCount = force;
    profile.consumptionWarningPercentage = consumption;
    MspResult::Ack
}

/// C: `mspWritePortBaudRates` (msp.c:686): die vier Baudraten-Klassen je Anschluss.
fn write_port_baud_rates(w: &mut Writer, cfg: &Config, identifier: i8) {
    for class in 0..SERIAL_BAUD_CLASS_COUNT {
        w.u8(synthesize_port_baud(cfg, identifier, class));
    }
}

/// C: `serialSynthesizePortBaud` (serial_feature_map.c:803): Baudrate der Klasse,
/// soweit ein Feature den Anschluss beansprucht, sonst der Klassen-Standard.
/// Alle `USE_*` der Klassen sind im Vergleichsbau gesetzt (shim-full/target.h).
fn synthesize_port_baud(cfg: &Config, identifier: i8, class: u8) -> u8 {
    if identifier == SERIAL_PORT_NONE {
        return default_port_baud(class);
    }
    match class {
        SERIAL_BAUD_MSP => {
            let msp = cfg.get::<MspConfig>();
            for i in 0..MAX_MSP_PORT_COUNT {
                if let (Some(uart), Some(baud)) = (msp.msp_uart.get(i), msp.msp_baud.get(i)) {
                    if *uart == identifier {
                        return *baud;
                    }
                }
            }
        }
        SERIAL_BAUD_GPS => {
            let gps = cfg.get::<GpsConfig>();
            if gps.gps_uart == identifier {
                return gps.gps_baud;
            }
        }
        SERIAL_BAUD_TELEMETRY => {
            let telemetry = cfg.get::<TelemetryConfig>();
            let uarts = [
                telemetry.providers_0_uart,
                telemetry.providers_1_uart,
                telemetry.providers_2_uart,
            ];
            let bauds = [
                telemetry.providers_0_baud,
                telemetry.providers_1_baud,
                telemetry.providers_2_baud,
            ];
            for i in 0..MAX_TELEMETRY_PROVIDERS {
                if let (Some(uart), Some(baud)) = (uarts.get(i), bauds.get(i)) {
                    if *uart == identifier {
                        return *baud;
                    }
                }
            }
            // C: `USE_OSD`: die eigenen Texte melden sich über die Telemetrie-Klasse
            let osd = cfg.get::<OsdConfig>();
            if osd.osd_custom_text_uart == identifier {
                return osd.osd_custom_text_baud;
            }
        }
        SERIAL_BAUD_BLACKBOX => {
            let blackbox = cfg.get::<BlackboxConfig>();
            if blackbox.blackbox_uart == identifier {
                return blackbox.blackbox_baud;
            }
        }
        _ => {}
    }
    default_port_baud(class)
}

/// C: `serialDefaultPortBaud` (serial_feature_map.c:788)
fn default_port_baud(class: u8) -> u8 {
    match class {
        SERIAL_BAUD_MSP | SERIAL_BAUD_BLACKBOX => BAUD_115200,
        SERIAL_BAUD_GPS => BAUD_57600,
        _ => BAUD_AUTO, // SERIAL_BAUD_TELEMETRY und Rest
    }
}

/// C: `gyroSetTargetLooptime` (gyro_init.c:814) mit `pidConfig()->pid_process_denom`
/// (init.c:733): Regler-Taktzeit in µs. C rechnet sie beim Start aus; Prozess-Teiler
/// und Gyro-Rate ändern sich während der Befehle nicht.
fn target_pid_looptime(live: &Live, cfg: &Config) -> u32 {
    if live.gyro_rate_hz == 0 {
        return 0; // C: else-Zweig, `targetLooptime = 0`
    }
    let denom = cfg.get::<PidConfig>().pid_process_denom;
    (f32::from(denom) * 1e6 / live.gyro_rate_hz as f32) as u32
}

/// C: `blackboxInit` (blackbox.c:2396): I-Intervall = 32 ms / Regler-Taktzeit.
fn blackbox_i_interval(looptime: u32) -> u16 {
    (32000u32.checked_div(looptime).unwrap_or(0)) as u16
}

/// C: `blackboxCalculateSampleRate` (blackbox.c:2374)
fn calculate_sample_rate(looptime: u32, p_ratio: u16) -> u8 {
    if p_ratio == 0 {
        // C: Sentinel für nur I-Frames, nicht darstellbar, daher sparsamste Rate
        return BLACKBOX_SAMPLE_RATE_MAX;
    }
    let quotient = 32000u32
        .checked_div(looptime.wrapping_mul(u32::from(p_ratio)))
        .unwrap_or(0);
    llog2(quotient).min(u32::from(BLACKBOX_SAMPLE_RATE_MAX)) as u8
}

/// C: `llog2` (utils.h:130)
fn llog2(n: u32) -> u32 {
    31u32 - (n | 1).leading_zeros()
}
