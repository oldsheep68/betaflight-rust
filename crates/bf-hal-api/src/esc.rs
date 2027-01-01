// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/serial_4way_impl.h

/// Motorleitungen als langsame Ein-Draht-Schnittstelle zum Bootloader der Regler, dazu eine Uhr.
/// Regler zählen ab 0. Jeder Aufruf wirkt sofort; niemand sonst bedient in dieser Zeit die Motoren.
pub trait EscLine {
    /// Läuft nach 2^32 µs über. C: `micros`
    fn micros(&mut self) -> u32;
    /// C: `millis`
    fn millis(&mut self) -> u32;
    /// C: `delayMicroseconds`
    fn delay_us(&mut self, us: u32);
    /// C: `isEscHi`
    fn is_high(&mut self, esc: u8) -> bool;
    /// Pegel des Ausgangs, auch vor dem Umschalten auf Ausgang. C: `setEscHi`, `setEscLo`
    fn set(&mut self, esc: u8, high: bool);
    /// `false`: Eingang mit Widerstand nach oben. C: `setEscOutput`, `setEscInput`
    fn set_output(&mut self, esc: u8, output: bool);
    /// Statusleuchte während der Übertragung. C: `LED0_ON`, `LED0_OFF`
    fn led(&mut self, on: bool);
}
