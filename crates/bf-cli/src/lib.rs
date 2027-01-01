// SPDX-License-Identifier: GPL-3.0-or-later
//! Kommandozeile.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod beeper;
pub mod dma;
pub mod dma_cmd;
pub mod dump;
pub mod flash;
pub mod led;
pub mod mixers;
pub mod print;
pub mod profiles;
pub mod ranges;
pub mod resource;
pub mod section;
pub mod sections;
pub mod serial;
pub mod set;
pub mod shell;
pub mod status;
pub mod timer;
pub mod value;
pub mod vtx;
