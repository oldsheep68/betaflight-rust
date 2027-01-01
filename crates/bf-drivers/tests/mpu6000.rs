// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_mpu6000.c

use bf_drivers::imu::ImuKind;
use bf_drivers::mpu6000::{detect, init};
use bf_oracle::mock_bus::{MockBus, Op};

fn detect_log_with_product_id() -> Vec<Op> {
    vec![
        Op::Write(0x6B, 0x80),
        Op::DelayUs(100_000),
        Op::Write(0x68, 0x07),
        Op::DelayUs(100_000),
        Op::Read(0x75, 1),
        Op::DelayUs(1),
        Op::Read(0x0C, 1),
    ]
}

fn init_log() -> Vec<Op> {
    vec![
        Op::Write(0x6B, 0x03),
        Op::DelayUs(15),
        Op::Write(0x6A, 0x10),
        Op::DelayUs(15),
        Op::Write(0x6C, 0x00),
        Op::DelayUs(15),
        Op::Write(0x19, 0x00),
        Op::DelayUs(15),
        Op::Write(0x1B, 0x18),
        Op::DelayUs(15),
        Op::Write(0x1C, 0x18),
        Op::DelayUs(15),
        Op::Write(0x37, 0x10),
        Op::DelayUs(15),
        Op::Write(0x38, 0x01),
        Op::DelayUs(15),
        Op::Write(0x1A, 0x00),
        Op::DelayUs(1),
        Op::Clock(20_000_000),
        Op::Read(0x43, 6),
    ]
}

#[test]
fn detect_protocol_valid() {
    let mut bus = MockBus::new();
    bus.set(0, 0x75, 0x68);
    bus.set(0, 0x0C, 0x54);
    assert_eq!(detect(&mut bus), Some(ImuKind::Mpu6000));
    assert_eq!(bus.log, detect_log_with_product_id());
}

#[test]
fn detect_wrong_who_am_i_does_not_read_product_id() {
    let mut bus = MockBus::new();
    // Auch eine gültige Produktkennung darf nicht gelesen werden.
    bus.set(0, 0x75, 0x00);
    bus.set(0, 0x0C, 0x54);
    assert_eq!(detect(&mut bus), None);
    assert_eq!(
        bus.log,
        vec![
            Op::Write(0x6B, 0x80),
            Op::DelayUs(100_000),
            Op::Write(0x68, 0x07),
            Op::DelayUs(100_000),
            Op::Read(0x75, 1),
            Op::DelayUs(1),
        ]
    );
}

#[test]
fn detect_all_256_product_ids() {
    for product_id in 0u16..=255 {
        let mut bus = MockBus::new();
        bus.set(0, 0x75, 0x68);
        bus.set(0, 0x0C, product_id as u8);
        let expected = if (0x14..=0x18).contains(&product_id) || (0x54..=0x5A).contains(&product_id)
        {
            Some(ImuKind::Mpu6000)
        } else {
            None
        };
        assert_eq!(detect(&mut bus), expected, "Produkt-ID {product_id:#x}");
        assert_eq!(
            bus.log,
            detect_log_with_product_id(),
            "Produkt-ID {product_id:#x}"
        );
    }
}

#[test]
fn init_protocol() {
    let mut bus = MockBus::new();
    assert!(init(&mut bus, 0));
    assert_eq!(bus.log, init_log());
}

#[test]
fn init_hardware_lpf_does_not_change_protocol() {
    for hardware_lpf in [0, 1, 2, 3, 255] {
        let mut bus = MockBus::new();
        assert!(init(&mut bus, hardware_lpf));
        assert_eq!(bus.log, init_log(), "hardware_lpf {hardware_lpf}");
        assert_eq!(bus.get(0, 0x1A), 0x00);
    }
}

#[test]
fn init_fails_only_if_both_low_bytes_are_ff() {
    // Beide niederwertigen Bytes 0xFF: X low (0x44) und Y low (0x46).
    let mut bus = MockBus::new();
    bus.set(0, 0x44, 0xFF);
    bus.set(0, 0x46, 0xFF);
    assert!(!init(&mut bus, 0));
    assert_eq!(bus.log, init_log());

    // Nur X low 0xFF: kein Fehler.
    let mut bus = MockBus::new();
    bus.set(0, 0x44, 0xFF);
    assert!(init(&mut bus, 0));

    // Nur Y low 0xFF: kein Fehler.
    let mut bus = MockBus::new();
    bus.set(0, 0x46, 0xFF);
    assert!(init(&mut bus, 0));

    // Nur die Hochbytes 0xFF: kein Fehler.
    let mut bus = MockBus::new();
    bus.set(0, 0x43, 0xFF);
    bus.set(0, 0x45, 0xFF);
    assert!(init(&mut bus, 0));
}
