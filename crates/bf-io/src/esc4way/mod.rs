// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/serial_4way.h und src/main/io/serial_4way_impl.h

//! ESC-Durchleitung: Der Rechner spricht über den Flugcontroller mit dem Bootloader der Regler.

pub mod blheli;
pub mod interface;
pub mod simonk;

use bf_hal_api::esc::EscLine;

/// Betriebsarten der Durchleitung, Teil des Protokolls. C: `imSIL_BLB` und folgende
pub mod mode {
    pub const NONE: u8 = 0;
    pub const SILABS: u8 = 1;
    pub const ATMEL: u8 = 2;
    pub const SIMONK: u8 = 3;
    pub const ARM: u8 = 4;
}

/// Verbindung zu einem Regler.
pub struct Link<'a> {
    pub line: &'a mut dyn EscLine,
    /// C: `selected_esc`
    pub esc: u8,
    /// Kennung (niederes Byte zuerst), Bootloaderversion, Betriebsart. C: `DeviceInfo`
    pub info: [u8; 4],
}

impl Link<'_> {
    /// Mit verbundenem Regler tragen Blöcke eine Prüfsumme. C: `isMcuConnected`
    pub fn connected(&self) -> bool {
        self.info[0] > 0
    }
    /// C: `ESC_IS_HI`
    pub fn is_high(&mut self) -> bool {
        self.line.is_high(self.esc)
    }
    /// C: `ESC_SET_HI`, `ESC_SET_LO`
    pub fn set(&mut self, high: bool) {
        self.line.set(self.esc, high);
    }
    /// C: `ESC_OUTPUT`, `ESC_INPUT`
    pub fn set_output(&mut self, output: bool) {
        self.line.set_output(self.esc, output);
    }
}
