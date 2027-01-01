// SPDX-License-Identifier: GPL-3.0-or-later
//! Parametergruppen, EEPROM-Abbild und CLI-Tabelle.
#![cfg_attr(not(test), no_std)]
#![deny(unsafe_code)] // Ausnahme: view.rs

pub mod board;
pub mod boards;
pub mod eeprom;
pub mod gen_cli;
pub mod gen_defaults;
#[allow(non_snake_case)]
pub mod gen_pg;
#[rustfmt::skip]
#[allow(clippy::approx_constant)]
pub mod gen_tables;
pub mod lookup;
pub mod pg;
pub mod serial_assign;
pub mod serial_functions;
pub mod setup;
pub mod simplified;
pub mod validate;
pub mod validate_gyro;
pub mod validate_rx;
pub mod version;
pub mod view;
