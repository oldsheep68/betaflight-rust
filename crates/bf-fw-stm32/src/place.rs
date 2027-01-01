// SPDX-License-Identifier: GPL-3.0-or-later

//! Statischer Platz für grosse Teile der Firmware, die erst beim Start entstehen (App, Regler, Schnittstelle).
//! Auf dem Stapel hätten sie samt Kopien keinen Platz.

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicBool, Ordering};

pub struct Place<T> {
    value: UnsafeCell<MaybeUninit<T>>,
    used: AtomicBool,
}

// SAFETY: `put` gibt höchstens einmal eine Referenz heraus, dafür sorgt `used`. Danach gehört der Inhalt allein
// dem Aufrufer. Alle Plätze werden im Hauptprogramm gefüllt und benutzt, nie in einem Interrupt.
unsafe impl<T> Sync for Place<T> {}

impl<T> Place<T> {
    pub const fn new() -> Self {
        Self {
            value: UnsafeCell::new(MaybeUninit::uninit()),
            used: AtomicBool::new(false),
        }
    }

    /// Baut den Inhalt und gibt die einzige Referenz darauf zurück; `None` beim zweiten Aufruf. Nicht
    /// eingebettet, damit der Stapel der Zwischenkopie beim Rücksprung wieder frei ist.
    #[inline(never)]
    #[allow(clippy::mut_from_ref)] // höchstens einmal, siehe `used`
    pub fn put(&'static self, make: impl FnOnce() -> T) -> Option<&'static mut T> {
        if self.used.swap(true, Ordering::AcqRel) {
            return None;
        }
        // SAFETY: `used` war falsch, es gibt also keine andere Referenz auf den Platz.
        Some(unsafe { (*self.value.get()).write(make()) })
    }
}

impl<T> Default for Place<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::Place;

    #[test]
    fn gives_out_one_reference() {
        static PLACE: Place<[u32; 4]> = Place::new();
        let first = PLACE.put(|| [1, 2, 3, 4]).expect("erster Aufruf");
        first[2] = 7;
        assert!(PLACE.put(|| panic!("darf nicht bauen")).is_none());
        assert_eq!(first, &[1, 2, 7, 4]);
    }
}
