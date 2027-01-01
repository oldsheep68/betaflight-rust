// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_hal_at32::regs::{CRM_AHBEN2, CRM_AHBEN2_OTGFS1, CRM_AHBRST2};
use bf_hal_at32::usb::enable_otg;
use common::Model;

#[test]
fn takt_an_reset_an_und_wieder_aus() {
    let m = Model::new();

    enable_otg(&m);

    assert_eq!(m.get(CRM_AHBEN2), CRM_AHBEN2_OTGFS1);
    assert_eq!(m.get(CRM_AHBRST2), 0);
    assert_eq!(
        m.writes(),
        [
            (CRM_AHBEN2, CRM_AHBEN2_OTGFS1),
            (CRM_AHBRST2, CRM_AHBEN2_OTGFS1),
            (CRM_AHBRST2, 0),
        ]
    );
}

#[test]
fn andere_bits_bleiben_erhalten() {
    let m = Model::new();
    m.set(CRM_AHBEN2, 0b1010_0000);
    m.set(CRM_AHBRST2, 0b0101_0000);

    enable_otg(&m);

    assert_eq!(m.get(CRM_AHBEN2), 0b1010_0000 | CRM_AHBEN2_OTGFS1);
    assert_eq!(m.get(CRM_AHBRST2), 0b0101_0000);
    assert_eq!(
        m.writes(),
        [
            (CRM_AHBEN2, 0b1010_0000 | CRM_AHBEN2_OTGFS1),
            (CRM_AHBRST2, 0b0101_0000 | CRM_AHBEN2_OTGFS1),
            (CRM_AHBRST2, 0b0101_0000),
        ]
    );
}

#[test]
fn bit_null_bleibt_erhalten() {
    // Bit 0 ist der Unterscheidungsfall für `modify(addr, 0, set)`:
    // Ein versehentliches `clear = 1` würde Bit 0 still löschen.
    let m = Model::new();
    m.set(CRM_AHBEN2, 0b0110_0001);
    m.set(CRM_AHBRST2, 0b0010_0001);

    enable_otg(&m);

    assert_eq!(m.get(CRM_AHBEN2), 0b0110_0001 | CRM_AHBEN2_OTGFS1);
    assert_eq!(m.get(CRM_AHBRST2), 0b0010_0001);
    assert_eq!(
        m.writes(),
        [
            (CRM_AHBEN2, 0b0110_0001 | CRM_AHBEN2_OTGFS1),
            (CRM_AHBRST2, 0b0010_0001 | CRM_AHBEN2_OTGFS1),
            (CRM_AHBRST2, 0b0010_0001),
        ]
    );
}

#[test]
fn reset_puls_auch_bei_gesetztem_bit() {
    // Wie im C-Original wird das Reset-Bit immer gesetzt und wieder
    // gelöscht, auch wenn es vorher schon stand.
    let m = Model::new();
    m.set(CRM_AHBRST2, CRM_AHBEN2_OTGFS1);

    enable_otg(&m);

    assert_eq!(m.get(CRM_AHBEN2), CRM_AHBEN2_OTGFS1);
    assert_eq!(m.get(CRM_AHBRST2), 0);
    assert_eq!(
        m.writes(),
        [
            (CRM_AHBEN2, CRM_AHBEN2_OTGFS1),
            (CRM_AHBRST2, CRM_AHBEN2_OTGFS1),
            (CRM_AHBRST2, 0),
        ]
    );
}

#[test]
fn ignore_vbus_sets_only_vbusig() {
    for start in [0, 0x0001_0000, 0xFFDF_FFFF] {
        let m = Model::new();
        m.set(0x5000_0038, start);
        bf_hal_at32::usb::ignore_vbus(&m);
        assert_eq!(m.get(0x5000_0038), start | 0x0020_0000);
        assert_eq!(m.writes().len(), 1);
    }
}
