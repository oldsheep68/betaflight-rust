// SPDX-License-Identifier: GPL-3.0-or-later
//! Sensorverarbeitung: Ausrichtung, Kalibrierung, Filterkette, Beschleunigung.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod acceleration;
pub mod adc_internal;
pub mod alignment;
pub mod barometer;
pub mod battery;
pub mod compass;
pub mod current;
pub mod gyro;
pub mod gyro_cal;
pub mod gyro_config;
pub mod gyro_filters;
pub mod gyro_guard;
pub mod voltage;
