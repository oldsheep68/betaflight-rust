// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI-Diagnosebefehl `baro_stats`, nur mit Feature `pilot-diag`.
#![cfg(feature = "pilot-diag")]

use bf_core::app::{App, BaroDiag};
use bf_core::port::{Port, Serial};
use std::collections::VecDeque;

#[derive(Default)]
struct Pipe(VecDeque<u8>, Vec<u8>);

impl Serial for Pipe {
    fn read(&mut self) -> Option<u8> {
        self.0.pop_front()
    }
    fn available(&self) -> usize {
        self.0.len()
    }
    fn write(&mut self, data: &[u8]) -> usize {
        self.1.extend_from_slice(data);
        data.len()
    }
    fn write_all(&mut self, data: &[u8]) {
        self.1.extend_from_slice(data);
    }
    fn tx_free(&self) -> usize {
        4096
    }
    fn is_drained(&self) -> bool {
        true
    }
    fn is_connected(&self) -> bool {
        true
    }
}

fn stats(diag: BaroDiag) -> String {
    let (mut io, mut port, mut app) = (Pipe::default(), Port::new(), App::new());
    app.baro_diag = diag;
    io.0.push_back(b'#');
    port.process(&mut io, &mut app, 0);
    port.process(&mut io, &mut app, 100);
    io.1.clear();
    io.0.extend(b"baro_stats\n");
    port.process(&mut io, &mut app, 100);
    String::from_utf8(io.1).unwrap()
}

#[test]
fn prints_all_lines() {
    let out = stats(BaroDiag {
        sensor: "DPS310",
        pressure: 96_123,
        temperature: -512,
        samples: 7,
        bus_errors: 3,
    });
    let want = "sensor = DPS310\r\npressure_pa = 96123\r\ntemp_centi = -512\r\nsamples = 7\r\nbus_errors = 3\r\n";
    assert!(out.contains(want), "{out}");
    assert!(stats(BaroDiag::default()).contains("sensor = NONE\r\n"));
}
