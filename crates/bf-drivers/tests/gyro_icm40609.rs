// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_spi_icm40609.c

#[path = "common/gyro.rs"]
mod gyro;

use bf_drivers::icm40609::{detect, init};
use bf_drivers::imu::ImuKind;
use gyro::{chip, compare_detect, compare_init};

/// Register, die C in der Einrichtung liest und ändert (Read-Modify-Write):
/// ACCEL_CONFIG_STATIC2, GYRO_CONFIG_STATIC2, GYRO_CONFIG_STATIC10,
/// INTF_CONFIG0, GYRO_CONFIG1, GYRO_ACCEL_CONFIG1. Der Baustein kennt keine
/// Bänke: gleiche Nummern in verschiedenen Bänken teilen sich einen Wert,
/// das gilt für beide Seiten.
const READ_MODIFY_WRITE_REGS: [u8; 6] = [0x03, 0x0B, 0x13, 0x4C, 0x51, 0x53];

#[test]
fn detect_every_id() {
    for id in 0..=u8::MAX {
        let mut c = chip(ImuKind::Icm40609d);
        c.set(0x75, &[id]);
        let found = compare_detect("icm40609", &c, detect);
        let expected = (id == 0x3B).then_some(ImuKind::Icm40609d);
        assert_eq!(found, expected, "Kennung {id:#04x}");
    }
}

#[test]
fn init_every_filter() {
    for hardware_lpf in 0..=4u8 {
        let (ok, _) = compare_init(
            ImuKind::Icm40609d,
            &chip(ImuKind::Icm40609d),
            hardware_lpf,
            |_| {},
            |bus| init(bus, ImuKind::Icm40609d, hardware_lpf),
        );
        assert!(ok, "Filter {hardware_lpf}");
    }
}

#[test]
fn init_read_modify_write_registers_extremes() {
    for reg in READ_MODIFY_WRITE_REGS {
        for value in [0x00u8, 0xFF] {
            for hardware_lpf in 0..=4u8 {
                let (ok, _) = compare_init(
                    ImuKind::Icm40609d,
                    &chip(ImuKind::Icm40609d),
                    hardware_lpf,
                    |c| c.set(reg, &[value]),
                    |bus| init(bus, ImuKind::Icm40609d, hardware_lpf),
                );
                assert!(
                    ok,
                    "Register {reg:#04x} = {value:#04x}, Filter {hardware_lpf}"
                );
            }
        }
    }
}

#[test]
fn init_foreign_kind_without_access() {
    for kind in [
        ImuKind::Mpu6000,
        ImuKind::Icm42688p,
        ImuKind::Icm56686,
        ImuKind::Bmi423,
    ] {
        let mut bus = chip(ImuKind::Icm40609d);
        assert!(!init(&mut bus, kind, 0), "{kind:?}");
        assert!(bus.log.is_empty(), "{kind:?}: doch ein Zugriff");
    }
}

#[test]
fn init_write_does_not_stick() {
    // Ein Schreibzugriff auf GYRO_CONFIG1 (0x51) nimmt seinen Wert nicht an:
    // das nächste Lesen muss den alten Wert liefern. Beide Seiten sehen
    // denselben Baustein, die Einrichtung muss trotzdem übereinstimmen.
    for hardware_lpf in 0..=4u8 {
        let (ok, _) = compare_init(
            ImuKind::Icm40609d,
            &chip(ImuKind::Icm40609d),
            hardware_lpf,
            |c| {
                c.set(0x51, &[0xFF]);
                // Der erste Schreibzugriff auf 0x51 (0x1F) wird überhört.
                c.on_write(0x51, 0x1F, 0x51, &[0xFF]);
            },
            |bus| init(bus, ImuKind::Icm40609d, hardware_lpf),
        );
        assert!(ok, "Filter {hardware_lpf}");
    }
}
