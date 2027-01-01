// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/SIMULATOR/sitl.c
// (TCP-Port 5761). dyad wird durch einen einzigen `TcpStream`
// ersetzt: Ein Thread besitzt Listener und Verbindung (F-004).

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

use bf_core::port::Serial;

/// Empfangspuffer fuer Bytes, die schon gelesen, aber noch nicht
/// vom `Port` verbraucht wurden.
const RX_BUFFER_SIZE: usize = 8192;

/// TCP-Server mit genau einer Verbindung. Eine neue Verbindung
/// ersetzt die alte; alle Sockets werden vom aufrufenden Thread
/// gehalten (F-004).
pub struct TcpServer {
    listener: TcpListener,
    conn: Option<TcpStream>,
    rx: VecDeque<u8>,
    /// Ausgehende Bytes bis `flush_tx`, ohne Obergrenze: Die CLI schreibt
    /// ganze Dumps in einem Aufruf.
    tx_pending: Vec<u8>,
}

impl TcpServer {
    /// Listener auf `port` binden, nicht blockierend.
    pub fn bind(port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            conn: None,
            rx: VecDeque::new(),
            tx_pending: Vec::new(),
        })
    }

    /// Eine wartende Verbindung annehmen, falls vorhanden. Eine neue
    /// Verbindung ersetzt die alte (die alte wird geschlossen).
    pub fn accept_new(&mut self) {
        if let Ok((stream, _addr)) = self.listener.accept() {
            let _ = stream.set_nonblocking(true);
            self.conn = Some(stream);
            self.rx.clear();
            self.tx_pending.clear();
        }
    }

    /// Nicht blockierend empfangen und in den Puffer legen.
    /// `Ok(0)` bedeutet geschlossene Verbindung.
    pub fn poll(&mut self) {
        self.poll_recv();
    }

    /// `tx_pending` senden, soweit der Socket es annimmt.
    pub fn flush_tx(&mut self) {
        let Some(conn) = self.conn.as_mut() else {
            self.tx_pending.clear();
            return;
        };
        while !self.tx_pending.is_empty() {
            match conn.write(&self.tx_pending) {
                Ok(n) if n > 0 => {
                    self.tx_pending.drain(..n);
                }
                _ => break,
            }
        }
    }

    fn poll_recv(&mut self) {
        let Some(conn) = self.conn.as_mut() else {
            return;
        };
        let mut tmp = [0u8; 1024];
        match conn.read(&mut tmp) {
            Ok(0) => {
                self.conn = None;
                self.rx.clear();
                self.tx_pending.clear();
            }
            Ok(n) => {
                if let Some(bytes) = tmp.get(..n.min(RX_BUFFER_SIZE)) {
                    for &byte in bytes {
                        if self.rx.len() >= RX_BUFFER_SIZE {
                            break;
                        }
                        self.rx.push_back(byte);
                    }
                }
            }
            Err(_) => {}
        }
    }
}

impl Serial for TcpServer {
    fn read(&mut self) -> Option<u8> {
        if self.rx.is_empty() {
            self.poll_recv();
        }
        self.rx.pop_front()
    }

    fn available(&self) -> usize {
        self.rx.len()
    }

    fn write(&mut self, data: &[u8]) -> usize {
        self.write_all(data);
        data.len()
    }

    fn write_all(&mut self, data: &[u8]) {
        // Ohne Verbindung verwerfen, wie C.
        if self.conn.is_some() {
            self.tx_pending.extend_from_slice(data);
        }
    }

    fn tx_free(&self) -> usize {
        RX_BUFFER_SIZE.saturating_sub(self.tx_pending.len())
    }

    fn is_drained(&self) -> bool {
        self.tx_pending.is_empty()
    }

    fn is_connected(&self) -> bool {
        self.conn.is_some()
    }
}
