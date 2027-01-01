// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_hal_at32::mmio::Mmio;
use common::{Model, Op};

#[test]
fn modify_liest_und_schreibt_einmal() {
    let m = Model::new();
    m.set(16, 0b1011);
    m.modify(16, 0b0011, 0b0100);
    assert_eq!(m.get(16), 0b1100);
    assert_eq!(m.log(), [Op::Read(16), Op::Write(16, 0b1100)]);
}

#[test]
fn wait_haelt_die_grenze_ein() {
    let mut n = 0;
    let m = Model::with_hook(move |r, op| {
        if op == Op::Read(4) {
            n += 1;
            r.insert(4, if n >= 3 { 0b110 } else { 0b010 });
        }
    });
    assert!(!m.wait(4, 0b100, 0b100, 2));
    assert!(m.wait(4, 0b100, 0b100, 1));
    assert!(!m.wait(4, 0b010, 0, 5));
    assert_eq!(m.log().len(), 8);
    assert!(!m.wait(4, 0b100, 0b100, 0));
}
