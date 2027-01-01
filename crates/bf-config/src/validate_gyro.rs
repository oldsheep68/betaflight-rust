// SPDX-License-Identifier: GPL-3.0-or-later
//! Gyrofilter, Reglertakt und Motorprotokoll prüfen.
//!
//! Portiert aus `ref/betaflight/src/main/config/config.c`
//! (`validateAndFixGyroConfig`, `validateAndFixConfig`).
//! `gyro.sampleRateHz` wird hier als Parameter übergeben; die Erkennung
//! des Sensors ist nicht im Umfang.
//!
//! `lrintf` wird hier mit einer eigenen Ties-to-Even-Rundung ersetzt:
//! `bf-config` hat keine `libm`-Abhängigkeit und ist `no_std`, wo
//! `f32::round_ties_even` nicht verfügbar ist.

use crate::gen_pg::{
    BatteryProfiles, BeeperConfig, ControlRateProfiles, GyroConfig, MotorConfig, PidConfig,
    PidProfiles, SystemConfig,
};
use crate::pg::Config;

pub const LPF_MAX_HZ: u16 = 1000;
pub const MAX_PID_PROCESS_DENOM: u8 = 16;
pub const BRUSHLESS_MOTORS_PWM_RATE: u16 = 480;

/// Motorprotokoll `MOTOR_PROTOCOL_PWM` (`src/main/pg/motor_types.h`).
pub const MOTOR_PROTOCOL_PWM: u8 = 0;
/// Motorprotokoll `MOTOR_PROTOCOL_ONESHOT125`.
pub const MOTOR_PROTOCOL_ONESHOT125: u8 = 1;
/// Motorprotokoll `MOTOR_PROTOCOL_ONESHOT42`.
pub const MOTOR_PROTOCOL_ONESHOT42: u8 = 2;
/// Motorprotokoll `MOTOR_PROTOCOL_MULTISHOT`.
pub const MOTOR_PROTOCOL_MULTISHOT: u8 = 3;
/// Motorprotokoll `MOTOR_PROTOCOL_BRUSHED`.
pub const MOTOR_PROTOCOL_BRUSHED: u8 = 4;
/// Motorprotokoll `MOTOR_PROTOCOL_DSHOT150`.
pub const MOTOR_PROTOCOL_DSHOT150: u8 = 5;
/// Motorprotokoll `MOTOR_PROTOCOL_DSHOT300`.
pub const MOTOR_PROTOCOL_DSHOT300: u8 = 6;
/// Motorprotokoll `MOTOR_PROTOCOL_DSHOT600`.
pub const MOTOR_PROTOCOL_DSHOT600: u8 = 7;
/// Motorprotokoll `MOTOR_PROTOCOL_PROSHOT1000`.
pub const MOTOR_PROTOCOL_PROSHOT1000: u8 = 8;
/// Motorprotokoll `MOTOR_PROTOCOL_DISABLED`.
pub const MOTOR_PROTOCOL_DISABLED: u8 = 9;

/// `DSHOT_BITBANG_OFF` (`src/main/pg/motor.h`).
pub const DSHOT_BITBANG_OFF: u8 = 0;
/// `DSHOT_BITBANG_ON` (`src/main/pg/motor.h`).
pub const DSHOT_BITBANG_ON: u8 = 1;
/// `DSHOT_BITBANG_AUTO` (`src/main/pg/motor.h`).
pub const DSHOT_BITBANG_AUTO: u8 = 2;
/// `DSHOT_DMAR_ON` (`src/main/pg/motor.h`).
pub const DSHOT_DMAR_ON: u8 = 1;
/// `DSHOT_CMD_BEACON1` (`src/main/drivers/dshot_command.h`).
pub const DSHOT_CMD_BEACON1: u8 = 1;
/// `DSHOT_CMD_BEACON5` (`src/main/drivers/dshot_command.h`).
pub const DSHOT_CMD_BEACON5: u8 = 5;
/// `BEEPER_ALLOWED_MODES` (`src/main/io/beeper.h`): alle Modi 1..=23.
pub const BEEPER_ALLOWED_MODES: u32 = 0x007F_FFFF;
/// `DSHOT_BEACON_ALLOWED_MODES` (`src/main/io/beeper.h`):
/// `BEEPER_RX_LOST` (2) und `BEEPER_RX_SET` (10).
pub const DSHOT_BEACON_ALLOWED_MODES: u32 = 0x0000_0202;
/// `DEFAULT_DSHOT_BEACON_OFF_FLAGS` ohne `USE_RACE_PRO`:
/// `DSHOT_BEACON_ALLOWED_MODES`.
pub const DEFAULT_DSHOT_BEACON_OFF_FLAGS: u32 = DSHOT_BEACON_ALLOWED_MODES;

/// C: `adjustFilterLimit` (`config.c:198`): Werte über `LPF_MAX_HZ`
/// werden auf `reset_value` gesetzt.
fn adjust_filter_limit(parm: &mut u16, reset_value: u16) {
    if *parm > LPF_MAX_HZ {
        *parm = reset_value;
    }
}

/// C: `lrintf` (`config.c:716`): `float` auf den nächsten Integer
/// mit Ties-to-Even runden. Die Rückgabe wird als `i32` gelesen;
/// die Aufrufwerte liegen im `u32`-Bereich von C.
fn lrintf(value: f32) -> i32 {
    // Eingaben sind positiv (1 / motorUpdateRestriction), daher ist
    // die Trunkierung die Untergrenze.
    let trunc = value as i32;
    let frac = value - trunc as f32;
    if frac > 0.5 || (frac == 0.5 && trunc % 2 != 0) {
        trunc + 1
    } else {
        trunc
    }
}

/// C: `checkMotorProtocolEnabled` für `isDshot` (`config.c`): nur die
/// DShot-Protokolle 5..=8 zählen. `MOTOR_PROTOCOL_DRONECAN` (10) ist
/// nicht DShot.
pub fn is_dshot(protocol: u8) -> bool {
    matches!(
        protocol,
        MOTOR_PROTOCOL_DSHOT150
            | MOTOR_PROTOCOL_DSHOT300
            | MOTOR_PROTOCOL_DSHOT600
            | MOTOR_PROTOCOL_PROSHOT1000
    )
}

/// C: `validateAndFixGyroConfig` (`config.c:639`). `gyro_rate_hz` ist
/// `gyro.sampleRateHz`; 0 bedeutet, dass noch kein Sensor erkannt
/// wurde, dann entfällt die Prüfung des Takts.
pub fn validate_gyro(cfg: &mut Config, gyro_rate_hz: u32) {
    {
        let gyro = cfg.get_mut::<GyroConfig>();
        // Fix gyro filter settings to handle cases where an older configurator
        // was used that allowed higher cutoff limits from previous firmware
        // versions.
        adjust_filter_limit(&mut gyro.gyro_lpf1_static_hz, LPF_MAX_HZ);
        adjust_filter_limit(&mut gyro.gyro_lpf2_static_hz, LPF_MAX_HZ);
        adjust_filter_limit(&mut gyro.gyro_soft_notch_hz_1, LPF_MAX_HZ);
        adjust_filter_limit(&mut gyro.gyro_soft_notch_cutoff_1, 0);
        adjust_filter_limit(&mut gyro.gyro_soft_notch_hz_2, LPF_MAX_HZ);
        adjust_filter_limit(&mut gyro.gyro_soft_notch_cutoff_2, 0);

        // Prevent invalid notch cutoff
        if gyro.gyro_soft_notch_cutoff_1 >= gyro.gyro_soft_notch_hz_1 {
            gyro.gyro_soft_notch_hz_1 = 0;
        }
        if gyro.gyro_soft_notch_cutoff_2 >= gyro.gyro_soft_notch_hz_2 {
            gyro.gyro_soft_notch_hz_2 = 0;
        }
        // Prevent invalid dynamic lowpass filter (`USE_DYN_LPF` ist in
        // `common_pre.h` gesetzt)
        if gyro.gyro_lpf1_dyn_min_hz > gyro.gyro_lpf1_dyn_max_hz {
            gyro.gyro_lpf1_dyn_min_hz = 0;
        }
    }

    if gyro_rate_hz > 0 {
        let sampling_time = 1.0f32 / gyro_rate_hz as f32;

        // `USE_DSHOT && USE_PID_DENOM_CHECK`, ohne `USE_PID_DENOM_OVERCLOCK_LEVEL`:
        // auf dem F405 gilt die Übersteuerung nicht, DSHOT600 mit Rückkanal
        // wird DSHOT300.
        if cfg.get_mut::<MotorConfig>().dev_useDshotTelemetry != 0 {
            if cfg.get_mut::<MotorConfig>().dev_motorProtocol == MOTOR_PROTOCOL_DSHOT600 {
                cfg.get_mut::<MotorConfig>().dev_motorProtocol = MOTOR_PROTOCOL_DSHOT300;
            }
            if gyro_rate_hz > 4000 && cfg.get_mut::<PidConfig>().pid_process_denom < 2 {
                cfg.get_mut::<PidConfig>().pid_process_denom = 2;
            }
        }

        let protocol = cfg.get_mut::<MotorConfig>().dev_motorProtocol;
        let motor_update_restriction = match protocol {
            MOTOR_PROTOCOL_PWM => 1.0f32 / BRUSHLESS_MOTORS_PWM_RATE as f32,
            MOTOR_PROTOCOL_ONESHOT125 => 0.0005f32,
            MOTOR_PROTOCOL_ONESHOT42 => 0.0001f32,
            MOTOR_PROTOCOL_DSHOT150 => 0.000250f32,
            MOTOR_PROTOCOL_DSHOT300 => 0.0001f32,
            _ => 0.00003125f32,
        };

        if cfg.get_mut::<MotorConfig>().dev_useContinuousUpdate != 0 {
            // Prevent overriding the max rate of motors
            if !is_dshot(protocol) && protocol != MOTOR_PROTOCOL_PWM {
                let max_esc_rate = lrintf(1.0f32 / motor_update_restriction);
                if cfg.get_mut::<MotorConfig>().dev_motorPwmRate > max_esc_rate as u16 {
                    cfg.get_mut::<MotorConfig>().dev_motorPwmRate = max_esc_rate as u16;
                }
            }
        } else {
            let pid_looptime =
                sampling_time * f32::from(cfg.get_mut::<PidConfig>().pid_process_denom);
            let mut motor_update_restriction = motor_update_restriction;
            if cfg.get_mut::<MotorConfig>().dev_useDshotTelemetry != 0 {
                motor_update_restriction *= 2.0f32;
            }
            if pid_looptime < motor_update_restriction {
                let ratio = motor_update_restriction / sampling_time;
                // `uint8_t`: abschneiden, dann aufrunden, wenn ein
                // Bruchteil vorhanden ist
                let mut min_pid_process_denom = ratio as u8;
                if ratio > f32::from(min_pid_process_denom) {
                    min_pid_process_denom = min_pid_process_denom.wrapping_add(1);
                }
                let min_pid_process_denom = min_pid_process_denom.clamp(1, MAX_PID_PROCESS_DENOM);
                if cfg.get_mut::<PidConfig>().pid_process_denom < min_pid_process_denom {
                    cfg.get_mut::<PidConfig>().pid_process_denom = min_pid_process_denom;
                }
            }
        }
    }

    // Ungültige Profilnummern ergeben 0 (`cfg.count::<…>()` liefert die
    // Anzahl der Profile). Die `load*Profile`-Funktionen von C sind
    // nicht im Umfang.
    let rate_count = cfg.count::<ControlRateProfiles>();
    let pid_count = cfg.count::<PidProfiles>();
    let battery_count = cfg.count::<BatteryProfiles>();
    let system = cfg.get_mut::<SystemConfig>();
    if system.activeRateProfile as usize >= rate_count {
        system.activeRateProfile = 0;
    }
    if system.pidProfileIndex as usize >= pid_count {
        system.pidProfileIndex = 0;
    }
    if system.activeBatteryProfile as usize >= battery_count {
        system.activeBatteryProfile = 0;
    }
}

/// C: die Motor-, Pieper- und Telemetrie-Ausschnitte von
/// `validateAndFixConfig` (`config.c`). `n_channel` ist
/// `nChannelTimerUsed`: ein Motorpin liegt auf einem N-Kanal.
/// Timer-abhängige Teile (Beeper-Frequenz) sind nicht im Umfang.
/// Die Reihenfolge entspricht C: PWM-Deckel, PROSHOT-Bitbang,
/// Pieper, `checkMotorProtocolEnabled`, Telemetrie.
pub fn validate_motor(cfg: &mut Config, n_channel: bool) {
    let protocol = cfg.get_mut::<MotorConfig>().dev_motorProtocol;
    if protocol == MOTOR_PROTOCOL_BRUSHED && cfg.get_mut::<MotorConfig>().mincommand < 1000 {
        cfg.get_mut::<MotorConfig>().mincommand = 1000;
    }
    if protocol == MOTOR_PROTOCOL_PWM
        && cfg.get_mut::<MotorConfig>().dev_motorPwmRate > BRUSHLESS_MOTORS_PWM_RATE
    {
        cfg.get_mut::<MotorConfig>().dev_motorPwmRate = BRUSHLESS_MOTORS_PWM_RATE;
    }

    if protocol == MOTOR_PROTOCOL_PROSHOT1000
        && cfg.get_mut::<MotorConfig>().dev_useDshotTelemetry != 0
        && cfg.get_mut::<MotorConfig>().dev_useDshotBitbang == DSHOT_BITBANG_ON
    {
        cfg.get_mut::<MotorConfig>().dev_useDshotBitbang = DSHOT_BITBANG_AUTO;
    }

    {
        let beeper = cfg.get_mut::<BeeperConfig>();
        if (beeper.beeper_off_flags & !BEEPER_ALLOWED_MODES) != 0 {
            beeper.beeper_off_flags = 0;
        }
        if (beeper.dshotBeaconOffFlags & !DSHOT_BEACON_ALLOWED_MODES) != 0 {
            beeper.dshotBeaconOffFlags = DEFAULT_DSHOT_BEACON_OFF_FLAGS;
        }
        if beeper.dshotBeaconTone < DSHOT_CMD_BEACON1 || beeper.dshotBeaconTone > DSHOT_CMD_BEACON5
        {
            beeper.dshotBeaconTone = DSHOT_CMD_BEACON1;
        }
    }

    let dshot = is_dshot(protocol);
    // If using DSHOT protocol disable unsynched PWM as it's meaningless
    if dshot && cfg.get_mut::<MotorConfig>().dev_useContinuousUpdate != 0 {
        cfg.get_mut::<MotorConfig>().dev_useContinuousUpdate = 0;
    }

    // `useDshotTelemetry` fällt weg, wenn kein DShot, oder Bitbang aus
    // (0) und zugleich Burst an (1) oder N-Kanal.
    let motor = cfg.get_mut::<MotorConfig>();
    if motor.dev_useDshotTelemetry != 0
        && (!dshot
            || (motor.dev_useDshotBitbang == DSHOT_BITBANG_OFF
                && (motor.dev_useBurstDshot == DSHOT_DMAR_ON || n_channel)))
    {
        motor.dev_useDshotTelemetry = 0;
    }
}
