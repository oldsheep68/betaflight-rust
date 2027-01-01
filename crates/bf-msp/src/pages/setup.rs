// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Ausrichtung, Mischer, Sensoren und Takt

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{
    AccelerometerConfig, ArmingConfig, BarometerConfig, BoardAlignment, CompassConfig, GyroConfig,
    GyroDeviceConfig, ImuConfig, MixerConfig, MotorConfig, OpticalflowConfig, PidConfig,
    RangefinderConfig, SystemConfig,
};
use bf_config::pg::Config;

use super::{i16_in, lookup, u16_in, u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h (`MSP_BOARD_ALIGNMENT_CONFIG`)
pub const MSP_BOARD_ALIGNMENT_CONFIG: u16 = 38;
/// C: msp_protocol.h (`MSP_SET_BOARD_ALIGNMENT_CONFIG`)
pub const MSP_SET_BOARD_ALIGNMENT_CONFIG: u16 = 39;
/// C: msp_protocol.h (`MSP_MIXER_CONFIG`)
pub const MSP_MIXER_CONFIG: u16 = 42;
/// C: msp_protocol.h (`MSP_SET_MIXER_CONFIG`)
pub const MSP_SET_MIXER_CONFIG: u16 = 43;
/// C: msp_protocol.h (`MSP_PID_CONTROLLER`)
pub const MSP_PID_CONTROLLER: u16 = 59;
/// C: msp_protocol.h (`MSP_SET_PID_CONTROLLER`)
pub const MSP_SET_PID_CONTROLLER: u16 = 60;
/// C: msp_protocol.h (`MSP_ARMING_CONFIG`)
pub const MSP_ARMING_CONFIG: u16 = 61;
/// C: msp_protocol.h (`MSP_SET_ARMING_CONFIG`)
pub const MSP_SET_ARMING_CONFIG: u16 = 62;
/// C: msp_protocol.h (`MSP_ADVANCED_CONFIG`)
pub const MSP_ADVANCED_CONFIG: u16 = 90;
/// C: msp_protocol.h (`MSP_SET_ADVANCED_CONFIG`)
pub const MSP_SET_ADVANCED_CONFIG: u16 = 91;
/// C: msp_protocol.h (`MSP_SENSOR_CONFIG`)
pub const MSP_SENSOR_CONFIG: u16 = 96;
/// C: msp_protocol.h (`MSP_SET_SENSOR_CONFIG`)
pub const MSP_SET_SENSOR_CONFIG: u16 = 97;
/// C: msp_protocol.h (`MSP_SENSOR_ALIGNMENT`)
pub const MSP_SENSOR_ALIGNMENT: u16 = 126;
/// C: msp_protocol.h (`MSP_COMPASS_CONFIG`)
pub const MSP_COMPASS_CONFIG: u16 = 133;
/// C: msp_protocol.h (`MSP_SET_SENSOR_ALIGNMENT`)
pub const MSP_SET_SENSOR_ALIGNMENT: u16 = 220;
/// C: msp_protocol.h (`MSP_SET_COMPASS_CONFIG`)
pub const MSP_SET_COMPASS_CONFIG: u16 = 224;
/// C: msp_protocol.h (`MSP_SET_ACC_TRIM`)
pub const MSP_SET_ACC_TRIM: u16 = 239;
/// C: msp_protocol.h (`MSP_ACC_TRIM`)
pub const MSP_ACC_TRIM: u16 = 240;

/// C: src/main/sensors/boardalignment.h:29
const BOARD_ALIGNMENT_MIN: i16 = -180;
/// C: src/main/sensors/boardalignment.h:30
const BOARD_ALIGNMENT_MAX: i16 = 360;
/// C: src/main/flight/mixer.h:40
const MIXER_TRI: u8 = 1;
/// C: src/main/flight/mixer.h:66
const MIXER_OCTOX8P: u8 = 27;
/// C: src/main/fc/rc_controls.h:78
const AUTO_DISARM_DELAY_MAX: u8 = 60;
/// C: src/main/flight/imu.h:58
const IMU_SMALL_ANGLE_MAX: u8 = 180;
/// C: src/main/flight/imu.h:57
const IMU_MAG_DECLINATION_MAX: i16 = 300;
/// C: src/main/flight/pid.h:33
const MAX_PID_PROCESS_DENOM: u8 = 16;
/// C: src/main/flight/pid.h:34
const PID_CONTROLLER_BETAFLIGHT: u8 = 1;
/// C: src/main/pg/motor.h:27
const MOTOR_PWM_RATE_MIN: u16 = 200;
/// C: src/main/pg/motor.h:28
const MOTOR_PWM_RATE_MAX: u16 = 32000;
/// C: src/main/pg/motor.h:26
const MOTOR_IDLE_MAX: u16 = 2000;
/// C: src/main/sensors/gyro.h:54
const GYRO_CALIB_NOISE_LIMIT_MAX: u8 = 200;
/// C: src/main/sensors/gyro.h:52
const GYRO_CALIB_DURATION_MIN: u16 = 50;
/// C: src/main/sensors/gyro.h:53
const GYRO_CALIB_DURATION_MAX: u16 = 3000;
/// C: src/main/sensors/gyro.h:55
const GYRO_OFFSET_YAW_MAX: i16 = 1000;
/// C: src/main/common/sensor_alignment.h:45
const SENSOR_CUSTOM_ALIGN_MAX: i16 = 3600;
/// C: src/main/sensors/acceleration.h:33
const ACC_TRIM_MAX: i16 = 300;
/// C: src/main/build/debug.h:228
const DEBUG_COUNT: u8 = 116;
/// C: src/main/sensors/pitot.h:26 (`PITOT_NONE`; `USE_PITOT` ist im Original nicht eingebaut)
const PITOT_NONE: u8 = 1;

/// C: `mspProcessOutCommand` (msp.c:1466-1527, 1592-1594, 1707-1716, 1948-1992, 2181-2216)
pub fn reply(
    cmd: u16,
    _r: &mut Reader,
    live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        MSP_BOARD_ALIGNMENT_CONFIG => {
            let c = cfg.get::<BoardAlignment>();
            w.u16(c.rollDegrees as u16);
            w.u16(c.pitchDegrees as u16);
            w.u16(c.yawDegrees as u16);
        }
        MSP_MIXER_CONFIG => {
            let c = cfg.get::<MixerConfig>();
            w.u8(c.mixerMode);
            w.u8(c.yaw_motors_reversed);
        }
        MSP_PID_CONTROLLER => {
            w.u8(PID_CONTROLLER_BETAFLIGHT);
        }
        MSP_ARMING_CONFIG => {
            let arming = cfg.get::<ArmingConfig>();
            w.u8(arming.auto_disarm_delay);
            w.u8(0); // reserved, disarm_kill_switch wurde in #5073 entfernt
            w.u8(cfg.get::<ImuConfig>().small_angle);
            w.u8(arming.gyro_cal_on_first_arm);
        }
        MSP_ADVANCED_CONFIG => {
            let pid = cfg.get::<PidConfig>();
            let motor = cfg.get::<MotorConfig>();
            let gyro = cfg.get::<GyroConfig>();
            w.u8(1); // früher gyro_sync_denom, in API 1.43 entfernt
            w.u8(pid.pid_process_denom);
            w.u8(motor.dev_useContinuousUpdate);
            w.u8(motor.dev_motorProtocol);
            w.u16(motor.dev_motorPwmRate);
            w.u16(motor.motorIdle);
            w.u8(0); // DEPRECATED: gyro_use_32kHz
            w.u8(motor.dev_motorInversion);
            w.u8(0); // deprecated gyro_to_use
            w.u8(gyro.gyro_high_fsr);
            w.u8(gyro.gyroMovementCalibrationThreshold);
            w.u16(gyro.gyroCalibrationDuration);
            w.u16(gyro.gyro_offset_yaw as u16);
            w.u8(gyro.checkOverflow);
            // Added in MSP API 1.42
            w.u8(cfg.get::<SystemConfig>().debug_mode);
            w.u8(DEBUG_COUNT);
        }
        MSP_SENSOR_CONFIG => {
            // sensorIndex_e: 0:GyroHardware, 1:AccHardware, 2:BaroHardware, 3:MagHardware,
            // 4:RangefinderHardware, 5:OpticalflowHardware, 6:PitotHardware
            w.u8(cfg.get::<AccelerometerConfig>().acc_hardware);
            w.u8(cfg.get::<BarometerConfig>().baro_hardware);
            w.u8(cfg.get::<CompassConfig>().mag_hardware);
            // Added in MSP API 1.46
            w.u8(cfg.get::<RangefinderConfig>().rangefinder_hardware);
            w.u8(cfg.get::<OpticalflowConfig>().opticalflow_hardware);
            // Added in MSP API 1.49
            w.u8(PITOT_NONE);
        }
        MSP_SENSOR_ALIGNMENT => {
            // C: `gyroDeviceConfig(firstEnabledGyro())->alignment` (msp.c:1949).
            // `firstEnabledGyro` (gyro_init.c:857) nimmt das niedrigste gesetzte Bit
            // des Laufzeit-Bitmasks `gyro.gyroEnabledBitmask`, der nach dem Start
            // dem Konfigurationswert entspricht (gyro_init.c:769). `get_at`
            // begrenzt auf das letzte Element; bei `GYRO_COUNT` 1 ist das wie in C
            // immer Element 0.
            let bitmask = cfg.get::<GyroConfig>().gyro_enabled_bitmask;
            let alignment = cfg
                .get_at::<GyroDeviceConfig>(bitmask.trailing_zeros() as usize)
                .alignment;
            w.u8(alignment);
            w.u8(alignment); // Starting with 4.0 gyro and acc alignment are the same
            let mag = cfg.get::<CompassConfig>();
            w.u8(mag.mag_alignment);
            // API 1.41 - Add multi-gyro indicator, selected gyro, and support for
            // separate gyro 1 & 2 alignment
            w.u8(live.gyro_detected); // C: `getGyroDetectedFlags()`
            w.u8(bitmask); // deprecates gyro_to_use
            w.u16(mag.mag_customAlignment_roll as u16);
            w.u16(mag.mag_customAlignment_pitch as u16);
            w.u16(mag.mag_customAlignment_yaw as u16);
        }
        MSP_COMPASS_CONFIG => {
            w.u16(cfg.get::<ImuConfig>().mag_declination as u16);
        }
        MSP_ACC_TRIM => {
            let c = cfg.get::<AccelerometerConfig>();
            w.u16(c.accelerometerTrims_values_pitch as u16);
            w.u16(c.accelerometerTrims_values_roll as u16);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand` (msp.c:3117-3135, 3319-3321, 3456-3516, 3780-3819, 4257-4278)
pub fn set(cmd: u16, r: &mut Reader, live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_BOARD_ALIGNMENT_CONFIG => {
            let c = cfg.get_mut::<BoardAlignment>();
            c.rollDegrees = i16_in(r, BOARD_ALIGNMENT_MIN, BOARD_ALIGNMENT_MAX) as i32;
            c.pitchDegrees = i16_in(r, BOARD_ALIGNMENT_MIN, BOARD_ALIGNMENT_MAX) as i32;
            c.yawDegrees = i16_in(r, BOARD_ALIGNMENT_MIN, BOARD_ALIGNMENT_MAX) as i32;
        }
        MSP_SET_MIXER_CONFIG => {
            // C prüft den Mischer, bevor es etwas schreibt; bei ungültigem Wert
            // bleibt alles unverändert (msp.c:4263-4278)
            let mixer_mode = r.u8();
            if !(MIXER_TRI..=MIXER_OCTOX8P).contains(&mixer_mode) {
                return Some(MspResult::Error);
            }
            let c = cfg.get_mut::<MixerConfig>();
            c.mixerMode = mixer_mode;
            if r.remaining() >= 1 {
                // C-Feld ist `bool` (flight/mixer.h:96): die Zuweisung normalisiert auf 0/1
                c.yaw_motors_reversed = (r.u8() != 0) as u8;
            }
        }
        MSP_SET_PID_CONTROLLER => {
            // Der Regler ist fest `PID_CONTROLLER_BETAFLIGHT`, nichts zu setzen
        }
        MSP_SET_ARMING_CONFIG => {
            cfg.get_mut::<ArmingConfig>().auto_disarm_delay = u8_in(r, 0, AUTO_DISARM_DELAY_MAX);
            r.u8(); // reserved. disarm_kill_switch was removed in #5073
            if r.remaining() >= 1 {
                cfg.get_mut::<ImuConfig>().small_angle = u8_in(r, 0, IMU_SMALL_ANGLE_MAX);
            }
            if r.remaining() >= 1 {
                cfg.get_mut::<ArmingConfig>().gyro_cal_on_first_arm = (r.u8() != 0) as u8;
            }
        }
        MSP_SET_ADVANCED_CONFIG => {
            r.u8(); // was gyro_sync_denom - removed in API 1.43
            cfg.get_mut::<PidConfig>().pid_process_denom = u8_in(r, 1, MAX_PID_PROCESS_DENOM);
            cfg.get_mut::<MotorConfig>().dev_useContinuousUpdate = r.u8();
            cfg.get_mut::<MotorConfig>().dev_motorProtocol = lookup(r, 25); // motor_pwm_protocol
            cfg.get_mut::<MotorConfig>().dev_motorPwmRate =
                u16_in(r, MOTOR_PWM_RATE_MIN, MOTOR_PWM_RATE_MAX);
            if r.remaining() >= 2 {
                cfg.get_mut::<MotorConfig>().motorIdle = u16_in(r, 0, MOTOR_IDLE_MAX);
            }
            if r.remaining() >= 1 {
                r.u8(); // DEPRECATED: gyro_use_32khz
            }
            if r.remaining() >= 1 {
                cfg.get_mut::<MotorConfig>().dev_motorInversion = r.u8();
            }
            if r.remaining() >= 8 {
                r.u8(); // deprecated gyro_to_use
                let gyro = cfg.get_mut::<GyroConfig>();
                gyro.gyro_high_fsr = r.u8();
                gyro.gyroMovementCalibrationThreshold = u8_in(r, 0, GYRO_CALIB_NOISE_LIMIT_MAX);
                gyro.gyroCalibrationDuration =
                    u16_in(r, GYRO_CALIB_DURATION_MIN, GYRO_CALIB_DURATION_MAX);
                gyro.gyro_offset_yaw = i16_in(r, -GYRO_OFFSET_YAW_MAX, GYRO_OFFSET_YAW_MAX);
                // `USE_GYRO_OVERFLOW_CHECK` ist gesetzt (common_pre.h:388)
                gyro.checkOverflow = lookup(r, 38); // gyro_overflow_detect
            }
            if r.remaining() >= 1 {
                // Added in MSP API 1.42
                cfg.get_mut::<SystemConfig>().debug_mode = lookup(r, 24); // debug_mode
            }
            // C: `validateAndFixGyroConfig()` (msp.c:3514); die übrigen Teile von
            // C's Berichtigung ruft dieser Befehl nicht auf
            bf_config::validate_gyro::validate_gyro(cfg, live.gyro_rate_hz);
        }
        MSP_SET_SENSOR_CONFIG => {
            cfg.get_mut::<AccelerometerConfig>().acc_hardware = lookup(r, 21); // acc_hardware
            cfg.get_mut::<BarometerConfig>().baro_hardware = lookup(r, 22); // baro_hardware
            cfg.get_mut::<CompassConfig>().mag_hardware = lookup(r, 23); // mag_hardware
            if r.remaining() >= 1 {
                // rangefinder_hardware
                cfg.get_mut::<RangefinderConfig>().rangefinder_hardware = lookup(r, 35);
            }
            if r.remaining() >= 1 {
                // opticalflow_hardware
                cfg.get_mut::<OpticalflowConfig>().opticalflow_hardware = lookup(r, 36);
            }
            if r.remaining() >= 1 {
                r.u8(); // Pitot: `USE_PITOT` ist im Original nicht eingebaut
            }
        }
        MSP_SET_SENSOR_ALIGNMENT => {
            r.u8(); // Gyro-Ausrichtung, wird nicht übernommen
            r.u8(); // discard deprecated acc_align
            cfg.get_mut::<CompassConfig>().mag_alignment = lookup(r, 2); // align_mag
            cfg.get_mut::<GyroConfig>().gyro_enabled_bitmask = r.u8();
            if r.remaining() >= 6 {
                let mag = cfg.get_mut::<CompassConfig>();
                mag.mag_customAlignment_roll =
                    i16_in(r, -SENSOR_CUSTOM_ALIGN_MAX, SENSOR_CUSTOM_ALIGN_MAX);
                mag.mag_customAlignment_pitch =
                    i16_in(r, -SENSOR_CUSTOM_ALIGN_MAX, SENSOR_CUSTOM_ALIGN_MAX);
                mag.mag_customAlignment_yaw =
                    i16_in(r, -SENSOR_CUSTOM_ALIGN_MAX, SENSOR_CUSTOM_ALIGN_MAX);
            }
        }
        MSP_SET_COMPASS_CONFIG => {
            cfg.get_mut::<ImuConfig>().mag_declination =
                i16_in(r, -IMU_MAG_DECLINATION_MAX, IMU_MAG_DECLINATION_MAX);
        }
        MSP_SET_ACC_TRIM => {
            let c = cfg.get_mut::<AccelerometerConfig>();
            c.accelerometerTrims_values_pitch = i16_in(r, -ACC_TRIM_MAX, ACC_TRIM_MAX);
            c.accelerometerTrims_values_roll = i16_in(r, -ACC_TRIM_MAX, ACC_TRIM_MAX);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}
