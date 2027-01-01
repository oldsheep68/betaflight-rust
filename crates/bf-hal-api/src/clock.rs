// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/time.h und src/main/drivers/system.h

/// Systemzeit und Zykluszähler.
///
/// C: src/main/drivers/time.h (`micros`, `millis`), src/main/drivers/system.h
/// (`getCycleCounter`, `clockMicrosToCycles`).
pub trait Clock {
    /// C: src/main/drivers/time.h: `timeUs_t micros(void)`.
    fn micros(&self) -> u32;
    /// C: src/main/drivers/time.h: `timeMs_t millis(void)`.
    fn millis(&self) -> u32;
    /// C: src/main/drivers/system.h: `uint32_t getCycleCounter(void)`.
    fn cycles(&self) -> u32;
    /// Anzahl Zyklen je Mikrosekunde (`usTicks` in `clockMicrosToCycles`).
    ///
    /// C: src/main/drivers/system.h: `uint32_t clockMicrosToCycles(uint32_t micros)`.
    fn cycles_per_us(&self) -> u32;
}

/// C: src/main/drivers/system.h: `uint32_t clockMicrosToCycles(uint32_t micros)`
/// (`return micros * usTicks`).
pub fn micros_to_cycles(us: u32, cycles_per_us: u32) -> u32 {
    us.wrapping_mul(cycles_per_us)
}
