// SPDX-License-Identifier: GPL-3.0-or-later
//! Scheduler, Portverwaltung und Anwendung.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod adjustments;
pub mod app;
pub mod arm;
pub mod arming;
pub mod commands;
pub mod dataflash;
pub mod failsafe;
pub mod fc;
pub mod flight;
pub mod live_status;
pub mod log_flash;
pub mod modes;
pub mod motor_override;
pub mod osd;
pub mod osd_screen;
pub mod pilot;
pub mod port;
pub mod power;
pub mod rc_controls;
pub mod rc_modes;
pub mod rx_process;
pub mod sched;
pub mod signals;
pub mod telemetry;
pub mod vtx;
