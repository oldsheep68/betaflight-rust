// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/compass/compass.h
//! Kompass-Bausteine. Muster für neue Treiber: `ist8310.rs` mit `tests/mag_ist8310.rs`.

pub mod ak8963;
pub mod ak8975;
pub mod ak9916;
pub mod bmm350;
pub mod hmc5883l;
pub mod ist8310;
pub mod lis2mdl;
pub mod lis3mdl;
pub mod mmc560x;
pub mod qmc5883;

use bf_hal_api::device::DeviceBus;

/// Ein erkannter Baustein samt allem, was in C `static` im Treiber liegt.
///
/// C: `magDev_t`
pub trait MagDriver: Sized {
    /// Sucht den Baustein. C setzt hier `init` und `read`.
    fn detect<B: DeviceBus>(bus: &mut B) -> Option<Self>;
    /// Richtet ihn ein. `false`: Der Kompass wird nicht benutzt.
    fn init<B: DeviceBus>(&mut self, bus: &mut B) -> bool;
    /// Ein Schritt der Messung, nur aufrufen, wenn `busy` `false` meldet. `true`: `data` enthält einen neuen Messwert.
    /// Schreibt C bei `false` schon in `data`, dann auch hier.
    fn read<B: DeviceBus>(&mut self, bus: &mut B, data: &mut [i16; 3]) -> bool;
    /// Messungen je Sekunde nach `init`, 0 = unbekannt.
    ///
    /// C: `magOdrHz`
    fn odr_hz(&self) -> u32;
}
