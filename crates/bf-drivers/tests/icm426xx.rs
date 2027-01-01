// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_icm426xx.c

use bf_drivers::icm426xx::{detect, init};
use bf_drivers::imu::ImuKind;
use bf_oracle::mock_bus::{MockBus, Op};

fn bus_with_banks() -> MockBus {
    let mut bus = MockBus::new();
    bus.bank_select = Some(0x76);
    bus
}

/// Hilfsfunktion: Wert eines Registers in der angegebenen Bank.
fn reg(bus: &MockBus, bank: u8, reg: u8) -> u8 {
    bus.get(bank, reg)
}

#[test]
fn detect_protocol_immediate() {
    let mut bus = bus_with_banks();
    bus.set(0, 0x75, 0x47);
    assert_eq!(detect(&mut bus), Some(ImuKind::Icm42688p));
    assert_eq!(
        bus.log,
        vec![
            Op::DelayUs(1000),
            Op::Write(0x76, 0x00),
            Op::Write(0x11, 0x01),
            Op::DelayUs(1000),
            Op::Write(0x4E, 0x00),
            Op::DelayUs(1000),
            Op::Read(0x75, 1),
        ]
    );
}

#[test]
fn detect_every_kind() {
    let cases: [(u8, ImuKind); 6] = [
        (0x42, ImuKind::Icm42605),
        (0x46, ImuKind::Icm42622p),
        (0x44, ImuKind::Icm42686p),
        (0x47, ImuKind::Icm42688p),
        (0x6F, ImuKind::Iim42652),
        (0x56, ImuKind::Iim42653),
    ];
    for (who_am_i, kind) in cases {
        let mut bus = bus_with_banks();
        bus.set(0, 0x75, who_am_i);
        assert_eq!(detect(&mut bus), Some(kind), "WHO_AM_I {who_am_i:#x}");
    }
}

#[test]
fn detect_at_21st_attempt() {
    let mut bus = bus_with_banks();
    bus.set(0, 0x75, 0x47);
    // 20 falsche Antworten, die 21. liefert den gespeicherten Wert.
    bus.answer_once(0x75, &[0xFF; 20]);
    assert_eq!(detect(&mut bus), Some(ImuKind::Icm42688p));
    let reads = bus
        .log
        .iter()
        .filter(|op| matches!(op, Op::Read(0x75, 1)))
        .count();
    assert_eq!(reads, 21);
}

#[test]
fn detect_never_21_reads() {
    let mut bus = bus_with_banks();
    bus.set(0, 0x75, 0x00);
    assert_eq!(detect(&mut bus), None);
    let reads = bus
        .log
        .iter()
        .filter(|op| matches!(op, Op::Read(0x75, 1)))
        .count();
    assert_eq!(reads, 21);
}

#[test]
fn init_protocol_icm42688p_filter_0() {
    let mut bus = bus_with_banks();
    bus.set(0, 0x64, 0x10);
    bus.set(0, 0x4D, 0x91);
    init(&mut bus, ImuKind::Icm42688p, 0);
    assert_eq!(
        bus.log,
        vec![
            Op::Clock(24_000_000),
            Op::Write(0x76, 0x00),
            Op::Write(0x4E, 0x00),
            Op::Write(0x76, 0x01),
            Op::Write(0x0C, 0x06),
            Op::Write(0x0D, 0x24),
            Op::Write(0x0E, 0xA0),
            Op::Write(0x76, 0x02),
            Op::Write(0x03, 0x0C),
            Op::Write(0x04, 0x24),
            Op::Write(0x05, 0xA0),
            Op::Write(0x76, 0x00),
            Op::Write(0x52, 0xFF),
            Op::Write(0x14, 0x03),
            Op::Write(0x63, 0x00),
            Op::Write(0x65, 0x08),
            Op::Read(0x64, 1),
            Op::Write(0x64, 0x60),
            Op::Read(0x4D, 1),
            Op::Write(0x4D, 0x51),
            Op::Write(0x4E, 0x0F),
            Op::DelayUs(1000),
            Op::Write(0x4F, 0x03),
            Op::DelayUs(15_000),
            Op::Write(0x50, 0x03),
            Op::DelayUs(15_000),
        ]
    );
}

#[test]
fn icm42605_filter_1() {
    let mut bus = bus_with_banks();
    init(&mut bus, ImuKind::Icm42605, 1);
    // Gyro AAF (Bank 1): {39, 1536, 4} -> 0x27, 0x00, 0x46.
    assert_eq!(reg(&bus, 1, 0x0C), 0x27);
    assert_eq!(reg(&bus, 1, 0x0D), 0x00);
    assert_eq!(reg(&bus, 1, 0x0E), 0x46);
    // Acc AAF (Bank 2) immer erster Eintrag {21, 440, 6}:
    // 21 << 1 = 42, 440 & 0xFF = 0xB8, (440 >> 8) | (6 << 4) = 0x61.
    assert_eq!(reg(&bus, 2, 0x03), 42);
    assert_eq!(reg(&bus, 2, 0x04), 0xB8);
    assert_eq!(reg(&bus, 2, 0x05), 0x61);
}

#[test]
fn icm42686p_fs_sel() {
    let mut bus = bus_with_banks();
    init(&mut bus, ImuKind::Icm42686p, 0);
    // FS_SEL = 1, ODR = 3 -> 0x23.
    assert_eq!(reg(&bus, 0, 0x4F), 0x23);
    assert_eq!(reg(&bus, 0, 0x50), 0x23);
    // Andere Bausteine: FS_SEL = 0 -> 0x03.
    let mut bus2 = bus_with_banks();
    init(&mut bus2, ImuKind::Iim42653, 0);
    assert_eq!(reg(&bus2, 0, 0x4F), 0x03);
    assert_eq!(reg(&bus2, 0, 0x50), 0x03);
}

#[test]
fn filter_3_and_9() {
    // Icm42688p, Filter 3 (experimentell): {37, 1376, 4}
    // -> 37, 1376 & 0xFF = 0x60, (1376 >> 8) | (4 << 4) = 0x45.
    let mut bus = bus_with_banks();
    init(&mut bus, ImuKind::Icm42688p, 3);
    assert_eq!(reg(&bus, 1, 0x0C), 37);
    assert_eq!(reg(&bus, 1, 0x0D), 0x60);
    assert_eq!(reg(&bus, 1, 0x0E), 0x45);

    // Icm42688p, Filter 9 (unbekannt): normal {6, 36, 10}.
    let mut bus = bus_with_banks();
    init(&mut bus, ImuKind::Icm42688p, 9);
    assert_eq!(reg(&bus, 1, 0x0C), 0x06);
    assert_eq!(reg(&bus, 1, 0x0D), 0x24);
    assert_eq!(reg(&bus, 1, 0x0E), 0xA0);

    // Icm42605, Filter 3 (experimentell wie normal): {21, 440, 6}.
    let mut bus = bus_with_banks();
    init(&mut bus, ImuKind::Icm42605, 3);
    assert_eq!(reg(&bus, 1, 0x0C), 21);
    assert_eq!(reg(&bus, 1, 0x0D), 0xB8);
    assert_eq!(reg(&bus, 1, 0x0E), 0x61);

    // Icm42605, Filter 9 (unbekannt): normal wie oben.
    let mut bus = bus_with_banks();
    init(&mut bus, ImuKind::Icm42605, 9);
    assert_eq!(reg(&bus, 1, 0x0C), 21);
    assert_eq!(reg(&bus, 1, 0x0D), 0xB8);
    assert_eq!(reg(&bus, 1, 0x0E), 0x61);
}

#[test]
fn foreign_bits_preserved() {
    let mut bus = bus_with_banks();
    // INT_CONFIG1 0xD7: Bit 4 (async reset) wird gelöscht,
    // Bits 5 und 6 gesetzt, alle übrigen bleiben.
    bus.set(0, 0x64, 0xD7);
    // INTF_CONFIG1 0xE3: Bits 7 und 6 werden maskiert,
    // Bit 6 (AFSR disable) gesetzt, die übrigen bleiben.
    bus.set(0, 0x4D, 0xE3);
    init(&mut bus, ImuKind::Icm42688p, 0);
    // 0xD7 & ~(1 << 4) | (1 << 6) | (1 << 5) = 0xE7.
    assert_eq!(reg(&bus, 0, 0x64), 0xE7);
    // 0xE3 & ~0xC0 | 0x40 = 0x63.
    assert_eq!(reg(&bus, 0, 0x4D), 0x63);
}
