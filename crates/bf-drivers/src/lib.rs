// SPDX-License-Identifier: GPL-3.0-or-later
//! Bausteintreiber, ohne eigenen Hardwarezugriff: Sensoren über `bf_hal_api::bus::SensorBus`,
//! Barometer und Kompass über `bf_hal_api::device::DeviceBus`, Flash und OSD über `bf_hal_api::spi::SpiDevice`.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod baro;
pub mod bmi270;
pub mod bmi270_config;
pub mod bmi423;
pub mod detect;
pub mod dshot;
pub mod dshot_bitbang;
pub mod dshot_command;
pub mod dshot_edges;
pub mod dshot_telemetry;
pub mod flash;
pub mod gyro_read;
pub mod icm20689;
pub mod icm40609;
pub mod icm426xx;
pub mod icm456xx;
pub mod icm56686;
pub mod imu;
pub mod lsm6dso;
pub mod lsm6dsv;
pub mod mag;
pub mod max7456;
pub mod mpu6000;
pub mod mpu6500;
pub mod sdcard;
