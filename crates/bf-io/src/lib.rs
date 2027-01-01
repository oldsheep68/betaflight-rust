// SPDX-License-Identifier: GPL-3.0-or-later
//! Alles, was nach aussen spricht, ohne zu fliegen: Telemetrie, Blackbox, Videosender, GPS, Anzeige, Pieper, LED.
//! Die Module lesen den Flugzustand nur aus [`data::FlightData`] und senden über `bf_hal_api::serial::Serial`.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod beeper;
pub mod blackbox;
pub mod camera;
pub mod data;
pub mod date_time;
pub mod esc4way;
pub mod esc_sensor;
pub mod flight_stats;
pub mod gps;
pub mod huffman;
mod huffman_table;
pub mod led;
pub mod osd;
pub mod range;
pub mod telemetry;
pub mod vtx;
