// SPDX-License-Identifier: GPL-3.0-or-later
//! T-310: Zeitbasis gegen ein SysTick-Modell mit bekannter wahrer Zeit.

use bf_hal_stm32::time::{TickRegs, TimeBase};
use std::cell::Cell;

const US_TICKS: u64 = 168;
const PERIOD: u64 = US_TICKS * 1000;

/// SysTick: Jeder Registerzugriff kostet `step` Takte.
struct Model<'a> {
    base: &'a TimeBase,
    now: Cell<u64>,
    step: u64,
    /// Takte vom Umlauf bis zum Handler.
    latency: u64,
    /// Umlaeufe, die der Handler gezaehlt hat.
    handled: Cell<u64>,
    /// Umlaeufe bis zum letzten Lesen von COUNTFLAG.
    flag_read: Cell<u64>,
    interrupt: Cell<bool>,
    masked: Cell<bool>,
}

impl<'a> Model<'a> {
    fn new(base: &'a TimeBase, start: u64, step: u64) -> Self {
        base.set_us_ticks(US_TICKS as u32);
        Self {
            base,
            now: Cell::new(start),
            step,
            latency: 0,
            handled: Cell::new(0),
            flag_read: Cell::new(0),
            interrupt: Cell::new(false),
            masked: Cell::new(false),
        }
    }

    fn advance(&self, cycles: u64) {
        self.now.set(self.now.get() + cycles);
        self.run_handler();
    }

    fn run_handler(&self) {
        while !self.interrupt.get()
            && !self.masked.get()
            && self.handled.get() < self.now.get().saturating_sub(self.latency) / PERIOD
        {
            self.handled.set(self.handled.get() + 1);
            self.interrupt.set(true);
            self.base.on_systick(self);
            self.interrupt.set(false);
        }
    }
}

impl TickRegs for Model<'_> {
    fn val(&self) -> u32 {
        let val = PERIOD - 1 - self.now.get() % PERIOD;
        self.advance(self.step);
        val as u32
    }

    fn take_countflag(&self) -> bool {
        let wraps = self.now.get() / PERIOD;
        let set = wraps > self.flag_read.get();
        self.flag_read.set(wraps);
        self.advance(self.step);
        set
    }

    fn in_interrupt(&self) -> bool {
        self.interrupt.get()
    }

    fn critical<T>(&self, f: impl FnOnce() -> T) -> T {
        let was = self.masked.replace(true);
        let result = f();
        self.masked.set(was);
        self.run_handler();
        result
    }
}

/// Zwischen Anfang und Ende des Aufrufs, mit 1 us Rundung.
fn check(model: &Model) {
    let before = model.now.get() / US_TICKS;
    let us = u64::from(model.base.micros(model));
    let after = model.now.get() / US_TICKS;
    assert!(
        (before..=after + 1).contains(&us),
        "{us} nicht in {before}..={after}"
    );
}

#[test]
fn micros_is_exact_around_every_rollover() {
    for step in [1, 3, 7] {
        let base = TimeBase::new();
        let mut model = Model::new(&base, 0, step);
        model.latency = 12;
        model.advance(PERIOD + 5);
        for i in 0..200_000u64 {
            // Meist grob, um den Umlauf fein.
            let phase = model.now.get() % PERIOD;
            model.advance(if !(200..PERIOD - 200).contains(&phase) {
                i % 5 + 1
            } else {
                9_973
            });
            check(&model);
        }
    }
}

/// In einem Interrupt mit Vorrang steht SysTick aus; `micros` zaehlt einen
/// Umlauf trotzdem mit, auch bei mehreren Aufrufen.
#[test]
fn micros_in_interrupt_counts_a_pending_rollover() {
    for lead in (0..400).chain([5_000, 100_000]) {
        let base = TimeBase::new();
        let model = Model::new(&base, 0, 2);
        model.advance(3 * PERIOD - lead);
        model.interrupt.set(true);
        for _ in 0..40 {
            check(&model);
            model.advance(11);
        }
        model.interrupt.set(false);
        model.run_handler();
        check(&model);
        assert_eq!(u64::from(base.millis()), model.now.get() / PERIOD);
    }
}

/// Umlauf nach 2^32 us ohne Sprung.
#[test]
fn micros_wraps_after_71_minutes() {
    let base = TimeBase::new();
    let model = Model::new(&base, 0, 0);
    model.advance(PERIOD * 4_294_966 + PERIOD / 2);
    let mut last = base.micros(&model);
    assert!(last > u32::MAX - 1000);
    for _ in 0..1000 {
        model.advance(US_TICKS);
        let now = base.micros(&model);
        assert!((1..=2).contains(&now.wrapping_sub(last)));
        last = now;
    }
    assert!(last < 1000);
}
