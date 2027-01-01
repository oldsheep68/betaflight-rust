// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/accgyro/accgyro_mpu.c

use bf_hal_api::bus::SensorBus;

use crate::imu::ImuKind;
use crate::{
    bmi270, bmi423, icm20689, icm40609, icm426xx, icm456xx, icm56686, lsm6dso, lsm6dsv, mpu6000,
    mpu6500,
};

/// C: src/main/drivers/accgyro/accgyro_mpu.c:73 (`MPU_MAX_SPI_DETECT_CLK_HZ`).
/// Langsamer Takt, den alle Sensoren waehrend der Erkennung vertragen.
const MPU_MAX_SPI_DETECT_CLK_HZ: u32 = 1_000_000;

/// Welche Gyro-Treiber ein Board sucht. In C legen das die Makros `USE_GYRO_SPI_…` und
/// `USE_ACCGYRO_…` in der `config.h` des Boards fest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GyroDrivers(u16);

impl GyroDrivers {
    pub const NONE: Self = Self(0);
    /// LSM6DSV16X und LSM6DSV32X
    pub const LSM6DSV: Self = Self(1 << 0);
    pub const LSM6DSK320X: Self = Self(1 << 1);
    pub const ICM20689: Self = Self(1 << 2);
    pub const MPU6000: Self = Self(1 << 3);
    /// MPU6500, MPU9250, ICM20601, ICM20602 und ICM20608G
    pub const MPU6500: Self = Self(1 << 4);
    pub const LSM6DSO: Self = Self(1 << 5);
    pub const BMI270: Self = Self(1 << 6);
    pub const BMI423: Self = Self(1 << 7);
    pub const ICM426XX: Self = Self(1 << 8);
    pub const ICM456XX: Self = Self(1 << 9);
    pub const ICM56686: Self = Self(1 << 10);
    pub const ICM40609D: Self = Self(1 << 11);
    pub const ALL: Self = Self((1 << 12) - 1);

    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn has(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// C: src/main/drivers/accgyro/accgyro_mpu.c:373 (`gyroSpiDetectFnTable`) und
/// src/main/drivers/accgyro/accgyro_mpu.c:424 (`detectSPISensorsAndUpdateDetectionResult`).
///
/// Sucht die Treiber aus `drivers` in der Reihenfolge des C-Originals bei 1 MHz.
/// CS ist vor dem ersten Versuch high; findet sich nichts, steht CS am Ende wieder high.
/// Die Wartezeit von 100 ms nach dem Einschalten wartet der Aufrufer ab.
pub fn detect(bus: &mut impl SensorBus, drivers: GyroDrivers) -> Option<ImuKind> {
    // Set a slow SPI clock that all potential devices can handle during gyro detection
    bus.set_max_clock(MPU_MAX_SPI_DETECT_CLK_HZ);

    // Ensure device is disabled, important when two devices are on the same bus.
    bus.set_cs(true);

    let found = detect_in_order(bus, drivers);
    if found.is_none() {
        // Detection failed, disable CS pin again
        bus.set_cs(true);
    }
    found
}

fn detect_in_order(bus: &mut impl SensorBus, drivers: GyroDrivers) -> Option<ImuKind> {
    if drivers.has(GyroDrivers::LSM6DSV) {
        if let Some(kind) = lsm6dsv::detect_dsv(bus) {
            return Some(kind);
        }
    }
    if drivers.has(GyroDrivers::LSM6DSK320X) {
        if let Some(kind) = lsm6dsv::detect_dsk(bus) {
            return Some(kind);
        }
    }
    if drivers.has(GyroDrivers::ICM20689) {
        if let Some(kind) = icm20689::detect(bus) {
            return Some(kind);
        }
    }
    if drivers.has(GyroDrivers::MPU6000) {
        if let Some(kind) = mpu6000::detect(bus) {
            return Some(kind);
        }
    }
    if drivers.has(GyroDrivers::MPU6500) {
        if let Some(kind) = mpu6500::detect(bus) {
            return Some(kind);
        }
    }
    if drivers.has(GyroDrivers::LSM6DSO) {
        if let Some(kind) = lsm6dso::detect(bus) {
            return Some(kind);
        }
    }
    if drivers.has(GyroDrivers::BMI270) && bmi270::detect(bus) {
        return Some(ImuKind::Bmi270);
    }
    if drivers.has(GyroDrivers::BMI423) {
        if let Some(kind) = bmi423::detect(bus) {
            return Some(kind);
        }
    }
    if drivers.has(GyroDrivers::ICM426XX) {
        if let Some(kind) = icm426xx::detect(bus) {
            return Some(kind);
        }
    }
    if drivers.has(GyroDrivers::ICM456XX) {
        if let Some(kind) = icm456xx::detect(bus) {
            return Some(kind);
        }
    }
    if drivers.has(GyroDrivers::ICM56686) {
        if let Some(kind) = icm56686::detect(bus) {
            return Some(kind);
        }
    }
    if drivers.has(GyroDrivers::ICM40609D) {
        if let Some(kind) = icm40609::detect(bus) {
            return Some(kind);
        }
    }
    None
}

/// C: src/main/sensors/gyro_init.c:310 (`gyroInitSensor` ruft `gyroSetSampleRate` und `initFn`).
///
/// Richtet den Sensor ein und gibt die Abtastrate des Gyros in Hz zurück; `None` bei Fehler.
/// Nur beim LSM6DSO weicht die Rate von `ImuKind::gyro_rate_hz` ab, er meldet seine eigene.
pub fn init(bus: &mut impl SensorBus, kind: ImuKind, hardware_lpf: u8) -> Option<u16> {
    let ok = match kind {
        ImuKind::Mpu6000 => mpu6000::init(bus, hardware_lpf),
        ImuKind::Mpu6500
        | ImuKind::Mpu9250
        | ImuKind::Icm20601
        | ImuKind::Icm20602
        | ImuKind::Icm20608g => mpu6500::init(bus, kind, hardware_lpf),
        ImuKind::Icm20689 => icm20689::init(bus, kind, hardware_lpf),
        ImuKind::Lsm6dso => return Some(lsm6dso::init(bus)),
        ImuKind::Lsm6dsv16x | ImuKind::Lsm6dsv32x | ImuKind::Lsm6dsk320x => {
            lsm6dsv::init(bus, kind, hardware_lpf)
        }
        ImuKind::Bmi270 => {
            bmi270::init(bus, hardware_lpf);
            true
        }
        ImuKind::Bmi423 => bmi423::init(bus, kind, hardware_lpf),
        ImuKind::Icm42605
        | ImuKind::Icm42622p
        | ImuKind::Icm42686p
        | ImuKind::Icm42688p
        | ImuKind::Iim42652
        | ImuKind::Iim42653 => {
            icm426xx::init(bus, kind, hardware_lpf);
            true
        }
        ImuKind::Icm45605 | ImuKind::Icm45686 => icm456xx::init(bus, kind, hardware_lpf),
        ImuKind::Icm56686 => icm56686::init(bus, kind, hardware_lpf),
        ImuKind::Icm40609d => icm40609::init(bus, kind, hardware_lpf),
    };
    ok.then(|| kind.gyro_rate_hz(hardware_lpf))
}
