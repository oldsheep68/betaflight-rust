// SPDX-License-Identifier: GPL-3.0-or-later
//! T-415: USB-Ringpuffer und Sendelogik gegen Attrappen.

use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_stm32::usb_ring::{pump, CdcPort, Ring, RingSerial, Shared};
use std::cell::{Cell, RefCell};

fn byte_at(i: usize) -> u8 {
    (i.wrapping_mul(31).wrapping_add(7)) as u8
}

fn rand_range(state: &mut u32, max: u32) -> u32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    x % max
}

struct FakePort {
    incoming: Vec<u8>,
    sent: Vec<u8>,
    accept_per_call: usize,
    flush_ok: bool,
    read_sizes: Vec<usize>,
    flush_calls: usize,
}

impl FakePort {
    fn new() -> Self {
        Self {
            incoming: Vec::new(),
            sent: Vec::new(),
            accept_per_call: usize::MAX,
            flush_ok: true,
            read_sizes: Vec::new(),
            flush_calls: 0,
        }
    }
}

impl CdcPort for FakePort {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        self.read_sizes.push(buf.len());
        let n = buf.len().min(self.incoming.len());
        for i in 0..n {
            if let (Some(b), Some(slot)) = (self.incoming.get(i), buf.get_mut(i)) {
                *slot = *b;
            }
        }
        self.incoming.drain(..n);
        n
    }

    fn write(&mut self, data: &[u8]) -> usize {
        let n = data.len().min(self.accept_per_call);
        if let Some(slice) = data.get(..n) {
            self.sent.extend_from_slice(slice);
        }
        n
    }

    fn flush(&mut self) -> bool {
        self.flush_calls += 1;
        self.flush_ok
    }
}

struct FakeClock {
    now: &'static Cell<u32>,
}

fn clock_at(start: u32) -> (FakeClock, &'static Cell<u32>) {
    let cell: &'static Cell<u32> = Box::leak(Box::new(Cell::new(start)));
    (FakeClock { now: cell }, cell)
}

impl Clock for FakeClock {
    fn micros(&self) -> u32 {
        self.now.get()
    }

    fn millis(&self) -> u32 {
        let v = self.now.get();
        self.now.set(v.wrapping_add(1));
        v
    }

    fn cycles(&self) -> u32 {
        0
    }

    fn cycles_per_us(&self) -> u32 {
        1
    }
}

fn new_shared() -> &'static Shared {
    Box::leak(Box::new(Shared::new()))
}

fn bytes_pattern(start: usize, count: usize) -> Vec<u8> {
    (0..count).map(|i| byte_at(start + i)).collect()
}

#[test]
fn ring_fill_and_order() {
    let ring = Ring::<2048>::new();
    let data = bytes_pattern(0, 2048);
    assert_eq!(ring.push(&data), 2048);
    assert_eq!(ring.push(&[1]), 0);
    assert_eq!(ring.len(), 2048);
    assert_eq!(ring.free(), 0);
    assert!(!ring.is_empty());

    let mut buf = [0u8; 10];
    assert_eq!(ring.peek(&mut buf), 10);
    assert_eq!(&buf[..], &data[..10]);
    assert_eq!(ring.len(), 2048);

    ring.discard(10);
    assert_eq!(ring.len(), 2038);
    for expected in &data[10..] {
        assert_eq!(ring.pop(), Some(*expected));
    }
    assert!(ring.is_empty());
    assert_eq!(ring.pop(), None);
    assert_eq!(ring.free(), 2048);
}

#[test]
fn ring_million_bytes() {
    let ring = Ring::<2048>::new();
    let mut state = 1u32;
    let mut pushed = 0usize;
    let mut popped = 0usize;

    while pushed < 1_000_000 {
        let chunk_len = ((1 + rand_range(&mut state, 512)) as usize).min(1_000_000 - pushed);
        let chunk = bytes_pattern(pushed, chunk_len);
        pushed += chunk_len;
        let mut offset = 0usize;
        while offset < chunk.len() {
            let n = ring.push(&chunk[offset..]);
            if n == 0 {
                let pop_n = (1 + rand_range(&mut state, 512)) as usize;
                for _ in 0..pop_n {
                    assert_eq!(ring.pop(), Some(byte_at(popped)));
                    popped += 1;
                }
            } else {
                offset += n;
            }
        }
        let pop_n = ((1 + rand_range(&mut state, 512)) as usize).min(ring.len());
        for _ in 0..pop_n {
            assert_eq!(ring.pop(), Some(byte_at(popped)));
            popped += 1;
        }
    }
    while let Some(b) = ring.pop() {
        assert_eq!(b, byte_at(popped));
        popped += 1;
    }
    assert_eq!(popped, 1_000_000);
    assert!(ring.is_empty());
}

#[test]
fn ring_head_wraps_u32_max() {
    let ring = Ring::<2048>::with_start(u32::MAX - 2);
    let data = bytes_pattern(0, 2048);
    assert_eq!(ring.push(&data), 2048);
    assert_eq!(ring.len(), 2048);
    for expected in &data {
        assert_eq!(ring.pop(), Some(*expected));
    }
    assert!(ring.is_empty());

    let data2 = bytes_pattern(5000, 2048);
    assert_eq!(ring.push(&data2), 2048);
    for expected in &data2 {
        assert_eq!(ring.pop(), Some(*expected));
    }
    assert!(ring.is_empty());
}

#[test]
fn rx_full_blocks_and_read_kicks() {
    let sh = new_shared();
    let data = bytes_pattern(0, 2048);
    assert_eq!(sh.rx.push(&data), 2048);

    let mut port = FakePort::new();
    port.incoming = (0..100).map(|i| (100 + i) as u8).collect();

    let kicks = Cell::new(0u32);
    let (clock, _cell) = clock_at(0);
    let mut serial = RingSerial::new(sh, clock, || {
        kicks.set(kicks.get() + 1);
    });

    pump(sh, true, &mut port);
    assert!(port.read_sizes.is_empty());
    assert_eq!(port.incoming.len(), 100);
    assert_eq!(sh.rx.len(), 2048);

    assert_eq!(serial.read(), Some(byte_at(0)));
    assert_eq!(kicks.get(), 1);

    pump(sh, true, &mut port);
    assert_eq!(port.read_sizes, vec![1]);
    assert_eq!(port.incoming.len(), 99);
    assert_eq!(sh.rx.len(), 2048);

    let mut expected = bytes_pattern(1, 2047);
    expected.extend((0..100).map(|i| (100 + i) as u8));
    let mut got = Vec::new();
    while !port.incoming.is_empty() {
        let Some(b) = serial.read() else { break };
        got.push(b);
        pump(sh, true, &mut port);
    }
    while let Some(b) = serial.read() {
        got.push(b);
    }
    assert_eq!(got, expected);
    // Jeder pump, der rx wieder füllt, setzt rx_blocked erneut:
    // 1 + 99 + 1 Aufrufe.
    assert_eq!(kicks.get(), 101);
}

#[test]
fn rx_ten_free_places_reads_at_most_ten() {
    let sh = new_shared();
    assert_eq!(sh.rx.push(&bytes_pattern(0, 2038)), 2038);
    let mut port = FakePort::new();
    port.incoming = bytes_pattern(0, 100);
    pump(sh, true, &mut port);
    assert_eq!(port.read_sizes, vec![10]);
    assert_eq!(sh.rx.len(), 2048);
    assert_eq!(port.incoming.len(), 90);
}

#[test]
fn port_takes_only_seven_per_call() {
    let sh = new_shared();
    let data = bytes_pattern(0, 100);
    assert_eq!(sh.tx.push(&data), 100);
    let mut port = FakePort::new();
    port.accept_per_call = 7;
    pump(sh, true, &mut port);
    assert_eq!(port.sent, data);
    assert!(sh.tx.is_empty());
    assert_eq!(port.flush_calls, 1);
}

#[test]
fn write_all_5000_with_pump_kick() {
    let sh = new_shared();
    let port = RefCell::new(FakePort::new());
    pump(sh, true, &mut *port.borrow_mut());
    let (clock, _cell) = clock_at(0);
    let kick = || {
        let mut p = port.borrow_mut();
        pump(sh, true, &mut *p);
    };
    let mut serial = RingSerial::new(sh, clock, kick);
    let data = bytes_pattern(0, 5000);
    serial.write_all(&data);
    assert_eq!(port.borrow().sent, data);
    assert!(sh.tx.is_empty());
    assert!(serial.is_drained());
}

#[test]
fn write_all_timeout_then_stuck_then_accepts() {
    let sh = new_shared();
    let port = RefCell::new(FakePort::new());
    port.borrow_mut().accept_per_call = 0;
    pump(sh, true, &mut *port.borrow_mut());
    let (clock, cell) = clock_at(0);
    let kick = || {
        let mut p = port.borrow_mut();
        pump(sh, true, &mut *p);
    };
    let mut serial = RingSerial::new(sh, clock, kick);
    let data = bytes_pattern(0, 5000);

    let before = cell.get();
    serial.write_all(&data);
    let elapsed = cell.get().wrapping_sub(before);
    assert!((50..=60).contains(&elapsed));
    assert!(port.borrow().sent.is_empty());
    assert_eq!(sh.tx.len(), 2048);

    let before = cell.get();
    serial.write_all(&data);
    assert!(cell.get().wrapping_sub(before) <= 3);
    assert!(port.borrow().sent.is_empty());

    port.borrow_mut().accept_per_call = usize::MAX;
    pump(sh, true, &mut *port.borrow_mut());
    port.borrow_mut().sent.clear();
    let new_data = bytes_pattern(9000, 5000);
    serial.write_all(&new_data);
    assert_eq!(port.borrow().sent, new_data);
    assert!(sh.tx.is_empty());
}

#[test]
fn write_all_timeout_clock_wraps() {
    let sh = new_shared();
    let port = RefCell::new(FakePort::new());
    port.borrow_mut().accept_per_call = 0;
    pump(sh, true, &mut *port.borrow_mut());
    let (clock, cell) = clock_at(u32::MAX - 10);
    let kick = || {
        let mut p = port.borrow_mut();
        pump(sh, true, &mut *p);
    };
    let mut serial = RingSerial::new(sh, clock, kick);
    let before = cell.get();
    serial.write_all(&bytes_pattern(0, 5000));
    let elapsed = cell.get().wrapping_sub(before);
    assert!((50..=60).contains(&elapsed));
}

#[test]
fn not_connected_discards() {
    let sh = new_shared();
    let kicks = Cell::new(0u32);
    let (clock, _cell) = clock_at(0);
    let mut serial = RingSerial::new(sh, clock, || {
        kicks.set(kicks.get() + 1);
    });
    let data = bytes_pattern(0, 10);
    assert!(!serial.is_connected());
    assert!(serial.is_drained());
    assert_eq!(serial.write(&data), data.len());
    assert_eq!(serial.tx_free(), 2048);
    assert!(sh.tx.is_empty());
    assert_eq!(kicks.get(), 0);
    serial.write_all(&data);
    assert!(sh.tx.is_empty());

    assert_eq!(sh.tx.push(&data), 10);
    let mut port = FakePort::new();
    pump(sh, false, &mut port);
    assert!(sh.tx.is_empty());
    assert!(serial.is_drained());
    assert!(port.sent.is_empty());
}

#[test]
fn disconnect_with_full_tx_clears() {
    let sh = new_shared();
    let (clock, _cell) = clock_at(0);
    let serial = RingSerial::new(sh, clock, || {});
    let mut port = FakePort::new();
    pump(sh, true, &mut port);
    assert_eq!(sh.tx.push(&bytes_pattern(0, 2048)), 2048);
    assert!(!serial.is_drained());

    let mut port = FakePort::new();
    pump(sh, false, &mut port);
    assert!(sh.tx.is_empty());
    assert!(serial.is_drained());

    pump(sh, true, &mut port);
    assert!(serial.is_connected());
    assert!(serial.is_drained());
    assert!(port.sent.is_empty());
}

#[test]
fn tx_empty_but_flush_false_not_drained() {
    let sh = new_shared();
    let (clock, _cell) = clock_at(0);
    let serial = RingSerial::new(sh, clock, || {});
    let mut port = FakePort::new();
    port.flush_ok = false;
    pump(sh, true, &mut port);
    assert!(sh.tx.is_empty());
    assert!(!serial.is_drained());

    port.flush_ok = true;
    pump(sh, true, &mut port);
    assert!(serial.is_drained());
}
