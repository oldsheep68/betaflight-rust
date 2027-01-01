// SPDX-License-Identifier: GPL-3.0-or-later
//! Kennwerte der Gyros gegen die C-Treiber, nach Erkennung und Einrichtung eines simulierten Bausteins.

#[path = "common/gyro.rs"]
mod gyro;

use bf_drivers::imu::ImuKind;
use bf_hal_api::device::BusKind;
use bf_oracle_fc::device::{BusOp, CDevice};
use gyro::{c_driver, chip};

const KINDS: [ImuKind; 15] = [
    ImuKind::Mpu6500,
    ImuKind::Mpu9250,
    ImuKind::Icm20601,
    ImuKind::Icm20602,
    ImuKind::Icm20608g,
    ImuKind::Icm20689,
    ImuKind::Lsm6dso,
    ImuKind::Lsm6dsv16x,
    ImuKind::Lsm6dsv32x,
    ImuKind::Lsm6dsk320x,
    ImuKind::Bmi423,
    ImuKind::Icm45605,
    ImuKind::Icm45686,
    ImuKind::Icm56686,
    ImuKind::Icm40609d,
];

#[test]
fn info_matches_c() {
    for kind in KINDS {
        let (name, sensor) = c_driver(kind);
        let c = CDevice::new(name, BusKind::Spi);
        let mut chip = chip(kind);
        assert_eq!(c.gyro_detect(&mut chip), Some(sensor), "{kind:?}");
        assert!(c.gyro_init(&mut chip, 0), "{kind:?}: C bricht ab");
        let (c, rust) = (c.gyro_info(), kind.info());
        assert_eq!(rust.scale, c.scale, "{kind:?}");
        // Das Feld für den Feinabgleich steht hier auf 0: C rechnet dann mit 6667 Hz.
        let rate = if kind == ImuKind::Lsm6dso {
            6667
        } else {
            rust.gyro_rate_hz
        };
        assert_eq!(rate, c.gyro_rate_hz, "{kind:?}");
        assert_eq!(rust.acc_rate_hz, c.acc_rate_hz, "{kind:?}");
        assert_eq!(rust.acc_1g, c.acc_1g, "{kind:?}");
        let clock = chip.log.iter().rev().find_map(|op| match op {
            BusOp::Clock(hz) => Some(*hz),
            _ => None,
        });
        assert_eq!(Some(rust.max_clock_hz), clock, "{kind:?}");
        if let Some((scale, zero)) = kind.temperature() {
            assert_eq!((scale, zero), (c.temp_scale, c.temp_zero), "{kind:?}");
        }
    }
}
