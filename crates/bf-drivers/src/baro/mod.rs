// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/barometer/barometer.h
//! Barometer-Bausteine. Muster für neue Treiber: `bmp280.rs` mit `tests/baro_bmp280.rs`.

pub mod bmp085;
pub mod bmp280;
pub mod bmp388;
pub mod bmp5xx;
pub mod dps310;
pub mod lps;
pub mod lps22df;
pub mod ms5611;
pub mod qmp6988;
pub mod smpb_02b;

use bf_hal_api::device::DeviceBus;

/// Ein erkannter Baustein samt allem, was in C `static` im Treiber liegt.
/// Der Aufrufer fragt vor jedem Schritt `busy` ab und geht dann der Reihe nach durch
/// `start_ut`, `read_ut`, `get_ut`, `start_up`, `read_up`, `get_up`, `calculate`; bei `combined_read` ohne die ersten drei.
///
/// C: `baroDev_t`
pub trait BaroDriver: Sized {
    /// Sucht den Baustein und richtet ihn ein.
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self>;

    /// Druck und Temperatur kommen gemeinsam.
    fn combined_read(&self) -> bool;
    /// Wartezeit nach `start_ut` in µs
    fn ut_delay(&self) -> u32;
    /// Wartezeit nach `start_up` in µs
    fn up_delay(&self) -> u32;

    fn start_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool;
    fn read_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool;
    fn get_ut<B: DeviceBus>(&mut self, bus: &mut B) -> bool;
    fn start_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool;
    fn read_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool;
    fn get_up<B: DeviceBus>(&mut self, bus: &mut B) -> bool;

    /// Druck in Pa, Temperatur in 0,01 °C. Was C nicht beschreibt, bleibt unverändert.
    fn calculate(&mut self, pressure: &mut i32, temperature: &mut i32);
}
