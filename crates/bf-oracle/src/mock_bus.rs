// SPDX-License-Identifier: GPL-3.0-or-later
//! Sensorattrappe für Treibertests: Registerspeicher mit Bänken und lückenlosem Protokoll.

use bf_hal_api::bus::SensorBus;
use std::collections::HashMap;

/// Ein Vorgang auf dem Bus, in der Reihenfolge des Auftretens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Clock(u32),
    Write(u8, u8),
    WriteMany(u8, Vec<u8>),
    /// Registeradresse ohne 0x80, Anzahl gelesener Bytes
    Read(u8, usize),
    Cs(bool),
    DelayUs(u32),
}

/// Registerspeicher. `bank_select` nennt das Register, das die Bank umschaltet (ICM-426xx: 0x76).
#[derive(Default)]
pub struct MockBus {
    pub log: Vec<Op>,
    pub bank_select: Option<u8>,
    pub bank: u8,
    /// Bytes ohne Bedeutung vor den Daten (BMI270: 1)
    pub dummy: usize,
    regs: HashMap<(u8, u8), u8>,
    /// Antworten, die je einmal vor dem gespeicherten Wert geliefert werden
    once: HashMap<u8, Vec<u8>>,
}

impl MockBus {
    pub fn new() -> Self {
        Self::default()
    }

    /// Belegt ein Register, ohne das Protokoll zu verändern.
    pub fn set(&mut self, bank: u8, reg: u8, value: u8) {
        self.regs.insert((bank, reg), value);
    }

    /// Aktueller Wert eines Registers; nie beschriebene liefern 0.
    pub fn get(&self, bank: u8, reg: u8) -> u8 {
        self.regs.get(&(bank, reg)).copied().unwrap_or(0)
    }

    /// Die nächsten Lesezugriffe auf `reg` liefern diese Werte, danach gilt wieder der gespeicherte.
    pub fn answer_once(&mut self, reg: u8, values: &[u8]) {
        self.once.entry(reg).or_default().extend(values);
    }

    /// Protokollierte Schreibzugriffe als (Register, Wert).
    pub fn writes(&self) -> Vec<(u8, u8)> {
        self.log
            .iter()
            .filter_map(|op| match op {
                Op::Write(reg, value) => Some((*reg, *value)),
                _ => None,
            })
            .collect()
    }

    /// Summe aller Wartezeiten.
    pub fn waited_us(&self) -> u32 {
        self.log
            .iter()
            .map(|op| if let Op::DelayUs(us) = op { *us } else { 0 })
            .sum()
    }
}

impl SensorBus for MockBus {
    fn set_max_clock(&mut self, hz: u32) {
        self.log.push(Op::Clock(hz));
    }

    fn write_reg(&mut self, reg: u8, value: u8) {
        assert_eq!(reg & 0x80, 0, "Schreiben mit gesetztem Lesebit");
        self.log.push(Op::Write(reg, value));
        if self.bank_select == Some(reg) {
            self.bank = value;
        } else {
            self.regs.insert((self.bank, reg), value);
        }
    }

    fn write_regs(&mut self, reg: u8, data: &[u8]) {
        assert_eq!(reg & 0x80, 0, "Schreiben mit gesetztem Lesebit");
        self.log.push(Op::WriteMany(reg, data.to_vec()));
    }

    fn read_regs(&mut self, reg: u8, buf: &mut [u8]) {
        let reg = reg & 0x7F;
        self.log.push(Op::Read(reg, buf.len()));
        for (i, slot) in buf.iter_mut().enumerate() {
            let Some(i) = i.checked_sub(self.dummy) else {
                *slot = 0;
                continue;
            };
            let at = reg.wrapping_add(i as u8);
            *slot = match self.once.get_mut(&at) {
                Some(values) if !values.is_empty() => values.remove(0),
                _ => self.get(self.bank, at),
            };
        }
    }

    fn set_cs(&mut self, high: bool) {
        self.log.push(Op::Cs(high));
    }

    fn delay_us(&mut self, us: u32) {
        self.log.push(Op::DelayUs(us));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banks_dummy_and_single_answers() {
        let mut bus = MockBus::new();
        bus.bank_select = Some(0x76);
        bus.write_reg(0x76, 1);
        bus.write_reg(0x0C, 5);
        bus.write_reg(0x76, 0);
        assert_eq!((bus.get(1, 0x0C), bus.read_reg(0x0C)), (5, 0));
        bus.set(0, 0x75, 0x47);
        bus.answer_once(0x75, &[0xFF]);
        assert_eq!((bus.read_reg(0xF5), bus.read_reg(0x75)), (0xFF, 0x47));
        bus.dummy = 1;
        let mut buf = [9u8; 2];
        bus.read_regs(0x75, &mut buf);
        assert_eq!(buf, [0, 0x47]);
        assert_eq!(bus.writes(), [(0x76, 1), (0x0C, 5), (0x76, 0)]);
        bus.delay_ms(2);
        assert_eq!(bus.waited_us(), 2000);
    }
}
