// SPDX-License-Identifier: GPL-3.0-or-later
//! Der simulierte SX1280 im C-Original: Start, Empfang, Abbruch bei hängendem BUSY.
#[path = "common/chip.rs"]
mod common;
use common::*;

#[test]
fn c_receives_and_recovers() {
    let mut c = CElrs::new(true, true);
    c.set_time(1_000_000);
    let settings = Settings {
        uid: [0, 0, 1, 2, 3, 4],
        rate: 3,
        model: 0xFF,
        ..Default::default()
    };
    assert!(c.start(settings, true));
    println!("{:?}", c_events(&c));
    c.poll();
    c.chip().receive(&[1; 8], 24, 2, [90, 12]);
    assert!(c.edge(DIO));
    while c.transferring() {
        c.set_pin(BUSY, true);
        c.transfer_done();
        let waited = c.waits(BUSY);
        c.set_pin(BUSY, false);
        assert_eq!(c.edge(BUSY), waited);
    }
    assert!(!c.waits(BUSY));
    assert_eq!(c.chip().irq, 0);
    // BUSY fällt nie: Der Timer bricht nach 1 ms ab.
    c_events(&c);
    c.set_pin(BUSY, true);
    assert!(c.edge(DIO) && c.waits(BUSY) && !c.transferring());
    c.set_time(1_100_000);
    c.timer();
    c.timer();
    assert!(!c.waits(BUSY));
    assert_eq!(c_events(&c).last(), Some(&Event::Listen));
}
