// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüft die Ausprägung mit allen Funktionen: startet, zeichnet, sendet.
use bf_oracle_fc::{flight::*, Fc};

#[test]
fn osd_draws() {
    let fc = Fc::full();
    fc.boot(&test_config());
    fc.screen_init(53, 20);
    for i in 0..400u64 {
        fc.set_time(6_000_000 + i * 10_000);
        fc.task("OSD");
    }
    let text: Vec<String> = (0..20)
        .map(|y| (0..53).map(|x| fc.screen_cell(x, y).0 as char).collect())
        .collect();
    println!("{}", text.join("\n"));
    assert!(text.iter().any(|l| l.trim() != ""));
}
