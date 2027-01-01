// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/telemetry/mavlink.c
//! Empfang der Bodenstation: Nachrichten beantworten (PING, TIMESYNC, COMMAND_LONG,
//! COMMAND_INT) und Befehle an `commands` weiterreichen. Das Zerlegen der Bytes liegt
//! bei `bf_common::mavlink::Parser`, das Öffnen der Schnittstelle und das Ausführen
//! der Handlungen (`Action`) beim Aufrufer.

use super::commands;
use super::messages::send;
use super::schedule::Schedule;
use super::{mav_mode, mav_result, Action, MavInput, COMPONENT_ID, SYSTEM_ID};
use bf_common::mavlink::{kind, Encoder, Kind, Message, Parser, MAX_PAYLOAD};
use bf_common::sbuf::Writer;
use bf_config::gen_pg::TelemetryConfig;
use bf_hal_api::serial::Serial;

/// Nummern der empfangenen Nachrichten. C: MAVLINK_MSG_ID_…
const ID_HEARTBEAT: u32 = 0;
const ID_PING: u32 = 4;
const ID_COMMAND_INT: u32 = 75;
const ID_COMMAND_LONG: u32 = 76;
const ID_TIMESYNC: u32 = 111;

/// Nummern der gesendeten Nachrichten. C: MAVLINK_MSG_ID_…
const ID_COMMAND_ACK: u32 = 77;
const ID_AUTOPILOT_VERSION: u32 = 148;
const ID_MESSAGE_INTERVAL: u32 = 244;
const ID_PROTOCOL_VERSION: u32 = 300;
const ID_COMPONENT_INFORMATION: u32 = 395;
const ID_AVAILABLE_MODES: u32 = 435;
const ID_AVAILABLE_MODES_MONITOR: u32 = 437;

/// Befehle der Bodenstation. C: MAV_CMD_… (lib/modules/mavlink/message_definitions/common.xml)
const MAV_CMD_DO_SET_HOME: u16 = 179;
const MAV_CMD_SET_MESSAGE_INTERVAL: u16 = 511;
const MAV_CMD_REQUEST_MESSAGE: u16 = 512;
const MAV_CMD_REQUEST_AUTOPILOT_CAPABILITIES: u16 = 520;

/// C: MAVLINK_TARGET_SYSTEM_SENTINEL (lib/modules/mavlink/mavlink_types.h:37)
const TARGET_SYSTEM_SENTINEL: u8 = u8::MAX;
/// C: BF_MAV_MODES_SEQ (src/main/telemetry/mavlink.c:137)
const MODES_SEQ: u8 = 1;
/// C: MAVLINK_MSG_AVAILABLE_MODES_FIELD_MODE_NAME_LEN
const MODE_NAME_LEN: usize = 35;
/// Wie viele Bytes ein Durchgang höchstens liest. C: rxBudget = 64
/// (src/main/telemetry/mavlink.c:801)
const RX_BUDGET: usize = 64;

/// C: MAVLINK_MSG_ID_COMMAND_ACK, …_LEN, …_CRC
const COMMAND_ACK: Kind = Kind {
    id: ID_COMMAND_ACK,
    len: 10,
    crc_extra: 143,
};
/// C: MAVLINK_MSG_ID_AUTOPILOT_VERSION, …_LEN, …_CRC
/// (lib/modules/mavlink/standard/mavlink_msg_autopilot_version.h)
const AUTOPILOT_VERSION: Kind = Kind {
    id: ID_AUTOPILOT_VERSION,
    len: 78,
    crc_extra: 178,
};
/// C: MAVLINK_MSG_ID_PROTOCOL_VERSION, …_LEN, …_CRC
const PROTOCOL_VERSION: Kind = Kind {
    id: ID_PROTOCOL_VERSION,
    len: 22,
    crc_extra: 217,
};
/// C: MAVLINK_MSG_ID_COMPONENT_INFORMATION, …_LEN, …_CRC — der CRC-Zusatz ist im
/// Original 0 (lib/modules/mavlink/common/mavlink_msg_component_information.h)
const COMPONENT_INFORMATION: Kind = Kind {
    id: ID_COMPONENT_INFORMATION,
    len: 212,
    crc_extra: 0,
};
/// C: MAVLINK_MSG_ID_AVAILABLE_MODES, …_LEN, …_CRC
const AVAILABLE_MODES: Kind = Kind {
    id: ID_AVAILABLE_MODES,
    len: 47,
    crc_extra: 134,
};
/// C: MAVLINK_MSG_ID_AVAILABLE_MODES_MONITOR, …_LEN, …_CRC
const AVAILABLE_MODES_MONITOR: Kind = Kind {
    id: ID_AVAILABLE_MODES_MONITOR,
    len: 1,
    crc_extra: 30,
};
/// C: MAVLINK_MSG_ID_MESSAGE_INTERVAL, …_LEN, …_CRC
const MESSAGE_INTERVAL: Kind = Kind {
    id: ID_MESSAGE_INTERVAL,
    len: 6,
    crc_extra: 95,
};

/// Beschreibung eines Flugmodus für AVAILABLE_MODES. C: bfMavModeDescriptor_t
/// (src/main/telemetry/mavlink.c:133)
struct ModeDescriptor {
    name: &'static str,
    /// C: MAV_STANDARD_MODE_… (lib/modules/mavlink/common/common.h:2851)
    standard_mode: u8,
    /// C: MAV_MODE_PROPERTY_… (lib/modules/mavlink/common/common.h:2916)
    properties: u32,
}

/// C: bfMavModeDescriptors (src/main/telemetry/mavlink.c:139). Standardmodus:
/// 0 NON_STANDARD, 1 POSITION_HOLD, 4 ALTITUDE_HOLD, 5 SAFE_RECOVERY, 6 MISSION;
/// Eigenschaft 2 ist MAV_MODE_PROPERTY_NOT_USER_SELECTABLE.
const MODE_DESCRIPTORS: [ModeDescriptor; mav_mode::COUNT as usize] = [
    ModeDescriptor {
        name: "Acro",
        standard_mode: 0,
        properties: 0,
    },
    ModeDescriptor {
        name: "Angle",
        standard_mode: 0,
        properties: 0,
    },
    ModeDescriptor {
        name: "Horizon",
        standard_mode: 0,
        properties: 0,
    },
    ModeDescriptor {
        name: "Alt Hold",
        standard_mode: 4,
        properties: 0,
    },
    ModeDescriptor {
        name: "Pos Hold",
        standard_mode: 1,
        properties: 0,
    },
    ModeDescriptor {
        name: "Autopilot",
        standard_mode: 6,
        properties: 0,
    },
    ModeDescriptor {
        name: "RTL",
        standard_mode: 5,
        properties: 0,
    },
    ModeDescriptor {
        name: "Failsafe",
        standard_mode: 5,
        properties: 2,
    },
];

/// Byte der Nutzdaten an fester Stelle; bei abgeschnittenen Rahmen fehlt es und
/// gilt als 0. C: memset vor memcpy in mavlink_msg_…_decode
/// (lib/modules/mavlink/common/mavlink_msg_command_long.h)
fn u8_at(p: &[u8; MAX_PAYLOAD], at: usize) -> u8 {
    p.get(at).copied().unwrap_or(0)
}

/// Wie [`u8_at`], als Little-Endian-Zahl. C: _mav_get_uint16_t usw.
/// (lib/modules/mavlink/mavlink_helpers.h)
fn u16_at(p: &[u8; MAX_PAYLOAD], at: usize) -> u16 {
    u16::from_le_bytes([u8_at(p, at), u8_at(p, at + 1)])
}

/// Wie [`u8_at`].
fn u32_at(p: &[u8; MAX_PAYLOAD], at: usize) -> u32 {
    u32::from_le_bytes([
        u8_at(p, at),
        u8_at(p, at + 1),
        u8_at(p, at + 2),
        u8_at(p, at + 3),
    ])
}

/// Wie [`u8_at`].
fn i32_at(p: &[u8; MAX_PAYLOAD], at: usize) -> i32 {
    i32::from_le_bytes([
        u8_at(p, at),
        u8_at(p, at + 1),
        u8_at(p, at + 2),
        u8_at(p, at + 3),
    ])
}

/// Wie [`u8_at`].
fn u64_at(p: &[u8; MAX_PAYLOAD], at: usize) -> u64 {
    u64::from_le_bytes([
        u8_at(p, at),
        u8_at(p, at + 1),
        u8_at(p, at + 2),
        u8_at(p, at + 3),
        u8_at(p, at + 4),
        u8_at(p, at + 5),
        u8_at(p, at + 6),
        u8_at(p, at + 7),
    ])
}

/// Wie [`u8_at`].
fn i64_at(p: &[u8; MAX_PAYLOAD], at: usize) -> i64 {
    i64::from_le_bytes([
        u8_at(p, at),
        u8_at(p, at + 1),
        u8_at(p, at + 2),
        u8_at(p, at + 3),
        u8_at(p, at + 4),
        u8_at(p, at + 5),
        u8_at(p, at + 6),
        u8_at(p, at + 7),
    ])
}

/// Wie [`u8_at`], als f32 aus seinen Bits. C: _mav_get_float
fn f32_at(p: &[u8; MAX_PAYLOAD], at: usize) -> f32 {
    f32::from_bits(u32_at(p, at))
}

/// Schreibt Little-Endian-Werte, für die [`Writer`] keine eigene Methode hat.
/// C: _mav_put_uint64_t (lib/modules/mavlink/mavlink_helpers.h)
fn put_u64(w: &mut Writer, v: u64) {
    w.data(&v.to_le_bytes());
}

/// Wie [`put_u64`]. C: _mav_put_int64_t
fn put_i64(w: &mut Writer, v: i64) {
    w.data(&v.to_le_bytes());
}

/// Wie [`put_u64`]. C: _mav_put_int32_t
fn put_i32(w: &mut Writer, v: i32) {
    w.data(&v.to_le_bytes());
}

/// Kennung des Ziels im Nutzdatenfeld: über 255 der Platzhalter, die volle
/// Kennung steht dann im Rahmenkopf. C: mavlink_msg_target_field
/// (lib/modules/mavlink/protocol.h:52)
fn target_field(sysid: u32) -> u8 {
    if sysid > u32::from(u8::MAX) {
        TARGET_SYSTEM_SENTINEL
    } else {
        sysid as u8
    }
}

/// Zielprüfung der Befehle: Broadcast (0) oder an uns gerichtet.
/// C: handleCommandLong, handleCommandInt (src/main/telemetry/mavlink.c:699, 717)
fn addressed_to_us(target_system: u8, target_component: u8) -> bool {
    (target_system == 0 || target_system == SYSTEM_ID)
        && (target_component == 0 || target_component == COMPONENT_ID)
}

/// C: mavlinkSendCommandAck (src/main/telemetry/mavlink.c:293). Die Kennung des
/// Absenders kommt hier als uint8_t an, ist also auf das niedrige Byte gekürzt;
/// das Rahmenziel ist damit nie breiter als ein Byte.
fn send_command_ack(
    command: u16,
    result: u8,
    target_system: u8,
    target_component: u8,
    encoder: &mut Encoder,
    port: &mut dyn Serial,
) {
    send(COMMAND_ACK, u32::from(target_system), encoder, port, |w| {
        w.u16(command);
        w.u8(result);
        w.u8(0); // progress
        put_i32(w, 0); // result_param2
        w.u8(target_system);
        w.u8(target_component);
    });
}

/// C: mavlinkSendAutopilotVersion (src/main/telemetry/mavlink.c:303)
fn send_autopilot_version(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    // C: MAV_PROTOCOL_CAPABILITY_MAVLINK2 = 1 << 13
    let capabilities = 1u64 << 13;
    // C: (FC_VERSION_YEAR - FC_CALVER_BASE_YEAR) << 24 | FC_VERSION_MONTH << 16
    //    | FC_VERSION_PATCH_LEVEL << 8 (src/main/build/version.h:28-36). Der
    // Vergleichsbau setzt FC_VERSION_PATCH_LEVEL=2 wie das Release 2026.12.2.
    let flight_sw_version = (26u32 << 24) | (12 << 16) | (2 << 8);
    // C: ((uint64_t)U_ID_0 << 32) | U_ID_1
    let uid = (u64::from(input.uid[0]) << 32) | u64::from(input.uid[1]);
    send(AUTOPILOT_VERSION, 0, encoder, port, |w| {
        put_u64(w, capabilities);
        put_u64(w, uid);
        w.u32(flight_sw_version);
        w.u32(0); // middleware_sw_version
        w.u32(0); // os_sw_version
        w.u32(0); // board_version
        w.u16(0); // vendor_id
        w.u16(0); // product_id
        w.data(&[0u8; 24]); // flight/middleware/os_custom_version
                            // C: memcpy(uid2, uidWords, 12) legt die drei Wörter in Little-Endian
                            // ab; der Rest der 18 Bytes bleibt 0.
        for word in input.uid {
            w.data(&word.to_le_bytes());
        }
        w.data(&[0u8; 6]);
    });
}

/// C: mavlinkSendProtocolVersion (src/main/telemetry/mavlink.c:326)
fn send_protocol_version(encoder: &mut Encoder, port: &mut dyn Serial) {
    send(PROTOCOL_VERSION, 0, encoder, port, |w| {
        w.u16(200); // version
        w.u16(100); // min_version
        w.u16(200); // max_version
        w.data(&[0u8; 16]); // spec_version_hash, library_version_hash
    });
}

/// C: mavlinkSendComponentInformation (src/main/telemetry/mavlink.c:334).
/// C übergibt NULL für die URIs, was die Felder mit Nullen füllt; hier bleiben
/// sie unbeschrieben und damit 0.
fn send_component_information(input: &MavInput, encoder: &mut Encoder, port: &mut dyn Serial) {
    send(COMPONENT_INFORMATION, 0, encoder, port, |w| {
        w.u32(input.now_ms); // time_boot_ms
    });
}

/// C: mavlinkSendAvailableMode (src/main/telemetry/mavlink.c:380)
fn send_available_mode(mode_index: u8, encoder: &mut Encoder, port: &mut dyn Serial) {
    // C: modeIndex < 1 || modeIndex > BF_MAV_MODE_COUNT
    if !(1..=mav_mode::COUNT).contains(&mode_index) {
        return;
    }
    let idx0 = mode_index - 1;
    let Some(desc) = MODE_DESCRIPTORS.get(usize::from(idx0)) else {
        return;
    };
    // C: strncpy kopiert den Namen und füllt mit Nullen auf die Feldbreite auf
    let mut name = [0u8; MODE_NAME_LEN];
    let src = desc.name.as_bytes();
    let n = src.len().min(MODE_NAME_LEN);
    if let (Some(s), Some(d)) = (src.get(..n), name.get_mut(..n)) {
        d.copy_from_slice(s);
    }
    send(AVAILABLE_MODES, 0, encoder, port, |w| {
        w.u32(u32::from(idx0)); // custom_mode
        w.u32(desc.properties);
        w.u8(mav_mode::COUNT); // number_modes
        w.u8(mode_index);
        w.u8(desc.standard_mode);
        w.data(&name);
        w.u8(MODES_SEQ);
    });
}

/// C: mavlinkSendAvailableModesMonitor (src/main/telemetry/mavlink.c:401)
fn send_available_modes_monitor(encoder: &mut Encoder, port: &mut dyn Serial) {
    send(AVAILABLE_MODES_MONITOR, 0, encoder, port, |w| {
        w.u8(MODES_SEQ);
    });
}

/// C: mavlinkSendMessageInterval (src/main/telemetry/mavlink.c:425). Das Packen
/// nimmt die Nummer als uint16_t, also wird sie auf die niedrigen 16 Bit gekürzt.
fn send_message_interval(
    message_id: u32,
    schedule: &Schedule,
    encoder: &mut Encoder,
    port: &mut dyn Serial,
) {
    send(MESSAGE_INTERVAL, 0, encoder, port, |w| {
        put_i32(w, schedule.interval_us(message_id));
        w.u16(message_id as u16);
    });
}

/// C: handlePing (src/main/telemetry/mavlink.c:253)
fn handle_ping(msg: &Message, encoder: &mut Encoder, port: &mut dyn Serial) -> Option<Action> {
    let p = &msg.payload;
    let time_usec = u64_at(p, 0);
    let seq = u32_at(p, 8);
    let target_system = u8_at(p, 12);
    let target_component = u8_at(p, 13);
    // C: Eine Anfrage hat Ziel 0/0; eine Antwort wird nicht wiederholt.
    if target_system != 0 || target_component != 0 {
        return None;
    }
    // C: Ziel ist die ganze Kennung des Absenders; über 255 steht im Feld der
    // Platzhalter und im Kopf die volle Kennung (TARGET32).
    send(kind::PING, msg.sysid, encoder, port, |w| {
        put_u64(w, time_usec);
        w.u32(seq);
        w.u8(target_field(msg.sysid));
        w.u8(msg.compid);
    });
    None
}

/// C: handleTimesync (src/main/telemetry/mavlink.c:267)
fn handle_timesync(
    msg: &Message,
    input: &MavInput,
    encoder: &mut Encoder,
    port: &mut dyn Serial,
) -> Option<Action> {
    let p = &msg.payload;
    let tc1 = i64_at(p, 0);
    let ts1 = i64_at(p, 8);
    let target_system = u8_at(p, 16);
    let target_component = u8_at(p, 17);
    // C: tc1 == 0 markiert eine Anfrage; eine Antwort wird nicht beantwortet.
    if tc1 != 0 {
        return None;
    }
    if !addressed_to_us(target_system, target_component) {
        return None;
    }
    send(kind::TIMESYNC, msg.sysid, encoder, port, |w| {
        // C: (int64_t)micros() * 1000LL
        put_i64(w, i64::from(input.now_us) * 1000);
        put_i64(w, ts1);
        w.u8(target_field(msg.sysid));
        w.u8(msg.compid);
    });
    None
}

/// C: handleRequestMessage (src/main/telemetry/mavlink.c:433)
#[allow(clippy::too_many_arguments)]
fn handle_request_message(
    param1: f32,
    param2: f32,
    sysid: u8,
    compid: u8,
    input: &MavInput,
    schedule: &Schedule,
    encoder: &mut Encoder,
    port: &mut dyn Serial,
) {
    let Some(message_id) = commands::param_to_u32(param1, u32::MAX) else {
        send_command_ack(
            MAV_CMD_REQUEST_MESSAGE,
            mav_result::DENIED,
            sysid,
            compid,
            encoder,
            port,
        );
        return;
    };
    let result = match message_id {
        ID_AUTOPILOT_VERSION => {
            send_autopilot_version(input, encoder, port);
            mav_result::ACCEPTED
        }
        ID_PROTOCOL_VERSION => {
            send_protocol_version(encoder, port);
            mav_result::ACCEPTED
        }
        ID_COMPONENT_INFORMATION => {
            send_component_information(input, encoder, port);
            mav_result::ACCEPTED
        }
        ID_AVAILABLE_MODES => match commands::param_to_u32(param2, u32::from(mav_mode::COUNT)) {
            // C: modeIndex < 1 wird abgelehnt
            Some(index) if index >= 1 => {
                send_available_mode(index as u8, encoder, port);
                mav_result::ACCEPTED
            }
            _ => mav_result::DENIED,
        },
        ID_AVAILABLE_MODES_MONITOR => {
            send_available_modes_monitor(encoder, port);
            mav_result::ACCEPTED
        }
        ID_MESSAGE_INTERVAL => match commands::param_to_u32(param2, u32::MAX) {
            Some(id) => {
                send_message_interval(id, schedule, encoder, port);
                mav_result::ACCEPTED
            }
            None => mav_result::DENIED,
        },
        _ => mav_result::UNSUPPORTED,
    };
    send_command_ack(
        MAV_CMD_REQUEST_MESSAGE,
        result,
        sysid,
        compid,
        encoder,
        port,
    );
}

/// C: handleSetMessageInterval (src/main/telemetry/mavlink.c:460)
#[allow(clippy::too_many_arguments)]
fn handle_set_message_interval(
    command: u16,
    param1: f32,
    param2: f32,
    sysid: u8,
    compid: u8,
    input: &MavInput,
    schedule: &mut Schedule,
    encoder: &mut Encoder,
    port: &mut dyn Serial,
) {
    let Some(message_id) = commands::param_to_u32(param1, u32::MAX) else {
        send_command_ack(command, mav_result::DENIED, sysid, compid, encoder, port);
        return;
    };
    // C-FIX(F-109): C wandelt param2 hier undefiniert um, wenn es nicht endlich
    // ist (auch -unendlich); stattdessen wird der Befehl abgelehnt.
    let success = if !param2.is_finite() {
        false
    } else if param2 < 0.0 {
        // C: param2 < 0 schaltet die Nachricht ab
        schedule.set_interval(message_id, u32::MAX, input.cfg, input.now_ms)
    } else if param2 == 0.0 {
        // C: param2 == 0 fragt die Rate aus der Konfiguration an
        schedule.set_interval(message_id, 0, input.cfg, input.now_ms)
    } else {
        let interval_ms = if param2 >= 1000.0 {
            (param2 / 1000.0) as u32
        } else {
            1
        };
        schedule.set_interval(message_id, interval_ms, input.cfg, input.now_ms)
    };
    let result = if success {
        mav_result::ACCEPTED
    } else {
        mav_result::DENIED
    };
    send_command_ack(command, result, sysid, compid, encoder, port);
}

/// C: handleCommandLong (src/main/telemetry/mavlink.c:713)
fn handle_command_long(
    msg: &Message,
    input: &MavInput,
    schedule: &mut Schedule,
    encoder: &mut Encoder,
    port: &mut dyn Serial,
) -> Option<Action> {
    let p = &msg.payload;
    let param1 = f32_at(p, 0);
    let param2 = f32_at(p, 4);
    let param5 = f32_at(p, 16);
    let param6 = f32_at(p, 20);
    let param7 = f32_at(p, 24);
    let command = u16_at(p, 28);
    let target_system = u8_at(p, 30);
    let target_component = u8_at(p, 31);
    // C: Broadcast oder an uns gerichtet; andere Systeme werden ignoriert.
    if !addressed_to_us(target_system, target_component) {
        return None;
    }
    // C: mavlinkSendCommandAck nimmt uint8_t, die Absenderkennung wird auf das
    // niedrige Byte gekürzt.
    let sysid = msg.sysid as u8;
    let compid = msg.compid;
    match command {
        MAV_CMD_REQUEST_AUTOPILOT_CAPABILITIES => {
            // C: param1 ist MAV_BOOL — 1 = AUTOPILOT_VERSION senden, 0 = ignorieren.
            match commands::param_to_u32(param1, 1) {
                None => {
                    send_command_ack(command, mav_result::DENIED, sysid, compid, encoder, port);
                }
                Some(request) => {
                    if request == 1 {
                        send_autopilot_version(input, encoder, port);
                    }
                    send_command_ack(command, mav_result::ACCEPTED, sysid, compid, encoder, port);
                }
            }
            None
        }
        MAV_CMD_REQUEST_MESSAGE => {
            handle_request_message(
                param1, param2, sysid, compid, input, schedule, encoder, port,
            );
            None
        }
        MAV_CMD_SET_MESSAGE_INTERVAL => {
            handle_set_message_interval(
                command, param1, param2, sysid, compid, input, schedule, encoder, port,
            );
            None
        }
        _ => {
            // C: Koordinaten trägt COMMAND_LONG als Grad in param5/param6; sie
            // werden nur beim Startpunkt-Befehl und nur wenn alle drei endlich
            // sind umgerechnet (sonst undefinierte Umwandlung in C).
            let home = if command == MAV_CMD_DO_SET_HOME
                && param5.is_finite()
                && param6.is_finite()
                && param7.is_finite()
            {
                Some((
                    libm::roundf(param5 * 1.0e7) as i32,
                    libm::roundf(param6 * 1.0e7) as i32,
                    libm::roundf(param7 * 100.0) as i32,
                ))
            } else {
                None
            };
            let (result, action) = commands::execute(command, param1, param2, home, input.data);
            send_command_ack(command, result, sysid, compid, encoder, port);
            action
        }
    }
}

/// C: handleCommandInt (src/main/telemetry/mavlink.c:696)
fn handle_command_int(
    msg: &Message,
    input: &MavInput,
    encoder: &mut Encoder,
    port: &mut dyn Serial,
) -> Option<Action> {
    let p = &msg.payload;
    let param1 = f32_at(p, 0);
    let param2 = f32_at(p, 4);
    let x = i32_at(p, 16);
    let y = i32_at(p, 20);
    let z = f32_at(p, 24);
    let command = u16_at(p, 28);
    let target_system = u8_at(p, 30);
    let target_component = u8_at(p, 31);
    if !addressed_to_us(target_system, target_component) {
        return None;
    }
    // C: isfinite(cmd.z) ? (int32_t)lroundf(cmd.z * 100.0f) : 0
    let alt_cm = if z.is_finite() {
        libm::roundf(z * 100.0) as i32
    } else {
        0
    };
    // C: mavlinkExecCommand(…, true, cmd.x, cmd.y, altCm) — die Koordinaten
    // gelten bei COMMAND_INT immer.
    let (result, action) =
        commands::execute(command, param1, param2, Some((x, y, alt_cm)), input.data);
    send_command_ack(command, result, msg.sysid as u8, msg.compid, encoder, port);
    action
}

/// Eine Nachricht beantworten; auch für Nachrichten, die der Empfänger zerlegt hat.
/// C: mavlinkDispatch (src/main/telemetry/mavlink.c:770)
pub fn dispatch(
    msg: &Message,
    input: &MavInput,
    schedule: &mut Schedule,
    encoder: &mut Encoder,
    port: &mut dyn Serial,
) -> Option<Action> {
    match msg.id {
        ID_HEARTBEAT => None, // C: handleHeartbeatRx ist ein Stub
        ID_PING => handle_ping(msg, encoder, port),
        ID_TIMESYNC => handle_timesync(msg, input, encoder, port),
        ID_COMMAND_LONG => handle_command_long(msg, input, schedule, encoder, port),
        ID_COMMAND_INT => handle_command_int(msg, input, encoder, port),
        _ => None,
    }
}

/// MAVLink an einer eigenen Schnittstelle. Die C-`static`-Variablen des Moduls
/// (Sendeplan, Rahmenzähler, Zerleger) sind Felder.
pub struct Mavlink {
    pub schedule: Schedule,
    pub encoder: Encoder,
    parser: Parser,
}

impl Mavlink {
    /// C: configureMAVLinkTelemetryPort, configureMAVLinkOutputMessagesIntervals
    pub fn new(cfg: &TelemetryConfig, now_ms: u32) -> Self {
        Self {
            schedule: Schedule::new(cfg, now_ms),
            encoder: Encoder::default(),
            parser: Parser::default(),
        }
    }

    /// Liest höchstens 64 Bytes, antwortet, sendet fällige Nachrichten. `action`
    /// bekommt jede Handlung; das Ausführen (etwa der Neustart, der in C auf das
    /// Ende der Antwort wartet) liegt beim Aufrufer.
    /// C: handleMAVLinkTelemetry (src/main/telemetry/mavlink.c:1591)
    pub fn process(
        &mut self,
        input: &MavInput,
        port: &mut dyn Serial,
        action: &mut dyn FnMut(Action),
    ) {
        // C: mavlinkProcessIncoming — der Vorrat wird einmal gemeldet, dann
        // höchstens 64 Bytes gelesen, damit eine Flut die Aufgabe nicht verhungern
        // lässt (src/main/telemetry/mavlink.c:797).
        let waiting = port.available().min(RX_BUDGET);
        for _ in 0..waiting {
            let Some(byte) = port.read() else {
                break;
            };
            if let Some(msg) = self.parser.push(byte) {
                if let Some(a) = dispatch(&msg, input, &mut self.schedule, &mut self.encoder, port)
                {
                    action(a);
                }
            }
        }
        // C: Sendeteil von handleMAVLinkTelemetry; eine tx_free-Meldung gibt es
        // an dieser Schnittstelle nicht.
        self.schedule.process(input, None, &mut self.encoder, port);
    }
}
