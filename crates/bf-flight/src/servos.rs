// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/flight/servos.c
//! Servos: Mischregeln je Bauart, Kanaldurchleitung, Tiefpass und Verteilung
//! auf die Ausgänge. Die C-Globalen `servo[]`, `servoRuleCount`,
//! `currentServoMixer[]`, `useServo`, `currentOutput[]` (statisch in
//! `servoMixer`), `servoFilter[]` und `servoWritten` sind Felder von [`Servos`].

use bf_common::filter::SvfLowpass;
use bf_config::gen_pg::{
    CustomServoMixers, GimbalConfig, MixerConfig, RxConfig, ServoConfig, ServoParams,
};
use bf_config::gen_tables::MIXERS;
use bf_config::pg::Config;

use crate::shared::{
    feature, mode, rc_norm_to_us, rc_us_to_norm, BoxId, Shared, PITCH, RC_CHANNELS, ROLL, THROTTLE,
    YAW,
};

/// C: `MAX_SUPPORTED_SERVOS` (src/main/target/common_defaults_post.h:436)
pub const MAX_SERVOS: usize = 8;

/// C: `MAX_SERVO_RULES` (src/main/flight/servos.h:87)
pub const MAX_SERVO_RULES: usize = 16;

/// C: `MAX_AUX_CHANNEL_COUNT` (src/main/rx/rx.h:84)
const MAX_AUX_CHANNEL_COUNT: i32 = RC_CHANNELS as i32 - 4;

/// C: `AUX1`..`AUX4` (src/main/fc/rc_controls.h), Kanäle hinter den Knüpeln.
const AUX1: usize = 4;
const AUX2: usize = 5;
const AUX3: usize = 6;
const AUX4: usize = 7;

// Ziel-Servos (src/main/flight/servos.h:46-87)
const SERVO_GIMBAL_PITCH: usize = 0;
const SERVO_GIMBAL_ROLL: usize = 1;
const SERVO_FLAPS: usize = 2;
const SERVO_FLAPPERON_1: usize = 3;
const SERVO_FLAPPERON_2: usize = 4;
const SERVO_RUDDER: usize = 5;
const SERVO_THROTTLE: usize = 7;
const SERVO_BICOPTER_LEFT: usize = 4;
const SERVO_BICOPTER_RIGHT: usize = 5;
const SERVO_DUALCOPTER_LEFT: usize = 4;
const SERVO_DUALCOPTER_RIGHT: usize = 5;
const SERVO_SINGLECOPTER_1: usize = 3;
const SERVO_SINGLECOPTER_4: usize = 6;
const SERVO_HELI_LEFT: usize = 0;
const SERVO_HELI_RIGHT: usize = 1;
const SERVO_HELI_TOP: usize = 2;
const SERVO_HELI_RUD: usize = 3;

// Eingabequellen (src/main/flight/servos.h:29-42)
const INPUT_STABILIZED_ROLL: usize = 0;
const INPUT_STABILIZED_PITCH: usize = 1;
const INPUT_STABILIZED_YAW: usize = 2;
const INPUT_STABILIZED_THROTTLE: usize = 3;
const INPUT_RC_ROLL: usize = 4;
const INPUT_RC_PITCH: usize = 5;
const INPUT_RC_YAW: usize = 6;
const INPUT_RC_THROTTLE: usize = 7;
const INPUT_RC_AUX1: usize = 8;
const INPUT_RC_AUX2: usize = 9;
const INPUT_RC_AUX3: usize = 10;
const INPUT_RC_AUX4: usize = 11;
const INPUT_GIMBAL_PITCH: usize = 12;
const INPUT_GIMBAL_ROLL: usize = 13;
const INPUT_SOURCE_COUNT: usize = 14;

// Bauarten (src/main/flight/mixer.h:38-67)
const MIXER_TRI: u8 = 1;
const MIXER_BICOPTER: u8 = 4;
const MIXER_GIMBAL: u8 = 5;
const MIXER_FLYING_WING: u8 = 8;
const MIXER_AIRPLANE: u8 = 14;
const MIXER_HELI_120_CCPM: u8 = 15;
const MIXER_DUALCOPTER: u8 = 20;
const MIXER_SINGLECOPTER: u8 = 21;
const MIXER_CUSTOM_AIRPLANE: u8 = 24;
const MIXER_CUSTOM_TRI: u8 = 25;

/// Zahl der Einträge in C `servoMixers[]` (src/main/flight/servos.c:187);
/// `mixerMode_e` geht bis 27, darüber liest C über das Array-Ende hinaus.
const SERVO_MIXER_MODES: usize = 27;

/// C: `CHANNEL_FORWARDING_DISABLED` (src/main/flight/mixer.h:112)
const CHANNEL_FORWARDING_DISABLED: u8 = 0xFF;
/// C: `DEFAULT_SERVO_MIDDLE` (src/main/drivers/servo_impl.h:31)
const DEFAULT_SERVO_MIDDLE: i16 = 1500;
/// C: `PWM_RANGE_MIDDLE` (src/main/rx/rx.h:36)
const PWM_RANGE_MIDDLE: f32 = 1500.0;
/// C: `PID_SERVO_MIXER_SCALING` (src/main/flight/pid.h:36)
const PID_SERVO_MIXER_SCALING: f32 = 0.7;
/// C: `SERVO_MIXER_INPUT_RANGE` (src/main/flight/servos.c:451)
const SERVO_MIXER_INPUT_RANGE: f32 = 500.0;
/// C: `GIMBAL_MODE_MIXTILT` (src/main/io/gimbal.h:27)
const GIMBAL_MODE_MIXTILT: u8 = 1;
/// C: `BOXSERVO1` (src/main/fc/rc_modes.h, `boxId_e`)
const BOX_SERVO1: u8 = BoxId::Servo1 as u8;

/// Leere Regel, wie `memset(currentServoMixer, 0, …)` sie hinterlässt.
const NO_RULE: CustomServoMixers = CustomServoMixers {
    targetChannel: 0,
    inputSource: 0,
    rate: 0,
    speed: 0,
    min: 0,
    max: 0,
    r#box: 0,
};

/// Eine Tabellenregel mit `speed` 0, `min` 0, `max` 100, `box` 0 wie in C.
const fn rule(target: usize, input: usize, rate: i8) -> CustomServoMixers {
    CustomServoMixers {
        targetChannel: target as u8,
        inputSource: input as u8,
        rate,
        speed: 0,
        min: 0,
        max: 100,
        r#box: 0,
    }
}

/// C: `servoMixerTri` (src/main/flight/servos.c:127)
static RULE_TRI: [CustomServoMixers; 1] = [rule(SERVO_RUDDER, INPUT_STABILIZED_YAW, 100)];

/// C: `servoMixerBI` (src/main/flight/servos.c:133)
static RULE_BI: [CustomServoMixers; 4] = [
    rule(SERVO_BICOPTER_LEFT, INPUT_STABILIZED_YAW, 100),
    rule(SERVO_BICOPTER_LEFT, INPUT_STABILIZED_PITCH, -100),
    rule(SERVO_BICOPTER_RIGHT, INPUT_STABILIZED_YAW, 100),
    rule(SERVO_BICOPTER_RIGHT, INPUT_STABILIZED_PITCH, 100),
];

/// C: `servoMixerGimbal` (src/main/flight/servos.c:181)
static RULE_GIMBAL: [CustomServoMixers; 2] = [
    rule(SERVO_GIMBAL_PITCH, INPUT_GIMBAL_PITCH, 125),
    rule(SERVO_GIMBAL_ROLL, INPUT_GIMBAL_ROLL, 125),
];

/// C: `servoMixerFlyingWing` (src/main/flight/servos.c:137)
static RULE_FLYING_WING: [CustomServoMixers; 5] = [
    rule(SERVO_FLAPPERON_1, INPUT_STABILIZED_ROLL, 100),
    rule(SERVO_FLAPPERON_1, INPUT_STABILIZED_PITCH, 100),
    rule(SERVO_FLAPPERON_2, INPUT_STABILIZED_ROLL, -100),
    rule(SERVO_FLAPPERON_2, INPUT_STABILIZED_PITCH, 100),
    rule(SERVO_THROTTLE, INPUT_STABILIZED_THROTTLE, 100),
];

/// C: `servoMixerAirplane` (src/main/flight/servos.c:122)
static RULE_AIRPLANE: [CustomServoMixers; 5] = [
    rule(SERVO_FLAPPERON_1, INPUT_STABILIZED_ROLL, 100),
    rule(SERVO_FLAPPERON_2, INPUT_STABILIZED_ROLL, 100),
    rule(SERVO_RUDDER, INPUT_STABILIZED_YAW, 100),
    rule(6, INPUT_STABILIZED_PITCH, 100), // SERVO_ELEVATOR
    rule(SERVO_THROTTLE, INPUT_STABILIZED_THROTTLE, 100),
];

/// C: `servoMixerHeli` (src/main/flight/servos.c:161)
static RULE_HELI: [CustomServoMixers; 9] = [
    rule(SERVO_HELI_LEFT, INPUT_STABILIZED_PITCH, -50),
    rule(SERVO_HELI_LEFT, INPUT_STABILIZED_ROLL, -87),
    rule(SERVO_HELI_LEFT, INPUT_RC_AUX1, 100),
    rule(SERVO_HELI_RIGHT, INPUT_STABILIZED_PITCH, -50),
    rule(SERVO_HELI_RIGHT, INPUT_STABILIZED_ROLL, 87),
    rule(SERVO_HELI_RIGHT, INPUT_RC_AUX1, 100),
    rule(SERVO_HELI_TOP, INPUT_STABILIZED_PITCH, 100),
    rule(SERVO_HELI_TOP, INPUT_RC_AUX1, 100),
    rule(SERVO_HELI_RUD, INPUT_STABILIZED_YAW, 100),
];

/// C: `servoMixerDual` (src/main/flight/servos.c:144)
static RULE_DUAL: [CustomServoMixers; 2] = [
    rule(SERVO_DUALCOPTER_LEFT, INPUT_STABILIZED_PITCH, 100),
    rule(SERVO_DUALCOPTER_RIGHT, INPUT_STABILIZED_ROLL, 100),
];

/// C: `servoMixerSingle` (src/main/flight/servos.c:149)
static RULE_SINGLE: [CustomServoMixers; 8] = [
    rule(SERVO_SINGLECOPTER_1, INPUT_STABILIZED_YAW, 100),
    rule(SERVO_SINGLECOPTER_1, INPUT_STABILIZED_PITCH, 100),
    rule(4, INPUT_STABILIZED_YAW, 100), // SERVO_SINGLECOPTER_2
    rule(4, INPUT_STABILIZED_PITCH, 100),
    rule(5, INPUT_STABILIZED_YAW, 100), // SERVO_SINGLECOPTER_3
    rule(5, INPUT_STABILIZED_ROLL, 100),
    rule(SERVO_SINGLECOPTER_4, INPUT_STABILIZED_YAW, 100),
    rule(SERVO_SINGLECOPTER_4, INPUT_STABILIZED_ROLL, 100),
];

/// C: `servoMixers[]` (src/main/flight/servos.c:187), Index = Bauart.
/// `None` bei unbekannter Bauart: C liest dort über das Array-Ende hinaus,
/// hier gibt es keine Regeln und keinen Abbruch.
fn servo_rules(mixer_mode: u8) -> Option<&'static [CustomServoMixers]> {
    Some(match mixer_mode {
        MIXER_TRI => &RULE_TRI,
        MIXER_BICOPTER => &RULE_BI,
        MIXER_GIMBAL => &RULE_GIMBAL,
        MIXER_FLYING_WING => &RULE_FLYING_WING,
        MIXER_AIRPLANE => &RULE_AIRPLANE,
        MIXER_HELI_120_CCPM => &RULE_HELI,
        MIXER_DUALCOPTER => &RULE_DUAL,
        MIXER_SINGLECOPTER => &RULE_SINGLE,
        0..=26 => &[],
        _ => return None,
    })
}

/// C: `constrain` (src/main/common/maths.h:175). Bei `low > high` bricht C
/// nicht ab: erst `amt < low`, dann `amt > high` prüfen.
fn constrain_i32(amt: i32, low: i32, high: i32) -> i32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// Wie [`constrain_i32`] für die `int16_t`-Werte der Servogrenzen.
fn constrain_i16(amt: i16, low: i16, high: i16) -> i16 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: `constrainf` (src/main/common/maths.h:185)
fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// C: `scaleRange` (src/main/common/maths.c:124); `long` ist am PC 64 Bit,
/// die Subtraktionen laufen wie in C zuerst in `int`.
fn scale_range(x: i32, src_from: i32, src_to: i32, dst_from: i32, dst_to: i32) -> i32 {
    let a = i64::from(dst_to - dst_from) * i64::from(x - src_from);
    let b = i64::from(src_to - src_from);
    ((a / b) + i64::from(dst_from)) as i32
}

/// C: `scaleRangef` (src/main/common/maths.c:130)
fn scale_rangef(x: f32, src_from: f32, src_to: f32, dst_from: f32, dst_to: f32) -> f32 {
    let a = (dst_to - dst_from) * (x - src_from);
    let b = src_to - src_from;
    a / b + dst_from
}

/// C: `IS_RC_MODE_ACTIVE(boxId)`; die 64-Bit-Maske kennt keine IDs ab 64
/// (C liest dort je nach Build über die Maske hinaus).
fn box_active(sh: &Shared, id: u32) -> bool {
    id < 64 && sh.boxes.get(id as u8)
}

/// C: `hasIndividualServoForwarding` (src/main/flight/servos.c:277)
fn has_individual_forwarding(cfg: &Config) -> bool {
    (0..MAX_SERVOS).any(|i| {
        cfg.get_at::<ServoParams>(i).forwardFromChannel as u8 != CHANNEL_FORWARDING_DISABLED
    })
}

/// C: `servoRcInput` (src/main/flight/servos.c:453)
fn servo_rc_input(sh: &Shared, cfg: &Config, channel: usize) -> i16 {
    let midrc = rc_us_to_norm(f32::from(cfg.get::<RxConfig>().midrc));
    let rc = sh.rc_data.get(channel).copied().unwrap_or(0.0);
    (libm::rintf((rc - midrc) * SERVO_MIXER_INPUT_RANGE) as i32) as i16
}

/// Werte von ausserhalb von `Shared`.
#[derive(Clone, Copy, Debug)]
pub struct ServoInputs {
    /// C: `motorDeviceCount() ? motorConvertToExternal(motor[0]) : motor[0]`
    pub motor0_us: f32,
    /// C: `rxRuntimeState.channelCount`
    pub channel_count: u8,
}

/// Zustand der Servos; der Aufrufer besitzt ihn (C: Modul-Globale).
pub struct Servos {
    /// C: `servo[]` (src/main/flight/servos.c:115)
    servo: [i16; MAX_SERVOS],
    /// C: `currentServoMixer[]` (src/main/flight/servos.c:113)
    rules: [CustomServoMixers; MAX_SERVO_RULES],
    /// C: `servoRuleCount` (src/main/flight/servos.c:112)
    rule_count: usize,
    /// C: `useServo` (src/main/flight/servos.c:114)
    use_servo: bool,
    /// C: `currentOutput[]`, statisch in `servoMixer` (src/main/flight/servos.c:466)
    current_output: [i16; MAX_SERVO_RULES],
    /// C: `servoFilter[]` (src/main/flight/servos.c:580)
    filter: [SvfLowpass; MAX_SERVOS],
    /// C: `servoWritten` (src/main/flight/servos.c:343); wird nie zurückgesetzt,
    /// Bauart und Funktionen ändern sich erst nach einem Neustart (C-COMPAT).
    servo_written: u32,
    /// C: `currentMixerMode` über `getMixerMode()`; steht seit `servosInit` fest.
    mixer_mode: u8,
}

impl Servos {
    /// C: `servosInit` (src/main/flight/servos.c:296) und `servosFilterInit`
    /// (src/main/flight/servos.c:582). `features` ist die Feature-Maske zur
    /// Initialisierungszeit, `looptime_us` C `targetPidLooptime`.
    pub fn new(cfg: &Config, features: u32, looptime_us: u32) -> Self {
        let mixer_mode = cfg.get::<MixerConfig>().mixerMode;
        // enable servos for mixes that require them. note, this shifts motor counts.
        let mut use_servo = MIXERS.get(mixer_mode as usize).is_some_and(|m| m.use_servo);
        // if we want camstab/trig, that also enables servos, even if mixer doesn't
        if features & (feature::SERVO_TILT | feature::CHANNEL_FORWARDING) != 0 {
            use_servo = true;
        }
        // enable servos if any individual channel forwarding is configured
        if has_individual_forwarding(cfg) {
            use_servo = true;
        }
        let mut servos = Self {
            // give all servos a default command
            servo: [DEFAULT_SERVO_MIDDLE; MAX_SERVOS],
            rules: [NO_RULE; MAX_SERVO_RULES],
            rule_count: 0,
            use_servo,
            current_output: [0; MAX_SERVO_RULES],
            filter: [SvfLowpass::default(); MAX_SERVOS],
            servo_written: 0,
            mixer_mode,
        };
        // mixerIsTricopter(): `servosTricopterInit` ist in C leer.
        servos.configure_output(cfg);

        let freq = cfg.get::<ServoConfig>().servo_lowpass_freq;
        if freq != 0 {
            let dt = looptime_us as f32 * 1e-6f32;
            for filter in &mut servos.filter {
                *filter = SvfLowpass::new(f32::from(freq), dt);
            }
        }
        servos
    }

    /// C: `isMixerUsingServos` (src/main/flight/servos.c:575)
    pub fn in_use(&self) -> bool {
        self.use_servo
    }

    /// C: `loadCustomServoMixer` (src/main/flight/servos.c:240)
    pub fn load_custom(&mut self, cfg: &Config) {
        // reset settings
        self.rule_count = 0;
        self.rules = [NO_RULE; MAX_SERVO_RULES];
        // load custom mixer into currentServoMixer
        for i in 0..MAX_SERVO_RULES {
            let custom = *cfg.get_at::<CustomServoMixers>(i);
            // check if done
            if custom.rate == 0 {
                break;
            }
            self.rules[i] = custom;
            self.rule_count += 1;
        }
    }

    /// C: `servoConfigureOutput` (src/main/flight/servos.c:257)
    fn configure_output(&mut self, cfg: &Config) {
        if self.use_servo {
            if let Some(rules) = servo_rules(self.mixer_mode) {
                self.rule_count = rules.len();
                for (dst, src) in self.rules.iter_mut().zip(rules.iter()) {
                    *dst = *src;
                }
            }
        }
        if self.mixer_mode == MIXER_CUSTOM_AIRPLANE || self.mixer_mode == MIXER_CUSTOM_TRI {
            self.load_custom(cfg);
        }
    }

    /// C: `servo[]` (src/main/flight/servos.c:115)
    pub fn values(&self) -> &[i16; MAX_SERVOS] {
        &self.servo
    }

    /// Ein Durchgang; `out(ausgang, µs)` steht für `servoWrite`.
    /// C: `writeServos` (src/main/flight/servos.c:356)
    pub fn write(
        &mut self,
        sh: &Shared,
        cfg: &Config,
        inp: &ServoInputs,
        out: &mut impl FnMut(u8, f32),
    ) {
        self.servo_table(sh, cfg, inp);
        self.filter_servos(cfg);

        let mut servo_index: u8 = 0;
        match self.mixer_mode {
            MIXER_TRI | MIXER_CUSTOM_TRI => {
                // We move servo if unarmed flag set or armed
                // C: `servosTricopterIsEnabledServoUnarmed` = `tri_unarmed_servo`
                if cfg.get::<ServoConfig>().tri_unarmed_servo == 0 && !sh.armed() {
                    self.servo[SERVO_RUDDER] = 0; // kill servo signal completely.
                }
                self.write_tracked(&mut servo_index, SERVO_RUDDER, out);
            }
            MIXER_FLYING_WING => {
                self.write_tracked(&mut servo_index, SERVO_FLAPPERON_1, out);
                self.write_tracked(&mut servo_index, SERVO_FLAPPERON_2, out);
            }
            MIXER_CUSTOM_AIRPLANE | MIXER_AIRPLANE => {
                for i in SERVO_FLAPS..=SERVO_THROTTLE {
                    self.write_tracked(&mut servo_index, i, out);
                }
            }
            MIXER_BICOPTER => {
                self.write_tracked(&mut servo_index, SERVO_BICOPTER_LEFT, out);
                self.write_tracked(&mut servo_index, SERVO_BICOPTER_RIGHT, out);
            }
            MIXER_HELI_120_CCPM => {
                self.write_tracked(&mut servo_index, SERVO_HELI_LEFT, out);
                self.write_tracked(&mut servo_index, SERVO_HELI_RIGHT, out);
                self.write_tracked(&mut servo_index, SERVO_HELI_TOP, out);
                self.write_tracked(&mut servo_index, SERVO_HELI_RUD, out);
            }
            MIXER_DUALCOPTER => {
                self.write_tracked(&mut servo_index, SERVO_DUALCOPTER_LEFT, out);
                self.write_tracked(&mut servo_index, SERVO_DUALCOPTER_RIGHT, out);
            }
            MIXER_SINGLECOPTER => {
                for i in SERVO_SINGLECOPTER_1..=SERVO_SINGLECOPTER_4 {
                    self.write_tracked(&mut servo_index, i, out);
                }
            }
            _ => {}
        }

        // Two servos for SERVO_TILT, if enabled
        if sh.has_feature(feature::SERVO_TILT) || self.mixer_mode == MIXER_GIMBAL {
            self.write_tracked(&mut servo_index, SERVO_GIMBAL_PITCH, out);
            self.write_tracked(&mut servo_index, SERVO_GIMBAL_ROLL, out);
        }

        // Scan servos and write those marked forwarded and not written yet
        for i in 0..MAX_SERVOS {
            let channel = cfg.get_at::<ServoParams>(i).forwardFromChannel as u8;
            if channel != CHANNEL_FORWARDING_DISABLED && self.servo_written & (1 << i) == 0 {
                // C: planes `servoWrite` ohne Merker in `servoWritten`
                out(servo_index, f32::from(self.servo[i]));
                servo_index = servo_index.wrapping_add(1);
            }
        }

        // forward AUX to remaining servo outputs (not constrained)
        if sh.has_feature(feature::CHANNEL_FORWARDING) {
            self.forward_aux(servo_index, sh, cfg, out);
        }
    }

    /// C: `writeServoWithTracking` (src/main/flight/servos.c:348)
    fn write_tracked(&mut self, servo_index: &mut u8, servo: usize, out: &mut impl FnMut(u8, f32)) {
        out(*servo_index, f32::from(self.servo[servo]));
        *servo_index = servo_index.wrapping_add(1);
        self.servo_written |= 1 << servo;
    }

    /// C: `forwardAuxChannelsToServos` (src/main/flight/servos.c:333)
    fn forward_aux(
        &self,
        first_servo_index: u8,
        sh: &Shared,
        cfg: &Config,
        out: &mut impl FnMut(u8, f32),
    ) {
        // start forwarding from this channel
        let mut channel_offset = i32::from(cfg.get::<ServoConfig>().channelForwardingStartChannel);
        let max_aux = MAX_AUX_CHANNEL_COUNT.min(i32::from(cfg.get::<RxConfig>().max_aux_channel));
        let mut servo_offset = 0i32;
        while servo_offset < max_aux && channel_offset < RC_CHANNELS as i32 {
            let rc = sh
                .rc_data
                .get(channel_offset as usize)
                .copied()
                .unwrap_or(0.0);
            out(
                (i32::from(first_servo_index) + servo_offset) as u8,
                rc_norm_to_us(rc),
            );
            channel_offset += 1;
            servo_offset += 1;
        }
    }

    /// C: `filterServos` (src/main/flight/servos.c:594)
    fn filter_servos(&mut self, cfg: &Config) {
        if cfg.get::<ServoConfig>().servo_lowpass_freq != 0 {
            for i in 0..MAX_SERVOS {
                let filtered =
                    (libm::rintf(self.filter[i].apply(f32::from(self.servo[i]))) as i32) as i16;
                let params = cfg.get_at::<ServoParams>(i);
                // Sanity check
                self.servo[i] = constrain_i16(filtered, params.min, params.max);
            }
        }
    }

    /// C: `servoTable` (src/main/flight/servos.c:516)
    fn servo_table(&mut self, sh: &Shared, cfg: &Config, inp: &ServoInputs) {
        // Jeder Zweig des C-`switch` ruft `servoMixer` (für Tri over
        // `servosTricopterMixer`, das in C nur `servoMixer` aufruft).
        self.servo_mixer(sh, cfg, inp);

        // camera stabilization
        if sh.has_feature(feature::SERVO_TILT) {
            // center at fixed position, or vary either pitch or roll by RC channel
            self.servo[SERVO_GIMBAL_PITCH] =
                self.middle_or_forward(SERVO_GIMBAL_PITCH, sh, cfg, inp);
            self.servo[SERVO_GIMBAL_ROLL] = self.middle_or_forward(SERVO_GIMBAL_ROLL, sh, cfg, inp);

            if sh.box_active(BoxId::CamStab) {
                let pitch_params = *cfg.get_at::<ServoParams>(SERVO_GIMBAL_PITCH);
                let roll_params = *cfg.get_at::<ServoParams>(SERVO_GIMBAL_ROLL);
                let pitch = i32::from(sh.attitude[1]);
                let roll = i32::from(sh.attitude[0]);
                if cfg.get::<GimbalConfig>().mode == GIMBAL_MODE_MIXTILT {
                    let a = (-i32::from(pitch_params.rate)) * pitch / 50;
                    let b = i32::from(roll_params.rate) * roll / 50;
                    self.servo[SERVO_GIMBAL_PITCH] =
                        (i32::from(self.servo[SERVO_GIMBAL_PITCH]) - (a - b)) as i16;
                    self.servo[SERVO_GIMBAL_ROLL] =
                        (i32::from(self.servo[SERVO_GIMBAL_ROLL]) + (a + b)) as i16;
                } else {
                    self.servo[SERVO_GIMBAL_PITCH] = (i32::from(self.servo[SERVO_GIMBAL_PITCH])
                        + i32::from(pitch_params.rate) * pitch / 50)
                        as i16;
                    self.servo[SERVO_GIMBAL_ROLL] = (i32::from(self.servo[SERVO_GIMBAL_ROLL])
                        + i32::from(roll_params.rate) * roll / 50)
                        as i16;
                }
            }
        }

        // constrain servos
        for i in 0..MAX_SERVOS {
            let params = cfg.get_at::<ServoParams>(i);
            self.servo[i] = constrain_i16(self.servo[i], params.min, params.max);
            // limit the values
        }
    }

    /// C: `servoMixer` (src/main/flight/servos.c:464)
    fn servo_mixer(&mut self, sh: &Shared, cfg: &Config, inp: &ServoInputs) {
        let mut input = [0i16; INPUT_SOURCE_COUNT]; // Range [-500:+500]

        if sh.in_mode(mode::PASSTHRU) {
            // Direct passthru from RX
            input[INPUT_STABILIZED_ROLL] =
                (libm::rintf(sh.rc_command[ROLL] * SERVO_MIXER_INPUT_RANGE) as i32) as i16;
            input[INPUT_STABILIZED_PITCH] =
                (libm::rintf(sh.rc_command[PITCH] * SERVO_MIXER_INPUT_RANGE) as i32) as i16;
            input[INPUT_STABILIZED_YAW] =
                (libm::rintf(sh.rc_command[YAW] * SERVO_MIXER_INPUT_RANGE) as i32) as i16;
        } else {
            // Assisted modes (gyro only or gyro+acc according to AUX configuration in Gui
            input[INPUT_STABILIZED_ROLL] = (sh.pid[0].sum * PID_SERVO_MIXER_SCALING) as i32 as i16;
            input[INPUT_STABILIZED_PITCH] = (sh.pid[1].sum * PID_SERVO_MIXER_SCALING) as i32 as i16;
            input[INPUT_STABILIZED_YAW] = (sh.pid[2].sum * PID_SERVO_MIXER_SCALING) as i32 as i16;

            // Reverse yaw servo when inverted in 3D mode
            let midrc = rc_us_to_norm(f32::from(cfg.get::<RxConfig>().midrc));
            if sh.has_feature(feature::F3D) && sh.rc_data[THROTTLE] < midrc {
                input[INPUT_STABILIZED_YAW] = input[INPUT_STABILIZED_YAW].wrapping_neg();
            }
        }

        input[INPUT_GIMBAL_PITCH] =
            scale_range(i32::from(sh.attitude[1]), -1800, 1800, -500, 500) as i16;
        input[INPUT_GIMBAL_ROLL] =
            scale_range(i32::from(sh.attitude[0]), -1800, 1800, -500, 500) as i16;

        // with no motor device (servo-only throttle) there is nothing to convert through,
        // motor[0] is microseconds for PWM
        input[INPUT_STABILIZED_THROTTLE] = (inp.motor0_us - PWM_RANGE_MIDDLE) as i32 as i16;

        input[INPUT_RC_ROLL] = servo_rc_input(sh, cfg, ROLL);
        input[INPUT_RC_PITCH] = servo_rc_input(sh, cfg, PITCH);
        input[INPUT_RC_YAW] = servo_rc_input(sh, cfg, YAW);
        input[INPUT_RC_THROTTLE] = servo_rc_input(sh, cfg, THROTTLE);
        input[INPUT_RC_AUX1] = servo_rc_input(sh, cfg, AUX1);
        input[INPUT_RC_AUX2] = servo_rc_input(sh, cfg, AUX2);
        input[INPUT_RC_AUX3] = servo_rc_input(sh, cfg, AUX3);
        input[INPUT_RC_AUX4] = servo_rc_input(sh, cfg, AUX4);

        for value in &mut self.servo {
            *value = 0;
        }

        // mix servos according to rules
        for i in 0..self.rule_count {
            let rule = self.rules[i];
            // consider rule if no box assigned or box is active
            if rule.r#box == 0 || box_active(sh, u32::from(BOX_SERVO1) + u32::from(rule.r#box) - 1)
            {
                let target = rule.targetChannel as usize;
                let from = rule.inputSource as usize;
                // C liest bei Nummern ausserhalb der Arrays über deren Ende hinaus;
                // solche Regeln überspringen wir, statt fremden Speicher zu treffen.
                if target >= MAX_SERVOS {
                    continue;
                }
                let Some(&wanted_i16) = input.get(from) else {
                    continue;
                };
                let params = *cfg.get_at::<ServoParams>(target);
                let servo_width = (i32::from(params.max) - i32::from(params.min)) as u16;
                let width = i32::from(servo_width);
                let min = ((i32::from(rule.min) * width) / 100 - width / 2) as i16;
                let max = ((i32::from(rule.max) * width) / 100 - width / 2) as i16;

                let current = i32::from(self.current_output[i]);
                let wanted = i32::from(wanted_i16);
                if rule.speed == 0 {
                    self.current_output[i] = wanted_i16;
                } else if current < wanted {
                    self.current_output[i] =
                        constrain_i32(current + i32::from(rule.speed), current, wanted) as i16;
                } else if current > wanted {
                    self.current_output[i] =
                        constrain_i32(current - i32::from(rule.speed), wanted, current) as i16;
                }

                // C: `servoDirection`: Verschiebungen ab 32 Bit sind in C undefiniert.
                let reversed = params.reversedSources
                    & 1u32.checked_shl(u32::from(rule.inputSource)).unwrap_or(0);
                let direction = if reversed != 0 { -1 } else { 1 };
                let scaled = (i32::from(self.current_output[i]) * i32::from(rule.rate)) / 100;
                let contribution =
                    direction * constrain_i32(scaled, i32::from(min), i32::from(max));
                self.servo[target] = (i32::from(self.servo[target]) + contribution) as i16;
            } else {
                self.current_output[i] = 0;
            }
        }

        for i in 0..MAX_SERVOS {
            let params = cfg.get_at::<ServoParams>(i);
            self.servo[i] = ((i32::from(params.rate) * i32::from(self.servo[i])) / 100) as i16;
            let middle = self.middle_or_forward(i, sh, cfg, inp);
            self.servo[i] = self.servo[i].wrapping_add(middle);
        }
    }

    /// C: `determineServoMiddleOrForwardFromChannel` (src/main/flight/servos.c:220)
    fn middle_or_forward(&self, index: usize, sh: &Shared, cfg: &Config, inp: &ServoInputs) -> i16 {
        let params = *cfg.get_at::<ServoParams>(index);
        // C: vorzeichenbehaftetes `forwardFromChannel`, Vergleich über `uint8_t`
        let channel = params.forwardFromChannel as u8;
        if channel != CHANNEL_FORWARDING_DISABLED && channel < inp.channel_count {
            let Some(&rc) = sh.rc_data.get(channel as usize) else {
                // C liest bei `channel >= 18` über `rcData` hinaus; dann wie ohne Weiterleitung.
                return params.middle;
            };
            // TODO make a struct and function version of scaleRangef to handle this at lower cpu
            let x = constrainf(rc, -1.0, 1.0);
            (scale_rangef(x, -1.0, 1.0, f32::from(params.min), f32::from(params.max)) as i32) as i16
        } else {
            params.middle
        }
    }
}

/// Regeln einer Bauart in die eigenen Regeln übernehmen (CLI `smix load`).
/// `false`: Bauart unbekannt. C: `servoMixerLoadMix` (src/main/flight/servos.c:313)
pub fn load_mix(index: usize, custom: &mut [CustomServoMixers; MAX_SERVO_RULES]) -> bool {
    // we're 1-based
    let mode = index + 1;
    if mode >= SERVO_MIXER_MODES {
        // C liest hier über `servoMixers[]` hinaus.
        return false;
    }
    let Some(rules) = servo_rules(mode as u8) else {
        return false;
    };
    // clear existing: nur diese vier Felder, `speed`, `min` und `max` alter
    // Regeln bleiben stehen (C-COMPAT).
    for rule in custom.iter_mut() {
        rule.targetChannel = 0;
        rule.inputSource = 0;
        rule.rate = 0;
        rule.r#box = 0;
    }
    for (dst, src) in custom.iter_mut().zip(rules.iter()) {
        *dst = *src;
    }
    true
}
