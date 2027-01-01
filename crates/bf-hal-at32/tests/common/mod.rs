// SPDX-License-Identifier: GPL-3.0-or-later
//! Registermodell für alle Tests dieses Crates. Einbinden mit `mod common;`.
#![allow(dead_code)]

use bf_hal_api::clock::Clock;
use bf_hal_at32::mmio::Mmio;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Read(u32),
    Write(u32, u32),
    Read8(u32),
    Write8(u32, u8),
}

pub type Regs = BTreeMap<u32, u32>;
type Hook = Box<dyn FnMut(&mut Regs, Op)>;

/// Merkt sich jeden Registerwert und jeden Zugriff. Nie geschriebene Register lesen 0.
#[derive(Default)]
pub struct Model {
    regs: RefCell<Regs>,
    log: RefCell<Vec<Op>>,
    hook: RefCell<Option<Hook>>,
}

impl Model {
    pub fn new() -> Self {
        Self::default()
    }

    /// `hook` läuft nach jedem Schreiben und **vor** jedem Lesen. Damit spielt der Test die Hardware,
    /// zum Beispiel ein Bereit-Bit setzen, sobald das Freigabebit geschrieben wurde.
    pub fn with_hook(hook: impl FnMut(&mut Regs, Op) + 'static) -> Self {
        let m = Self::default();
        *m.hook.borrow_mut() = Some(Box::new(hook));
        m
    }

    /// Startwert setzen, ohne Eintrag im Protokoll.
    pub fn set(&self, addr: u32, value: u32) {
        self.regs.borrow_mut().insert(addr, value);
    }

    /// Wert ansehen, ohne Eintrag im Protokoll.
    pub fn get(&self, addr: u32) -> u32 {
        self.regs.borrow().get(&addr).copied().unwrap_or(0)
    }

    pub fn log(&self) -> Vec<Op> {
        self.log.borrow().clone()
    }

    pub fn clear_log(&self) {
        self.log.borrow_mut().clear();
    }

    /// Alle 32-Bit-Schreibzugriffe in ihrer Reihenfolge.
    pub fn writes(&self) -> Vec<(u32, u32)> {
        self.log()
            .iter()
            .filter_map(|op| match *op {
                Op::Write(a, v) => Some((a, v)),
                _ => None,
            })
            .collect()
    }

    fn run_hook(&self, op: Op) {
        self.log.borrow_mut().push(op);
        if let Some(h) = self.hook.borrow_mut().as_mut() {
            h(&mut self.regs.borrow_mut(), op);
        }
    }
}

impl Mmio for Model {
    fn read(&self, addr: u32) -> u32 {
        self.run_hook(Op::Read(addr));
        self.get(addr)
    }

    fn write(&self, addr: u32, value: u32) {
        self.set(addr, value);
        self.run_hook(Op::Write(addr, value));
    }

    fn read8(&self, addr: u32) -> u8 {
        self.run_hook(Op::Read8(addr));
        self.get(addr) as u8
    }

    fn write8(&self, addr: u32, value: u8) {
        self.set(addr, u32::from(value));
        self.run_hook(Op::Write8(addr, value));
    }
}

/// Uhr mit 288 Zyklen je µs; jeder Aufruf von `cycles` kostet 288 Zyklen.
#[derive(Default)]
pub struct TestClock(pub Cell<u32>);

impl Clock for TestClock {
    fn micros(&self) -> u32 {
        self.0.get() / 288
    }

    fn millis(&self) -> u32 {
        self.micros() / 1000
    }

    fn cycles(&self) -> u32 {
        self.0.set(self.0.get().wrapping_add(288));
        self.0.get()
    }

    fn cycles_per_us(&self) -> u32 {
        288
    }
}
