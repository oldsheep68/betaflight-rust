// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/bus_spi_stdperiph.c

use bf_hal_stm32::spi_dma::{DmaEvent, SpiDma, SpiDmaRegs, StreamRegs};
use std::cell::RefCell;
use std::rc::Rc;

const DR_ADDR: u32 = 0x4001_300c;
const TX_ADDR: u32 = 0x2000_0000;
const RX_ADDR: u32 = 0x2000_1000;
const RX_CR: u32 = 0x0601_0415;
const TX_CR: u32 = 0x0600_0445;
const RX_CR_BASE: u32 = 0x0601_0414;
const TX_CR_BASE: u32 = 0x0600_0444;
const FLAG_TEIF: u32 = 1 << 3;
const FLAG_TCIF: u32 = 1 << 5;
const FLAG_HTIF: u32 = 1 << 4;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Op {
    ClearFlags(u8),
    ReadCr(u8),
    WriteCr(u8, u32),
    WriteNdtr(u8, u16),
    WritePar(u8, u32),
    WriteM0ar(u8, u32),
    WriteFcr(u8, u32),
    ReadFlags(u8),
    DrAddress,
    SetRequests(bool),
    SpiBusy,
    Drain,
}

struct StreamState {
    cr: u32,
    ndtr: u16,
    par: u32,
    m0ar: u32,
    fcr: u32,
    flags: u32,
    sticky_en_reads: u32,
    en_stuck: bool,
}

struct StreamModel {
    state: RefCell<StreamState>,
    log: Rc<RefCell<Vec<Op>>>,
    index: u8,
}

impl StreamModel {
    fn new(log: Rc<RefCell<Vec<Op>>>, index: u8) -> Self {
        Self {
            state: RefCell::new(StreamState {
                cr: 0,
                ndtr: 0,
                par: 0,
                m0ar: 0,
                fcr: 0,
                flags: 0,
                sticky_en_reads: 0,
                en_stuck: false,
            }),
            log,
            index,
        }
    }

    fn en_set(&self) -> bool {
        (self.state.borrow().cr & 1) != 0
    }
}

impl StreamRegs for StreamModel {
    fn read_cr(&self) -> u32 {
        self.log.borrow_mut().push(Op::ReadCr(self.index));
        let mut state = self.state.borrow_mut();
        if state.en_stuck {
            return state.cr | 1;
        }
        if state.sticky_en_reads > 0 {
            state.sticky_en_reads -= 1;
            return state.cr | 1;
        }
        state.cr
    }

    fn write_cr(&self, v: u32) {
        let mut state = self.state.borrow_mut();
        if (v & 1) != 0 && state.flags != 0 {
            panic!("EN gesetzt mit stehenden Merkern");
        }
        state.cr = v;
        state.sticky_en_reads = if (v & 1) == 0 { 2 } else { 0 };
        drop(state);
        self.log.borrow_mut().push(Op::WriteCr(self.index, v));
    }

    fn write_ndtr(&self, n: u16) {
        let mut state = self.state.borrow_mut();
        if (state.cr & 1) != 0 {
            panic!("NDTR mit gesetztem EN");
        }
        state.ndtr = n;
        drop(state);
        self.log.borrow_mut().push(Op::WriteNdtr(self.index, n));
    }

    fn write_par(&self, a: u32) {
        let mut state = self.state.borrow_mut();
        if (state.cr & 1) != 0 {
            panic!("PAR mit gesetztem EN");
        }
        state.par = a;
        drop(state);
        self.log.borrow_mut().push(Op::WritePar(self.index, a));
    }

    fn write_m0ar(&self, a: u32) {
        let mut state = self.state.borrow_mut();
        if (state.cr & 1) != 0 {
            panic!("M0AR mit gesetztem EN");
        }
        state.m0ar = a;
        drop(state);
        self.log.borrow_mut().push(Op::WriteM0ar(self.index, a));
    }

    fn write_fcr(&self, v: u32) {
        let mut state = self.state.borrow_mut();
        if (state.cr & 1) != 0 {
            panic!("FCR mit gesetztem EN");
        }
        state.fcr = v;
        drop(state);
        self.log.borrow_mut().push(Op::WriteFcr(self.index, v));
    }

    fn flags(&self) -> u32 {
        self.log.borrow_mut().push(Op::ReadFlags(self.index));
        self.state.borrow().flags
    }

    fn clear_flags(&self) {
        self.state.borrow_mut().flags = 0;
        self.log.borrow_mut().push(Op::ClearFlags(self.index));
    }
}

struct TestModel {
    rx: StreamModel,
    tx: StreamModel,
    log: Rc<RefCell<Vec<Op>>>,
    requests: RefCell<bool>,
    busy: RefCell<bool>,
}

impl TestModel {
    fn new() -> Self {
        let log = Rc::new(RefCell::new(Vec::new()));
        Self {
            rx: StreamModel::new(log.clone(), 0),
            tx: StreamModel::new(log.clone(), 1),
            log,
            requests: RefCell::new(false),
            busy: RefCell::new(false),
        }
    }

    fn set_rx_flags(&self, flags: u32) {
        self.rx.state.borrow_mut().flags = flags & 0x3f;
    }

    fn set_busy(&self, busy: bool) {
        *self.busy.borrow_mut() = busy;
    }

    fn set_en_stuck(&self, stuck: bool) {
        self.rx.state.borrow_mut().en_stuck = stuck;
        self.tx.state.borrow_mut().en_stuck = stuck;
    }

    fn log(&self) -> Vec<Op> {
        self.log.borrow().clone()
    }

    fn clear_log(&self) {
        self.log.borrow_mut().clear();
    }

    fn rx_cr(&self) -> u32 {
        self.rx.state.borrow().cr
    }

    fn tx_cr(&self) -> u32 {
        self.tx.state.borrow().cr
    }

    fn requests(&self) -> bool {
        *self.requests.borrow()
    }
}

impl SpiDmaRegs for TestModel {
    type Rx = StreamModel;
    type Tx = StreamModel;

    fn rx(&self) -> &Self::Rx {
        &self.rx
    }

    fn tx(&self) -> &Self::Tx {
        &self.tx
    }

    fn dr_address(&self) -> u32 {
        self.log.borrow_mut().push(Op::DrAddress);
        DR_ADDR
    }

    fn set_requests(&self, on: bool) {
        if on && (!self.rx.en_set() || !self.tx.en_set()) {
            panic!("Anforderungen vor beiden EN");
        }
        *self.requests.borrow_mut() = on;
        self.log.borrow_mut().push(Op::SetRequests(on));
    }

    fn spi_busy(&self) -> bool {
        self.log.borrow_mut().push(Op::SpiBusy);
        *self.busy.borrow()
    }

    fn drain(&self) {
        self.log.borrow_mut().push(Op::Drain);
    }
}

fn make() -> SpiDma<TestModel> {
    SpiDma {
        regs: TestModel::new(),
        channel: 3,
    }
}

fn expected_start_log(tx_addr: u32, rx_addr: u32, len: u16) -> Vec<Op> {
    vec![
        Op::ClearFlags(0),
        Op::ClearFlags(1),
        Op::WriteCr(0, 0),
        Op::WriteCr(1, 0),
        Op::ReadCr(0),
        Op::ReadCr(1),
        Op::ReadCr(0),
        Op::ReadCr(1),
        Op::ReadCr(0),
        Op::ReadCr(1),
        Op::DrAddress,
        Op::WriteFcr(0, 0),
        Op::WriteFcr(1, 0),
        Op::WriteNdtr(0, len),
        Op::WritePar(0, DR_ADDR),
        Op::WriteM0ar(0, rx_addr),
        Op::WriteNdtr(1, len),
        Op::WritePar(1, DR_ADDR),
        Op::WriteM0ar(1, tx_addr),
        Op::WriteCr(0, RX_CR_BASE),
        Op::WriteCr(1, TX_CR_BASE),
        Op::WriteCr(1, TX_CR),
        Op::WriteCr(0, RX_CR),
        Op::SetRequests(true),
    ]
}

#[test]
fn start_writes_complete_sequence() {
    let dma = make();
    dma.start(TX_ADDR, RX_ADDR, 8);
    assert_eq!(dma.regs.log(), expected_start_log(TX_ADDR, RX_ADDR, 8));
    assert_eq!(dma.regs.rx_cr(), RX_CR);
    assert_eq!(dma.regs.tx_cr(), TX_CR);
    assert!(dma.regs.requests());
    assert!(dma.is_running());
}

#[test]
fn start_with_len_zero_starts_nothing() {
    let dma = make();
    dma.start(TX_ADDR, RX_ADDR, 0);
    assert!(dma.regs.log().is_empty());
    assert_eq!(dma.regs.rx_cr(), 0);
    assert_eq!(dma.regs.tx_cr(), 0);
    assert!(!dma.regs.requests());
    assert!(!dma.is_running());
}

#[test]
fn done_on_tcif() {
    let dma = make();
    dma.start(TX_ADDR, RX_ADDR, 4);
    dma.regs.clear_log();
    dma.regs.set_rx_flags(FLAG_TCIF);
    assert_eq!(dma.on_rx_interrupt(), DmaEvent::Done);
    assert_eq!(
        dma.regs.log(),
        vec![
            Op::ReadFlags(0),
            Op::ClearFlags(0),
            Op::ClearFlags(1),
            Op::WriteCr(0, 0),
            Op::WriteCr(1, 0),
            Op::SetRequests(false),
        ]
    );
    assert_eq!(dma.regs.rx_cr(), 0);
    assert_eq!(dma.regs.tx_cr(), 0);
    assert!(!dma.regs.requests());
    // EN liest noch sticky 1 (zwei Abfragen), dann 0.
    assert!(dma.is_running());
    assert!(dma.is_running());
    assert!(!dma.is_running());
}

#[test]
fn failed_on_teif_aborts() {
    let dma = make();
    dma.start(TX_ADDR, RX_ADDR, 4);
    dma.regs.clear_log();
    dma.regs.set_rx_flags(FLAG_TEIF);
    assert_eq!(dma.on_rx_interrupt(), DmaEvent::Failed);
    assert_eq!(
        dma.regs.log(),
        vec![
            Op::ReadFlags(0),
            Op::WriteCr(0, 0),
            Op::WriteCr(1, 0),
            Op::SetRequests(false),
            Op::SpiBusy,
            Op::Drain,
            Op::ClearFlags(0),
            Op::ClearFlags(1),
        ]
    );
    assert_eq!(dma.regs.rx_cr(), 0);
    assert_eq!(dma.regs.tx_cr(), 0);
    assert!(!dma.regs.requests());
    // EN liest noch sticky 1 (zwei Abfragen), dann 0.
    assert!(dma.is_running());
    assert!(dma.is_running());
    assert!(!dma.is_running());
}

#[test]
fn spurious_without_tcif_or_teif() {
    let dma = make();
    dma.start(TX_ADDR, RX_ADDR, 4);
    dma.regs.clear_log();
    dma.regs.set_rx_flags(FLAG_HTIF);
    assert_eq!(dma.on_rx_interrupt(), DmaEvent::Spurious);
    assert_eq!(dma.regs.log(), vec![Op::ReadFlags(0)]);
    assert_eq!(dma.regs.rx_cr(), RX_CR);
    assert_eq!(dma.regs.tx_cr(), TX_CR);
    assert!(dma.regs.requests());
    assert!(dma.is_running());
}

#[test]
fn abort_mid_transfer_then_new_start() {
    let dma = make();
    dma.start(TX_ADDR, RX_ADDR, 8);
    dma.regs.clear_log();
    dma.abort();
    assert_eq!(
        dma.regs.log(),
        vec![
            Op::WriteCr(0, 0),
            Op::WriteCr(1, 0),
            Op::SetRequests(false),
            Op::SpiBusy,
            Op::Drain,
            Op::ClearFlags(0),
            Op::ClearFlags(1),
        ]
    );
    // EN liest noch sticky 1 (zwei Abfragen), dann 0.
    assert!(dma.is_running());
    assert!(dma.is_running());
    assert!(!dma.is_running());
    dma.regs.clear_log();
    dma.start(0x2000_2000, 0x2000_3000, 16);
    assert_eq!(
        dma.regs.log(),
        expected_start_log(0x2000_2000, 0x2000_3000, 16)
    );
    assert_eq!(dma.regs.rx_cr(), RX_CR);
    assert_eq!(dma.regs.tx_cr(), TX_CR);
    assert!(dma.is_running());
}

#[test]
fn abort_waits_bounded_for_busy() {
    let dma = make();
    dma.start(TX_ADDR, RX_ADDR, 4);
    dma.regs.set_busy(true);
    dma.regs.clear_log();
    dma.abort();
    let log = dma.regs.log();
    let busy_count = log.iter().filter(|op| matches!(op, Op::SpiBusy)).count();
    assert_eq!(busy_count, 10000);
    assert_eq!(
        &log[10003..],
        &[Op::Drain, Op::ClearFlags(0), Op::ClearFlags(1)]
    );
    assert_eq!(dma.regs.rx_cr(), 0);
    assert_eq!(dma.regs.tx_cr(), 0);
}

#[test]
fn start_stops_when_en_stuck() {
    let dma = make();
    dma.regs.set_en_stuck(true);
    dma.start(TX_ADDR, RX_ADDR, 8);
    let log = dma.regs.log();
    assert_eq!(
        &log[..4],
        &[
            Op::ClearFlags(0),
            Op::ClearFlags(1),
            Op::WriteCr(0, 0),
            Op::WriteCr(1, 0),
        ]
    );
    assert_eq!(log.len(), 4 + 2 * 1000);
    assert_eq!(dma.regs.rx_cr(), 0);
    assert_eq!(dma.regs.tx_cr(), 0);
    assert!(!dma.regs.requests());
}

#[test]
#[should_panic(expected = "EN gesetzt mit stehenden Merkern")]
fn model_rejects_en_with_flags() {
    let dma = make();
    dma.regs.set_rx_flags(FLAG_TCIF);
    dma.regs.rx().write_cr(1);
}

#[test]
#[should_panic(expected = "NDTR mit gesetztem EN")]
fn model_rejects_ndtr_with_en() {
    let dma = make();
    dma.regs.rx().write_cr(1);
    dma.regs.rx().write_ndtr(4);
}
