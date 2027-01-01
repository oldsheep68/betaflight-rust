// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! Empfänger und Ausfallschutz

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{
    FailsafeConfig, Flight3DConfig, PosHoldConfig, RcControlsConfig, RxConfig,
    RxFailsafeChannelConfigs,
};
use bf_config::pg::Config;

use super::{lookup, u16_in, u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h:116 (`MSP_RX_CONFIG`)
pub const MSP_RX_CONFIG: u16 = 44;
/// C: msp_protocol.h:117 (`MSP_SET_RX_CONFIG`)
pub const MSP_SET_RX_CONFIG: u16 = 45;
/// C: msp_protocol.h:122 (`MSP_RSSI_CONFIG`)
pub const MSP_RSSI_CONFIG: u16 = 50;
/// C: msp_protocol.h:123 (`MSP_SET_RSSI_CONFIG`)
pub const MSP_SET_RSSI_CONFIG: u16 = 51;
/// C: msp_protocol.h:137 (`MSP_RX_MAP`)
pub const MSP_RX_MAP: u16 = 64;
/// C: msp_protocol.h:138 (`MSP_SET_RX_MAP`)
pub const MSP_SET_RX_MAP: u16 = 65;
/// C: msp_protocol.h:143 (`MSP_FAILSAFE_CONFIG`)
pub const MSP_FAILSAFE_CONFIG: u16 = 75;
/// C: msp_protocol.h:144 (`MSP_SET_FAILSAFE_CONFIG`)
pub const MSP_SET_FAILSAFE_CONFIG: u16 = 76;
/// C: msp_protocol.h:145 (`MSP_RXFAIL_CONFIG`)
pub const MSP_RXFAIL_CONFIG: u16 = 77;
/// C: msp_protocol.h:146 (`MSP_SET_RXFAIL_CONFIG`)
pub const MSP_SET_RXFAIL_CONFIG: u16 = 78;
/// C: msp_protocol.h:192 (`MSP_RC_DEADBAND`)
pub const MSP_RC_DEADBAND: u16 = 125;
/// C: msp_protocol.h:253 (`MSP_SET_RC_DEADBAND`)
pub const MSP_SET_RC_DEADBAND: u16 = 218;

/// C: src/main/rx/rx.h:33
const PWM_RANGE_MIN: u16 = 1000;
/// C: src/main/rx/rx.h:34
const PWM_RANGE_MAX: u16 = 2000;
/// C: src/main/rx/rx.h:42
const PWM_PULSE_MIN: u16 = 750;
/// C: src/main/rx/rx.h:43
const PWM_PULSE_MAX: u16 = 2250;
/// C: src/main/rx/rx.h:45 (`RX_MIN_CHECK_MAX`)
const RX_MIN_CHECK_MAX: u16 = PWM_RANGE_MAX - 1;
/// C: src/main/rx/rx.h:81
const MAX_SUPPORTED_RC_CHANNEL_COUNT: u8 = 18;
/// C: src/main/target/common_defaults_post.h:91
const RX_MAPPABLE_CHANNEL_COUNT: usize = 8;
/// C: src/main/pg/rx.h:27
const RX_MIDRC_MIN: u16 = 1200;
/// C: src/main/pg/rx.h:28
const RX_MIDRC_MAX: u16 = 1700;
/// C: src/main/pg/rx.h:31
const RX_FPV_CAM_ANGLE_MAX: u8 = 90;
/// C: src/main/rx/spektrum.h:28
const SPEKTRUM_SAT_BIND_MAX: u8 = 10;
/// C: src/main/fc/rc.h:28
const RC_SMOOTHING_AUTO_FACTOR_MIN: u8 = 0;
/// C: src/main/fc/rc.h:29
const RC_SMOOTHING_AUTO_FACTOR_MAX: u8 = 250;
/// C: src/main/flight/failsafe.h:34 (`PERIOD_RXDATA_RECOVERY / MILLIS_PER_TENTH_SECOND` = 100/100)
const FAILSAFE_DELAY_MIN: u8 = 1;
/// C: src/main/flight/failsafe.h:35
const FAILSAFE_DELAY_MAX: u8 = 200;
/// C: src/main/flight/failsafe.h:36
const FAILSAFE_LANDING_TIME_MAX: u8 = 250;
/// C: src/main/flight/failsafe.h:37
const FAILSAFE_THROTTLE_LOW_DELAY_MAX: u16 = 300;
/// C: src/main/fc/rc_controls.h:80
const RC_DEADBAND_MAX: u8 = 32;
/// C: src/main/fc/rc_controls.h:81
const RC_YAW_DEADBAND_MAX: u8 = 100;
/// C: src/main/pg/pos_hold.h:27
const POSHOLD_DEADBAND_MAX: u8 = 50;
/// C: src/main/fc/rc_controls.h:83
const DEADBAND3D_THROTTLE_MIN: u16 = 1;
/// C: src/main/fc/rc_controls.h:84
const DEADBAND3D_THROTTLE_MAX: u16 = 100;

/// C: `mspProcessOutCommand` (msp.c:1718-1808 und 1937-1946).
/// Im Vergleichsbau ist `USE_RC_SMOOTHING_FILTER` und `USE_POSITION_HOLD` an,
/// `USE_RX_SPI`, `USE_USB_CDC_HID` und `USE_RX_EXPRESSLRS` aus.
pub fn reply(
    cmd: u16,
    _r: &mut Reader,
    live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        MSP_RX_CONFIG => {
            let c = cfg.get::<RxConfig>();
            w.u8(c.serialrx_provider);
            w.u16(c.maxcheck);
            w.u16(c.midrc);
            w.u16(c.mincheck);
            w.u8(c.spektrum_sat_bind);
            w.u16(c.rx_min_usec);
            w.u16(c.rx_max_usec);
            w.u8(0); // not required in API 1.44, was rcInterpolation
            w.u8(0); // not required in API 1.44, was rcInterpolationInterval
            w.u16(c.airModeActivateThreshold as u16 * 10 + PWM_RANGE_MIN);
            // USE_RX_SPI aus: Nullen statt rxSpiConfig
            w.u8(0);
            w.u32(0);
            w.u8(0);
            w.u8(c.fpvCamAngleDegrees);
            w.u8(0); // not required in API 1.44, was rcSmoothingChannels
                     // USE_RC_SMOOTHING_FILTER an
            w.u8(0); // not required in API 1.44, was rc_smoothing_type
            w.u8(c.rc_smoothing_setpoint_cutoff);
            w.u8(c.rc_smoothing_throttle_cutoff); // was rc_smoothing_feedforward_cutoff
            w.u8(c.rc_smoothing_auto_factor_throttle); // was rc_smoothing_input_type
            w.u8(0); // not required in API 1.44, was rc_smoothing_derivative_type
                     // USE_USB_CDC_HID aus: 0 statt usbDevConfig()->type
            w.u8(0);
            // Added in MSP API 1.42
            w.u8(c.rc_smoothing_auto_factor_rpy);
            // Added in MSP API 1.44
            w.u8(c.rc_smoothing);
            // Added in MSP API 1.45, USE_RX_EXPRESSLRS aus: leere UID
            w.data(&[0; 6]);
            // Added in MSP API 1.47, USE_RX_EXPRESSLRS aus
            w.u8(0);
        }
        MSP_FAILSAFE_CONFIG => {
            let c = cfg.get::<FailsafeConfig>();
            w.u8(c.failsafe_delay);
            w.u8(c.failsafe_landing_time);
            w.u16(c.failsafe_throttle);
            w.u8(c.failsafe_switch_mode);
            w.u16(c.failsafe_throttle_low_delay);
            w.u8(c.failsafe_procedure);
        }
        MSP_RXFAIL_CONFIG => {
            // C: rxRuntimeState.channelCount ist live.channels
            for i in 0..live.channels as usize {
                let c = cfg.get_at::<RxFailsafeChannelConfigs>(i);
                w.u8(c.mode);
                // RXFAIL_STEP_TO_CHANNEL_VALUE (rx.h:47)
                w.u16(PWM_PULSE_MIN + 25 * c.step as u16);
            }
        }
        MSP_RSSI_CONFIG => {
            w.u8(cfg.get::<RxConfig>().rssi_channel);
        }
        MSP_RX_MAP => {
            w.data(&cfg.get::<RxConfig>().rcmap);
        }
        MSP_RC_DEADBAND => {
            let rc = cfg.get::<RcControlsConfig>();
            w.u8(rc.deadband);
            w.u8(rc.yaw_deadband);
            // USE_POSITION_HOLD an
            w.u8(cfg.get::<PosHoldConfig>().deadband);
            w.u16(cfg.get::<Flight3DConfig>().deadband3d_throttle);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand` (msp.c:3441-3450 und 4280-4429)
pub fn set(cmd: u16, r: &mut Reader, _live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_RX_CONFIG => return Some(set_rx_config(r, cfg)),
        MSP_SET_FAILSAFE_CONFIG => {
            let c = cfg.get_mut::<FailsafeConfig>();
            c.failsafe_delay = u8_in(r, FAILSAFE_DELAY_MIN, FAILSAFE_DELAY_MAX);
            c.failsafe_landing_time = u8_in(r, 0, FAILSAFE_LANDING_TIME_MAX);
            c.failsafe_throttle = u16_in(r, PWM_PULSE_MIN, PWM_PULSE_MAX);
            c.failsafe_switch_mode = lookup(r, 30); // TABLE_FAILSAFE_SWITCH_MODE
            c.failsafe_throttle_low_delay = u16_in(r, 0, FAILSAFE_THROTTLE_LOW_DELAY_MAX);
            c.failsafe_procedure = lookup(r, 29); // TABLE_FAILSAFE
        }
        MSP_SET_RXFAIL_CONFIG => return Some(set_rxfail(r, cfg)),
        MSP_SET_RSSI_CONFIG => {
            cfg.get_mut::<RxConfig>().rssi_channel = u8_in(r, 0, MAX_SUPPORTED_RC_CHANNEL_COUNT);
        }
        MSP_SET_RX_MAP => return Some(set_rx_map(r, cfg)),
        MSP_SET_RC_DEADBAND => {
            {
                let c = cfg.get_mut::<RcControlsConfig>();
                c.deadband = u8_in(r, 0, RC_DEADBAND_MAX);
                c.yaw_deadband = u8_in(r, 0, RC_YAW_DEADBAND_MAX);
            }
            // USE_POSITION_HOLD an
            cfg.get_mut::<PosHoldConfig>().deadband = u8_in(r, 0, POSHOLD_DEADBAND_MAX);
            cfg.get_mut::<Flight3DConfig>().deadband3d_throttle =
                u16_in(r, DEADBAND3D_THROTTLE_MIN, DEADBAND3D_THROTTLE_MAX);
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `MSP_SET_RX_CONFIG` (msp.c:4280-4395): erst alles prüfen, dann übernehmen.
/// `configRebootUpdateCheckU8` ist hier eine einfache Zuweisung.
fn set_rx_config(r: &mut Reader, cfg: &mut Config) -> MspResult {
    // USE_SERIALRX an: Lookup statt rohem Byte
    let serialrx_provider = lookup(r, 18); // TABLE_SERIAL_RX
    let maxcheck = u16_in(r, PWM_PULSE_MIN, PWM_PULSE_MAX);
    let midrc = u16_in(r, RX_MIDRC_MIN, RX_MIDRC_MAX);
    let mincheck = u16_in(r, PWM_PULSE_MIN, RX_MIN_CHECK_MAX);
    let spektrum_sat_bind = u8_in(r, 0, SPEKTRUM_SAT_BIND_MAX);
    if mincheck >= maxcheck {
        return MspResult::Error;
    }
    let has_rx_usec = r.remaining() >= 4;
    let mut rx_min_usec = 0;
    let mut rx_max_usec = 0;
    if has_rx_usec {
        rx_min_usec = u16_in(r, PWM_PULSE_MIN, PWM_PULSE_MAX);
        rx_max_usec = u16_in(r, PWM_PULSE_MIN, PWM_PULSE_MAX);
        if rx_min_usec >= rx_max_usec {
            return MspResult::Error;
        }
    }
    {
        let c = cfg.get_mut::<RxConfig>();
        c.serialrx_provider = serialrx_provider;
        c.maxcheck = maxcheck;
        c.midrc = midrc;
        c.mincheck = mincheck;
        c.spektrum_sat_bind = spektrum_sat_bind;
        if has_rx_usec {
            c.rx_min_usec = rx_min_usec;
            c.rx_max_usec = rx_max_usec;
        }
    }
    if r.remaining() >= 4 {
        r.u8(); // not required in API 1.44, was rcInterpolation
        r.u8(); // not required in API 1.44, was rcInterpolationInterval
        let threshold = u16_in(r, PWM_RANGE_MIN, PWM_RANGE_MAX);
        cfg.get_mut::<RxConfig>().airModeActivateThreshold =
            ((threshold - PWM_RANGE_MIN) / 10) as u8;
    }
    if r.remaining() >= 6 {
        // USE_RX_SPI aus: Bytes verwerfen statt rxSpiConfig zu schreiben
        r.u8();
        r.u32();
        r.u8();
    }
    if r.remaining() >= 1 {
        cfg.get_mut::<RxConfig>().fpvCamAngleDegrees = u8_in(r, 0, RX_FPV_CAM_ANGLE_MAX);
    }
    if r.remaining() >= 6 {
        // Added in MSP API 1.40
        r.u8(); // not required in API 1.44, was rcSmoothingChannels
                // USE_RC_SMOOTHING_FILTER an
        r.u8(); // not required in API 1.44, was rc_smoothing_type
        let c = cfg.get_mut::<RxConfig>();
        c.rc_smoothing_setpoint_cutoff = r.u8();
        c.rc_smoothing_throttle_cutoff = r.u8(); // was rc_smoothing_feedforward_cutoff
        c.rc_smoothing_auto_factor_throttle = u8_in(
            r,
            RC_SMOOTHING_AUTO_FACTOR_MIN,
            RC_SMOOTHING_AUTO_FACTOR_MAX,
        ); // was rc_smoothing_input_type
        r.u8(); // not required in API 1.44, was rc_smoothing_derivative_type
    }
    if r.remaining() >= 1 {
        // Added in MSP API 1.40, USE_USB_CDC_HID aus: Byte verwerfen
        r.u8();
    }
    if r.remaining() >= 1 {
        // Added in MSP API 1.42
        cfg.get_mut::<RxConfig>().rc_smoothing_auto_factor_rpy = u8_in(
            r,
            RC_SMOOTHING_AUTO_FACTOR_MIN,
            RC_SMOOTHING_AUTO_FACTOR_MAX,
        );
    }
    if r.remaining() >= 1 {
        // Added in MSP API 1.44
        cfg.get_mut::<RxConfig>().rc_smoothing = (r.u8() != 0) as u8;
    }
    if r.remaining() >= 6 {
        // Added in MSP API 1.45, USE_RX_EXPRESSLRS aus: Bytes verwerfen
        let mut uid = [0u8; 6];
        r.data(&mut uid);
    }
    if r.remaining() >= 1 {
        // Added in MSP API 1.47, USE_RX_EXPRESSLRS aus: Byte verwerfen
        r.u8();
    }
    MspResult::Ack
}

/// C: `MSP_SET_RX_MAP` (msp.c:4420-4429): jedes Byte prüfen, erst dann kopieren
fn set_rx_map(r: &mut Reader, cfg: &mut Config) -> MspResult {
    let mut rcmap = [0u8; RX_MAPPABLE_CHANNEL_COUNT];
    for slot in rcmap.iter_mut() {
        *slot = r.u8();
        if *slot >= RX_MAPPABLE_CHANNEL_COUNT as u8 {
            return MspResult::Error;
        }
    }
    cfg.get_mut::<RxConfig>().rcmap = rcmap;
    MspResult::Ack
}

/// C: `MSP_SET_RXFAIL_CONFIG` (msp.c:4406-4414)
fn set_rxfail(r: &mut Reader, cfg: &mut Config) -> MspResult {
    let i = r.u8();
    if i >= MAX_SUPPORTED_RC_CHANNEL_COUNT {
        return MspResult::Error;
    }
    let c = cfg.get_at_mut::<RxFailsafeChannelConfigs>(i as usize);
    c.mode = r.u8();
    // CHANNEL_VALUE_TO_RXFAIL_STEP (rx.h:48)
    let value = r.u16().clamp(PWM_PULSE_MIN, PWM_PULSE_MAX);
    c.step = ((value - PWM_PULSE_MIN) / 25) as u8;
    MspResult::Ack
}
