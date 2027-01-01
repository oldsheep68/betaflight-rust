// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro.h

/// C: src/main/sensors/gyro.h:157 (gyroConfig_t)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GyroConfig {
    pub movement_calibration_threshold: u8,
    pub hardware_lpf: u8,
    pub high_fsr: u8,
    pub lpf1_static_hz: u16,
    pub lpf2_static_hz: u16,
    pub soft_notch_hz_1: u16,
    pub soft_notch_cutoff_1: u16,
    pub soft_notch_hz_2: u16,
    pub soft_notch_cutoff_2: u16,
    pub offset_yaw: i16,
    pub check_overflow: u8,
    pub lpf1_type: u8,
    pub lpf2_type: u8,
    pub yaw_spin_recovery: u8,
    pub yaw_spin_threshold: i16,
    pub calibration_duration: u16,
    pub lpf1_dyn_min_hz: u16,
    pub lpf1_dyn_max_hz: u16,
    pub filter_debug_axis: u8,
    pub gyros_detected: u8,
    pub lpf1_dyn_expo: u8,
    pub simplified_gyro_filter: u8,
    pub simplified_gyro_filter_multiplier: u8,
    pub enabled_bitmask: u8,
}

impl GyroConfig {
    /// C: src/main/sensors/gyro.h:157 (gyroConfig_t, PG 10)
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < 36 {
            return None;
        }
        Some(Self {
            movement_calibration_threshold: byte_at(b, 0)?,
            hardware_lpf: byte_at(b, 1)?,
            high_fsr: byte_at(b, 2)?,
            lpf1_static_hz: u16_le(b, 4)?,
            lpf2_static_hz: u16_le(b, 6)?,
            soft_notch_hz_1: u16_le(b, 8)?,
            soft_notch_cutoff_1: u16_le(b, 10)?,
            soft_notch_hz_2: u16_le(b, 12)?,
            soft_notch_cutoff_2: u16_le(b, 14)?,
            offset_yaw: i16_le(b, 16)?,
            check_overflow: byte_at(b, 18)?,
            lpf1_type: byte_at(b, 19)?,
            lpf2_type: byte_at(b, 20)?,
            yaw_spin_recovery: byte_at(b, 21)?,
            yaw_spin_threshold: i16_le(b, 22)?,
            calibration_duration: u16_le(b, 24)?,
            lpf1_dyn_min_hz: u16_le(b, 26)?,
            lpf1_dyn_max_hz: u16_le(b, 28)?,
            filter_debug_axis: byte_at(b, 30)?,
            gyros_detected: byte_at(b, 31)?,
            lpf1_dyn_expo: byte_at(b, 32)?,
            simplified_gyro_filter: byte_at(b, 33)?,
            simplified_gyro_filter_multiplier: byte_at(b, 34)?,
            enabled_bitmask: byte_at(b, 35)?,
        })
    }
}

/// C: src/main/pg/gyrodev.h:32 (gyroDeviceConfig_t)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GyroDeviceConfig {
    pub index: u8,
    pub bus_type: u8,
    pub spi_bus: u8,
    pub csn_tag: u8,
    pub i2c_bus: u8,
    pub i2c_address: u8,
    pub exti_tag: u8,
    pub alignment: u8,
    pub custom_alignment: [i16; 3],
    pub clk_in_tag: u8,
}

impl GyroDeviceConfig {
    /// C: src/main/pg/gyrodev.h:32 (gyroDeviceConfig_t, PG 540)
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < 16 {
            return None;
        }
        Some(Self {
            index: byte_at(b, 0)?,
            bus_type: byte_at(b, 1)?,
            spi_bus: byte_at(b, 2)?,
            csn_tag: byte_at(b, 3)?,
            i2c_bus: byte_at(b, 4)?,
            i2c_address: byte_at(b, 5)?,
            exti_tag: byte_at(b, 6)?,
            alignment: byte_at(b, 7)?,
            custom_alignment: i16_triplet(b, 8)?,
            clk_in_tag: byte_at(b, 14)?,
        })
    }
}

/// C: src/main/sensors/acceleration.h:93 (accelerometerConfig_t)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AccelerometerConfig {
    pub lpf_hz: u16,
    pub hardware: u8,
    pub high_fsr: bool,
    pub zero: [i16; 3],
    pub calibration_completed: i16,
    pub trims: [i16; 2],
}

impl AccelerometerConfig {
    /// C: src/main/sensors/acceleration.h:93 (accelerometerConfig_t, PG 35)
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < 16 {
            return None;
        }
        Some(Self {
            lpf_hz: u16_le(b, 0)?,
            hardware: byte_at(b, 2)?,
            high_fsr: byte_at(b, 3)? != 0,
            zero: i16_triplet(b, 4)?,
            calibration_completed: i16_le(b, 10)?,
            trims: i16_pair(b, 12)?,
        })
    }

    /// C: src/main/sensors/acceleration.h:93 (accelerometerConfig_t, PG 35)
    pub fn write_to(&self, b: &mut [u8]) -> bool {
        if b.len() < 16 {
            return false;
        }
        let Some(z0) = self.zero.first().copied() else {
            return false;
        };
        let Some(z1) = self.zero.get(1).copied() else {
            return false;
        };
        let Some(z2) = self.zero.get(2).copied() else {
            return false;
        };
        let Some(t0) = self.trims.first().copied() else {
            return false;
        };
        let Some(t1) = self.trims.get(1).copied() else {
            return false;
        };
        write_u16_le(b, 0, self.lpf_hz);
        write_byte(b, 2, self.hardware);
        write_byte(b, 3, u8::from(self.high_fsr));
        write_i16_le(b, 4, z0);
        write_i16_le(b, 6, z1);
        write_i16_le(b, 8, z2);
        write_i16_le(b, 10, self.calibration_completed);
        write_i16_le(b, 12, t0);
        write_i16_le(b, 14, t1);
        true
    }
}

/// C: src/main/sensors/boardalignment.h:32 (boardAlignment_t, PG 2)
pub fn board_alignment_degrees(b: &[u8]) -> Option<[i32; 3]> {
    if b.len() < 12 {
        return None;
    }
    Some([i32_le(b, 0)?, i32_le(b, 4)?, i32_le(b, 8)?])
}

/// C: src/main/sensors/gyro.h:157 (gyroConfig_t)
fn byte_at(b: &[u8], offset: usize) -> Option<u8> {
    b.get(offset).copied()
}

/// C: src/main/sensors/gyro.h:157 (gyroConfig_t)
fn u16_le(b: &[u8], offset: usize) -> Option<u16> {
    let lo = byte_at(b, offset)?;
    let hi = byte_at(b, offset + 1)?;
    Some(u16::from_le_bytes([lo, hi]))
}

/// C: src/main/sensors/gyro.h:157 (gyroConfig_t)
fn i16_le(b: &[u8], offset: usize) -> Option<i16> {
    let lo = byte_at(b, offset)?;
    let hi = byte_at(b, offset + 1)?;
    Some(i16::from_le_bytes([lo, hi]))
}

/// C: src/main/sensors/boardalignment.h:32 (boardAlignment_t)
fn i32_le(b: &[u8], offset: usize) -> Option<i32> {
    let bytes = [
        byte_at(b, offset)?,
        byte_at(b, offset + 1)?,
        byte_at(b, offset + 2)?,
        byte_at(b, offset + 3)?,
    ];
    Some(i32::from_le_bytes(bytes))
}

/// C: src/main/pg/gyrodev.h:32 (gyroDeviceConfig_t)
fn i16_triplet(b: &[u8], offset: usize) -> Option<[i16; 3]> {
    Some([
        i16_le(b, offset)?,
        i16_le(b, offset + 2)?,
        i16_le(b, offset + 4)?,
    ])
}

/// C: src/main/sensors/acceleration.h:93 (accelerometerConfig_t)
fn i16_pair(b: &[u8], offset: usize) -> Option<[i16; 2]> {
    Some([i16_le(b, offset)?, i16_le(b, offset + 2)?])
}

/// C: src/main/sensors/acceleration.h:93 (accelerometerConfig_t)
fn write_byte(b: &mut [u8], offset: usize, value: u8) {
    if let Some(slot) = b.get_mut(offset) {
        *slot = value;
    }
}

/// C: src/main/sensors/acceleration.h:93 (accelerometerConfig_t)
fn write_u16_le(b: &mut [u8], offset: usize, value: u16) {
    let bytes = value.to_le_bytes();
    if let Some(slot) = b.get_mut(offset) {
        *slot = bytes[0];
    }
    if let Some(slot) = b.get_mut(offset + 1) {
        *slot = bytes[1];
    }
}

/// C: src/main/sensors/acceleration.h:93 (accelerometerConfig_t)
fn write_i16_le(b: &mut [u8], offset: usize, value: i16) {
    let bytes = value.to_le_bytes();
    if let Some(slot) = b.get_mut(offset) {
        *slot = bytes[0];
    }
    if let Some(slot) = b.get_mut(offset + 1) {
        *slot = bytes[1];
    }
}
