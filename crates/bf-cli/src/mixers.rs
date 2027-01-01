// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cli/cli.c
//! Befehle `mmix`, `servo` und `smix` samt ihren Abschnitten in `dump`
//! und `diff`.

use crate::print::{print, print_linefeed, Out};
use crate::section::{
    atoi, count_error, errorf_line, next_arg, parse_error, printf, printf_line, range_error, Dump,
};
use bf_common::typeconv::{fast_a2f, ftoa, FTOA_BUFFER_LENGTH};
use bf_config::gen_pg::{CustomMotorMixer, CustomServoMixers, ServoParams};
use bf_config::gen_tables::{MIXERS, MIXER_NAMES};
use bf_config::pg::Config;

/// C: `strncasecmp(cmdline, pattern, len)` mit fester Laenge: nur die ersten
/// `len` Zeichen zaehlen; ein kuuerzeres Wort passt nie.
fn starts_with_ci(text: &str, pattern: &str) -> bool {
    text.len() >= pattern.len()
        && text.as_bytes()[..pattern.len()].eq_ignore_ascii_case(pattern.as_bytes())
}

/// C: `strncasecmp(ptr, mixerNames[i], len)`: `len` ist die Laenge von `ptr`.
fn prefix_len_match(text: &str, pattern: &str, len: usize) -> bool {
    len <= pattern.len()
        && text.len() >= len
        && text.as_bytes()[..len].eq_ignore_ascii_case(&pattern.as_bytes()[..len])
}

/// C: `ftoa` in einen `FTOA_BUFFER_LENGTH`-Puffer.
fn ftoa_str(x: f32, buf: &mut [u8; FTOA_BUFFER_LENGTH]) -> &str {
    let len = ftoa(x, buf);
    core::str::from_utf8(&buf[..len]).unwrap_or("")
}

/// `H` der Abschnitte: fehlende Ueberschrift (`NULL` im C-Original).
pub type H = Option<&'static str>;

/// C: `MAX_SUPPORTED_MOTORS` (`target/common_defaults_post.h`).
const MAX_SUPPORTED_MOTORS: usize = 8;
/// C: `MAX_SUPPORTED_SERVOS` (`target/common_defaults_post.h`).
const MAX_SUPPORTED_SERVOS: usize = 8;
/// C: `MAX_SUPPORTED_RC_CHANNEL_COUNT` (`rx/rx.h`).
const MAX_SUPPORTED_RC_CHANNEL_COUNT: i32 = 18;
/// C: `INPUT_SOURCE_COUNT` (`flight/servos.h`).
const INPUT_SOURCE_COUNT: usize = 14;
/// C: `MAX_SERVO_RULES` (`flight/servos.h`).
const MAX_SERVO_RULES: usize = 16;
/// C: `SERVO_RATE_MAX` (`flight/servos.h`).
const SERVO_RATE_MAX: i32 = 100;
/// C: `MAX_SERVO_SPEED` (`flight/servos.h`).
const MAX_SERVO_SPEED: i32 = 255;
/// C: `SERVO_MIX_RANGE_MAX` (`flight/servos.h`).
const SERVO_MIX_RANGE_MAX: i32 = 100;
/// C: `MAX_SERVO_BOXES` (`flight/servos.h`).
const MAX_SERVO_BOXES: i32 = 3;
/// C: `PWM_SERVO_MIN` / `PWM_SERVO_MAX` (`drivers/servo_impl.h`).
const PWM_SERVO_MIN: i16 = 500;
const PWM_SERVO_MAX: i16 = 2500;
/// C: `MOTOR_MIX_WEIGHT_MAX` (`cli.c`).
const MOTOR_MIX_WEIGHT_MAX: f32 = 10.0;

/// C: `printMotorMix`
#[inline(never)]
pub fn print_mmix(d: &mut Dump, cfg: &Config, h: H) {
    let mut h = h;
    for i in 0..MAX_SUPPORTED_MOTORS {
        let cur = cfg.get_at::<CustomMotorMixer>(i);
        if cur.throttle == 0.0 {
            break;
        }
        let default = d.default_of::<CustomMotorMixer>(cfg, i);
        let equals = default
            .as_ref()
            .map(|def| {
                cur.throttle == def.throttle
                    && cur.roll == def.roll
                    && cur.pitch == def.pitch
                    && cur.yaw == def.yaw
            })
            .unwrap_or(false);
        if let Some(def) = default {
            h = d.heading(h, !equals);
            let mut b0 = [0u8; FTOA_BUFFER_LENGTH];
            let mut b1 = [0u8; FTOA_BUFFER_LENGTH];
            let mut b2 = [0u8; FTOA_BUFFER_LENGTH];
            let mut b3 = [0u8; FTOA_BUFFER_LENGTH];
            d.default_line(
                equals,
                format_args!(
                    "mmix {} {} {} {} {}",
                    i,
                    ftoa_str(def.throttle, &mut b0),
                    ftoa_str(def.roll, &mut b1),
                    ftoa_str(def.pitch, &mut b2),
                    ftoa_str(def.yaw, &mut b3),
                ),
            );
        }
        let mut b0 = [0u8; FTOA_BUFFER_LENGTH];
        let mut b1 = [0u8; FTOA_BUFFER_LENGTH];
        let mut b2 = [0u8; FTOA_BUFFER_LENGTH];
        let mut b3 = [0u8; FTOA_BUFFER_LENGTH];
        d.line(
            equals,
            format_args!(
                "mmix {} {} {} {} {}",
                i,
                ftoa_str(cur.throttle, &mut b0),
                ftoa_str(cur.roll, &mut b1),
                ftoa_str(cur.pitch, &mut b2),
                ftoa_str(cur.yaw, &mut b3),
            ),
        );
    }
}

/// C: `mixerLoadMix` (`flight/mixer_init.c`). `index` ist die 0-basierte
/// Position in `mixerNames`; der C-Code inkrementiert sie auf die
/// 1-basierte Position in `mixers`.
fn mixer_load_mix(cfg: &mut Config, index: usize) {
    for i in 0..MAX_SUPPORTED_MOTORS {
        cfg.get_at_mut::<CustomMotorMixer>(i).throttle = 0.0;
    }
    if let Some(mixer) = MIXERS.get(index + 1) {
        for (i, motor) in mixer.motors.iter().enumerate() {
            let mix = cfg.get_at_mut::<CustomMotorMixer>(i);
            mix.throttle = motor.throttle;
            mix.roll = motor.roll;
            mix.pitch = motor.pitch;
            mix.yaw = motor.yaw;
        }
    }
}

/// C: `cliMotorMix`
#[inline(never)]
pub fn cmd_mmix(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        print_mmix(&mut Dump::command(out), cfg, None);
    } else if starts_with_ci(args, "reset") {
        // erase custom mixer
        for i in 0..MAX_SUPPORTED_MOTORS {
            cfg.get_at_mut::<CustomMotorMixer>(i).throttle = 0.0;
        }
    } else if starts_with_ci(args, "load") {
        if let Some(ptr) = next_arg(args) {
            let len = ptr.len();
            let mut found = None;
            for (i, mixer_name) in MIXER_NAMES.iter().enumerate() {
                if prefix_len_match(ptr, mixer_name, len) {
                    found = Some(i);
                    break;
                }
            }
            match found {
                Some(i) => {
                    mixer_load_mix(cfg, i);
                    printf_line(out, format_args!("Loaded {}", MIXER_NAMES[i]));
                    cmd_mmix(cfg, out, name, "");
                }
                None => {
                    errorf_line(out, name, format_args!("INVALID NAME: {}", args));
                }
            }
        }
    } else {
        let index = atoi(args);
        if index < 0 || index as usize >= MAX_SUPPORTED_MOTORS {
            range_error(out, name, "INDEX", 0, MAX_SUPPORTED_MOTORS as i32 - 1);
        } else {
            let mut weights = [0.0f32; 4];
            let mut check = 0usize;
            let mut ptr = args;
            for weight in &mut weights {
                match next_arg(ptr) {
                    Some(next) => {
                        ptr = next;
                        *weight = fast_a2f(ptr.as_bytes());
                        check += 1;
                    }
                    None => break,
                }
            }
            if check != 4 {
                count_error(out, name);
            } else if !weights
                .iter()
                .all(|w| w.is_finite() && w.abs() <= MOTOR_MIX_WEIGHT_MAX)
            {
                range_error(
                    out,
                    name,
                    "WEIGHT",
                    -(MOTOR_MIX_WEIGHT_MAX as i32),
                    MOTOR_MIX_WEIGHT_MAX as i32,
                );
            } else {
                let mix = cfg.get_at_mut::<CustomMotorMixer>(index as usize);
                mix.throttle = weights[0];
                mix.roll = weights[1];
                mix.pitch = weights[2];
                mix.yaw = weights[3];
                print_mmix(&mut Dump::command(out), cfg, None);
            }
        }
    }
}

/// C: `printServo`
#[inline(never)]
pub fn print_servo(d: &mut Dump, cfg: &Config, h: H) {
    let mut h = d.heading(h, false);
    for i in 0..MAX_SUPPORTED_SERVOS {
        let cur = cfg.get_at::<ServoParams>(i);
        let default = d.default_of::<ServoParams>(cfg, i);
        let equals = default
            .as_ref()
            .map(|def| {
                cur.reversedSources == def.reversedSources
                    && cur.min == def.min
                    && cur.max == def.max
                    && cur.middle == def.middle
                    && cur.rate == def.rate
                    && cur.forwardFromChannel == def.forwardFromChannel
            })
            .unwrap_or(false);
        if let Some(def) = default {
            h = d.heading(h, !equals);
            d.default_line(
                equals,
                format_args!(
                    "servo {} {} {} {} {} {}",
                    i, def.min, def.max, def.middle, def.rate, def.forwardFromChannel,
                ),
            );
        }
        d.line(
            equals,
            format_args!(
                "servo {} {} {} {} {} {}",
                i, cur.min, cur.max, cur.middle, cur.rate, cur.forwardFromChannel,
            ),
        );
    }
    // print servo directions
    for i in 0..MAX_SUPPORTED_SERVOS {
        let cur = cfg.get_at::<ServoParams>(i);
        let default = d.default_of::<ServoParams>(cfg, i);
        if let Some(def) = default {
            for channel in 0..INPUT_SOURCE_COUNT {
                let equal_bit = ((cur.reversedSources ^ def.reversedSources) & (1 << channel)) == 0;
                if (def.reversedSources & (1 << channel)) != 0 {
                    d.default_line(equal_bit, format_args!("smix reverse {} {} r", i, channel));
                }
                if (cur.reversedSources & (1 << channel)) != 0 {
                    d.line(equal_bit, format_args!("smix reverse {} {} r", i, channel));
                }
            }
        } else {
            for channel in 0..INPUT_SOURCE_COUNT {
                if (cur.reversedSources & (1 << channel)) != 0 {
                    d.line(true, format_args!("smix reverse {} {} r", i, channel));
                }
            }
        }
    }
}

/// C: `cliServo`
#[inline(never)]
pub fn cmd_servo(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        print_servo(&mut Dump::command(out), cfg, None);
        return;
    }
    // Command line is integers (possibly negative) separated by spaces,
    // no other characters allowed.
    let mut arguments = [0i16; 6];
    let mut valid_argument_count = 0usize;
    let mut pos = 0usize;
    while pos < args.len() {
        let byte = args.as_bytes()[pos];
        if byte == b'-' || byte.is_ascii_digit() {
            if valid_argument_count >= 6 {
                count_error(out, name);
                return;
            }
            arguments[valid_argument_count] = atoi(&args[pos..]) as i16;
            valid_argument_count += 1;
            pos += 1;
            while pos < args.len() && args.as_bytes()[pos].is_ascii_digit() {
                pos += 1;
            }
        } else if byte == b' ' {
            pos += 1;
        } else {
            parse_error(out, name);
            return;
        }
    }
    let index = arguments[0];
    if valid_argument_count != 6 || index < 0 || index as usize >= MAX_SUPPORTED_SERVOS {
        count_error(out, name);
        return;
    }
    if arguments[1] < PWM_SERVO_MIN
        || arguments[1] > PWM_SERVO_MAX
        || arguments[2] < PWM_SERVO_MIN
        || arguments[2] > PWM_SERVO_MAX
        || arguments[3] < arguments[1]
        || arguments[3] > arguments[2]
        || arguments[1] > arguments[2]
        || arguments[4] < -(SERVO_RATE_MAX as i16)
        || arguments[4] > SERVO_RATE_MAX as i16
        || arguments[5] >= MAX_SUPPORTED_RC_CHANNEL_COUNT as i16
    {
        range_error(out, name, "", 0, 0);
        return;
    }
    let servo = cfg.get_at_mut::<ServoParams>(index as usize);
    servo.min = arguments[1];
    servo.max = arguments[2];
    servo.middle = arguments[3];
    servo.rate = arguments[4] as i8;
    servo.forwardFromChannel = arguments[5] as i8;
    printf_line(
        out,
        format_args!(
            "servo {} {} {} {} {} {}",
            index, servo.min, servo.max, servo.middle, servo.rate, servo.forwardFromChannel,
        ),
    );
}

/// C: `servoMixer_t` (`flight/servos.h`).
struct ServoRule {
    target_channel: u8,
    input_source: u8,
    rate: i8,
    speed: u8,
    min: i8,
    max: i8,
    r#box: u8,
}

/// C: `servoMixers` (`flight/servos.c`), `USE_UNCOMMON_MIXERS` gesetzt.
/// Reihenfolge wie `mixerNames`, mit Eintrag 0 an der Spitze.
const SERVO_MIXERS: [&[ServoRule]; 28] = [
    &[],
    // MULTITYPE_TRI
    &[ServoRule {
        target_channel: 5,
        input_source: 2,
        rate: 100,
        speed: 0,
        min: 0,
        max: 100,
        r#box: 0,
    }],
    &[], // MULTITYPE_QUADP
    &[], // MULTITYPE_QUADX
    // MULTITYPE_BI
    &[
        ServoRule {
            target_channel: 4,
            input_source: 2,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 4,
            input_source: 1,
            rate: -100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 5,
            input_source: 2,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 5,
            input_source: 1,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
    ],
    // MULTITYPE_GIMBAL
    &[
        ServoRule {
            target_channel: 0,
            input_source: 12,
            rate: 125,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 1,
            input_source: 13,
            rate: 125,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
    ],
    &[], // MULTITYPE_Y6
    &[], // MULTITYPE_HEX6
    // MULTITYPE_FLYING_WING
    &[
        ServoRule {
            target_channel: 3,
            input_source: 0,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 3,
            input_source: 1,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 4,
            input_source: 0,
            rate: -100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 4,
            input_source: 1,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 7,
            input_source: 3,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
    ],
    &[], // MULTITYPE_Y4
    &[], // MULTITYPE_HEX6X
    &[], // MULTITYPE_OCTOX8
    &[], // MULTITYPE_OCTOFLATP
    &[], // MULTITYPE_OCTOFLATX
    // MULTITYPE_AIRPLANE
    &[
        ServoRule {
            target_channel: 3,
            input_source: 0,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 4,
            input_source: 0,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 5,
            input_source: 2,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 6,
            input_source: 1,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 7,
            input_source: 3,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
    ],
    // MULTITYPE_HELI_120_CCPM
    &[
        ServoRule {
            target_channel: 0,
            input_source: 1,
            rate: -50,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 0,
            input_source: 0,
            rate: -87,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 0,
            input_source: 8,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 1,
            input_source: 1,
            rate: -50,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 1,
            input_source: 0,
            rate: 87,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 1,
            input_source: 8,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 2,
            input_source: 1,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 2,
            input_source: 8,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 3,
            input_source: 2,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
    ],
    &[], // MULTITYPE_HELI_90_DEG
    &[], // MULTITYPE_VTAIL4
    &[], // MULTITYPE_HEX6H
    &[], // MULTITYPE_PPM_TO_SERVO
    // MULTITYPE_DUALCOPTER
    &[
        ServoRule {
            target_channel: 4,
            input_source: 1,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 5,
            input_source: 0,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
    ],
    // MULTITYPE_SINGLECOPTER
    &[
        ServoRule {
            target_channel: 3,
            input_source: 2,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 3,
            input_source: 1,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 4,
            input_source: 2,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 4,
            input_source: 1,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 5,
            input_source: 2,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 5,
            input_source: 0,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 6,
            input_source: 2,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
        ServoRule {
            target_channel: 6,
            input_source: 0,
            rate: 100,
            speed: 0,
            min: 0,
            max: 100,
            r#box: 0,
        },
    ],
    &[], // MULTITYPE_ATAIL4
    &[], // MULTITYPE_CUSTOM
    &[], // MULTITYPE_CUSTOM_PLANE
    &[], // MULTITYPE_CUSTOM_TRI
    &[], // QUADX1234
    &[], // OCTOX8P
];

/// C: `servoMixerLoadMix` (`flight/servos.c`). `index` ist die 0-basierte
/// Position in `mixerNames`; der C-Code inkrementiert sie auf die
/// 1-basierte Position in `servoMixers`. Nur `targetChannel`,
/// `inputSource`, `rate` und `box` werden geloescht.
fn servo_mixer_load_mix(cfg: &mut Config, index: usize) {
    for i in 0..MAX_SERVO_RULES {
        let rule = cfg.get_at_mut::<CustomServoMixers>(i);
        rule.targetChannel = 0;
        rule.inputSource = 0;
        rule.rate = 0;
        rule.r#box = 0;
    }
    if let Some(rules) = SERVO_MIXERS.get(index + 1) {
        for (i, rule) in rules.iter().enumerate() {
            let mix = cfg.get_at_mut::<CustomServoMixers>(i);
            mix.targetChannel = rule.target_channel;
            mix.inputSource = rule.input_source;
            mix.rate = rule.rate;
            mix.speed = rule.speed;
            mix.min = rule.min;
            mix.max = rule.max;
            mix.r#box = rule.r#box;
        }
    }
}

/// C: `printServoMix`
#[inline(never)]
pub fn print_smix(d: &mut Dump, cfg: &Config, h: H) {
    let mut h = d.heading(h, false);
    for i in 0..MAX_SERVO_RULES {
        let cur = cfg.get_at::<CustomServoMixers>(i);
        if cur.rate == 0 {
            break;
        }
        let default = d.default_of::<CustomServoMixers>(cfg, i);
        let equals = default
            .as_ref()
            .map(|def| {
                cur.targetChannel == def.targetChannel
                    && cur.inputSource == def.inputSource
                    && cur.rate == def.rate
                    && cur.speed == def.speed
                    && cur.min == def.min
                    && cur.max == def.max
                    && cur.r#box == def.r#box
            })
            .unwrap_or(false);
        if let Some(def) = default {
            h = d.heading(h, !equals);
            d.default_line(
                equals,
                format_args!(
                    "smix {} {} {} {} {} {} {} {}",
                    i,
                    def.targetChannel,
                    def.inputSource,
                    def.rate,
                    def.speed,
                    def.min,
                    def.max,
                    def.r#box,
                ),
            );
        }
        d.line(
            equals,
            format_args!(
                "smix {} {} {} {} {} {} {} {}",
                i,
                cur.targetChannel,
                cur.inputSource,
                cur.rate,
                cur.speed,
                cur.min,
                cur.max,
                cur.r#box,
            ),
        );
    }
}

/// C: `strtok_r` mit dem Trennzeichen `' '`: Leerzeichen werden
/// uebersprungen, leere Stuecke entfallen.
fn next_token<'a>(rest: &mut &'a str) -> Option<&'a str> {
    *rest = rest.trim_start_matches(' ');
    if rest.is_empty() {
        return None;
    }
    let end = rest.find(' ').unwrap_or(rest.len());
    let token = &rest[..end];
    *rest = &rest[end..];
    Some(token)
}

/// C: `cliServoMix`
#[inline(never)]
pub fn cmd_smix(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str) {
    if args.is_empty() {
        print_smix(&mut Dump::command(out), cfg, None);
    } else if starts_with_ci(args, "reset") {
        // erase custom mixer
        for i in 0..MAX_SERVO_RULES {
            let rule = cfg.get_at_mut::<CustomServoMixers>(i);
            rule.targetChannel = 0;
            rule.inputSource = 0;
            rule.rate = 0;
            rule.speed = 0;
            rule.min = 0;
            rule.max = 0;
            rule.r#box = 0;
        }
        for i in 0..MAX_SUPPORTED_SERVOS {
            cfg.get_at_mut::<ServoParams>(i).reversedSources = 0;
        }
    } else if starts_with_ci(args, "load") {
        if let Some(ptr) = next_arg(args) {
            let len = ptr.len();
            let mut found = None;
            for (i, mixer_name) in MIXER_NAMES.iter().enumerate() {
                if prefix_len_match(ptr, mixer_name, len) {
                    found = Some(i);
                    break;
                }
            }
            match found {
                Some(i) => {
                    servo_mixer_load_mix(cfg, i);
                    printf_line(out, format_args!("Loaded {}", MIXER_NAMES[i]));
                    cmd_smix(cfg, out, name, "");
                }
                None => {
                    errorf_line(out, name, format_args!("INVALID NAME: {}", args));
                }
            }
        }
    } else if starts_with_ci(args, "reverse") {
        if args.find(' ').is_none() {
            print(out, "s");
            for input_source in 0..INPUT_SOURCE_COUNT {
                printf(out, format_args!("\ti{}", input_source));
            }
            print_linefeed(out);
            for servo_index in 0..MAX_SUPPORTED_SERVOS {
                printf(out, format_args!("{}", servo_index));
                for input_source in 0..INPUT_SOURCE_COUNT {
                    let reversed = (cfg.get_at::<ServoParams>(servo_index).reversedSources
                        & (1 << input_source))
                        != 0;
                    printf(
                        out,
                        format_args!("\t{}  ", if reversed { "r" } else { "n" }),
                    );
                }
                print_linefeed(out);
            }
            return;
        }
        // C: `strchr(cmdline, ' ')` ueberspringt das Wort `reverse` selbst.
        let mut rest = args;
        let _ = next_token(&mut rest);
        let mut values = [0i32; 2];
        let mut check = 0usize;
        while check < 2 {
            match next_token(&mut rest) {
                Some(token) => {
                    values[check] = atoi(token);
                    check += 1;
                }
                None => break,
            }
        }
        let third = next_token(&mut rest);
        if third.is_none() || check != 2 {
            count_error(out, name);
            return;
        }
        let third = third.unwrap();
        if values[0] >= 0
            && values[0] < MAX_SUPPORTED_SERVOS as i32
            && values[1] >= 0
            && values[1] < INPUT_SOURCE_COUNT as i32
            && matches!(third.as_bytes().first(), Some(b'r') | Some(b'n'))
        {
            let servo = cfg.get_at_mut::<ServoParams>(values[0] as usize);
            if third.as_bytes().first() == Some(&b'r') {
                servo.reversedSources |= 1 << values[1];
            } else {
                servo.reversedSources &= !(1 << values[1]);
            }
        } else {
            range_error(out, name, "servo", 0, MAX_SUPPORTED_SERVOS as i32);
            return;
        }
        cmd_smix(cfg, out, name, "reverse");
    } else {
        let mut values = [0i32; 8];
        let mut check = 0usize;
        let mut rest = args;
        while check < 8 {
            match next_token(&mut rest) {
                Some(token) => {
                    values[check] = atoi(token);
                    check += 1;
                }
                None => break,
            }
        }
        if next_token(&mut rest).is_some() || check != 8 {
            count_error(out, name);
            return;
        }
        let rule = values[0];
        if rule >= 0
            && rule < MAX_SERVO_RULES as i32
            && values[1] >= 0
            && values[1] < MAX_SUPPORTED_SERVOS as i32
            && values[2] >= 0
            && values[2] < INPUT_SOURCE_COUNT as i32
            && values[3] >= -SERVO_RATE_MAX
            && values[3] <= SERVO_RATE_MAX
            && values[4] >= 0
            && values[4] <= MAX_SERVO_SPEED
            && values[5] >= 0
            && values[5] <= SERVO_MIX_RANGE_MAX
            && values[6] >= 0
            && values[6] <= SERVO_MIX_RANGE_MAX
            && values[5] < values[6]
            && values[7] >= 0
            && values[7] <= MAX_SERVO_BOXES
        {
            let mix = cfg.get_at_mut::<CustomServoMixers>(rule as usize);
            mix.targetChannel = values[1] as u8;
            mix.inputSource = values[2] as u8;
            mix.rate = values[3] as i8;
            mix.speed = values[4] as u8;
            mix.min = values[5] as i8;
            mix.max = values[6] as i8;
            mix.r#box = values[7] as u8;
            cmd_smix(cfg, out, name, "");
        } else {
            range_error(out, name, "", 0, 0);
        }
    }
}
