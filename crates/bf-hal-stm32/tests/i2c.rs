// SPDX-License-Identifier: GPL-3.0-or-later
//! I2C gegen ein Modell der Einheit und eines Bausteins mit 256 Registern, nach RM0090 Kapitel 27.3.3.
//! Das Modell kennt je ein Daten- und ein Schieberegister, hält den Takt an und merkt sich, was auf dem Bus geschah.

use bf_hal_stm32::i2c::{timing, unstick, I2c, Job, Lines, Start, Timing, I2C1_BASE, MAX_READ};
use bf_hal_stm32::mmio::Mmio;
use std::cell::RefCell;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bus {
    Start,
    /// Adressbyte, bestätigt
    Address(u8, bool),
    /// Vom Master gesendetes Byte
    Sent(u8),
    /// Empfangenes Byte, bestätigt
    Received(u8, bool),
    Stop,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Idle,
    WaitAddress,
    /// Adresse bestätigt, Takt angehalten, bis SR2 gelesen ist
    Stretch(bool),
    Send,
    Receive,
    /// Letztes Byte abgelehnt
    Ended,
}

struct Chip {
    cr1: u32,
    cr2: u32,
    sr1: u32,
    ccr: u32,
    trise: u32,
    oar1: u32,
    dr: u8,
    shift: Option<u8>,
    tx: Option<u8>,
    phase: Phase,
    sr1_seen: bool,
    count: usize,
    regs: [u8; 256],
    pointer: u8,
    first: bool,
    address: u8,
    log: Vec<Bus>,
    /// Lehnt die n-te Adresse ab (0 = erste)
    refuse_address: Option<usize>,
    addresses: usize,
    /// Ab dieser Zahl von Busereignissen bewegt sich nichts mehr.
    freeze_after: Option<usize>,
}

const START: u32 = 1 << 8;
const STOP: u32 = 1 << 9;
const ACK: u32 = 1 << 10;
const POS: u32 = 1 << 11;
const SB: u32 = 1;
const ADDR: u32 = 2;
const BTF: u32 = 4;
const RXNE: u32 = 1 << 6;
const TXE: u32 = 1 << 7;
const AF: u32 = 1 << 10;

impl Chip {
    fn frozen(&self) -> bool {
        self.freeze_after.is_some_and(|n| self.log.len() >= n)
    }

    /// Ein Schritt auf dem Bus. `false`: Es bewegt sich nichts.
    fn step(&mut self) -> bool {
        if self.frozen() || self.cr1 & 1 == 0 {
            return false;
        }
        let line_free = match self.phase {
            Phase::Idle | Phase::Ended => true,
            Phase::Send => self.tx.is_none() && self.shift.is_none(),
            _ => false,
        };
        if self.cr1 & STOP != 0 && line_free {
            self.cr1 &= !STOP;
            if self.phase != Phase::Idle {
                self.log.push(Bus::Stop);
            }
            self.phase = Phase::Idle;
            self.sr1 &= !(TXE | BTF);
            return true;
        }
        if self.cr1 & START != 0 && line_free {
            self.cr1 &= !START;
            self.log.push(Bus::Start);
            self.phase = Phase::WaitAddress;
            self.sr1 &= !(TXE | BTF);
            self.sr1 |= SB;
            return true;
        }
        match self.phase {
            Phase::Send => {
                if let Some(byte) = self.shift.take() {
                    self.log.push(Bus::Sent(byte));
                    if self.first {
                        self.pointer = byte;
                        self.first = false;
                    } else {
                        self.regs[usize::from(self.pointer)] = byte;
                        self.pointer = self.pointer.wrapping_add(1);
                    }
                    self.shift = self.tx.take();
                    self.sr1 |= TXE;
                    if self.shift.is_none() {
                        self.sr1 |= BTF;
                    }
                    return true;
                }
                false
            }
            Phase::Receive => {
                if self.shift.is_some() {
                    return false; // beide Register voll, Takt angehalten
                }
                let byte = self.regs[usize::from(self.pointer)];
                self.pointer = self.pointer.wrapping_add(1);
                let ack = if self.cr1 & POS != 0 && self.count == 0 {
                    true
                } else {
                    self.cr1 & ACK != 0
                };
                self.count += 1;
                self.log.push(Bus::Received(byte, ack));
                if self.sr1 & RXNE == 0 {
                    self.dr = byte;
                    self.sr1 |= RXNE;
                } else {
                    self.shift = Some(byte);
                    self.sr1 |= BTF;
                }
                if !ack {
                    self.phase = Phase::Ended;
                }
                true
            }
            _ => false,
        }
    }

    fn event_irq(&self) -> bool {
        self.cr2 & (1 << 9) != 0
            && (self.sr1 & (SB | ADDR | BTF) != 0
                || self.cr2 & (1 << 10) != 0 && self.sr1 & (TXE | RXNE) != 0)
    }

    fn error_irq(&self) -> bool {
        self.cr2 & (1 << 8) != 0 && self.sr1 & 0xF00 != 0
    }
}

struct Model(RefCell<Chip>);

impl Model {
    fn new() -> Self {
        Self(RefCell::new(Chip {
            cr1: 0,
            cr2: 0,
            sr1: 0,
            ccr: 0,
            trise: 0,
            oar1: 0,
            dr: 0,
            shift: None,
            tx: None,
            phase: Phase::Idle,
            sr1_seen: false,
            count: 0,
            regs: core::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(11)),
            pointer: 0,
            first: true,
            address: 0x76,
            log: Vec::new(),
            refuse_address: None,
            addresses: 0,
            freeze_after: None,
        }))
    }
}

impl Mmio for Model {
    fn read(&self, addr: u32) -> u32 {
        let c = &mut *self.0.borrow_mut();
        match addr - I2C1_BASE {
            0x00 => {
                // Wer auf das Ende einer Start- oder Stoppbedingung wartet, lässt Zeit vergehen.
                let now = c.cr1;
                if now & (START | STOP) != 0 {
                    c.step();
                }
                now
            }
            0x04 => c.cr2,
            0x10 => {
                let value = c.dr;
                c.sr1 &= !(RXNE | BTF);
                if let Some(next) = c.shift.take() {
                    c.dr = next;
                    c.sr1 |= RXNE;
                }
                value.into()
            }
            0x14 => {
                c.sr1_seen = true;
                c.sr1
            }
            0x18 => {
                if let (Phase::Stretch(receive), true) = (c.phase, c.sr1_seen) {
                    c.sr1 &= !ADDR;
                    c.phase = if receive { Phase::Receive } else { Phase::Send };
                    c.sr1 |= if receive { 0 } else { TXE };
                    c.count = 0;
                }
                0
            }
            0x1C => c.ccr,
            0x20 => c.trise,
            other => panic!("Register {other:#x} gelesen"),
        }
    }

    fn write(&self, addr: u32, value: u32) {
        let c = &mut *self.0.borrow_mut();
        match addr - I2C1_BASE {
            0x00 => c.cr1 = value,
            0x04 => c.cr2 = value,
            0x08 => c.oar1 = value,
            0x10 => match c.phase {
                Phase::WaitAddress => {
                    assert!(c.sr1_seen, "SB ohne Lesen von SR1");
                    c.sr1 &= !SB;
                    c.sr1_seen = false;
                    let refused = c.refuse_address == Some(c.addresses);
                    c.addresses += 1;
                    let known = (value >> 1) as u8 == c.address && !refused;
                    c.log.push(Bus::Address(value as u8, known));
                    if known {
                        c.sr1 |= ADDR;
                        c.phase = Phase::Stretch(value & 1 != 0);
                        c.first = value & 1 == 0;
                    } else {
                        c.sr1 |= AF;
                        c.phase = Phase::Ended;
                    }
                }
                Phase::Send => {
                    c.sr1 &= !BTF;
                    if c.shift.is_none() {
                        c.shift = Some(value as u8);
                    } else {
                        c.tx = Some(value as u8);
                        c.sr1 &= !TXE;
                    }
                }
                other => panic!("DR in {other:?} geschrieben"),
            },
            0x14 => c.sr1 &= value | 0xFF, // nur Fehlerbits lassen sich löschen
            0x1C => {
                assert_eq!(c.cr1 & 1, 0, "CCR bei eingeschalteter Einheit");
                c.ccr = value;
            }
            0x20 => {
                assert_eq!(c.cr1 & 1, 0, "TRISE bei eingeschalteter Einheit");
                c.trise = value;
            }
            other => panic!("Register {other:#x} geschrieben"),
        }
    }

    fn read8(&self, _: u32) -> u8 {
        unreachable!()
    }
    fn write8(&self, _: u32, _: u8) {
        unreachable!()
    }
}

/// `late(n)`: so viele Busschritte vergehen, bevor der n-te Interrupt bedient wird.
fn run(i2c: &mut I2c<&Model>, model: &Model, mut late: impl FnMut(usize) -> usize) {
    for n in 0..500 {
        for _ in 0..late(n) {
            model.0.borrow_mut().step();
        }
        let (event, error) = {
            let c = model.0.borrow();
            (c.event_irq(), c.error_irq())
        };
        if error {
            i2c.on_error();
        } else if event {
            i2c.on_event();
        } else if !model.0.borrow_mut().step() && !i2c.busy() {
            return;
        }
    }
}

fn ready(model: &Model) -> I2c<&Model> {
    let mut i2c = I2c::new(model, I2C1_BASE);
    assert_eq!(i2c.start(0x76, 0, Job::Read(1)), Start::Refused, "vor init");
    i2c.init(timing(42_000_000, 800));
    i2c
}

fn expected_read(model: &Model, reg: u8, len: u8) -> (Vec<u8>, Vec<Bus>) {
    let regs = model.0.borrow().regs;
    let bytes: Vec<u8> = (0..len)
        .map(|i| regs[usize::from(reg.wrapping_add(i))])
        .collect();
    let mut log = vec![
        Bus::Start,
        Bus::Address(0xEC, true),
        Bus::Sent(reg),
        Bus::Start,
        Bus::Address(0xED, true),
    ];
    log.extend(
        bytes
            .iter()
            .enumerate()
            .map(|(i, b)| Bus::Received(*b, i + 1 < usize::from(len))),
    );
    log.push(Bus::Stop);
    (bytes, log)
}

#[test]
fn reads_every_length_with_every_latency() {
    for len in 1..=MAX_READ as u8 {
        for late in 0..=4usize {
            for pattern in 0..3usize {
                let model = Model::new();
                let mut i2c = ready(&model);
                let (bytes, log) = expected_read(&model, 0x10, len);
                assert_eq!(i2c.start(0x76, 0x10, Job::Read(len)), Start::Started);
                assert!(i2c.busy());
                run(&mut i2c, &model, |n| match pattern {
                    0 => late,
                    1 => late * (n % 2),
                    _ => late * usize::from(n % 3 == 0),
                });
                let what = format!("len {len}, spät {late}, Muster {pattern}");
                assert!(!i2c.busy() && !i2c.error(), "{what}");
                assert_eq!(model.0.borrow().log, log, "{what}");
                let mut buf = [0u8; MAX_READ];
                assert!(i2c.take(&mut buf), "{what}");
                assert_eq!(&buf[..usize::from(len)], &bytes[..], "{what}");
                assert!(!i2c.take(&mut buf), "nur einmal");
                assert_eq!(model.0.borrow().cr2 & 0x300, 0, "Interrupts aus");
            }
        }
    }
}

#[test]
fn writes_one_register() {
    for late in 0..=4 {
        let model = Model::new();
        let mut i2c = ready(&model);
        assert_eq!(i2c.start(0x76, 0x08, Job::Write(0xA5)), Start::Started);
        assert_eq!(i2c.start(0x76, 0x09, Job::Write(1)), Start::Refused);
        run(&mut i2c, &model, |_| late);
        assert!(!i2c.busy() && !i2c.error());
        let c = model.0.borrow();
        assert_eq!(c.regs[8], 0xA5);
        assert_eq!(
            c.log,
            [
                Bus::Start,
                Bus::Address(0xEC, true),
                Bus::Sent(8),
                Bus::Sent(0xA5),
                Bus::Stop
            ]
        );
        drop(c);
        assert!(!i2c.take(&mut [0; 4]), "Schreiben liefert keine Bytes");
    }
}

#[test]
fn register_0xff_is_not_sent() {
    let model = Model::new();
    model.0.borrow_mut().pointer = 0x20;
    let mut i2c = ready(&model);
    i2c.start(0x76, 0xFF, Job::Read(3));
    run(&mut i2c, &model, |_| 0);
    let mut buf = [0u8; 3];
    assert!(i2c.take(&mut buf));
    assert_eq!(buf, model.0.borrow().regs[0x20..0x23]);
    assert_eq!(model.0.borrow().log[1], Bus::Address(0xED, true));
    model.0.borrow_mut().log.clear();
    i2c.start(0x76, 0xFF, Job::Write(0x40));
    run(&mut i2c, &model, |_| 0);
    assert_eq!(model.0.borrow().pointer, 0x40);
    assert_eq!(model.0.borrow().log.len(), 4);
}

#[test]
fn transfers_follow_each_other() {
    let model = Model::new();
    let mut i2c = ready(&model);
    for n in 0..200u32 {
        let (reg, len) = ((n * 7) as u8, (n % 24 + 1) as u8);
        model.0.borrow_mut().log.clear();
        let (bytes, log) = expected_read(&model, reg, len);
        if reg == 0xFF {
            continue;
        }
        // Wie im Betrieb: gleich nach dem Ende, die Stoppbedingung läuft womöglich noch.
        while i2c.start(0x76, reg, Job::Read(len)) == Start::StopPending {}
        for _ in 0..200 {
            if !i2c.busy() {
                break;
            }
            if model.0.borrow().event_irq() {
                i2c.on_event();
            } else {
                model.0.borrow_mut().step();
            }
        }
        let mut buf = [0u8; MAX_READ];
        assert!(i2c.take(&mut buf), "Durchgang {n}");
        assert_eq!(&buf[..usize::from(len)], &bytes[..], "Durchgang {n}");
        let seen = model.0.borrow().log.clone();
        let seen = seen.strip_prefix(&[Bus::Stop]).unwrap_or(&seen);
        assert_eq!(seen[..seen.len().min(log.len() - 1)], log[..log.len() - 1]);
    }
}

#[test]
fn missing_chip_frees_the_bus() {
    let model = Model::new();
    let mut i2c = ready(&model);
    i2c.start(0x77, 0x0D, Job::Read(1));
    run(&mut i2c, &model, |_| 0);
    assert!(!i2c.busy() && i2c.error() && !i2c.needs_init());
    assert!(!i2c.take(&mut [0]));
    assert_eq!(
        model.0.borrow().log,
        [Bus::Start, Bus::Address(0xEE, false), Bus::Stop]
    );
    // Danach geht es ohne neue Einrichtung weiter.
    i2c.start(0x76, 0x0D, Job::Read(1));
    run(&mut i2c, &model, |_| 0);
    assert!(!i2c.error() && i2c.take(&mut [0]));
}

/// F-049: C merkt sich nach diesem Fehler „Registernummer gesendet“ und liest danach das falsche Register.
#[test]
fn refused_read_address_does_not_spoil_the_next_read() {
    let model = Model::new();
    model.0.borrow_mut().refuse_address = Some(1);
    let mut i2c = ready(&model);
    i2c.start(0x76, 0x10, Job::Read(6));
    run(&mut i2c, &model, |_| 0);
    assert!(i2c.error());
    model.0.borrow_mut().log.clear();
    let (bytes, log) = expected_read(&model, 0x30, 4);
    i2c.start(0x76, 0x30, Job::Read(4));
    run(&mut i2c, &model, |_| 0);
    let mut buf = [0u8; 4];
    assert!(i2c.take(&mut buf));
    assert_eq!(buf[..], bytes[..]);
    assert_eq!(model.0.borrow().log, log);
}

/// F-050: Nach einem Stillstand an jeder Stelle muss der Bus wieder zu gebrauchen sein.
#[test]
fn recovers_after_a_stall_anywhere() {
    for at in 0..10usize {
        let model = Model::new();
        model.0.borrow_mut().freeze_after = Some(at);
        let mut i2c = ready(&model);
        i2c.start(0x76, 0x10, Job::Read(6));
        run(&mut i2c, &model, |_| 0);
        if !i2c.busy() && !i2c.needs_init() {
            continue;
        }
        i2c.abort();
        assert!(!i2c.busy() && i2c.error() && i2c.needs_init(), "nach {at}");
        assert_eq!(i2c.start(0x76, 0x10, Job::Read(6)), Start::Refused);
        // Rücksetzen über RCC
        *model.0.borrow_mut() = Model::new().0.into_inner();
        i2c.init(timing(42_000_000, 800));
        let (bytes, _) = expected_read(&model, 0x10, 6);
        assert_eq!(i2c.start(0x76, 0x10, Job::Read(6)), Start::Started);
        run(&mut i2c, &model, |_| 0);
        let mut buf = [0u8; 6];
        assert!(i2c.take(&mut buf), "nach {at}");
        assert_eq!(buf[..], bytes[..]);
    }
}

#[test]
fn length_limits() {
    let model = Model::new();
    let mut i2c = ready(&model);
    assert_eq!(i2c.start(0x76, 0, Job::Read(0)), Start::Refused);
    assert_eq!(i2c.start(0x76, 0, Job::Read(33)), Start::Refused);
    assert!(!i2c.busy());
}

/// Von Hand aus `I2C_Init` gerechnet: PCLK1 42 MHz (F405) und 48 MHz (F411).
#[test]
fn timing_values() {
    let t = |freq, ccr, trise| Timing { freq, ccr, trise };
    assert_eq!(timing(42_000_000, 800), t(42, 0x8000 | 17, 13));
    assert_eq!(timing(42_000_000, 400), t(42, 0x8000 | 35, 13));
    assert_eq!(timing(42_000_000, 100), t(42, 210, 43));
    assert_eq!(timing(42_000_000, 101), t(42, 0x8000 | 138, 13));
    assert_eq!(timing(48_000_000, 1300), t(48, 0x8000 | 12, 15));
}

#[test]
fn init_sets_registers() {
    let model = Model::new();
    let _ = ready(&model);
    let c = model.0.borrow();
    assert_eq!(
        (c.cr1, c.cr2, c.ccr, c.trise, c.oar1),
        (0x401, 42, 0x8011, 13, 0x4000)
    );
}

#[derive(Default)]
struct Wires {
    scl: bool,
    sda: bool,
    edges: Vec<(bool, bool)>,
    /// SCL bleibt nach dem Loslassen so viele Abfragen low
    stretch: VecDeque<u32>,
    /// Baustein hält SDA, bis so viele Takte kamen
    hold_sda: usize,
    clocks: usize,
    us: u32,
}

impl Lines for Wires {
    fn scl(&mut self, high: bool) {
        self.clocks += usize::from(high && !self.scl);
        self.scl = high;
        self.edges.push((self.scl, self.sda));
    }
    fn sda(&mut self, high: bool) {
        self.sda = high;
        self.edges.push((self.scl, self.sda));
    }
    fn scl_is_high(&mut self) -> bool {
        match self.stretch.front_mut() {
            Some(0) => {
                self.stretch.pop_front();
                self.scl
            }
            Some(n) => {
                *n -= 1;
                false
            }
            None => self.scl,
        }
    }
    fn sda_is_high(&mut self) -> bool {
        self.sda && self.clocks > self.hold_sda
    }
    fn delay_us(&mut self, us: u32) {
        self.us += us;
    }
}

#[test]
fn unstick_clocks_nine_times_and_stops() {
    let mut w = Wires::default();
    assert!(unstick(&mut w));
    assert_eq!(w.clocks, 11); // Ruhelage, neun Takte, Stoppbedingung
    assert_eq!(w.us, 9 * 10 + 4 * 5);
    let n = w.edges.len();
    assert_eq!(
        w.edges[n - 4..],
        [(false, true), (false, false), (true, false), (true, true)]
    );
    // SDA hängt bis zum achten Takt, danach frei
    assert!(unstick(&mut Wires {
        hold_sda: 8,
        ..Wires::default()
    }));
    assert!(!unstick(&mut Wires {
        hold_sda: 99,
        ..Wires::default()
    }));
}

#[test]
fn unstick_waits_for_stretching() {
    let mut w = Wires {
        stretch: VecDeque::from([7]),
        ..Wires::default()
    };
    assert!(unstick(&mut w));
    assert_eq!(w.us, 9 * 10 + 4 * 5 + 7 * 10);
    // Höchstens 500 µs je Takt
    let mut w = Wires {
        stretch: VecDeque::from([u32::MAX]),
        ..Wires::default()
    };
    assert!(!unstick(&mut w));
    assert_eq!(w.us, 9 * 10 + 4 * 5 + 10 * 500);
}
