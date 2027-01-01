// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/serial_uart.c (Empfangspuffer)

//! Empfangspuffer mit Zeitstempel für die seriellen Schnittstellen.
//! Schreiber ist der Interrupt, Leser die Hauptschleife; beide UART-Treiber
//! (`uart` für den F405, `bf_hal_g4::uart` für den G4) benutzen denselben Puffer.

use core::sync::atomic::{AtomicU32, Ordering};

/// Empfangene Bytes mit Zeitstempel. Schreiber ist der Interrupt, Leser die Hauptschleife.
/// Ist er voll, gehen die neuen Bytes verloren; in C verdrängen sie alle alten.
pub struct RxRing {
    /// Bits 0..8 Byte, darüber die unteren 24 Bits der Zeit
    buf: [AtomicU32; 256],
    head: AtomicU32,
    tail: AtomicU32,
}

impl Default for RxRing {
    fn default() -> Self {
        Self::new()
    }
}

impl RxRing {
    /// Leerer Puffer. C: keine Entsprechung; bisher initialisierte jeder Treiber den Puffer selbst.
    pub const fn new() -> Self {
        Self {
            buf: [const { AtomicU32::new(0) }; 256],
            head: AtomicU32::new(0),
            tail: AtomicU32::new(0),
        }
    }

    pub fn len(&self) -> u32 {
        self.head
            .load(Ordering::Acquire)
            .wrapping_sub(self.tail.load(Ordering::Acquire))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn slot(&self, at: u32) -> Option<&AtomicU32> {
        self.buf.get(at as usize % self.buf.len())
    }

    pub fn push(&self, byte: u8, now_us: u32) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        if self.len() as usize >= self.buf.len() {
            return false;
        }
        if let Some(slot) = self.slot(head) {
            slot.store(now_us << 8 | u32::from(byte), Ordering::Relaxed);
        }
        self.head.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    pub fn pop(&self, now_us: u32) -> Option<(u8, u32)> {
        if self.is_empty() {
            return None;
        }
        let tail = self.tail.load(Ordering::Relaxed);
        let entry = self.slot(tail)?.load(Ordering::Relaxed);
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        // Mit Vorzeichen: Das Byte kann eintreffen, nachdem der Aufrufer die Uhr gelesen hat, und ist dann jünger.
        let age = ((now_us << 8).wrapping_sub(entry & !0xFF) as i32) >> 8;
        Some((entry as u8, now_us.wrapping_sub(age as u32)))
    }
}
