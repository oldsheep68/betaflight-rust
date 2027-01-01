// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_bmi423.c

#[path = "common/gyro.rs"]
mod gyro;

use bf_drivers::bmi423::{detect, init};
use bf_drivers::imu::ImuKind;
use gyro::{chip, compare_detect, compare_init};

#[test]
fn detect_every_id() {
    // C vergleicht `(uint8_t)chipId`: nur das Byte an Register 0x00 entscheidet,
    // das Byte danach (Register 0x01) ist ohne Wirkung.
    for id in 0..=u8::MAX {
        for next in [0x00u8, 0xFF] {
            let mut c = chip(ImuKind::Bmi423);
            c.set(0x00, &[id, next]);
            let found = compare_detect("bmi423", &c, detect);
            let expected = (id == 0xAB).then_some(ImuKind::Bmi423);
            assert_eq!(
                found, expected,
                "Kennung {id:#04x}, Byte danach {next:#04x}"
            );
        }
    }
}

#[test]
fn init_every_filter() {
    // 0 normal, 1 Option 1, 2 Option 2, 3 experimentell, 4 wie der `default`-Zweig in C.
    for hardware_lpf in 0..=4u8 {
        let (ok, _) = compare_init(
            ImuKind::Bmi423,
            &chip(ImuKind::Bmi423),
            hardware_lpf,
            |_| {},
            |bus| init(bus, ImuKind::Bmi423, hardware_lpf),
        );
        assert!(ok, "Filter {hardware_lpf}");
    }
}

#[test]
fn init_foreign_kind_without_access() {
    for kind in [ImuKind::Mpu6000, ImuKind::Icm42688p, ImuKind::Lsm6dso] {
        let mut bus = chip(ImuKind::Bmi423);
        assert!(!init(&mut bus, kind, 0), "{kind:?}");
        assert!(bus.log.is_empty(), "{kind:?}: doch ein Zugriff");
    }
}
