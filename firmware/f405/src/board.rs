// SPDX-License-Identifier: GPL-3.0-or-later
//! Boarddaten für den STM32F405: JHEF405PRO (T-325), mit Feature `betafpvf405` BETAFPVF405.

#[cfg_attr(feature = "betafpvf405", path = "board_betafpvf405.rs")]
#[cfg_attr(not(feature = "betafpvf405"), path = "board_jhef405pro.rs")]
mod selected;
#[allow(unused_imports)]
pub use selected::*;
