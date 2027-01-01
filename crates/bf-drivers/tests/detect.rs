// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_mpu.c

use bf_drivers::detect::{detect as detect_drivers, init, GyroDrivers};
use bf_drivers::imu::ImuKind;
use bf_oracle::mock_bus::{MockBus, Op};

/// Die Treiber der ersten Boards
const PILOT: GyroDrivers = GyroDrivers::MPU6000
    .with(GyroDrivers::BMI270)
    .with(GyroDrivers::ICM426XX);

fn detect(bus: &mut MockBus) -> Option<ImuKind> {
    detect_drivers(bus, PILOT)
}

fn icm_bus() -> MockBus {
    let mut bus = MockBus::new();
    bus.bank_select = Some(0x76);
    bus
}

fn bmi_bus() -> MockBus {
    let mut bus = MockBus::new();
    bus.dummy = 1;
    bus
}

/// Letzter protokollierter Takt, falls einer gesetzt wurde.
fn last_clock(bus: &MockBus) -> Option<u32> {
    bus.log.iter().rev().find_map(|op| match op {
        Op::Clock(hz) => Some(*hz),
        _ => None,
    })
}

fn mpu_attempt_log() -> Vec<Op> {
    vec![
        Op::Write(0x6B, 0x80),
        Op::DelayUs(100_000),
        Op::Write(0x68, 0x07),
        Op::DelayUs(100_000),
        Op::Read(0x75, 1),
        Op::DelayUs(1),
    ]
}

fn bmi_attempt_log() -> Vec<Op> {
    vec![
        Op::Cs(false),
        Op::DelayUs(1_000),
        Op::Cs(true),
        Op::DelayUs(10_000),
        Op::Read(0x00, 2),
    ]
}

#[test]
fn detects_mpu6000_and_stops() {
    let mut bus = MockBus::new();
    bus.set(0, 0x75, 0x68);
    bus.set(0, 0x0C, 0x54);
    assert_eq!(detect(&mut bus), Some(ImuKind::Mpu6000));
    let mut expected = vec![Op::Clock(1_000_000), Op::Cs(true)];
    expected.extend(mpu_attempt_log());
    expected.push(Op::Read(0x0C, 1));
    assert_eq!(bus.log, expected);
}

#[test]
fn detects_bmi270_after_mpu6000_attempt() {
    let mut bus = bmi_bus();
    bus.set(0, 0x00, 0x24);
    assert_eq!(detect(&mut bus), Some(ImuKind::Bmi270));
    let mut expected = vec![Op::Clock(1_000_000), Op::Cs(true)];
    expected.extend(mpu_attempt_log());
    expected.extend(bmi_attempt_log());
    assert_eq!(bus.log, expected);
}

#[test]
fn detects_icm426xx_after_mpu6000_and_bmi270_attempts() {
    let mut bus = icm_bus();
    bus.set(0, 0x75, 0x47);
    assert_eq!(detect(&mut bus), Some(ImuKind::Icm42688p));
    let mut expected = vec![Op::Clock(1_000_000), Op::Cs(true)];
    expected.extend(mpu_attempt_log());
    expected.extend(bmi_attempt_log());
    expected.extend([
        Op::DelayUs(1_000),
        Op::Write(0x76, 0x00),
        Op::Write(0x11, 0x01),
        Op::DelayUs(1_000),
        Op::Write(0x4E, 0x00),
        Op::DelayUs(1_000),
        Op::Read(0x75, 1),
    ]);
    assert_eq!(bus.log, expected);
}

#[test]
fn detects_every_icm_kind() {
    let cases: [(u8, ImuKind); 6] = [
        (0x42, ImuKind::Icm42605),
        (0x46, ImuKind::Icm42622p),
        (0x44, ImuKind::Icm42686p),
        (0x47, ImuKind::Icm42688p),
        (0x6F, ImuKind::Iim42652),
        (0x56, ImuKind::Iim42653),
    ];
    for (who_am_i, kind) in cases {
        let mut bus = icm_bus();
        bus.set(0, 0x75, who_am_i);
        assert_eq!(detect(&mut bus), Some(kind), "WHO_AM_I {who_am_i:#x}");
        assert_eq!(
            bus.log.first(),
            Some(&Op::Clock(1_000_000)),
            "WHO_AM_I {who_am_i:#x}"
        );
        assert_eq!(
            bus.log.get(1),
            Some(&Op::Cs(true)),
            "WHO_AM_I {who_am_i:#x}"
        );
    }
}

#[test]
fn empty_bus_finds_nothing_and_ends_with_cs_high() {
    let mut bus = MockBus::new();
    assert_eq!(detect(&mut bus), None);
    let mut expected = vec![Op::Clock(1_000_000), Op::Cs(true)];
    expected.extend(mpu_attempt_log());
    expected.extend(bmi_attempt_log());
    expected.extend([
        Op::DelayUs(1_000),
        Op::Write(0x76, 0x00),
        Op::Write(0x11, 0x01),
        Op::DelayUs(1_000),
        Op::Write(0x4E, 0x00),
    ]);
    for _ in 0..21 {
        expected.push(Op::DelayUs(1_000));
        expected.push(Op::Read(0x75, 1));
    }
    expected.push(Op::Cs(true));
    assert_eq!(bus.log, expected);
}

#[test]
fn all_ff_bus_finds_nothing_and_ends_with_cs_high() {
    let mut bus = icm_bus();
    // Alle gelesenen Register liefern 0xFF.
    bus.set(0, 0x00, 0xFF);
    bus.set(0, 0x01, 0xFF);
    bus.set(0, 0x75, 0xFF);
    assert_eq!(detect(&mut bus), None);
    assert_eq!(bus.log.first(), Some(&Op::Clock(1_000_000)));
    assert_eq!(bus.log.last(), Some(&Op::Cs(true)));
    let who_reads = bus
        .log
        .iter()
        .filter(|op| matches!(op, Op::Read(0x75, 1)))
        .count();
    // MPU6000 ein Versuch, ICM-426xx 21 Versuche; Produkt-ID wird nicht gelesen.
    assert_eq!(who_reads, 22);
    assert!(!bus.log.iter().any(|op| matches!(op, Op::Read(0x0C, 1))));
}

#[test]
fn init_ends_with_max_clock_of_every_kind() {
    let kinds = [
        ImuKind::Mpu6000,
        ImuKind::Bmi270,
        ImuKind::Icm42605,
        ImuKind::Icm42622p,
        ImuKind::Icm42686p,
        ImuKind::Icm42688p,
        ImuKind::Iim42652,
        ImuKind::Iim42653,
    ];
    for kind in kinds {
        for hardware_lpf in [0u8, 1, 2, 3, 255] {
            let mut bus = match kind {
                ImuKind::Bmi270 => bmi_bus(),
                _ if matches!(
                    kind,
                    ImuKind::Icm42605
                        | ImuKind::Icm42622p
                        | ImuKind::Icm42686p
                        | ImuKind::Icm42688p
                        | ImuKind::Iim42652
                        | ImuKind::Iim42653
                ) =>
                {
                    icm_bus()
                }
                _ => MockBus::new(),
            };
            let rate = match (kind, hardware_lpf) {
                (ImuKind::Bmi270, 3) => 6400,
                (ImuKind::Bmi270, _) => 3200,
                _ => 8000,
            };
            assert_eq!(
                init(&mut bus, kind, hardware_lpf),
                Some(rate),
                "{kind:?} lpf {hardware_lpf}"
            );
            assert_eq!(
                last_clock(&bus),
                Some(kind.info().max_clock_hz),
                "{kind:?} lpf {hardware_lpf}"
            );
        }
    }
}

#[test]
fn init_mpu6000_fails_only_with_ff_low_bytes() {
    let mut bus = MockBus::new();
    bus.set(0, 0x44, 0xFF);
    bus.set(0, 0x46, 0xFF);
    assert_eq!(init(&mut bus, ImuKind::Mpu6000, 0), None);
    assert_eq!(last_clock(&bus), Some(20_000_000));

    let mut bus = MockBus::new();
    bus.set(0, 0x44, 0xFF);
    assert_eq!(init(&mut bus, ImuKind::Mpu6000, 0), Some(8000));
}
