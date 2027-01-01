// SPDX-License-Identifier: GPL-3.0-or-later
//! Eine Zeile an die CLI schicken und die Antwort lesen.

use bf_core::app::App;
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

pub fn cli(app: &mut App, line: &str) -> String {
    let (mut io, mut port) = (Pipe::default(), Port::new());
    io.0.push_back(b'#');
    port.process(&mut io, app, 0);
    port.process(&mut io, app, 100);
    io.1.clear();
    io.0.extend(line.bytes().chain([b'\n']));
    port.process(&mut io, app, 100);
    String::from_utf8(io.1).unwrap()
}
