// SPDX-License-Identifier: GPL-3.0-or-later

//! Stapelbedarf messen: Beim Start wird der freie Stapel mit einem Muster gefüllt, später zeigt der noch
//! unberührte Teil, wie viel nie gebraucht wurde. Ein Überlauf lässt den Chip ohne Meldung stehen.

/// Muster im unberührten Stapel
pub const PATTERN: u32 = 0x5AFE_57AC;

/// Sucht schrittweise das unterste überschriebene Wort. Je Aufruf nur wenige Worte, damit der Regler nicht wartet.
#[derive(Clone, Copy, Debug)]
pub struct Watermark {
    /// Unberührte Worte ab dem unteren Ende, soweit bisher bekannt
    free: usize,
    next: usize,
}

impl Watermark {
    /// `painted`: Zahl der gefüllten Worte ab dem unteren Ende
    pub const fn new(painted: usize) -> Self {
        Self {
            free: painted,
            next: 0,
        }
    }

    /// Prüft bis zu `count` Worte; `read` liefert das Wort mit diesem Abstand vom unteren Ende.
    pub fn step(&mut self, count: usize, read: impl Fn(usize) -> u32) {
        for _ in 0..count {
            if self.next >= self.free {
                self.next = 0;
                return;
            }
            if read(self.next) != PATTERN {
                self.free = self.next;
                self.next = 0;
                return;
            }
            self.next += 1;
        }
    }

    pub fn free_bytes(&self) -> u32 {
        (self.free * 4) as u32
    }
}

#[cfg(feature = "hw")]
extern "C" {
    static mut _stack_end: u32;
    static mut _stack_start: u32;
}

/// Grösse in Bytes und oberes Ende. C: `stackTotalSize`, `stackHighMem` (src/main/fc/stack.c)
#[cfg(feature = "hw")]
pub fn bounds() -> (u32, u32) {
    let (end, start) = (&raw const _stack_end, &raw const _stack_start);
    ((start as u32).saturating_sub(end as u32), start as u32)
}

/// Füllt den freien Stapel; einmal ganz am Anfang aufrufen, bevor Interrupts laufen.
#[cfg(feature = "hw")]
#[inline(never)]
pub fn paint() -> Watermark {
    let end = &raw mut _stack_end;
    // Abstand zum eigenen Rahmen
    let top = cortex_m::register::msp::read().saturating_sub(256);
    let words = (top.saturating_sub(end as u32) / 4) as usize;
    for i in 0..words {
        // SAFETY: Zwischen dem Ende des Stapels und dem Stapelzeiger liegt nur unbenutzter Stapel.
        unsafe { end.add(i).write_volatile(PATTERN) };
    }
    Watermark::new(words)
}

/// Ein Wort des Stapels, für [`Watermark::step`].
#[cfg(feature = "hw")]
pub fn word(index: usize) -> u32 {
    let end = &raw const _stack_end;
    // SAFETY: `Watermark` fragt nur nach Worten, die `paint` geschrieben hat.
    unsafe { end.add(index).read_volatile() }
}

#[cfg(test)]
mod tests {
    use super::{Watermark, PATTERN};

    #[test]
    fn finds_the_lowest_touched_word() {
        let mut stack = [PATTERN; 100];
        let mut mark = Watermark::new(100);
        let run = |stack: &[u32; 100], mark: &mut Watermark| {
            for _ in 0..40 {
                mark.step(7, |i| stack[i]);
            }
        };
        run(&stack, &mut mark);
        assert_eq!(mark.free_bytes(), 400);
        stack[60] = 1;
        run(&stack, &mut mark);
        assert_eq!(mark.free_bytes(), 240);
        // Tiefer, mit unberührtem Loch darüber
        stack[20] = 0;
        run(&stack, &mut mark);
        assert_eq!(mark.free_bytes(), 80);
        // Zurück auf das Muster: der Bedarf bleibt gemerkt
        stack[20] = PATTERN;
        run(&stack, &mut mark);
        assert_eq!(mark.free_bytes(), 80);
        stack[0] = 0;
        run(&stack, &mut mark);
        assert_eq!(mark.free_bytes(), 0);
        run(&stack, &mut mark);
    }
}
