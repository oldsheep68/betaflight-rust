// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_bmi270.c

use bf_drivers::bmi270::{detect, init};
use bf_drivers::bmi270_config::BMI270_CONFIG;
use bf_oracle::mock_bus::{MockBus, Op};

fn bus_with_dummy() -> MockBus {
    let mut bus = MockBus::new();
    bus.dummy = 1;
    bus
}

fn expected_detect_log() -> Vec<Op> {
    vec![
        Op::Cs(false),
        Op::DelayUs(1000),
        Op::Cs(true),
        Op::DelayUs(10000),
        Op::Read(0x00, 2),
    ]
}

fn expected_init_log(gyro_conf: u8) -> Vec<Op> {
    vec![
        Op::Write(0x7E, 0xB6),
        Op::DelayUs(100_000),
        Op::Cs(false),
        Op::DelayUs(1000),
        Op::Cs(true),
        Op::DelayUs(10000),
        Op::Write(0x7C, 0x00),
        Op::DelayUs(1000),
        Op::Write(0x59, 0x00),
        Op::DelayUs(1000),
        Op::WriteMany(0x5E, BMI270_CONFIG.to_vec()),
        Op::DelayUs(10_000),
        Op::Write(0x59, 0x01),
        Op::DelayUs(1000),
        Op::Write(0x40, 0x9B),
        Op::DelayUs(1000),
        Op::Write(0x41, 0x03),
        Op::DelayUs(1000),
        Op::Write(0x42, gyro_conf),
        Op::DelayUs(1000),
        Op::Write(0x43, 0x08),
        Op::DelayUs(1000),
        Op::Write(0x58, 0x04),
        Op::DelayUs(1000),
        Op::Write(0x53, 0x0A),
        Op::DelayUs(1000),
        Op::Write(0x7C, 0x02),
        Op::DelayUs(1000),
        Op::Write(0x7D, 0x0E),
        Op::DelayUs(1000),
        Op::Clock(10_000_000),
    ]
}

#[test]
fn detect_protocol_correct_id() {
    let mut bus = bus_with_dummy();
    bus.set(0, 0x00, 0x24);
    assert!(detect(&mut bus));
    assert_eq!(bus.log, expected_detect_log());
}

#[test]
fn detect_wrong_id() {
    for wrong_id in [0x00, 0x23, 0x25, 0xFF] {
        let mut bus = bus_with_dummy();
        bus.set(0, 0x00, wrong_id);
        assert!(!detect(&mut bus), "Kennung {wrong_id:#x}");
        assert_eq!(bus.log, expected_detect_log(), "Kennung {wrong_id:#x}");
    }
}

#[test]
fn init_protocol_filter_0() {
    let mut bus = bus_with_dummy();
    init(&mut bus, 0);
    assert_eq!(bus.log, expected_init_log(0xCD));
}

#[test]
fn init_filters_0_to_4() {
    let cases: [(u8, u8); 5] = [(0, 0xCD), (1, 0xDD), (2, 0xED), (3, 0xED), (4, 0xCD)];
    for (hardware_lpf, gyro_conf) in cases {
        let mut bus = bus_with_dummy();
        init(&mut bus, hardware_lpf);
        assert_eq!(
            bus.log,
            expected_init_log(gyro_conf),
            "hardware_lpf {hardware_lpf}"
        );
    }
}

#[test]
fn init_config_block_length_and_bytes() {
    let mut bus = bus_with_dummy();
    init(&mut bus, 0);

    let write_many: Vec<&Op> = bus
        .log
        .iter()
        .filter(|op| matches!(op, Op::WriteMany(..)))
        .collect();
    assert_eq!(write_many.len(), 1, "genau ein Datenblock");

    let Op::WriteMany(reg, data) = write_many[0] else {
        unreachable!("geprüft: nur WriteMany");
    };
    assert_eq!(*reg, 0x5E);
    assert_eq!(data.len(), 328);
    assert_eq!(data.first(), Some(&0xC8));
    assert_eq!(data.last(), Some(&0x6F));
    assert_eq!(*data, BMI270_CONFIG.to_vec());
}
