// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c
//! GPS und Rettungsmodus

use bf_common::sbuf::{Reader, Writer};
use bf_config::gen_pg::{AutopilotConfig, GpsConfig, GpsRescueConfig};
use bf_config::pg::Config;

use super::{lookup, u16_in, u8_in, Live};
use crate::encoder::MspResult;

/// C: msp_protocol.h:199 (`MSP_GPS_CONFIG`)
pub const MSP_GPS_CONFIG: u16 = 132;
/// C: msp_protocol.h:202 (`MSP_GPS_RESCUE`)
pub const MSP_GPS_RESCUE: u16 = 135;
/// C: msp_protocol.h:203 (`MSP_GPS_RESCUE_PIDS`)
pub const MSP_GPS_RESCUE_PIDS: u16 = 136;
/// C: msp_protocol.h:258 (`MSP_SET_GPS_CONFIG`)
pub const MSP_SET_GPS_CONFIG: u16 = 223;
/// C: msp_protocol.h:260 (`MSP_SET_GPS_RESCUE`)
pub const MSP_SET_GPS_RESCUE: u16 = 225;
/// C: msp_protocol.h:261 (`MSP_SET_GPS_RESCUE_PIDS`)
pub const MSP_SET_GPS_RESCUE_PIDS: u16 = 226;

/// C: src/main/pg/autopilot.h:28
const AUTOPILOT_MAX_ANGLE_MIN: u16 = 10;
/// C: src/main/pg/autopilot.h:29
const AUTOPILOT_MAX_ANGLE_MAX: u16 = 70;
/// C: src/main/pg/autopilot.h:30
const AUTOPILOT_THROTTLE_MIN_MIN: u16 = 1050;
/// C: src/main/pg/autopilot.h:31
const AUTOPILOT_THROTTLE_MIN_MAX: u16 = 1400;
/// C: src/main/pg/autopilot.h:32
const AUTOPILOT_THROTTLE_MAX_MIN: u16 = 1400;
/// C: src/main/pg/autopilot.h:33
const AUTOPILOT_THROTTLE_MAX_MAX: u16 = 2000;
/// C: src/main/pg/autopilot.h:34
const AUTOPILOT_HOVER_THROTTLE_MAX: u16 = 1700;
/// C: src/main/pg/autopilot.h:35
const AUTOPILOT_PID_GAIN_MAX: u16 = 200;
/// C: src/main/pg/gps_rescue.h:23
const GPS_RESCUE_MIN_START_DIST_MIN_M: u16 = 5;
/// C: src/main/pg/gps_rescue.h:27 (ohne `USE_WING`)
const GPS_RESCUE_MIN_START_DIST_MAX_M: u16 = 30;
/// C: src/main/pg/gps_rescue.h:28
const GPS_RESCUE_INITIAL_CLIMB_MAX_M: u16 = 100;
/// C: src/main/pg/gps_rescue.h:29
const GPS_RESCUE_ASCEND_RATE_MIN: u16 = 50;
/// C: src/main/pg/gps_rescue.h:30
const GPS_RESCUE_ASCEND_RATE_MAX: u16 = 2500;
/// C: src/main/pg/gps_rescue.h:31
const GPS_RESCUE_RETURN_ALT_MIN_M: u16 = 5;
/// C: src/main/pg/gps_rescue.h:32
const GPS_RESCUE_RETURN_ALT_MAX_M: u16 = 1000;
/// C: src/main/pg/gps_rescue.h:33
const GPS_RESCUE_DESCEND_RATE_MIN: u16 = 25;
/// C: src/main/pg/gps_rescue.h:34
const GPS_RESCUE_DESCEND_RATE_MAX: u16 = 500;
/// C: src/main/pg/gps_rescue.h:35
const GPS_RESCUE_MIN_SATS_MIN: u8 = 5;
/// C: src/main/pg/gps_rescue.h:36
const GPS_RESCUE_MIN_SATS_MAX: u8 = 50;
/// C: src/main/pg/gps_rescue_multirotor.h:29
const GPS_RESCUE_GROUND_SPEED_MAX: u16 = 3000;
/// C: src/main/pg/gps_rescue_multirotor.h:30
const GPS_RESCUE_DESCENT_DIST_MIN_M: u16 = 5;
/// C: src/main/pg/gps_rescue_multirotor.h:31
const GPS_RESCUE_DESCENT_DIST_MAX_M: u16 = 500;
/// C: `TABLE_GPS_PROVIDER`; Nummer 3 bei `gps_provider` in `bf_config::gen_cli`
const TABLE_GPS_PROVIDER: usize = 3;
/// C: `TABLE_GPS_SBAS_MODE`; Nummer 4 bei `gps_sbas_mode` in `bf_config::gen_cli`
const TABLE_GPS_SBAS_MODE: usize = 4;
/// C: `TABLE_GPS_RESCUE_SANITY_CHECK`; Nummer 10 bei `gps_rescue_sanity_checks` in `bf_config::gen_cli`
const TABLE_GPS_RESCUE_SANITY_CHECK: usize = 10;
/// C: `TABLE_GPS_RESCUE_ALT_MODE`; Nummer 11 bei `gps_rescue_alt_mode` in `bf_config::gen_cli`
const TABLE_GPS_RESCUE_ALT_MODE: usize = 11;

/// C: `mspProcessOutCommand` (msp.c:1626-1634, 1670-1690, 1692-1701)
pub fn reply(
    cmd: u16,
    _r: &mut Reader,
    _live: &Live,
    cfg: &Config,
    w: &mut Writer,
) -> Option<MspResult> {
    match cmd {
        MSP_GPS_CONFIG => {
            let c = cfg.get::<GpsConfig>();
            w.u8(c.provider);
            w.u8(c.sbasMode);
            w.u8(c.autoConfig);
            w.u8(c.autoBaud);
            // Added in API version 1.43
            w.u8(c.gps_set_home_point_once);
            w.u8(c.gps_ublox_use_galileo);
        }
        MSP_GPS_RESCUE => {
            let ap = cfg.get::<AutopilotConfig>();
            let gr = cfg.get::<GpsRescueConfig>();
            w.u16(u16::from(ap.maxAngle));
            w.u16(gr.returnAltitudeM);
            w.u16(gr.descentDistanceM);
            w.u16(gr.groundSpeedCmS);
            w.u16(ap.throttleMin);
            w.u16(ap.throttleMax);
            w.u16(ap.hoverThrottle);
            w.u8(gr.sanityChecks);
            w.u8(gr.minSats);
            // Added in API version 1.43
            w.u16(gr.ascendRate);
            w.u16(gr.descendRate);
            w.u8(gr.allowArmingWithoutFix);
            w.u8(gr.altitudeMode);
            // Added in API version 1.44
            w.u16(gr.minStartDistM);
            // Added in API version 1.46
            w.u16(gr.initialClimbM);
        }
        MSP_GPS_RESCUE_PIDS => {
            let ap = cfg.get::<AutopilotConfig>();
            w.u16(u16::from(ap.altitudeP));
            w.u16(u16::from(ap.altitudeI));
            w.u16(u16::from(ap.altitudeD));
            // altitude_F not implemented yet
            w.u16(u16::from(ap.positionP));
            w.u16(u16::from(ap.positionI));
            w.u16(u16::from(ap.positionD));
            w.u16(0); // was gps_rescue_yaw_p
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}

/// C: `mspProcessInCommand` (msp.c:3305-3315, 3327-3352, 3354-3363)
pub fn set(cmd: u16, r: &mut Reader, _live: &Live, cfg: &mut Config) -> Option<MspResult> {
    match cmd {
        MSP_SET_GPS_CONFIG => {
            let c = cfg.get_mut::<GpsConfig>();
            c.provider = lookup(r, TABLE_GPS_PROVIDER);
            c.sbasMode = lookup(r, TABLE_GPS_SBAS_MODE);
            c.autoConfig = (r.u8() != 0) as u8;
            c.autoBaud = (r.u8() != 0) as u8;
            if r.remaining() >= 2 {
                // Added in API version 1.43
                c.gps_set_home_point_once = (r.u8() != 0) as u8;
                c.gps_ublox_use_galileo = (r.u8() != 0) as u8;
            }
        }
        MSP_SET_GPS_RESCUE => {
            // C schreibt abwechselnd in autopilotConfig und gpsRescueConfig; die
            // Reihenfolge der Lesezugriffe muss gleich bleiben.
            let max_angle = u16_in(r, AUTOPILOT_MAX_ANGLE_MIN, AUTOPILOT_MAX_ANGLE_MAX) as u8;
            let return_alt = u16_in(r, GPS_RESCUE_RETURN_ALT_MIN_M, GPS_RESCUE_RETURN_ALT_MAX_M);
            let descent_dist = u16_in(
                r,
                GPS_RESCUE_DESCENT_DIST_MIN_M,
                GPS_RESCUE_DESCENT_DIST_MAX_M,
            ); // 0 makes RESCUE_DESCENT unreachable
            let ground_speed = u16_in(r, 200, GPS_RESCUE_GROUND_SPEED_MAX);
            let throttle_min = u16_in(r, AUTOPILOT_THROTTLE_MIN_MIN, AUTOPILOT_THROTTLE_MIN_MAX);
            let throttle_max = u16_in(r, AUTOPILOT_THROTTLE_MAX_MIN, AUTOPILOT_THROTTLE_MAX_MAX);
            let hover_throttle = u16_in(r, 2, AUTOPILOT_HOVER_THROTTLE_MAX);
            let sanity_checks = lookup(r, TABLE_GPS_RESCUE_SANITY_CHECK);
            let min_sats = u8_in(r, GPS_RESCUE_MIN_SATS_MIN, GPS_RESCUE_MIN_SATS_MAX);
            let mut extra = None;
            if r.remaining() >= 6 {
                // Added in API version 1.43
                let ascend = u16_in(r, GPS_RESCUE_ASCEND_RATE_MIN, GPS_RESCUE_ASCEND_RATE_MAX);
                let descend = u16_in(r, GPS_RESCUE_DESCEND_RATE_MIN, GPS_RESCUE_DESCEND_RATE_MAX);
                let allow_arming = (r.u8() != 0) as u8;
                let alt_mode = lookup(r, TABLE_GPS_RESCUE_ALT_MODE);
                extra = Some((ascend, descend, allow_arming, alt_mode));
            }
            let mut min_start_dist = None;
            if r.remaining() >= 2 {
                // Added in API version 1.44
                min_start_dist = Some(u16_in(
                    r,
                    GPS_RESCUE_MIN_START_DIST_MIN_M,
                    GPS_RESCUE_MIN_START_DIST_MAX_M,
                ));
            }
            let mut initial_climb = None;
            if r.remaining() >= 2 {
                // Added in API version 1.46
                initial_climb = Some(u16_in(r, 0, GPS_RESCUE_INITIAL_CLIMB_MAX_M));
            }
            // Jetzt schreiben, in derselben Reihenfolge wie C
            {
                let ap = cfg.get_mut::<AutopilotConfig>();
                ap.maxAngle = max_angle;
                ap.throttleMin = throttle_min;
                ap.throttleMax = throttle_max;
                ap.hoverThrottle = hover_throttle;
            }
            {
                let gr = cfg.get_mut::<GpsRescueConfig>();
                gr.returnAltitudeM = return_alt;
                gr.descentDistanceM = descent_dist;
                gr.groundSpeedCmS = ground_speed;
                gr.sanityChecks = sanity_checks;
                gr.minSats = min_sats;
                if let Some((ascend, descend, allow_arming, alt_mode)) = extra {
                    gr.ascendRate = ascend;
                    gr.descendRate = descend;
                    gr.allowArmingWithoutFix = allow_arming;
                    gr.altitudeMode = alt_mode;
                }
                if let Some(v) = min_start_dist {
                    gr.minStartDistM = v;
                }
                if let Some(v) = initial_climb {
                    gr.initialClimbM = v;
                }
            }
        }
        MSP_SET_GPS_RESCUE_PIDS => {
            let ap = cfg.get_mut::<AutopilotConfig>();
            ap.altitudeP = u16_in(r, 0, AUTOPILOT_PID_GAIN_MAX) as u8;
            ap.altitudeI = u16_in(r, 0, AUTOPILOT_PID_GAIN_MAX) as u8;
            ap.altitudeD = u16_in(r, 0, AUTOPILOT_PID_GAIN_MAX) as u8;
            // altitude_F not included in msp yet
            ap.positionP = u16_in(r, 0, AUTOPILOT_PID_GAIN_MAX) as u8;
            ap.positionI = u16_in(r, 0, AUTOPILOT_PID_GAIN_MAX) as u8;
            ap.positionD = u16_in(r, 0, AUTOPILOT_PID_GAIN_MAX) as u8;
            r.u16(); // was gps_rescue_yaw_p
        }
        _ => return None,
    }
    Some(MspResult::Ack)
}
