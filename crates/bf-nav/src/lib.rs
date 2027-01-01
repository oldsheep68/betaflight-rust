// SPDX-License-Identifier: GPL-3.0-or-later
//! Positionsschätzung, Höhe und Position halten, GPS Rescue.
//!
//! Flugpläne (`USE_FLIGHT_PLAN`) baut kein Board des Release. Darum fehlen hier `position_nav.c`,
//! `flight_plan_*.c` und alle Zweige, die ein Navigationsziel voraussetzen (`positionNavHasActiveTarget()`
//! ist auf den Boards immer `false`).
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod alt_hold;
pub mod ap_altitude;
pub mod ap_position;
pub mod ap_yaw;
pub mod estimator;
pub mod gates;
pub mod horizontal;
pub mod input;
pub mod kalman;
pub mod pos_hold;
pub mod rescue;
pub mod rescue_checks;
pub mod rescue_state;
pub mod vertical;
