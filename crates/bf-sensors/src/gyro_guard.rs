// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro.c

use crate::gyro_config::GyroConfig;

/// C: src/main/sensors/gyro.c:107 (`GYRO_OVERFLOW_TRIGGER_THRESHOLD`)
const GYRO_OVERFLOW_TRIGGER_THRESHOLD: f32 = 31980.0;
/// C: src/main/sensors/gyro.c:108 (`GYRO_OVERFLOW_RESET_THRESHOLD`)
const GYRO_OVERFLOW_RESET_THRESHOLD: f32 = 30340.0;
/// C: src/main/sensors/gyro.h:48 (`YAW_SPIN_RECOVERY_THRESHOLD_MIN`)
const YAW_SPIN_RECOVERY_THRESHOLD_MIN: i32 = 500;
/// C: src/main/sensors/gyro.h:49 (`YAW_SPIN_RECOVERY_THRESHOLD_MAX`)
const YAW_SPIN_RECOVERY_THRESHOLD_MAX: i32 = 1950;
/// C: src/main/sensors/gyro.h:147 (`YAW_SPIN_RECOVERY_OFF`)
const YAW_SPIN_RECOVERY_OFF: u8 = 0;
/// C: src/main/sensors/gyro.h:148 (`YAW_SPIN_RECOVERY_ON`)
const YAW_SPIN_RECOVERY_ON: u8 = 1;
/// C: src/main/sensors/gyro.h:149 (`YAW_SPIN_RECOVERY_AUTO`)
const YAW_SPIN_RECOVERY_AUTO: u8 = 2;
/// C: src/main/drivers/accgyro/accgyro_mpu.h:194 (`GYRO_OVERFLOW_X`)
const GYRO_OVERFLOW_X: u8 = 0x01;
/// C: src/main/drivers/accgyro/accgyro_mpu.h:195 (`GYRO_OVERFLOW_Y`)
const GYRO_OVERFLOW_Y: u8 = 0x02;
/// C: src/main/drivers/accgyro/accgyro_mpu.h:196 (`GYRO_OVERFLOW_Z`)
const GYRO_OVERFLOW_Z: u8 = 0x04;

/// C: src/main/sensors/gyro.c:271 (`gyroSlewLimiter`) und
/// src/main/sensors/gyro_init.c:275 (`gyroInitSlewLimiter`)
#[derive(Clone, Copy, Debug, Default)]
pub struct SlewLimiter {
    previous: [i16; 3],
}

impl SlewLimiter {
    /// C: src/main/sensors/gyro_init.c:275 (`gyroInitSlewLimiter`)
    pub const fn new() -> Self {
        Self { previous: [0; 3] }
    }

    /// C: src/main/sensors/gyro.c:271 (`gyroSlewLimiter`)
    /// `active` ist genau dann wahr, wenn weder `checkOverflow` gesetzt
    /// noch ein eingebauter Überlaufschutz vorhanden ist.
    pub fn apply(&mut self, axis: usize, raw: i16, active: bool) -> i32 {
        let ret = raw as i32;
        if !active {
            return ret;
        }
        let Some(previous) = self.previous.get(axis).copied() else {
            return ret;
        };
        if (ret - previous as i32).unsigned_abs() > 1 << 14 {
            // Große Änderung: als Überlauf ansehen und den alten Wert
            // zurückgeben; `previous` bleibt unverändert.
            return previous as i32;
        }
        if let Some(slot) = self.previous.get_mut(axis) {
            *slot = raw;
        }
        ret
    }
}

/// C: src/main/sensors/gyro.c:64-69 (Überlauf- und Gierspin-Zustand),
/// 289 (`handleOverflow`), 311 (`checkForOverflow`), 352 (`handleYawSpin`),
/// 366 (`checkForYawSpin`) und 710 (`initYawSpinRecovery`)
pub struct SpinGuard {
    check_overflow: u8,
    has_overflow_protection: bool,
    overflow_axis_mask: u8,
    scale: f32,
    overflow_detected: bool,
    overflow_time_us: u32,
    yaw_spin_enabled: bool,
    yaw_spin_threshold: i32,
    yaw_spin_detected: bool,
    yaw_spin_time_us: u32,
}

impl SpinGuard {
    /// C: src/main/sensors/gyro_init.c:642 (`gyroInit`: Achsmaske aus
    /// `checkOverflow`) und src/main/sensors/gyro.c:710
    /// (`initYawSpinRecovery`).
    pub fn new(
        config: &GyroConfig,
        has_overflow_protection: bool,
        max_yaw_rate: i32,
        scale: f32,
    ) -> Self {
        // 1 = nur Gieren (Z), 2 = alle Achsen, sonst keine Maske.
        let overflow_axis_mask = match config.check_overflow {
            1 => GYRO_OVERFLOW_Z,
            2 => GYRO_OVERFLOW_X | GYRO_OVERFLOW_Y | GYRO_OVERFLOW_Z,
            _ => 0,
        };
        let (yaw_spin_enabled, yaw_spin_threshold) = match config.yaw_spin_recovery {
            YAW_SPIN_RECOVERY_ON => (true, config.yaw_spin_threshold as i32),
            YAW_SPIN_RECOVERY_AUTO => {
                let overshoot_allowance = core::cmp::max(max_yaw_rate / 4, 200);
                (
                    true,
                    (max_yaw_rate + overshoot_allowance).clamp(
                        YAW_SPIN_RECOVERY_THRESHOLD_MIN,
                        YAW_SPIN_RECOVERY_THRESHOLD_MAX,
                    ),
                )
            }
            YAW_SPIN_RECOVERY_OFF => (false, YAW_SPIN_RECOVERY_THRESHOLD_MAX),
            _ => (false, YAW_SPIN_RECOVERY_THRESHOLD_MAX),
        };
        Self {
            check_overflow: config.check_overflow,
            has_overflow_protection,
            overflow_axis_mask,
            scale,
            overflow_detected: false,
            overflow_time_us: 0,
            yaw_spin_enabled,
            yaw_spin_threshold,
            yaw_spin_detected: false,
            yaw_spin_time_us: 0,
        }
    }

    /// C: src/main/sensors/gyro.c:528-536 (`gyroFiltering`):
    /// Überlaufprüfung nur bei `checkOverflow != 0` und ohne eingebauten
    /// Schutz, danach Gierspin, wenn aktiviert.
    pub fn update(&mut self, now_us: u32, filtered: &[f32; 3]) {
        if self.check_overflow != 0 && !self.has_overflow_protection {
            self.check_for_overflow(now_us, filtered);
        }
        if self.yaw_spin_enabled {
            self.check_for_yaw_spin(now_us, filtered);
        }
    }

    /// C: src/main/sensors/gyro.c:645 (`gyroOverflowDetected`)
    pub fn overflow_detected(&self) -> bool {
        self.overflow_detected
    }

    /// C: src/main/sensors/gyro.c:652 (`gyroYawSpinDetected`)
    pub fn yaw_spin_detected(&self) -> bool {
        self.yaw_spin_detected
    }

    /// C: src/main/sensors/gyro.c:289 (`handleOverflow`)
    fn handle_overflow(&mut self, now_us: u32, filtered: &[f32; 3]) {
        let reset_rate = GYRO_OVERFLOW_RESET_THRESHOLD * self.scale;
        if libm::fabsf(axis_value(filtered, 0)) < reset_rate
            && libm::fabsf(axis_value(filtered, 1)) < reset_rate
            && libm::fabsf(axis_value(filtered, 2)) < reset_rate
        {
            // Erst nach mehr als 50 ms aufeinanderfolgender OK-Werte auf
            // allen Achsen gilt der Überlauf als beendet.
            if now_us.wrapping_sub(self.overflow_time_us) as i32 > 50000 {
                self.overflow_detected = false;
            }
        } else {
            self.overflow_time_us = now_us;
        }
    }

    /// C: src/main/sensors/gyro.c:311 (`checkForOverflow`)
    fn check_for_overflow(&mut self, now_us: u32, filtered: &[f32; 3]) {
        if self.overflow_detected {
            self.handle_overflow(now_us, filtered);
            return;
        }
        let trigger_rate = GYRO_OVERFLOW_TRIGGER_THRESHOLD * self.scale;
        let mut overflow_check = 0u8;
        if libm::fabsf(axis_value(filtered, 0)) > trigger_rate {
            overflow_check |= GYRO_OVERFLOW_X;
        }
        if libm::fabsf(axis_value(filtered, 1)) > trigger_rate {
            overflow_check |= GYRO_OVERFLOW_Y;
        }
        if libm::fabsf(axis_value(filtered, 2)) > trigger_rate {
            overflow_check |= GYRO_OVERFLOW_Z;
        }
        if overflow_check & self.overflow_axis_mask != 0 {
            self.overflow_detected = true;
            self.overflow_time_us = now_us;
            self.yaw_spin_detected = false;
        }
    }

    /// C: src/main/sensors/gyro.c:352 (`handleYawSpin`)
    fn handle_yaw_spin(&mut self, now_us: u32, filtered: &[f32; 3]) {
        let reset_rate = self.yaw_spin_threshold as f32 - 100.0;
        if libm::fabsf(axis_value(filtered, 2)) < reset_rate {
            if now_us.wrapping_sub(self.yaw_spin_time_us) as i32 > 20000 {
                self.yaw_spin_detected = false;
            }
        } else {
            self.yaw_spin_time_us = now_us;
        }
    }

    /// C: src/main/sensors/gyro.c:366 (`checkForYawSpin`)
    fn check_for_yaw_spin(&mut self, now_us: u32, filtered: &[f32; 3]) {
        if self.overflow_detected {
            self.yaw_spin_detected = false;
            return;
        }
        if self.yaw_spin_detected {
            self.handle_yaw_spin(now_us, filtered);
        } else if (axis_value(filtered, 2) as i32).unsigned_abs() as i64
            > self.yaw_spin_threshold as i64
        {
            self.yaw_spin_detected = true;
            self.yaw_spin_time_us = now_us;
        }
    }
}

/// C: src/main/sensors/gyro.c:289, 311, 352, 366 (Achsen X, Y, Z)
fn axis_value(filtered: &[f32; 3], axis: usize) -> f32 {
    filtered.get(axis).copied().unwrap_or(0.0)
}
