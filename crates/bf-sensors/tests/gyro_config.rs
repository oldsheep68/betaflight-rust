// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/gyro.h

use bf_config::gen_defaults::BASE_DEFAULTS;
use bf_sensors::gyro_config::{
    board_alignment_degrees, AccelerometerConfig, GyroConfig, GyroDeviceConfig,
};

fn put_u16(b: &mut [u8], offset: usize, value: u16) {
    let bytes = value.to_le_bytes();
    b[offset] = bytes[0];
    b[offset + 1] = bytes[1];
}

fn put_i16(b: &mut [u8], offset: usize, value: i16) {
    let bytes = value.to_le_bytes();
    b[offset] = bytes[0];
    b[offset + 1] = bytes[1];
}

fn put_i32(b: &mut [u8], offset: usize, value: i32) {
    let bytes = value.to_le_bytes();
    b[offset] = bytes[0];
    b[offset + 1] = bytes[1];
    b[offset + 2] = bytes[2];
    b[offset + 3] = bytes[3];
}

#[test]
fn gyro_from_base_defaults_group_10() {
    let (_, bytes) = BASE_DEFAULTS
        .iter()
        .find(|(pgn, _)| *pgn == 10)
        .expect("BASE_DEFAULTS contains group 10");
    let config = GyroConfig::from_bytes(bytes).expect("group 10 has 36 bytes");
    assert_eq!(config.lpf1_static_hz, 250);
    assert_eq!(config.lpf2_static_hz, 500);
    assert_eq!(config.check_overflow, 2);
    assert_eq!(config.yaw_spin_recovery, 2);
    assert_eq!(config.yaw_spin_threshold, 1950);
    assert_eq!(config.calibration_duration, 125);
    assert_eq!(config.lpf1_dyn_min_hz, 250);
    assert_eq!(config.lpf1_dyn_max_hz, 500);
    assert_eq!(config.lpf1_dyn_expo, 5);
    assert_eq!(config.enabled_bitmask, 1);
    assert_eq!(config.movement_calibration_threshold, 0x30);
    assert_eq!(config.offset_yaw, 0);
    assert_eq!(config.simplified_gyro_filter, 1);
    assert_eq!(config.simplified_gyro_filter_multiplier, 100);
}

#[test]
fn gyro_each_field_changes_only_that_field() {
    // Byte fields.
    for (offset, value) in [
        (0u8, 0x11u8),
        (1, 0x22),
        (2, 0x33),
        (18, 0x44),
        (19, 0x55),
        (20, 0x66),
        (21, 0x77),
        (30, 0x88),
        (31, 0x99),
        (32, 0xaa),
        (33, 0xbb),
        (34, 0xcc),
        (35, 0xdd),
    ] {
        let mut bytes = vec![0u8; 36];
        bytes[offset as usize] = value;
        let parsed = GyroConfig::from_bytes(&bytes).expect("36 bytes are enough");
        assert_eq!(parsed, GyroConfig::default().with_byte(offset, value));
    }
    // u16 fields.
    for (offset, value) in [
        (4usize, 0x1234u16),
        (6, 0x2345),
        (8, 0x3456),
        (10, 0x4567),
        (12, 0x5678),
        (14, 0x6789),
        (24, 0x789a),
        (26, 0x89ab),
        (28, 0x9abc),
    ] {
        let mut bytes = vec![0u8; 36];
        put_u16(&mut bytes, offset, value);
        let parsed = GyroConfig::from_bytes(&bytes).expect("36 bytes are enough");
        assert_eq!(parsed, GyroConfig::default().with_u16(offset, value));
    }
    // i16 fields.
    for (offset, value) in [(16usize, -1234i16), (22, -1950)] {
        let mut bytes = vec![0u8; 36];
        put_i16(&mut bytes, offset, value);
        let parsed = GyroConfig::from_bytes(&bytes).expect("36 bytes are enough");
        assert_eq!(parsed, GyroConfig::default().with_i16(offset, value));
    }
    // Padding byte 3 must not affect any field.
    let mut bytes = vec![0u8; 36];
    bytes[3] = 0xff;
    assert_eq!(
        GyroConfig::from_bytes(&bytes).expect("36 bytes are enough"),
        GyroConfig::default()
    );
}

trait WithByte {
    fn with_byte(self, offset: u8, value: u8) -> Self;
    fn with_u16(self, offset: usize, value: u16) -> Self;
    fn with_i16(self, offset: usize, value: i16) -> Self;
}

impl WithByte for GyroConfig {
    fn with_byte(mut self, offset: u8, value: u8) -> Self {
        match offset {
            0 => self.movement_calibration_threshold = value,
            1 => self.hardware_lpf = value,
            2 => self.high_fsr = value,
            18 => self.check_overflow = value,
            19 => self.lpf1_type = value,
            20 => self.lpf2_type = value,
            21 => self.yaw_spin_recovery = value,
            30 => self.filter_debug_axis = value,
            31 => self.gyros_detected = value,
            32 => self.lpf1_dyn_expo = value,
            33 => self.simplified_gyro_filter = value,
            34 => self.simplified_gyro_filter_multiplier = value,
            35 => self.enabled_bitmask = value,
            _ => {}
        }
        self
    }
    fn with_u16(mut self, offset: usize, value: u16) -> Self {
        match offset {
            4 => self.lpf1_static_hz = value,
            6 => self.lpf2_static_hz = value,
            8 => self.soft_notch_hz_1 = value,
            10 => self.soft_notch_cutoff_1 = value,
            12 => self.soft_notch_hz_2 = value,
            14 => self.soft_notch_cutoff_2 = value,
            24 => self.calibration_duration = value,
            26 => self.lpf1_dyn_min_hz = value,
            28 => self.lpf1_dyn_max_hz = value,
            _ => {}
        }
        self
    }
    fn with_i16(mut self, offset: usize, value: i16) -> Self {
        match offset {
            16 => self.offset_yaw = value,
            22 => self.yaw_spin_threshold = value,
            _ => {}
        }
        self
    }
}

#[test]
fn gyro_too_short_is_none() {
    assert_eq!(GyroConfig::from_bytes(&[]), None);
    assert_eq!(GyroConfig::from_bytes(&[0u8; 35]), None);
    assert!(GyroConfig::from_bytes(&[0u8; 37]).is_some());
}

#[test]
fn gyro_device_jhef405pro() {
    // Bytes: 0002012c00002d020000000084030000
    let bytes = [
        0x00, 0x02, 0x01, 0x2c, 0x00, 0x00, 0x2d, 0x02, 0x00, 0x00, 0x00, 0x00, 0x84, 0x03, 0x00,
        0x00,
    ];
    let config = GyroDeviceConfig::from_bytes(&bytes).expect("16 bytes are enough");
    assert_eq!(config.index, 0);
    assert_eq!(config.bus_type, 2);
    assert_eq!(config.spi_bus, 1);
    assert_eq!(config.csn_tag, 0x2c);
    assert_eq!(config.i2c_bus, 0);
    assert_eq!(config.i2c_address, 0);
    assert_eq!(config.exti_tag, 0x2d);
    assert_eq!(config.alignment, 2);
    assert_eq!(config.custom_alignment, [0, 0, 900]);
    assert_eq!(config.clk_in_tag, 0);
}

#[test]
fn gyro_device_each_field_changes_only_that_field() {
    for (offset, value) in [
        (0usize, 0x11u8),
        (1, 0x22),
        (2, 0x33),
        (3, 0x44),
        (4, 0x55),
        (5, 0x66),
        (6, 0x77),
        (7, 0x88),
        (14, 0x99),
    ] {
        let mut bytes = vec![0u8; 16];
        bytes[offset] = value;
        let parsed = GyroDeviceConfig::from_bytes(&bytes).expect("16 bytes are enough");
        assert_eq!(parsed, GyroDeviceConfig::default().with_byte(offset, value));
    }
    for (offset, value, index) in [(8usize, -111i16, 0usize), (10, -222, 1), (12, 900, 2)] {
        let mut bytes = vec![0u8; 16];
        put_i16(&mut bytes, offset, value);
        let parsed = GyroDeviceConfig::from_bytes(&bytes).expect("16 bytes are enough");
        assert_eq!(parsed.custom_alignment[index], value, "offset {offset}");
        let mut expected = GyroDeviceConfig::default();
        expected.custom_alignment[index] = value;
        assert_eq!(parsed, expected);
    }
    assert_eq!(GyroDeviceConfig::from_bytes(&[0u8; 15]), None);
    assert_eq!(GyroDeviceConfig::from_bytes(&[]), None);
    // Byte 15 is padding.
    let mut bytes = vec![0u8; 16];
    bytes[15] = 0xff;
    assert_eq!(
        GyroDeviceConfig::from_bytes(&bytes).expect("16 bytes are enough"),
        GyroDeviceConfig::default()
    );
}

trait DeviceWithByte {
    fn with_byte(self, offset: usize, value: u8) -> Self;
}

impl DeviceWithByte for GyroDeviceConfig {
    fn with_byte(mut self, offset: usize, value: u8) -> Self {
        match offset {
            0 => self.index = value,
            1 => self.bus_type = value,
            2 => self.spi_bus = value,
            3 => self.csn_tag = value,
            4 => self.i2c_bus = value,
            5 => self.i2c_address = value,
            6 => self.exti_tag = value,
            7 => self.alignment = value,
            14 => self.clk_in_tag = value,
            _ => {}
        }
        self
    }
}

#[test]
fn accelerometer_each_field_changes_only_that_field() {
    let mut bytes = vec![0u8; 16];
    put_u16(&mut bytes, 0, 0x1234);
    let parsed = AccelerometerConfig::from_bytes(&bytes).expect("16 bytes are enough");
    assert_eq!(parsed.lpf_hz, 0x1234);
    assert_eq!(
        parsed,
        AccelerometerConfig {
            lpf_hz: 0x1234,
            ..Default::default()
        }
    );

    let mut bytes = vec![0u8; 16];
    bytes[2] = 0x22;
    let parsed = AccelerometerConfig::from_bytes(&bytes).expect("16 bytes are enough");
    assert_eq!(parsed.hardware, 0x22);
    assert_eq!(
        parsed,
        AccelerometerConfig {
            hardware: 0x22,
            ..Default::default()
        }
    );

    let mut bytes = vec![0u8; 16];
    bytes[3] = 1;
    let parsed = AccelerometerConfig::from_bytes(&bytes).expect("16 bytes are enough");
    assert!(parsed.high_fsr);
    assert_eq!(
        parsed,
        AccelerometerConfig {
            high_fsr: true,
            ..Default::default()
        }
    );

    for (offset, value, index) in [(4usize, -111i16, 0usize), (6, -222, 1), (8, 333, 2)] {
        let mut bytes = vec![0u8; 16];
        put_i16(&mut bytes, offset, value);
        let parsed = AccelerometerConfig::from_bytes(&bytes).expect("16 bytes are enough");
        assert_eq!(parsed.zero[index], value, "offset {offset}");
        let mut expected = AccelerometerConfig::default();
        expected.zero[index] = value;
        assert_eq!(parsed, expected);
    }

    let mut bytes = vec![0u8; 16];
    put_i16(&mut bytes, 10, -444);
    let parsed = AccelerometerConfig::from_bytes(&bytes).expect("16 bytes are enough");
    assert_eq!(parsed.calibration_completed, -444);
    assert_eq!(
        parsed,
        AccelerometerConfig {
            calibration_completed: -444,
            ..Default::default()
        }
    );

    for (offset, value, index) in [(12usize, -555i16, 0usize), (14, 666, 1)] {
        let mut bytes = vec![0u8; 16];
        put_i16(&mut bytes, offset, value);
        let parsed = AccelerometerConfig::from_bytes(&bytes).expect("16 bytes are enough");
        assert_eq!(parsed.trims[index], value, "offset {offset}");
        let mut expected = AccelerometerConfig::default();
        expected.trims[index] = value;
        assert_eq!(parsed, expected);
    }

    assert_eq!(AccelerometerConfig::from_bytes(&[0u8; 15]), None);
    assert_eq!(AccelerometerConfig::from_bytes(&[]), None);
}

#[test]
fn accelerometer_write_to_round_trip_and_padding() {
    let config = AccelerometerConfig {
        lpf_hz: 0x1234,
        hardware: 0x22,
        high_fsr: true,
        zero: [-111, -222, 333],
        calibration_completed: -444,
        trims: [-555, 666],
    };
    let mut buffer = vec![0xaa; 20];
    assert!(config.write_to(&mut buffer));
    // Bytes beyond the 16-byte struct stay untouched.
    assert_eq!(&buffer[16..], &[0xaa, 0xaa, 0xaa, 0xaa]);
    // The 16 struct bytes round-trip through from_bytes.
    let parsed = AccelerometerConfig::from_bytes(&buffer).expect("16 bytes are enough");
    assert_eq!(parsed, config);
    assert_eq!(buffer[0..2], 0x1234u16.to_le_bytes());
    assert_eq!(buffer[2], 0x22);
    assert_eq!(buffer[3], 1);
    assert_eq!(buffer[4..6], (-111i16).to_le_bytes());
    assert_eq!(buffer[12..14], (-555i16).to_le_bytes());

    let zero = AccelerometerConfig::default();
    let mut buffer = vec![0xaa; 16];
    assert!(zero.write_to(&mut buffer));
    assert_eq!(buffer, vec![0u8; 16]);

    let mut short = vec![0xaa; 15];
    assert!(!config.write_to(&mut short));
    assert_eq!(short, vec![0xaa; 15]);
}

#[test]
fn board_alignment_each_axis_changes_only_that_axis() {
    for (offset, value, index) in [(0usize, -90i32, 0usize), (4, 45, 1), (8, 180, 2)] {
        let mut bytes = vec![0u8; 12];
        put_i32(&mut bytes, offset, value);
        let parsed = board_alignment_degrees(&bytes).expect("12 bytes are enough");
        assert_eq!(parsed[index], value, "offset {offset}");
        let mut expected = [0i32; 3];
        expected[index] = value;
        assert_eq!(parsed, expected);
    }
    let mut bytes = vec![0u8; 12];
    put_i32(&mut bytes, 0, -180);
    put_i32(&mut bytes, 4, 360);
    put_i32(&mut bytes, 8, -1);
    assert_eq!(board_alignment_degrees(&bytes), Some([-180, 360, -1]));
    assert_eq!(board_alignment_degrees(&[0u8; 11]), None);
    assert_eq!(board_alignment_degrees(&[]), None);
}
