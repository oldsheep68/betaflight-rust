// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI-Befehl `adc_stats`
#![cfg(feature = "pilot-diag")]

use bf_core::app::{AdcDiag, App};

mod common;

#[test]
fn prints_all_values() {
    let mut app = App::new();
    app.adc_diag = AdcDiag {
        battery: 1,
        current: 2,
        rssi: 3,
        vref_mv: 3300,
        core_c: -7,
        overruns: 4,
    };
    let head =
        "battery_raw = 1\r\ncurrent_raw = 2\r\nrssi_raw = 3\r\nvref_mv = 3300\r\noverruns = 4\r\n";
    let out = common::cli(&mut app, "adc_stats");
    assert!(out.contains(&format!("{head}core_c = -7\r\n")), "{out}");
    app.adc_diag.core_c = 48;
    assert!(common::cli(&mut app, "adc_stats").contains("core_c = 48\r\n"));
}
