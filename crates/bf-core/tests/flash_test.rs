// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI-Diagnosebefehl `flash_test`, nur mit Feature `pilot-diag`.
#![cfg(feature = "pilot-diag")]

use bf_core::app::{App, FlashDiag};

mod common;
use common::cli;

#[test]
fn prints_and_starts() {
    let mut app = App::new();
    assert!(cli(&mut app, "flash_test").contains("state = NONE\r\n"));
    assert!(!app.flash_test_start);
    app.flash_diag = FlashDiag {
        jedec: 1,
        size_kib: 2,
        osd: 3,
        state: "DONE",
        pages: 4,
        errors: 5,
        bus_errors: 6,
        program_ms: 7,
        erase_ms: 8,
    };
    let want =
        "state = DONE\r\njedec = 1\r\nsize_kib = 2\r\nosd = 3\r\npages = 4\r\nerrors = 5\r\n\
                bus_errors = 6\r\nprogram_ms = 7\r\nerase_ms = 8\r\n";
    assert!(cli(&mut app, "flash_test").contains(want));
    assert!(cli(&mut app, "flash_test start").contains("start = OK\r\n"));
    assert!(app.flash_test_start);
}
