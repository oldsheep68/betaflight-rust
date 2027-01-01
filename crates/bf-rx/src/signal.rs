// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/rx.c

use crate::channels::MAX_SUPPORTED_RC_CHANNEL_COUNT;
use crate::frame::status;
use bf_config::gen_pg::{FailsafeConfig, Flight3DConfig, RxConfig, RxFailsafeChannelConfigs};
use bf_flight::shared::{
    feature, rc_norm_to_us, rc_us_to_norm, BoxId, Shared, NON_AUX_CHANNEL_COUNT, PITCH, ROLL,
    THROTTLE, YAW,
};

/// C: `RX_FAILSAFE_MODE_AUTO` (`src/main/rx/rx.h:138`)
pub const RX_FAILSAFE_MODE_AUTO: u8 = 0;
/// C: `RX_FAILSAFE_MODE_HOLD` (`src/main/rx/rx.h:139`)
pub const RX_FAILSAFE_MODE_HOLD: u8 = 1;
/// C: `RX_FAILSAFE_MODE_SET` (`src/main/rx/rx.h:140`)
pub const RX_FAILSAFE_MODE_SET: u8 = 2;
/// C: `RX_FAILSAFE_MODE_INVALID` (`src/main/rx/rx.h:141`)
pub const RX_FAILSAFE_MODE_INVALID: u8 = 3;

/// C: `PWM_PULSE_MIN` (`src/main/rx/rx.h:37`)
pub const PWM_PULSE_MIN: f32 = 750.0;
/// C: `PWM_PULSE_MAX` (`src/main/rx/rx.h:38`)
pub const PWM_PULSE_MAX: f32 = 2250.0;
/// C: `MAX_INVALID_PULSE_TIME_MS` (`src/main/rx/rx.c:135`)
pub const MAX_INVALID_PULSE_TIME_MS: u32 = 300;
/// C: `RXLOSS_TRIGGER_INTERVAL` (`src/main/rx/rx.c:140`)
pub const RXLOSS_TRIGGER_INTERVAL_US: u32 = 150_000;
/// C: `RX_FRAME_RECHECK_INTERVAL` (`src/main/rx/rx.c:139`)
pub const RX_FRAME_RECHECK_INTERVAL_US: u32 = 50_000;

pub struct SignalConfig<'a> {
    pub rx: &'a RxConfig,
    pub rxfail: &'a [RxFailsafeChannelConfigs; 18],
    pub failsafe: &'a FailsafeConfig,
    pub flight3d: &'a Flight3DConfig,
}

pub struct Signal {
    pub receiving: bool,
    pub flight_channels_valid: bool,
    pub processing_required: bool,
    pub aux_required: bool,
    need_rx_signal_before: u32,
    valid_rx_signal_timeout: [u32; MAX_SUPPORTED_RC_CHANNEL_COUNT],
}

impl Signal {
    /// C: src/main/rx/rx.c:355 (Teil von `rxInit`), `needRxSignalBefore` startet bei 0.
    pub fn new(now_ms: u32) -> Self {
        Self {
            receiving: false,
            flight_channels_valid: false,
            processing_required: false,
            aux_required: false,
            need_rx_signal_before: 0,
            valid_rx_signal_timeout: [now_ms.wrapping_add(MAX_INVALID_PULSE_TIME_MS);
                MAX_SUPPORTED_RC_CHANNEL_COUNT],
        }
    }

    /// C: src/main/rx/rx.c:566
    /// `rxFrameCheck` nach dem Lesen des Status; Rückgabe: neuer guter Rahmen.
    /// Serielle Anbieter: gut ist `COMPLETE` ohne `FAILSAFE` oder `DROPPED`.
    pub fn check(&mut self, now_us: u32, status: u8) -> bool {
        let rx_data_received = (status & status::COMPLETE) != 0
            && (status & (status::FAILSAFE | status::DROPPED)) == 0;
        self.aux_required |= (status & status::PROCESSING_REQUIRED) != 0;
        if rx_data_received {
            self.need_rx_signal_before = now_us.wrapping_add(RXLOSS_TRIGGER_INTERVAL_US);
            self.receiving = true;
            self.processing_required = true;
            true
        } else if (now_us.wrapping_sub(self.need_rx_signal_before) as i32) > 0 {
            self.receiving = false;
            self.need_rx_signal_before = self
                .need_rx_signal_before
                .wrapping_add(RX_FRAME_RECHECK_INTERVAL_US);
            self.processing_required = true;
            false
        } else {
            false
        }
    }

    /// C: src/main/rx/rx.c:676
    fn get_rxfail_value(
        &self,
        channel: usize,
        sh: &Shared,
        raw: &[f32; 18],
        cfg: &SignalConfig,
    ) -> f32 {
        let channel_config = match cfg.rxfail.get(channel) {
            Some(c) => *c,
            None => return 0.0,
        };
        let raw_value = match raw.get(channel) {
            Some(v) => *v,
            None => 0.0,
        };
        let last_value = match sh.rc_data.get(channel) {
            Some(v) => *v,
            None => 0.0,
        };
        match channel_config.mode {
            RX_FAILSAFE_MODE_AUTO => match channel {
                ROLL | PITCH | YAW => f32::from(cfg.rx.midrc),
                THROTTLE => {
                    if sh.has_feature(feature::F3D)
                        && !sh.box_active(BoxId::Box3d)
                        && cfg.flight3d.switched_mode3d == 0
                    {
                        f32::from(cfg.rx.midrc)
                    } else {
                        f32::from(cfg.rx.rx_min_usec)
                    }
                }
                _ => {
                    if sh.box_active(BoxId::Failsafe) {
                        raw_value
                    } else {
                        rc_norm_to_us(last_value)
                    }
                }
            },
            RX_FAILSAFE_MODE_SET => f32::from(750u16 + 25u16 * u16::from(channel_config.step)),
            _ => {
                if sh.box_active(BoxId::Failsafe) {
                    raw_value
                } else {
                    rc_norm_to_us(last_value)
                }
            }
        }
    }

    /// C: src/main/rx/rx.c:234
    fn is_pulse_valid(sample: f32, rx: &RxConfig) -> bool {
        let pulse = sample as u16;
        pulse >= rx.rx_min_usec && pulse <= rx.rx_max_usec
    }

    /// C: src/main/rx/rx.c:748
    pub fn apply(
        &mut self,
        now_ms: u32,
        sh: &mut Shared,
        raw: &[f32; 18],
        count: usize,
        cfg: &SignalConfig,
    ) {
        let box_failsafe_switch_is_on = sh.box_active(BoxId::Failsafe);
        self.flight_channels_valid = self.receiving && !box_failsafe_switch_is_on;
        sh.rx_receiving = self.receiving;
        for channel in 0..count {
            let sample = match raw.get(channel) {
                Some(v) => *v,
                None => 0.0,
            };
            let this_channel_valid =
                self.flight_channels_valid && Self::is_pulse_valid(sample, cfg.rx);
            if this_channel_valid {
                if let Some(slot) = self.valid_rx_signal_timeout.get_mut(channel) {
                    *slot = now_ms.wrapping_add(MAX_INVALID_PULSE_TIME_MS);
                }
            }
            let sample = if sh.failsafe_active {
                if channel < NON_AUX_CHANNEL_COUNT {
                    if !this_channel_valid {
                        if channel == THROTTLE {
                            f32::from(cfg.failsafe.failsafe_throttle)
                        } else {
                            f32::from(cfg.rx.midrc)
                        }
                    } else {
                        sample
                    }
                } else {
                    self.get_rxfail_value(channel, sh, raw, cfg)
                }
            } else if box_failsafe_switch_is_on {
                self.get_rxfail_value(channel, sh, raw, cfg)
            } else if !this_channel_valid {
                let timeout = match self.valid_rx_signal_timeout.get(channel) {
                    Some(v) => *v,
                    None => 0,
                };
                if (now_ms.wrapping_sub(timeout) as i32) < 0 {
                    rc_norm_to_us(match sh.rc_data.get(channel) {
                        Some(v) => *v,
                        None => 0.0,
                    })
                } else {
                    if channel < NON_AUX_CHANNEL_COUNT {
                        self.flight_channels_valid = false;
                    }
                    self.get_rxfail_value(channel, sh, raw, cfg)
                }
            } else {
                sample
            };
            let sample = sample.clamp(PWM_PULSE_MIN, PWM_PULSE_MAX); // C: `constrainf` (`maths.h:185`)
            if let Some(slot) = sh.rc_data.get_mut(channel) {
                *slot = rc_us_to_norm(sample);
            }
        }
        self.processing_required = false;
        self.aux_required = false;
    }
}
