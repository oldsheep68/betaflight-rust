// SPDX-License-Identifier: GPL-3.0-or-later
//! Erkennung mit allen Treibern: jeder Baustein wird gefunden, auch wenn vorher andere Treiber an ihm suchen.

#[path = "common/gyro.rs"]
mod gyro;

use bf_drivers::detect::{detect, init, GyroDrivers};
use bf_drivers::imu::ImuKind;
use bf_hal_api::device::BusKind;
use bf_oracle_fc::device::SimChip;
use gyro::chip;

const KINDS: [(ImuKind, GyroDrivers); 15] = [
    (ImuKind::Lsm6dsv16x, GyroDrivers::LSM6DSV),
    (ImuKind::Lsm6dsv32x, GyroDrivers::LSM6DSV),
    (ImuKind::Lsm6dsk320x, GyroDrivers::LSM6DSK320X),
    (ImuKind::Icm20689, GyroDrivers::ICM20689),
    (ImuKind::Mpu6500, GyroDrivers::MPU6500),
    (ImuKind::Mpu9250, GyroDrivers::MPU6500),
    (ImuKind::Icm20601, GyroDrivers::MPU6500),
    (ImuKind::Icm20602, GyroDrivers::MPU6500),
    (ImuKind::Icm20608g, GyroDrivers::MPU6500),
    (ImuKind::Lsm6dso, GyroDrivers::LSM6DSO),
    (ImuKind::Bmi423, GyroDrivers::BMI423),
    (ImuKind::Icm45605, GyroDrivers::ICM456XX),
    (ImuKind::Icm45686, GyroDrivers::ICM456XX),
    (ImuKind::Icm56686, GyroDrivers::ICM56686),
    (ImuKind::Icm40609d, GyroDrivers::ICM40609D),
];

#[test]
fn every_chip_is_found_among_all_drivers() {
    for (kind, driver) in KINDS {
        let mut sim = chip(kind);
        assert_eq!(detect(&mut sim, GyroDrivers::ALL), Some(kind));
        let mut sim = chip(kind);
        assert_eq!(detect(&mut sim, driver), Some(kind), "{kind:?} allein");
        let mut sim = chip(kind);
        assert_eq!(detect(&mut sim, GyroDrivers::NONE), None, "{kind:?}");
    }
}

#[test]
fn init_returns_the_rate_of_gyro_sync() {
    for (kind, driver) in KINDS {
        for hardware_lpf in 0..4 {
            let mut sim = chip(kind);
            assert_eq!(detect(&mut sim, driver), Some(kind));
            let rate = match kind {
                // INTERNAL_FREQ_FINE = -4: 6667 Hz * (1 - 4 * 0,0015)
                ImuKind::Lsm6dso => {
                    sim.set(0x63, &[0xFC]);
                    6627
                }
                ImuKind::Bmi423 | ImuKind::Icm45605 | ImuKind::Icm45686 | ImuKind::Icm56686 => 6400,
                _ => 8000,
            };
            assert_eq!(init(&mut sim, kind, hardware_lpf), Some(rate), "{kind:?}");
        }
    }
}

/// Reihenfolge wie `gyroSpiDetectFnTable`: jeder Treiber beginnt seine Suche mit dem Anfang, den er
/// auch allein zeigt.
#[test]
fn drivers_search_in_the_order_of_the_c_table() {
    let order = [
        GyroDrivers::LSM6DSV,
        GyroDrivers::LSM6DSK320X,
        GyroDrivers::ICM20689,
        GyroDrivers::MPU6000,
        GyroDrivers::MPU6500,
        GyroDrivers::LSM6DSO,
        GyroDrivers::BMI270,
        GyroDrivers::BMI423,
        GyroDrivers::ICM426XX,
        GyroDrivers::ICM456XX,
        GyroDrivers::ICM56686,
        GyroDrivers::ICM40609D,
    ];
    let search = |drivers| {
        let mut sim = SimChip::new(BusKind::Spi);
        assert_eq!(detect(&mut sim, drivers), None);
        sim.log
    };
    // Rahmen ohne Treiber: Takt, CS am Anfang und am Ende
    let frame = search(GyroDrivers::NONE);
    let mut expected = frame[..frame.len() - 1].to_vec();
    for driver in order {
        let alone = search(driver);
        expected.extend_from_slice(&alone[frame.len() - 1..alone.len() - 1]);
    }
    expected.push(frame[frame.len() - 1]);
    assert_eq!(search(GyroDrivers::ALL), expected);
}
