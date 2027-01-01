// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/rx.c

use bf_config::gen_pg::{ModeActivationConditions, RxChannelRangeConfigs, RxConfig};
use bf_flight::shared::{rc_us_to_norm, NON_AUX_CHANNEL_COUNT, RC_CHANNELS, THROTTLE};

/// C: `MAX_SUPPORTED_RC_CHANNEL_COUNT` (`src/main/rx/rx.h:81`)
pub const MAX_SUPPORTED_RC_CHANNEL_COUNT: usize = RC_CHANNELS;

/// C: `RX_MAPPABLE_CHANNEL_COUNT` (`src/main/target/common_defaults_post.h:91`)
pub const RX_MAPPABLE_CHANNEL_COUNT: usize = 8;

/// C: `PWM_RANGE_MIN` / `PWM_RANGE_MAX` (`src/main/rx/rx.h:33`)
pub const PWM_RANGE_MIN: u16 = 1000;
pub const PWM_RANGE_MAX: u16 = 2000;

/// C: `PPM_RCVR_TIMEOUT` (`src/main/drivers/rx/rx_pwm.h:28`)
pub const PPM_RCVR_TIMEOUT: f32 = 0.0;

/// C: `BOXARM` (`src/main/fc/rc_modes.h:31`)
pub const BOXARM: u8 = 0;

/// C: `rcChannelLetters` (`src/main/rx/rx.c:76`)
pub const RC_CHANNEL_LETTERS: &str = "AERT12345678abcdefgh";

/// Kanalwerte in µs (`rcRaw`): Rohwerte nach Zuordnung und Bereichstreckung.
/// `scale` hält Faktor und Verschiebung je Knüppelkanal wie `scaleRangefInit`.
#[derive(Clone, Copy, Debug)]
pub struct Channels {
    pub raw: [f32; MAX_SUPPORTED_RC_CHANNEL_COUNT],
    pub count: usize,
    scale: [(f32, f32); NON_AUX_CHANNEL_COUNT],
}

impl Channels {
    /// C: src/main/rx/rx.c:345
    /// `scaleRangefInit` je Knüppelkanal und `rxChannelCount` wie in `rxInit`.
    pub fn new(
        rx: &RxConfig,
        ranges: &[RxChannelRangeConfigs; NON_AUX_CHANNEL_COUNT],
        receiver_channels: usize,
    ) -> Self {
        let mut scale = [(0.0, 0.0); NON_AUX_CHANNEL_COUNT];
        for (i, range) in ranges.iter().enumerate() {
            // C: src/main/common/maths.c:256
            let range_src = f32::from(range.max) - f32::from(range.min);
            let range_dest = f32::from(PWM_RANGE_MAX) - f32::from(PWM_RANGE_MIN);
            let scaler_scale = range_dest / range_src;
            let offset = f32::from(PWM_RANGE_MIN) - f32::from(range.min) * scaler_scale;
            if let Some(slot) = scale.get_mut(i) {
                *slot = (scaler_scale, offset);
            }
        }
        // C: src/main/rx/rx.c:459
        let count =
            (usize::from(rx.max_aux_channel) + NON_AUX_CHANNEL_COUNT).min(receiver_channels);
        Self {
            raw: [0.0; MAX_SUPPORTED_RC_CHANNEL_COUNT],
            count,
            scale,
        }
    }

    /// C: src/main/rx/rx.c:722
    /// `readRxChannelsApplyRanges`: Rohkanal über `rcmap` (erste 8), danach
    /// `applyRxChannelRangeConfiguraton` nur für die ersten 4 Kanäle.
    pub fn read(&mut self, rx: &RxConfig, sample: impl Fn(usize) -> f32) {
        for channel in 0..self.count {
            let raw_channel = if channel < RX_MAPPABLE_CHANNEL_COUNT {
                usize::from(*rx.rcmap.get(channel).unwrap_or(&0))
            } else {
                channel
            };
            // Beschädigte Konfiguration: Rohkanal über 17 -> 0.0 lesen.
            let mut value = if raw_channel >= MAX_SUPPORTED_RC_CHANNEL_COUNT {
                PPM_RCVR_TIMEOUT
            } else {
                sample(raw_channel)
            };
            if channel < NON_AUX_CHANNEL_COUNT {
                // C: src/main/rx/rx.c:710
                if value != PPM_RCVR_TIMEOUT {
                    if let Some((scaler_scale, offset)) = self.scale.get(channel) {
                        value = value * *scaler_scale + *offset;
                    }
                } else {
                    // C gibt das Literal `PPM_RCVR_TIMEOUT` (+0.0) zurück;
                    // `-0.0` muss also nicht unverändert bleiben.
                    value = PPM_RCVR_TIMEOUT;
                }
            }
            if let Some(slot) = self.raw.get_mut(channel) {
                *slot = value;
            }
        }
    }
}

/// C: src/main/rx/rx.c:354
/// Startwerte von `rcData` (Teil von `rxInit`): alle `midrc`, Gas `rx_min_usec`
/// ohne `FEATURE_3D`, Scharfschalterkanal ausserhalb des Schaltauslöserbereichs.
pub fn initial_rc_data(
    rx: &RxConfig,
    modes: &[ModeActivationConditions; 20],
    feature_3d: bool,
) -> [f32; MAX_SUPPORTED_RC_CHANNEL_COUNT] {
    let mut data = [0.0; MAX_SUPPORTED_RC_CHANNEL_COUNT];
    for slot in data.iter_mut() {
        *slot = rc_us_to_norm(f32::from(rx.midrc));
    }
    // C: src/main/rx/rx.c:360
    let throttle_source = if feature_3d { rx.midrc } else { rx.rx_min_usec };
    if let Some(slot) = data.get_mut(THROTTLE) {
        *slot = rc_us_to_norm(f32::from(throttle_source));
    }
    // C: src/main/rx/rx.c:362
    for mode in modes.iter() {
        // C: `IS_RANGE_USABLE` (`src/main/fc/rc_modes.h:148`)
        if mode.modeId == BOXARM && mode.range_startStep < mode.range_endStep {
            // C-Fund: `MODE_STEP_TO_CHANNEL_VALUE(step)` ist
            // `(CHANNEL_RANGE_MIN + 25 * step)` ohne Klammern um `step`;
            // `startStep - 1` wird also zu `25 * startStep - 1` ausgewertet
            // (und analog `25 * endStep + 1`). Hier wird das Verhalten
            // bitgleich nachgebaut, nicht die gemeinte Schritt-Mathematik.
            let us = if mode.range_startStep > 0 {
                900 + 25 * u16::from(mode.range_startStep) - 1
            } else {
                900 + 25 * u16::from(mode.range_endStep) + 1
            };
            let value = rc_us_to_norm(f32::from(us));
            let index = usize::from(mode.auxChannelIndex) + NON_AUX_CHANNEL_COUNT;
            if index < MAX_SUPPORTED_RC_CHANNEL_COUNT {
                if let Some(slot) = data.get_mut(index) {
                    *slot = value;
                }
            }
        }
    }
    data
}

/// C: src/main/rx/rx.c:864
/// `parseRcChannels` ohne Prüfung und Rückgabe: nur Zeichen aus den ersten
/// `RX_MAPPABLE_CHANNEL_COUNT` Buchstaben setzen `rcmap` (Index -> Position).
pub fn parse_map(text: &str, map: &mut [u8; RX_MAPPABLE_CHANNEL_COUNT]) {
    for (position, byte) in text.as_bytes().iter().enumerate() {
        // C: `for (const char *c = input; *c; c++)` stoppt am NUL.
        if *byte == 0 {
            break;
        }
        if let Some(index) = RC_CHANNEL_LETTERS
            .as_bytes()
            .iter()
            .position(|&letter| letter == *byte)
        {
            if index < RX_MAPPABLE_CHANNEL_COUNT {
                if let Some(slot) = map.get_mut(index) {
                    *slot = position as u8;
                }
            }
        }
    }
}

/// C: src/main/rx/rx.c:234
/// `isPulseValid`: `us` nach `u16` wandeln (Nachkommastellen fallen weg,
/// negativ wird 0), dann `rx_min_usec ..= rx_max_usec` vergleichen.
pub fn pulse_valid(rx: &RxConfig, us: f32) -> bool {
    let pulse = us as u16;
    pulse >= rx.rx_min_usec && pulse <= rx.rx_max_usec
}
