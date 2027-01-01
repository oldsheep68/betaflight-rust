// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/dshot.c

use bf_config::gen_pg::{Flight3DConfig, MotorConfig};

/// C: src/main/drivers/dshot.h:34
const DSHOT_MIN_THROTTLE: i32 = 48;
/// C: src/main/drivers/dshot.h:35
const DSHOT_MAX_THROTTLE: i32 = 2047;
/// C: src/main/drivers/dshot.h:36
const DSHOT_3D_FORWARD_MIN_THROTTLE: i32 = 1048;
/// C: src/main/drivers/dshot.h:37
const DSHOT_RANGE: i32 = DSHOT_MAX_THROTTLE - DSHOT_MIN_THROTTLE;
/// C: src/main/drivers/dshot_command.h:35
const DSHOT_CMD_MOTOR_STOP: i32 = 0;
/// C: src/main/rx/rx.h:33
const PWM_RANGE_MIN: u16 = 1000;
/// C: src/main/rx/rx.h:34
const PWM_RANGE_MAX: u16 = 2000;
/// C: src/main/rx/rx.h:36
const PWM_RANGE_MIDDLE: u16 = 1500;

/// C: src/main/drivers/motor_types.h:39
const MOTOR_PROTOCOL_PWM: u8 = 0;
/// C: src/main/drivers/motor_types.h:40
const MOTOR_PROTOCOL_ONESHOT125: u8 = 1;
/// C: src/main/drivers/motor_types.h:41
const MOTOR_PROTOCOL_ONESHOT42: u8 = 2;
/// C: src/main/drivers/motor_types.h:42
const MOTOR_PROTOCOL_MULTISHOT: u8 = 3;
/// C: src/main/drivers/motor_types.h:43
const MOTOR_PROTOCOL_BRUSHED: u8 = 4;
/// C: src/main/drivers/motor_types.h:44
const MOTOR_PROTOCOL_DSHOT150: u8 = 5;
/// C: src/main/drivers/motor_types.h:45
const MOTOR_PROTOCOL_DSHOT300: u8 = 6;
/// C: src/main/drivers/motor_types.h:46
const MOTOR_PROTOCOL_DSHOT600: u8 = 7;
/// C: src/main/drivers/motor_types.h:48
const MOTOR_PROTOCOL_PROSHOT1000: u8 = 8;

/// C: src/main/drivers/motor.c:237, `motorInitEndpoints`
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotorEndpoints {
    pub low: f32,
    pub high: f32,
    pub disarm: f32,
    pub deadband3d_high: f32,
    pub deadband3d_low: f32,
}

/// C: src/main/drivers/motor.c:156, `checkMotorProtocolEnabled`
pub fn is_dshot(protocol: u8) -> bool {
    matches!(
        protocol,
        MOTOR_PROTOCOL_DSHOT150
            | MOTOR_PROTOCOL_DSHOT300
            | MOTOR_PROTOCOL_DSHOT600
            | MOTOR_PROTOCOL_PROSHOT1000
    )
}

/// C: src/main/common/maths.h:83, `DEFINE_SCALE_FN`
fn scale_fn(input: f32, in_start: i32, in_end: i32, out_start: i32, out_end: i32) -> f32 {
    let factor = (out_end - out_start) as f32 / (in_end - in_start) as f32;
    let offset = out_start as f32 - (factor * in_start as f32);
    input * factor + offset
}

/// C: src/main/drivers/dshot.c:75
fn scale_range_dshot_from_external(input: f32) -> f32 {
    scale_fn(
        input,
        i32::from(PWM_RANGE_MIN) + 1,
        i32::from(PWM_RANGE_MAX),
        DSHOT_MIN_THROTTLE,
        DSHOT_MAX_THROTTLE,
    )
}

/// C: src/main/drivers/dshot.c:76
fn scale_range_dshot_from_external_3d_neg(input: f32) -> f32 {
    scale_fn(
        input,
        i32::from(PWM_RANGE_MIN),
        i32::from(PWM_RANGE_MIDDLE) - 1,
        DSHOT_3D_FORWARD_MIN_THROTTLE - 1,
        DSHOT_MIN_THROTTLE,
    )
}

/// C: src/main/drivers/dshot.c:77
fn scale_range_dshot_from_external_3d_pos(input: f32) -> f32 {
    scale_fn(
        input,
        i32::from(PWM_RANGE_MIDDLE) + 1,
        i32::from(PWM_RANGE_MAX),
        DSHOT_3D_FORWARD_MIN_THROTTLE,
        DSHOT_MAX_THROTTLE,
    )
}

/// C: src/main/drivers/dshot.c:79
fn scale_range_dshot_to_external(input: f32) -> f32 {
    scale_fn(
        input,
        DSHOT_MIN_THROTTLE,
        DSHOT_MAX_THROTTLE,
        i32::from(PWM_RANGE_MIN) + 1,
        i32::from(PWM_RANGE_MAX),
    )
}

/// C: src/main/drivers/dshot.c:80
fn scale_range_dshot_to_external_3d_neg(input: f32) -> f32 {
    scale_fn(
        input,
        DSHOT_MIN_THROTTLE,
        DSHOT_3D_FORWARD_MIN_THROTTLE - 1,
        i32::from(PWM_RANGE_MIDDLE) - 1,
        i32::from(PWM_RANGE_MIN),
    )
}

/// C: src/main/drivers/dshot.c:81
fn scale_range_dshot_to_external_3d_pos(input: f32) -> f32 {
    scale_fn(
        input,
        DSHOT_3D_FORWARD_MIN_THROTTLE,
        DSHOT_MAX_THROTTLE,
        i32::from(PWM_RANGE_MIDDLE) + 1,
        i32::from(PWM_RANGE_MAX),
    )
}

/// `limit` 0..1 aus `motor_output_limit`
///
/// C: src/main/drivers/motor.c:237, `motorInitEndpoints`
pub fn endpoints(m: &MotorConfig, f3d: Option<&Flight3DConfig>, limit: f32) -> MotorEndpoints {
    if is_dshot(m.dev_motorProtocol) {
        // C: src/main/drivers/dshot.c:59, `dshotInitEndpoints`
        let output_limit_offset = DSHOT_RANGE as f32 * (1.0 - limit);
        // `CONVERT_PARAMETER_TO_PERCENT(x)` ist `0.01 * x`; der Aufruf teilt vorher schon durch 100.
        let motor_idle_percent = 0.01 * (f32::from(m.motorIdle) * 0.01);
        let disarm = DSHOT_CMD_MOTOR_STOP as f32;
        if f3d.is_some() {
            MotorEndpoints {
                low: DSHOT_MIN_THROTTLE as f32
                    + motor_idle_percent
                        * (DSHOT_3D_FORWARD_MIN_THROTTLE - 1 - DSHOT_MIN_THROTTLE) as f32,
                high: DSHOT_MAX_THROTTLE as f32 - output_limit_offset / 2.0,
                disarm,
                deadband3d_high: DSHOT_3D_FORWARD_MIN_THROTTLE as f32
                    + motor_idle_percent
                        * (DSHOT_MAX_THROTTLE - DSHOT_3D_FORWARD_MIN_THROTTLE) as f32,
                deadband3d_low: (DSHOT_3D_FORWARD_MIN_THROTTLE - 1) as f32
                    - output_limit_offset / 2.0,
            }
        } else {
            MotorEndpoints {
                low: DSHOT_MIN_THROTTLE as f32 + motor_idle_percent * DSHOT_RANGE as f32,
                high: DSHOT_MAX_THROTTLE as f32 - output_limit_offset,
                disarm,
                deadband3d_high: 0.0,
                deadband3d_low: 0.0,
            }
        }
    } else if matches!(
        m.dev_motorProtocol,
        MOTOR_PROTOCOL_PWM
            | MOTOR_PROTOCOL_ONESHOT125
            | MOTOR_PROTOCOL_ONESHOT42
            | MOTOR_PROTOCOL_MULTISHOT
            | MOTOR_PROTOCOL_BRUSHED
    ) {
        // C: src/main/drivers/pwm_output.c:34, `analogInitEndpoints`
        if let Some(f3d) = f3d {
            let output_limit_offset =
                (f32::from(f3d.limit3d_high) - f32::from(f3d.limit3d_low)) * (1.0 - limit) / 2.0;
            MotorEndpoints {
                low: f32::from(f3d.limit3d_low) + output_limit_offset,
                high: f32::from(f3d.limit3d_high) - output_limit_offset,
                disarm: f32::from(f3d.neutral3d),
                deadband3d_high: f32::from(f3d.deadband3d_high),
                deadband3d_low: f32::from(f3d.deadband3d_low),
            }
        } else {
            let min_throttle = f32::from(m.mincommand) + f32::from(m.motorIdle) * 0.1;
            MotorEndpoints {
                low: min_throttle,
                high: f32::from(m.maxthrottle)
                    - ((f32::from(m.maxthrottle) - min_throttle) * (1.0 - limit)),
                disarm: f32::from(m.mincommand),
                deadband3d_high: 0.0,
                deadband3d_low: 0.0,
            }
        }
    } else {
        // Unbekannte und abgeschaltete Protokolle lassen C die Werte unverändert; hier 0.
        MotorEndpoints {
            low: 0.0,
            high: 0.0,
            disarm: 0.0,
            deadband3d_high: 0.0,
            deadband3d_low: 0.0,
        }
    }
}

/// C: src/main/drivers/dshot.c:83, `dshotConvertFromExternal`
pub fn dshot_from_external(us: u16, f3d: bool) -> f32 {
    let external_value = us.clamp(PWM_RANGE_MIN, PWM_RANGE_MAX);
    if f3d {
        if external_value == PWM_RANGE_MIDDLE {
            DSHOT_CMD_MOTOR_STOP as f32
        } else if external_value < PWM_RANGE_MIDDLE {
            scale_range_dshot_from_external_3d_neg(f32::from(external_value))
        } else {
            scale_range_dshot_from_external_3d_pos(f32::from(external_value))
        }
    } else if external_value == PWM_RANGE_MIN {
        DSHOT_CMD_MOTOR_STOP as f32
    } else {
        scale_range_dshot_from_external(f32::from(external_value))
    }
}

/// C: src/main/drivers/dshot.c:104, `dshotConvertToExternal`
pub fn dshot_to_external(value: f32, f3d: bool) -> u16 {
    let external_value = if f3d {
        if value == 0.0 || value < DSHOT_MIN_THROTTLE as f32 {
            f32::from(PWM_RANGE_MIDDLE)
        } else if value <= (DSHOT_3D_FORWARD_MIN_THROTTLE - 1) as f32 {
            scale_range_dshot_to_external_3d_neg(value)
        } else {
            scale_range_dshot_to_external_3d_pos(value)
        }
    } else if value < DSHOT_MIN_THROTTLE as f32 {
        f32::from(PWM_RANGE_MIN)
    } else {
        scale_range_dshot_to_external(value)
    };
    libm::rintf(external_value) as i32 as u16
}

/// geschätzte Höchstdrehzahl
///
/// C: src/main/drivers/motor.c:368, `motorEstimateMaxRpm`
pub fn estimate_max_rpm(kv: u16, battery_voltage: u16) -> f32 {
    let unloaded_max_rpm = 0.01 * f32::from(battery_voltage) * f32::from(kv);
    let load_derating = -5.44e-6 * unloaded_max_rpm + 0.944;
    unloaded_max_rpm * load_derating
}
