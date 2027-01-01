// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Akku, Motoren, Summer und Funktionsschalter

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{
    BatteryConfig, BatteryProfiles, BeeperConfig, CurrentSensorADCConfig,
    CurrentSensorVirtualConfig, FeatureConfig, Flight3DConfig, MotorConfig, SystemConfig,
    VoltageSensorADCConfig,
};
use bf_config::pg::Config;

use super::{i16_in, lookup, u16_in, u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h (`MSP_SET_BATTERY_CONFIG`)
pub const MSP_SET_BATTERY_CONFIG: u16 = 33;
/// C: msp_protocol.h (`MSP_SET_FEATURE_CONFIG`)
pub const MSP_SET_FEATURE_CONFIG: u16 = 37;
/// C: msp_protocol.h (`MSP_CURRENT_METER_CONFIG`)
pub const MSP_CURRENT_METER_CONFIG: u16 = 40;
/// C: msp_protocol.h (`MSP_SET_CURRENT_METER_CONFIG`)
pub const MSP_SET_CURRENT_METER_CONFIG: u16 = 41;
/// C: msp_protocol.h (`MSP_VOLTAGE_METER_CONFIG`)
pub const MSP_VOLTAGE_METER_CONFIG: u16 = 56;
/// C: msp_protocol.h (`MSP_SET_VOLTAGE_METER_CONFIG`)
pub const MSP_SET_VOLTAGE_METER_CONFIG: u16 = 57;
/// C: msp_protocol.h (`MSP_MOTOR_3D_CONFIG`)
pub const MSP_MOTOR_3D_CONFIG: u16 = 124;
/// C: msp_protocol.h (`MSP_MOTOR_CONFIG`)
pub const MSP_MOTOR_CONFIG: u16 = 131;
/// C: msp_protocol.h (`MSP_BEEPER_CONFIG`)
pub const MSP_BEEPER_CONFIG: u16 = 184;
/// C: msp_protocol.h (`MSP_SET_BEEPER_CONFIG`)
pub const MSP_SET_BEEPER_CONFIG: u16 = 185;
/// C: msp_protocol.h (`MSP_SET_MOTOR_3D_CONFIG`)
pub const MSP_SET_MOTOR_3D_CONFIG: u16 = 217;
/// C: msp_protocol.h (`MSP_SET_MOTOR_CONFIG`)
pub const MSP_SET_MOTOR_CONFIG: u16 = 222;

/// C: src/main/sensors/voltage_ids.h:30 und current_ids.h:30
const METER_ID_BATTERY_1: u8 = 10;
/// C: src/main/sensors/current_ids.h:69
const CURRENT_METER_ID_VIRTUAL_1: u8 = 80;
/// C: src/main/config/feature.h (`FEATURE_ESC_SENSOR`)
const FEATURE_ESC_SENSOR: u32 = 1 << 27;
/// C: src/main/io/beeper.h:68 (`BEEPER_ALLOWED_MODES`)
const BEEPER_ALLOWED_MODES: u32 = 0x007FFFFF;
/// C: src/main/io/beeper.h:94 (`DSHOT_BEACON_ALLOWED_MODES`)
const DSHOT_BEACON_ALLOWED_MODES: u32 = (1 << 1) | (1 << 9);
/// C: src/main/rx/rx.h:42
const PWM_PULSE_MIN: u16 = 750;
/// C: src/main/rx/rx.h:43
const PWM_PULSE_MAX: u16 = 2250;
/// C: src/main/rx/rx.h:36
const PWM_RANGE_MIDDLE: u16 = 1500;
/// C: src/main/sensors/current.h:35
const SCALE_MAX: i16 = 16000;
/// C: src/main/sensors/current.h:36
const ADC_OFFSET_MAX: i16 = 32000;
/// C: src/main/sensors/current.h:37
const VIRTUAL_OFFSET_MAX: u16 = 16000;

/// C: `mspProcessOutCommand` (msp.c:935-982, 1567, 1931 und 4242)
pub fn reply(
    cmd: u16,
    _r: &mut Reader,
    live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        MSP_VOLTAGE_METER_CONFIG => {
            let meter = cfg.get_at::<VoltageSensorADCConfig>(0);
            w.u8(1); // MAX_VOLTAGE_SENSOR_ADC
            w.u8(5);
            w.u8(METER_ID_BATTERY_1);
            w.u8(0); // VOLTAGE_SENSOR_TYPE_ADC_RESISTOR_DIVIDER
            w.u8(meter.vbatscale);
            w.u8(meter.vbatresdivval);
            w.u8(meter.vbatresdivmultiplier);
        }
        MSP_CURRENT_METER_CONFIG => {
            let adc = cfg.get::<CurrentSensorADCConfig>();
            let virt = cfg.get::<CurrentSensorVirtualConfig>();
            w.u8(2);
            w.u8(6);
            w.u8(METER_ID_BATTERY_1);
            w.u8(1); // CURRENT_SENSOR_ADC
            w.u16(adc.scale as u16);
            w.u16(adc.offset as u16);
            w.u8(6);
            w.u8(CURRENT_METER_ID_VIRTUAL_1);
            w.u8(0); // CURRENT_SENSOR_VIRTUAL
            w.u16(virt.scale as u16);
            w.u16(virt.offset);
        }
        MSP_MOTOR_3D_CONFIG => {
            let c = cfg.get::<Flight3DConfig>();
            w.u16(c.deadband3d_low);
            w.u16(c.deadband3d_high);
            w.u16(c.neutral3d);
        }
        MSP_MOTOR_CONFIG => {
            let c = cfg.get::<MotorConfig>();
            w.u16(0); // früher minthrottle
            w.u16(c.maxthrottle);
            w.u16(c.mincommand);
            w.u8(live.motor_count);
            w.u8(c.motorPoleCount);
            w.u8(live.dshot_telemetry as u8);
            w.u8((live.features & FEATURE_ESC_SENSOR != 0) as u8);
            w.u16(c.kv);
        }
        MSP_BEEPER_CONFIG => {
            let c = cfg.get::<BeeperConfig>();
            w.u32(c.beeper_off_flags);
            w.u8(c.dshotBeaconTone);
            w.u32(c.dshotBeaconOffFlags);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand` (msp.c:3283, 3435, 4237, 4242, 4794-4867)
pub fn set(cmd: u16, r: &mut Reader, _live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_FEATURE_CONFIG => cfg.get_mut::<FeatureConfig>().enabledFeatures = r.u32(),
        MSP_SET_VOLTAGE_METER_CONFIG => {
            if r.u8() == METER_ID_BATTERY_1 {
                let meter = cfg.get_at_mut::<VoltageSensorADCConfig>(0);
                meter.vbatscale = r.u8();
                meter.vbatresdivval = r.u8().max(1);
                meter.vbatresdivmultiplier = r.u8().max(1);
            }
        }
        MSP_SET_CURRENT_METER_CONFIG => match r.u8() {
            METER_ID_BATTERY_1 => {
                let c = cfg.get_mut::<CurrentSensorADCConfig>();
                c.scale = i16_in(r, -SCALE_MAX, SCALE_MAX);
                c.offset = i16_in(r, -ADC_OFFSET_MAX, ADC_OFFSET_MAX);
            }
            CURRENT_METER_ID_VIRTUAL_1 => {
                let c = cfg.get_mut::<CurrentSensorVirtualConfig>();
                c.scale = i16_in(r, -SCALE_MAX, SCALE_MAX);
                c.offset = u16_in(r, 0, VIRTUAL_OFFSET_MAX);
            }
            _ => {}
        },
        MSP_SET_BATTERY_CONFIG => return Some(set_battery(r, cfg)),
        MSP_SET_MOTOR_3D_CONFIG => {
            let c = cfg.get_mut::<Flight3DConfig>();
            c.deadband3d_low = u16_in(r, PWM_PULSE_MIN, PWM_RANGE_MIDDLE);
            c.deadband3d_high = u16_in(r, PWM_RANGE_MIDDLE, PWM_PULSE_MAX);
            c.neutral3d = u16_in(r, PWM_PULSE_MIN, PWM_PULSE_MAX);
        }
        MSP_SET_MOTOR_CONFIG => {
            let c = cfg.get_mut::<MotorConfig>();
            r.u16(); // früher minthrottle
            c.maxthrottle = u16_in(r, PWM_PULSE_MIN, PWM_PULSE_MAX);
            c.mincommand = u16_in(r, PWM_PULSE_MIN, PWM_PULSE_MAX);
            if r.remaining() >= 2 {
                c.motorPoleCount = r.u8().max(4); // MOTOR_POLE_COUNT_MIN
                c.dev_useDshotTelemetry = r.u8();
            }
            if r.remaining() >= 2 {
                c.kv = r.u16();
            }
        }
        MSP_SET_BEEPER_CONFIG => {
            let c = cfg.get_mut::<BeeperConfig>();
            c.beeper_off_flags = r.u32() & BEEPER_ALLOWED_MODES;
            if r.remaining() >= 1 {
                c.dshotBeaconTone = u8_in(r, 1, 5); // DSHOT_CMD_BEACON1 bis 5
            }
            if r.remaining() >= 4 {
                c.dshotBeaconOffFlags = r.u32() & DSHOT_BEACON_ALLOWED_MODES;
            }
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `MSP_SET_BATTERY_CONFIG` (msp.c:4842): erst alles prüfen, dann übernehmen
fn set_battery(r: &mut Reader, cfg: &mut Config) -> MspResult {
    if r.remaining() < 7 {
        return MspResult::Error;
    }
    let [mut min, mut max, mut warn] = [r.u8(), r.u8(), r.u8()].map(|v| v as u16 * 10);
    let capacity = r.u16();
    let voltage_source = lookup(r, 16); // battery_meter
    let current_source = lookup(r, 15); // current_meter
    if r.remaining() >= 6 {
        min = r.u16();
        max = r.u16();
        warn = r.u16();
    }
    if min < 100 || max > 500 || min > warn || warn > max {
        return MspResult::Error;
    }
    let battery = cfg.get_mut::<BatteryConfig>();
    battery.voltageMeterSource = voltage_source;
    battery.currentMeterSource = current_source;
    let active = cfg.get::<SystemConfig>().activeBatteryProfile as usize;
    let profile = cfg.get_at_mut::<BatteryProfiles>(active);
    profile.vbatmincellvoltage = min;
    profile.vbatmaxcellvoltage = max;
    profile.vbatwarningcellvoltage = warn;
    profile.batteryCapacity = capacity;
    MspResult::Ack
}
