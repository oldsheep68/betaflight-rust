// SPDX-License-Identifier: GPL-3.0-or-later
//! Registerzugriff hinter einem Trait, damit Tests am PC ein Modell einsetzen können.

pub trait Mmio {
    fn read(&self, addr: u32) -> u32;
    fn write(&self, addr: u32, value: u32);
    fn read8(&self, addr: u32) -> u8;
    fn write8(&self, addr: u32, value: u8);

    /// Liest einmal, löscht `clear`, setzt `set` und schreibt einmal.
    fn modify(&self, addr: u32, clear: u32, set: u32) {
        self.write(addr, (self.read(addr) & !clear) | set);
    }

    /// Liest höchstens `polls` Mal, bis `(Wert & mask) == value`. `false`: nie eingetreten.
    fn wait(&self, addr: u32, mask: u32, value: u32, polls: u32) -> bool {
        (0..polls).any(|_| self.read(addr) & mask == value)
    }
}

impl<M: Mmio + ?Sized> Mmio for &M {
    fn read(&self, addr: u32) -> u32 {
        (**self).read(addr)
    }

    fn write(&self, addr: u32, value: u32) {
        (**self).write(addr, value);
    }

    fn read8(&self, addr: u32) -> u8 {
        (**self).read8(addr)
    }

    fn write8(&self, addr: u32, value: u8) {
        (**self).write8(addr, value);
    }
}

/// Echte Register des Chips.
#[cfg(target_os = "none")]
#[derive(Clone, Copy)]
pub struct HwMmio;

#[cfg(target_os = "none")]
impl Mmio for HwMmio {
    fn read(&self, addr: u32) -> u32 {
        // SAFETY: Alle Aufrufer nehmen feste Registeradressen ihres Chips, ausgerichtet und lesbar.
        unsafe { (addr as *const u32).read_volatile() }
    }

    fn write(&self, addr: u32, value: u32) {
        // SAFETY: wie `read`; Flash-Adressen prüft `flash` vor dem Schreiben.
        unsafe { (addr as *mut u32).write_volatile(value) };
        // Ein Takt- oder Freigabebit muss wirken, bevor der nächste Zugriff kommt.
        cortex_m::asm::dsb();
    }

    fn read8(&self, addr: u32) -> u8 {
        // SAFETY: wie `read`.
        unsafe { (addr as *const u8).read_volatile() }
    }

    fn write8(&self, addr: u32, value: u8) {
        // SAFETY: wie `write`.
        unsafe { (addr as *mut u8).write_volatile(value) };
    }
}
