// SPDX-License-Identifier: GPL-3.0-or-later
//! MultiWii Serial Protocol.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod encoder;
pub mod flight;
pub mod ident;
pub mod pages;
pub mod parser;
pub mod status;
