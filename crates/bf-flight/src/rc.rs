// SPDX-License-Identifier: GPL-3.0-or-later
//! Knüppelwerte aus den Empfängerkanälen, `src/main/fc/rc.c`.

use bf_common::maths::fapply_deadband;
use bf_config::gen_pg::{Flight3DConfig, RcControlsConfig, RxConfig};

use crate::imu::Imu;
use crate::rates::ThrottleCurve;
use crate::shared::{feature, mode, BoxId, Shared, THROTTLE, YAW};

fn constrainf(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// Konfiguration für [`update_rc_commands`].
pub struct RcParams<'a> {
    pub rx: &'a RxConfig,
    pub controls: &'a RcControlsConfig,
    pub flight3d: &'a Flight3DConfig,
    pub curve: &'a ThrottleCurve,
}

/// C: `src/main/fc/rc.c:706` (`updateRcCommands`)
/// Schreibt `sh.rc_command` und `sh.motors_reversed`.
pub fn update_rc_commands(sh: &mut Shared, imu: &mut Imu, p: &RcParams) {
    let midrc = crate::shared::rc_us_to_norm(p.rx.midrc as f32);
    for axis in 0..3 {
        let mut rc = constrainf(sh.rc_data[axis] - midrc, -1.0, 1.0);
        let rc_deadband = if axis == YAW {
            crate::shared::rc_us_span_to_norm(p.controls.yaw_deadband as f32)
        } else {
            crate::shared::rc_us_span_to_norm(p.controls.deadband as f32)
        };
        if axis == YAW {
            // `GET_DIRECTION(x)` ist `x ? -1 : 1`; die Gier wird zusätzlich negiert.
            rc *= if p.controls.yaw_control_reversed != 0 {
                1.0
            } else {
                -1.0
            };
        }
        sh.rc_command[axis] = fapply_deadband(rc, rc_deadband) / (1.0 - rc_deadband);
    }

    let mut throttle;
    if sh.has_feature(feature::F3D) {
        throttle = (constrainf(sh.rc_data[THROTTLE], -1.0, 1.0) - (-1.0)) / 2.0;
    } else {
        let mincheck = crate::shared::rc_us_to_norm(p.rx.mincheck as f32);
        throttle = (constrainf(sh.rc_data[THROTTLE], mincheck, 1.0) - mincheck) / (1.0 - mincheck);
    }
    if let Some(percentage) = sh.low_voltage_cutoff {
        throttle *= percentage as f32 / 100.0;
    }
    sh.rc_command[THROTTLE] = p.curve.lookup(throttle);

    if sh.has_feature(feature::F3D) && !sh.failsafe_active {
        let mid_throttle = crate::shared::rc_us_to_throttle(p.rx.midrc as f32);
        if p.flight3d.switched_mode3d == 0 {
            if sh.box_active(BoxId::Box3d) {
                sh.rc_command[THROTTLE] =
                    mid_throttle + sh.rc_command[THROTTLE] * (1.0 - mid_throttle);
            }
        } else if sh.box_active(BoxId::Box3d) {
            sh.motors_reversed = true;
            sh.rc_command[THROTTLE] = mid_throttle - sh.rc_command[THROTTLE] * mid_throttle;
        } else {
            sh.motors_reversed = false;
            sh.rc_command[THROTTLE] = mid_throttle + sh.rc_command[THROTTLE] * (1.0 - mid_throttle);
        }
    }

    if sh.flight_mode & mode::HEADFREE != 0 {
        let no_yaw = sh.flight_mode
            & (mode::ANGLE | mode::ALT_HOLD | mode::POS_HOLD | mode::HORIZON | mode::GPS_RESCUE)
            != 0;
        let mut buffer = [
            sh.rc_command[0],
            sh.rc_command[1],
            if no_yaw { 0.0 } else { sh.rc_command[YAW] },
        ];
        imu.headfree_transform(&mut buffer);
        sh.rc_command[0] = buffer[0];
        sh.rc_command[1] = buffer[1];
        if !no_yaw {
            sh.rc_command[YAW] = buffer[2];
        }
    }
}

/// C: `src/main/fc/rc.c:774` (`resetYawAxis`)
/// Setzt Gier in `rc_command` und `setpoint` auf 0.
pub fn reset_yaw_axis(sh: &mut Shared) {
    sh.rc_command[YAW] = 0.0;
    sh.setpoint[YAW] = 0.0;
}
