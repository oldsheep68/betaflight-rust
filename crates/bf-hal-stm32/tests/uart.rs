// SPDX-License-Identifier: GPL-3.0-or-later
//! Serielle Schnittstellen gegen ein Registermodell nach RM0090, Kapitel 30.

use bf_hal_stm32::chip::{F405, F411};
use bf_hal_stm32::gpio::Pin;
use bf_hal_stm32::mmio::Mmio;
use bf_hal_stm32::uart::{divider, has_pin, info, Settings, Uart};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};

const TXE: u32 = 1 << 7;
const TC: u32 = 1 << 6;
const RXNE: u32 = 1 << 5;
const ORE: u32 = 1 << 3;

/// Eine Schnittstelle mit Schieberegister: `step` überträgt ein Byte.
struct Chip {
    base: u32,
    regs: RefCell<HashMap<u32, u32>>,
    status: Cell<u32>,
    received: Cell<u8>,
    /// Datenregister und Schieberegister des Senders
    holding: Cell<Option<u8>>,
    shifting: Cell<Option<u8>>,
    line: RefCell<Vec<u8>>,
}

impl Chip {
    fn new(id: u8) -> Self {
        Self {
            base: info(id).unwrap().base,
            regs: RefCell::default(),
            status: Cell::new(TXE | TC),
            received: Cell::new(0),
            holding: Cell::new(None),
            shifting: Cell::new(None),
            line: RefCell::default(),
        }
    }
    fn reg(&self, offset: u32) -> u32 {
        self.at(self.base + offset)
    }
    fn at(&self, addr: u32) -> u32 {
        self.regs.borrow().get(&addr).copied().unwrap_or(0)
    }
    /// Ein Byte trifft ein.
    fn arrive(&self, byte: u8) {
        if self.status.get() & RXNE != 0 {
            self.status.set(self.status.get() | ORE);
        } else {
            self.received.set(byte);
            self.status.set(self.status.get() | RXNE);
        }
    }
    /// Der Interrupt steht an.
    fn irq(&self) -> bool {
        let (cr1, sr) = (self.reg(0xC), self.status.get());
        cr1 & 1 << 5 != 0 && sr & (RXNE | ORE) != 0 || cr1 & 1 << 7 != 0 && sr & TXE != 0
    }
    /// Eine Byte-Zeit vergeht.
    fn step(&self) {
        if let Some(byte) = self.shifting.take() {
            self.line.borrow_mut().push(byte);
            if self.reg(0x14) & 1 << 3 != 0 {
                self.arrive(byte);
            }
        }
        self.shifting.set(self.holding.take());
        let idle = self.shifting.get().is_none();
        self.status
            .set(self.status.get() | TXE | if idle { TC } else { 0 });
    }
}

impl Mmio for Chip {
    fn read(&self, addr: u32) -> u32 {
        match addr.wrapping_sub(self.base) {
            0 => self.status.get(),
            4 => {
                self.status.set(self.status.get() & !(RXNE | ORE));
                self.received.get().into()
            }
            _ => self.at(addr),
        }
    }
    fn write(&self, addr: u32, value: u32) {
        if addr == self.base + 4 {
            assert!(self.holding.get().is_none(), "Byte überschrieben");
            self.holding.set(Some(value as u8));
            self.status.set(self.status.get() & !(TXE | TC));
        } else {
            self.regs.borrow_mut().insert(addr, value);
        }
    }
    fn read8(&self, _: u32) -> u8 {
        unreachable!()
    }
    fn write8(&self, _: u32, _: u8) {
        unreachable!()
    }
}

const PLAIN: Settings = Settings {
    baud: 115_200,
    rx: true,
    tx: true,
    two_stop_bits: false,
    even_parity: false,
    half_duplex: false,
};

/// Interrupts bedienen, dann eine Byte-Zeit; bis nichts mehr läuft.
fn run(chip: &Chip, uart: &Uart<'_, &Chip>, now: &mut u32, mut each: impl FnMut(u32)) {
    loop {
        for _ in 0..4 {
            if chip.irq() {
                uart.on_irq(*now);
            }
        }
        assert!(!chip.irq(), "Interrupt hört nicht auf");
        each(*now);
        if chip.holding.get().is_none() && chip.shifting.get().is_none() {
            return;
        }
        chip.step();
        *now = now.wrapping_add(10);
    }
}

#[test]
fn dividers() {
    // RM0090, Tabelle 135: 42 MHz, 115200 -> 22,8125 = 365/16
    assert_eq!(divider(42_000_000, 115_200), Some(365));
    assert_eq!(divider(84_000_000, 115_200), Some(729));
    assert_eq!(divider(42_000_000, 420_000), Some(100));
    assert_eq!(divider(84_000_000, 9_600), Some(8750));
    assert_eq!(divider(42_000_000, 1_870_000), Some(22));
    assert_eq!(divider(42_000_000, 2_625_000), Some(16));
    assert_eq!(divider(42_000_000, 5_250_000), None);
    assert_eq!(divider(84_000_000, 1_200), None);
    assert_eq!(divider(84_000_000, 0), None);
    assert_eq!(divider(u32::MAX, u32::MAX), None);
}

#[test]
fn pins() {
    let p = |port, num| Pin { port, num };
    // JHEF405PRO
    for (id, tx, rx) in [
        (1, p(1, 6), p(0, 10)),
        (2, p(3, 5), p(3, 6)),
        (3, p(1, 10), p(1, 11)),
        (4, p(0, 0), p(0, 1)),
        (5, p(2, 12), p(3, 2)),
        (6, p(2, 6), p(2, 7)),
    ] {
        assert!(has_pin(&F405, id, tx, true) && has_pin(&F405, id, rx, false));
        assert!(!has_pin(&F405, id, tx, false) && !has_pin(&F405, id, rx, true));
        let other = id % 6 + 1;
        assert!(!has_pin(&F405, other, tx, true) && !has_pin(&F405, other, rx, false));
        assert_eq!(has_pin(&F411, id, rx, false), matches!(id, 1 | 2 | 6));
    }
    assert!(has_pin(&F411, 1, p(0, 15), true) && !has_pin(&F405, 1, p(0, 15), true));
    assert!(has_pin(&F411, 6, p(0, 12), false) && !has_pin(&F405, 6, p(0, 12), false));
    assert!(!has_pin(&F405, 0, p(0, 9), true) && !has_pin(&F405, 7, p(0, 9), true));
    assert!(info(0).is_none() && info(7).is_none());
}

#[test]
fn registers() {
    for (id, clock, bit, af) in [
        (1, 0x4002_3844, 4, 7),
        (2, 0x4002_3840, 17, 7),
        (3, 0x4002_3840, 18, 7),
        (4, 0x4002_3840, 19, 8),
        (5, 0x4002_3840, 20, 8),
        (6, 0x4002_3844, 5, 8),
    ] {
        let chip = Chip::new(id);
        let uart = Uart::new(&chip, info(id).unwrap(), Box::leak(Box::default()));
        assert_eq!(info(id).unwrap().af, af);
        assert!(uart.start(42_000_000, &PLAIN));
        assert_eq!(chip.at(clock), 1 << bit);
        assert_eq!(chip.reg(8), 365);
        assert_eq!(chip.reg(0xC), 1 << 13 | 1 << 5 | 1 << 3 | 1 << 2);
        assert_eq!((chip.reg(0x10), chip.reg(0x14)), (0, 0));
    }
    let chip = Chip::new(1);
    let uart = Uart::new(&chip, info(1).unwrap(), Box::leak(Box::default()));
    // SBUS: gerade Parität, zwei Stoppbits, nur Empfang
    let sbus = Settings {
        baud: 100_000,
        tx: false,
        two_stop_bits: true,
        even_parity: true,
        ..PLAIN
    };
    assert!(uart.start(84_000_000, &sbus));
    assert_eq!(chip.reg(0xC), 1 << 13 | 1 << 12 | 1 << 10 | 1 << 5 | 1 << 2);
    assert_eq!((chip.reg(0x10), chip.reg(8)), (2 << 12, 840));
    let wire = Settings {
        rx: false,
        half_duplex: true,
        ..PLAIN
    };
    assert!(uart.start(84_000_000, &wire));
    assert_eq!(chip.reg(0xC), 1 << 13 | 1 << 3);
    assert_eq!((chip.reg(0x10), chip.reg(0x14)), (0, 1 << 3));
    uart.enable_transmitter(false);
    assert_eq!(chip.reg(0xC), 1 << 13);
    uart.enable_transmitter(true);
    assert_eq!(chip.reg(0xC), 1 << 13 | 1 << 3);
    // Unmögliche Baudrate: aus
    assert!(!uart.start(84_000_000, &Settings { baud: 0, ..PLAIN }));
    assert_eq!(chip.reg(0xC), 0);
}

#[test]
fn half_duplex_hears_itself() {
    let chip = Chip::new(3);
    let uart = Uart::new(&chip, info(3).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(
        42_000_000,
        &Settings {
            half_duplex: true,
            ..PLAIN
        }
    ));
    let mut now = 0xFFFF_F000;
    let mut echo = VecDeque::new();
    let data: Vec<u8> = (0..1000u32).map(|i| (i * 7 + i / 256) as u8).collect();
    for part in data.chunks(100) {
        assert_eq!(uart.queue(part), 100);
        assert!(!uart.tx_empty());
        uart.kick();
        run(&chip, &uart, &mut now, |now| {
            while let Some(e) = uart.read(now) {
                echo.push_back(e);
            }
        });
        assert!(uart.tx_empty() && uart.tx_complete());
        assert_eq!(chip.reg(0xC) & 1 << 7, 0, "TXE-Interrupt aus");
    }
    assert_eq!(*chip.line.borrow(), data);
    assert_eq!(echo.iter().map(|e| e.0).collect::<Vec<_>>(), data);
    // Zeit über den Umlauf des Zählers hinweg
    let times: Vec<u32> = echo.iter().map(|e| e.1.wrapping_sub(0xFFFF_F000)).collect();
    assert!(times.is_sorted() && times[0] == 20, "{:?}", &times[..5]);
    assert_eq!(times[99] - times[0], 990);
    assert_eq!(uart.lost(), 0);
}

#[test]
fn receive_buffer_keeps_the_oldest() {
    let chip = Chip::new(2);
    let uart = Uart::new(&chip, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(42_000_000, &PLAIN));
    for i in 0..300u32 {
        chip.arrive(i as u8);
        uart.on_irq(i * 1000);
    }
    assert_eq!((uart.available(), uart.lost()), (256, 44));
    // Zeitstempel bis 8 s Alter
    for i in 0..256u32 {
        assert_eq!(uart.read(8_000_000), Some((i as u8, i * 1000)));
    }
    assert_eq!((uart.read(0), uart.available()), (None, 0));
    // Vom Chip überschrieben: das ältere Byte bleibt, der Verlust zählt
    chip.arrive(1);
    chip.arrive(2);
    uart.on_irq(5);
    assert_eq!((uart.read(5), uart.read(5)), (Some((1, 5)), None));
    assert_eq!(uart.lost(), 45);
    chip.status.set(ORE | TXE);
    uart.on_irq(6);
    assert_eq!((uart.available(), uart.lost()), (0, 46));
    assert_eq!(chip.status.get() & ORE, 0);
    // Neu einrichten verwirft Altes
    chip.arrive(3);
    uart.on_irq(7);
    assert!(uart.start(42_000_000, &PLAIN));
    assert_eq!(uart.available(), 0);
}

/// Zwischen dem Lesen der Uhr und dem Abholen kann ein Interrupt liegen; am Board gefunden.
#[test]
fn byte_newer_than_the_clock_reading() {
    let chip = Chip::new(2);
    let uart = Uart::new(&chip, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(42_000_000, &PLAIN));
    for (now, at) in [
        (1_000, 1_003),
        (0xFF_FFFF, 0x100_0002),
        (u32::MAX, 1),
        (0, u32::MAX),
        (7, 7),
    ] {
        chip.arrive(9);
        uart.on_irq(at);
        assert_eq!(uart.read(now), Some((9, at)));
    }
}

#[test]
fn transmit_buffer_limit() {
    let chip = Chip::new(6);
    let uart = Uart::new(&chip, info(6).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(84_000_000, &PLAIN));
    assert_eq!(uart.tx_free(), 1279);
    uart.kick();
    assert_eq!(chip.reg(0xC) & 1 << 7, 0, "nichts zu senden");
    assert_eq!(uart.queue(&[7; 1000]), 1000);
    assert_eq!(uart.queue(&[8; 1000]), 279);
    assert_eq!((uart.queue(&[9]), uart.tx_free()), (0, 0));
    assert!(!uart.tx_complete());
    // Vor `kick` sendet auch ein Empfangs-Interrupt nichts.
    chip.arrive(1);
    uart.on_irq(0);
    assert_eq!(uart.tx_free(), 0);
    uart.kick();
    let mut now = 0;
    run(&chip, &uart, &mut now, |_| ());
    assert_eq!(chip.line.borrow().len(), 1279);
    assert_eq!(uart.tx_free(), 1279);
    // Neu einrichten verwirft Ungesendetes
    uart.queue(&[1, 2, 3]);
    assert!(uart.start(84_000_000, &PLAIN));
    assert!(uart.tx_empty());
}
