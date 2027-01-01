// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/gps.h, src/main/io/gps.c
//! Empfang der GPS-Daten: gemeinsamer Zustand der beiden Protokolle.

use crate::data::GpsData;

pub mod home;
pub mod link;
pub mod nmea;
pub mod plus_code;
pub mod time;
pub mod ubx;
pub mod ubx_config;

/// C: `GPS_SV_MAXSATS_LEGACY`, `GPS_SV_MAXSATS_M8N`
pub const SATS_LEGACY: usize = 16;
pub const SATS_MAX: usize = 32;

/// C: `GPS_svinfo_t`, gleiche Reihenfolge
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Satellite {
    pub chn: u8,
    pub svid: u8,
    pub quality: u8,
    pub cno: u8,
}

/// Was die Protokolle füllen. C: `gpsSol`, `GPS_svinfo`, Teile von `gpsData` und `stateFlags`.
#[derive(Clone, Debug, PartialEq)]
pub struct GpsState {
    /// Lösung; Startpunkt, Entfernung und Richtung füllt [`home`]
    pub data: GpsData,
    /// ms, 50 bis 2500. C: `gpsSol.navIntervalMs`
    pub nav_interval_ms: u32,
    /// C: `gpsData.lastNavSolTs`
    pub last_nav_ts: u32,
    /// C: `STATE(GPS_FIX)`, `STATE(GPS_FIX_EVER)`
    pub fix: bool,
    pub fix_ever: bool,
    /// C: `GPS_numCh`
    pub sat_count: u8,
    pub sats: [Satellite; SATS_MAX],
}

impl Default for GpsState {
    fn default() -> Self {
        Self::new()
    }
}

impl GpsState {
    pub fn new() -> Self {
        Self {
            data: GpsData::default(),
            nav_interval_ms: 0,
            last_nav_ts: 0,
            fix: false,
            fix_ever: false,
            sat_count: 0,
            sats: [Satellite::default(); SATS_MAX],
        }
    }

    /// C: src/main/io/gps.c:3135 (`gpsSetFixState`)
    pub fn set_fix(&mut self, fix: bool) {
        self.fix = fix;
        self.fix_ever |= fix;
    }
}

/// Uhrzeit in UTC, wie sie der Empfänger meldet. C: `dateTime_t`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub min: u8,
    pub sec: u8,
    pub millis: u16,
}

/// Schnittstelle zum Empfänger.
pub trait GpsPort {
    /// C: `isSerialTransmitBufferEmpty`
    fn tx_empty(&self) -> bool;
    fn write(&mut self, data: &[u8]);
    fn baud(&self) -> u32;
    fn set_baud(&mut self, baud: u32);
}
