// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI-Befehl `uart_test`
#![cfg(feature = "pilot-diag")]

use bf_core::app::{App, UartDiag};

mod common;

#[test]
fn shows_and_starts() {
    let mut app = App::new();
    app.uart_test_runs = 2;
    app.uart_diag[0] = Some(UartDiag {
        bytes: 4688,
        missing: 1,
        wrong: 2,
        lost: 3,
        off_permille: 4,
    });
    app.uart_diag[5] = Some(UartDiag::default());
    let out = common::cli(&mut app, "uart_test");
    assert!(
        out.contains(
            "runs = 2\r\nuart1 = 4688,1,2,3,4\r\nuart2 = NONE\r\nuart3 = NONE\r\nuart4 = NONE\r\nuart5 = NONE\r\nuart6 = 0,0,0,0,0\r\n"
        ),
        "{out}"
    );
    assert!(!app.uart_test_start);
    assert!(common::cli(&mut app, "uart_test start").contains("start = OK"));
    assert!(app.uart_test_start);
    assert!(!app.uart_test_wire);
    assert!(common::cli(&mut app, "uart_test wire").contains("start = OK"));
    assert!(app.uart_test_wire);
}
