// SPDX-License-Identifier: GPL-3.0-or-later
//! Empfänger: Protokolle der seriellen Empfänger, Kanalaufbereitung, Signalverlust.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
pub mod channels;
pub mod crsf;
pub mod fport;
pub mod frame;
pub mod ghst;
pub mod ibus;
pub mod jeti;
pub mod link;
pub mod mavlink;
pub mod receiver;
pub mod sbus;
pub mod signal;
pub mod spektrum;
pub mod srxl2;
pub mod sumd;
pub mod sumh;
pub mod xbus;
