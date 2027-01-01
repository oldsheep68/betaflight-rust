// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Servos und Motorreihenfolge

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{CustomServoMixers, MotorConfig, ServoParams};
use bf_config::pg::Config;

use super::Live;
use crate::encoder::MspResult;

/// C: msp_protocol.h:188 (`MSP_SERVO_CONFIGURATIONS`)
pub const MSP_SERVO_CONFIGURATIONS: u16 = 120;
/// C: msp_protocol.h:249 (`MSP_SET_SERVO_CONFIGURATION`)
pub const MSP_SET_SERVO_CONFIGURATION: u16 = 212;
/// C: msp_protocol.h:270 (`MSP_SERVO_MIX_RULES`)
pub const MSP_SERVO_MIX_RULES: u16 = 241;
/// C: msp_protocol.h:271 (`MSP_SET_SERVO_MIX_RULE`)
pub const MSP_SET_SERVO_MIX_RULE: u16 = 242;
/// C: msp_protocol_v2_betaflight.h:22 (`MSP2_MOTOR_OUTPUT_REORDERING`)
pub const MSP2_MOTOR_OUTPUT_REORDERING: u16 = 0x3001;
/// C: msp_protocol_v2_betaflight.h:23 (`MSP2_SET_MOTOR_OUTPUT_REORDERING`)
pub const MSP2_SET_MOTOR_OUTPUT_REORDERING: u16 = 0x3002;

/// C: src/main/target/common_defaults_post.h:436
const MAX_SUPPORTED_SERVOS: usize = 8;
/// C: src/main/target/common_defaults_post.h:434
const MAX_SUPPORTED_MOTORS: usize = 8;
/// C: src/main/flight/servos.h:87 (`MAX_SERVO_RULES`)
const MAX_SERVO_RULES: usize = 2 * MAX_SUPPORTED_SERVOS;
/// C: src/main/flight/servos.h:45 (`INPUT_SOURCE_COUNT`)
const INPUT_SOURCE_COUNT: u8 = 14;
/// C: src/main/flight/servos.h:96 (`MAX_SERVO_BOXES`)
const MAX_SERVO_BOXES: u8 = 3;
/// C: src/main/flight/servos.h:97 (`SERVO_RATE_MAX`)
const SERVO_RATE_MAX: i8 = 100;
/// C: src/main/flight/servos.h:98 (`SERVO_MIX_RANGE_MAX`)
const SERVO_MIX_RANGE_MAX: i8 = 100;
/// C: src/main/drivers/servo_impl.h:27 (`PWM_SERVO_MIN`)
const PWM_SERVO_MIN: u16 = 500;
/// C: src/main/drivers/servo_impl.h:28 (`PWM_SERVO_MAX`)
const PWM_SERVO_MAX: u16 = 2500;

/// C: `mspProcessOutCommand` (msp.c:1279-1300, 1386-1394)
pub fn reply(
    cmd: u16,
    _r: &mut Reader,
    _live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        MSP_SERVO_CONFIGURATIONS => {
            for i in 0..MAX_SUPPORTED_SERVOS {
                let p = cfg.get_at::<ServoParams>(i);
                w.u16(p.min as u16);
                w.u16(p.max as u16);
                w.u16(p.middle as u16);
                w.u8(p.rate as u8);
                w.u8(p.forwardFromChannel as u8);
                w.u32(p.reversedSources);
            }
        }
        MSP_SERVO_MIX_RULES => {
            for i in 0..MAX_SERVO_RULES {
                let m = cfg.get_at::<CustomServoMixers>(i);
                w.u8(m.targetChannel);
                w.u8(m.inputSource);
                w.u8(m.rate as u8);
                w.u8(m.speed);
                w.u8(m.min as u8);
                w.u8(m.max as u8);
                w.u8(m.r#box);
            }
        }
        MSP2_MOTOR_OUTPUT_REORDERING => {
            let c = cfg.get::<MotorConfig>();
            w.u8(MAX_SUPPORTED_MOTORS as u8);
            for &v in c.dev_motorOutputReordering.iter() {
                w.u8(v);
            }
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand` (msp.c:3377-3433, 4077-4097)
pub fn set(cmd: u16, r: &mut Reader, _live: &Live, cfg: &mut Config) -> Option<MspResult> {
    let data_size = r.remaining();
    match cmd {
        MSP_SET_SERVO_CONFIGURATION => {
            if data_size != 1 + 12 {
                return Some(MspResult::Error);
            }
            let i = r.u8() as usize;
            if i >= MAX_SUPPORTED_SERVOS {
                return Some(MspResult::Error);
            }
            let servo_min = r.u16();
            let servo_max = r.u16();
            let servo_middle = r.u16();
            let servo_rate = r.u8() as i8;
            if servo_min < PWM_SERVO_MIN
                || servo_max > PWM_SERVO_MAX
                || servo_middle < servo_min
                || servo_middle > servo_max
                || !(-SERVO_RATE_MAX..=SERVO_RATE_MAX).contains(&servo_rate)
            {
                return Some(MspResult::Error);
            }
            let p = cfg.get_at_mut::<ServoParams>(i);
            p.min = servo_min as i16;
            p.max = servo_max as i16;
            p.middle = servo_middle as i16;
            p.rate = servo_rate;
            p.forwardFromChannel = r.u8() as i8;
            p.reversedSources = r.u32();
        }
        MSP_SET_SERVO_MIX_RULE => {
            let i = r.u8() as usize;
            if i >= MAX_SERVO_RULES {
                return Some(MspResult::Error);
            }
            let target_channel = r.u8();
            let input_source = r.u8();
            let rate = r.u8() as i8;
            let speed = r.u8();
            let min = r.u8() as i8;
            let max = r.u8() as i8;
            let box_value = r.u8();
            if target_channel >= MAX_SUPPORTED_SERVOS as u8
                || input_source >= INPUT_SOURCE_COUNT
                || !(-SERVO_RATE_MAX..=SERVO_RATE_MAX).contains(&rate)
                || (rate != 0 && (min < 0 || max > SERVO_MIX_RANGE_MAX || min >= max))
                || box_value > MAX_SERVO_BOXES
            {
                return Some(MspResult::Error);
            }
            let m = cfg.get_at_mut::<CustomServoMixers>(i);
            m.targetChannel = target_channel;
            m.inputSource = input_source;
            m.rate = rate;
            m.speed = speed;
            m.min = min;
            m.max = max;
            m.r#box = box_value;
            // loadCustomServoMixer() entfällt (nur laufende Werte)
        }
        MSP2_SET_MOTOR_OUTPUT_REORDERING => {
            if data_size < 1 {
                return Some(MspResult::Error);
            }
            let array_size = r.u8();
            if r.remaining() < (array_size as usize).min(MAX_SUPPORTED_MOTORS) {
                return Some(MspResult::Error);
            }
            let c = cfg.get_mut::<MotorConfig>();
            for i in 0..MAX_SUPPORTED_MOTORS {
                let value = if i < array_size as usize {
                    r.u8()
                } else {
                    i as u8
                };
                if let Some(slot) = c.dev_motorOutputReordering.get_mut(i) {
                    *slot = value;
                }
            }
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}
