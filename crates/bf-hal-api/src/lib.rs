// SPDX-License-Identifier: GPL-3.0-or-later
//! Traits zwischen Logik und Hardware.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod bus;
pub mod clock;
pub mod device;
pub mod esc;
pub mod sdcard;
pub mod serial;
pub mod spi;
pub mod storage;
