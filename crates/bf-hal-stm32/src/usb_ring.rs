// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/serial_usb_vcp.c

//! USB-Ringpuffer und Sendelogik ohne Hardware.
//!
//! C: src/platform/STM32/serial_usb_vcp.c (`usbVcpWriteBuf`,
//! `isUsbVcpTransmitBufferEmpty`). Die C-Seite spricht direkt mit dem
//! CDC-Endpunkt; hier wird der Datenaustausch zwischen Interrupt und
//! Hauptschleife in Ringpuffern abgebildet.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};

use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;

/// USB_TIMEOUT aus src/platform/STM32/serial_usb_vcp.c:50.
///
/// C: src/platform/STM32/serial_usb_vcp.c:50 (`#define USB_TIMEOUT 50`).
const USB_TIMEOUT: u32 = 50;

/// Ringpuffer mit `N` Pl\u00e4tzen, `N` eine Zweierpotenz.
///
/// `head` und `tail` laufen frei \u00fcber `u32` (`wrapping_add`); der
/// Index ist `wert as usize & (N - 1)`. So sind alle `N` Pl\u00e4tze
/// nutzbar. Schreiber: Daten ablegen, dann `head` mit `Release`;
/// Leser: `head` mit `Acquire` lesen.
///
/// C: src/platform/STM32/serial_usb_vcp.c (`CDC_Send_DATA` /
/// `CDC_Receive_DATA`).
pub struct Ring<const N: usize> {
    buf: [AtomicU8; N],
    head: AtomicU32,
    tail: AtomicU32,
}

impl<const N: usize> Ring<N> {
    /// Leerer Ring mit `head` und `tail` gleich 0.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:53 (`static vcpPort_t vcpPort = {0}`).
    pub const fn new() -> Self {
        Self {
            buf: [const { AtomicU8::new(0) }; N],
            head: AtomicU32::new(0),
            tail: AtomicU32::new(0),
        }
    }

    /// Hilfsfunktion nur f\u00fcr Tests: `head` und `tail` auf `start` setzen.
    #[doc(hidden)]
    pub fn with_start(start: u32) -> Self {
        Self {
            buf: [const { AtomicU8::new(0) }; N],
            head: AtomicU32::new(start),
            tail: AtomicU32::new(start),
        }
    }

    fn mask() -> usize {
        N - 1
    }

    fn used(&self) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Acquire);
        head.wrapping_sub(tail) as usize
    }

    /// Nimmt so viel an, wie Platz ist; R\u00fcckgabe: Anzahl angenommener Bytes.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:190 (`usbVcpWrite`).
    pub fn push(&self, data: &[u8]) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Acquire);
        let free = N.saturating_sub(head.wrapping_sub(tail) as usize);
        let n = data.len().min(free);
        for i in 0..n {
            let idx = (head.wrapping_add(i as u32) as usize) & Self::mask();
            if let (Some(byte), Some(slot)) = (data.get(i), self.buf.get(idx)) {
                slot.store(*byte, Ordering::Relaxed);
            }
        }
        if n > 0 {
            self.head
                .store(head.wrapping_add(n as u32), Ordering::Release);
        }
        n
    }

    /// N\u00e4chstes Byte, oder `None`, wenn nichts wartet.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:117 (`usbVcpRead`).
    pub fn pop(&self) -> Option<u8> {
        let tail = self.tail.load(Ordering::Acquire);
        let head = self.head.load(Ordering::Acquire);
        if head.wrapping_sub(tail) == 0 {
            return None;
        }
        let idx = (tail as usize) & Self::mask();
        let byte = self.buf.get(idx).map(|slot| slot.load(Ordering::Acquire))?;
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        Some(byte)
    }

    /// Kopiert bis `buf.len()` Bytes, ohne sie zu entfernen.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:160 (`usbVcpFlush`).
    pub fn peek(&self, buf: &mut [u8]) -> usize {
        let tail = self.tail.load(Ordering::Acquire);
        let head = self.head.load(Ordering::Acquire);
        let n = buf.len().min(head.wrapping_sub(tail) as usize);
        for i in 0..n {
            let idx = (tail.wrapping_add(i as u32) as usize) & Self::mask();
            if let (Some(slot), Some(dst)) = (self.buf.get(idx), buf.get_mut(i)) {
                *dst = slot.load(Ordering::Acquire);
            }
        }
        n
    }

    /// Entfernt h\u00f6chstens `len()` Bytes.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:160 (`usbVcpFlush`).
    pub fn discard(&self, n: usize) {
        let tail = self.tail.load(Ordering::Acquire);
        let head = self.head.load(Ordering::Acquire);
        let n = n.min(head.wrapping_sub(tail) as usize);
        if n > 0 {
            self.tail
                .store(tail.wrapping_add(n as u32), Ordering::Release);
        }
    }

    /// Anzahl wartender Bytes.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:110 (`usbVcpAvailable`).
    pub fn len(&self) -> usize {
        self.used()
    }

    /// Freier Platz.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:110 (`usbVcpAvailable`).
    pub fn free(&self) -> usize {
        N.saturating_sub(self.used())
    }

    /// `true`, wenn nichts wartet.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:98 (`isUsbVcpTransmitBufferEmpty`).
    pub fn is_empty(&self) -> bool {
        self.used() == 0
    }
}

/// Geteilte Puffer zwischen Interrupt (`pump`) und Hauptschleife.
///
/// C: src/platform/STM32/serial_usb_vcp.c:53 (`static vcpPort_t vcpPort`).
pub struct Shared {
    pub rx: Ring<2048>,
    pub tx: Ring<2048>,
    pub configured: AtomicBool,
    pub rx_blocked: AtomicBool,
    pub tx_idle: AtomicBool,
}

impl<const N: usize> Default for Ring<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl Shared {
    /// Leere Puffer, nicht verbunden, nichts blockiert, `tx` idle.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:53 (`static vcpPort_t vcpPort = {0}`).
    pub const fn new() -> Self {
        Self {
            rx: Ring::new(),
            tx: Ring::new(),
            configured: AtomicBool::new(false),
            rx_blocked: AtomicBool::new(false),
            tx_idle: AtomicBool::new(false),
        }
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

/// Der USB-Endpunkt aus Sicht der Puffer.
///
/// C: src/platform/STM32/serial_usb_vcp.c (`CDC_Receive_DATA`,
/// `CDC_Send_DATA`, `CDC_Send_BytesPending`).
pub trait CdcPort {
    /// Liest bis `buf.len()` Bytes; 0 = nichts da.
    fn read(&mut self, buf: &mut [u8]) -> usize;
    /// Schreibt bis `data.len()` Bytes; 0 = kein Platz.
    fn write(&mut self, data: &[u8]) -> usize;
    /// `true` = nichts mehr unterwegs.
    fn flush(&mut self) -> bool;
}

/// Aus dem USB-Interrupt: Empfang in `rx`, Senden aus `tx`.
///
/// C: src/platform/STM32/serial_usb_vcp.c:117 (`usbVcpRead`),
/// src/platform/STM32/serial_usb_vcp.c:160 (`usbVcpFlush`).
pub fn pump(sh: &Shared, configured: bool, port: &mut dyn CdcPort) {
    sh.configured.store(configured, Ordering::Release);
    if !configured {
        sh.tx.discard(sh.tx.len());
        sh.tx_idle.store(true, Ordering::Release);
        return;
    }

    loop {
        let free = sh.rx.free();
        if free == 0 {
            sh.rx_blocked.store(true, Ordering::Release);
            break;
        }
        let cap = 64usize.min(free);
        let mut buf = [0u8; 64];
        let Some(chunk) = buf.get_mut(..cap) else {
            break;
        };
        let n = port.read(chunk);
        if n == 0 {
            break;
        }
        if let Some(data) = buf.get(..n) {
            sh.rx.push(data);
        }
    }

    loop {
        if sh.tx.is_empty() {
            break;
        }
        let mut buf = [0u8; 64];
        let avail = sh.tx.peek(&mut buf);
        if avail == 0 {
            break;
        }
        let Some(data) = buf.get(..avail) else {
            break;
        };
        let n = port.write(data);
        if n == 0 {
            break;
        }
        sh.tx.discard(n);
    }

    sh.tx_idle
        .store(port.flush() && sh.tx.is_empty(), Ordering::Release);
}

/// Hauptschleifenseite. `kick` l\u00f6st den USB-Interrupt aus.
///
/// C: src/platform/STM32/serial_usb_vcp.c:98-154.
pub struct RingSerial<C: Clock, K: Fn()> {
    sh: &'static Shared,
    clock: C,
    kick: K,
    stuck: bool,
}

impl<C: Clock, K: Fn()> RingSerial<C, K> {
    /// Neue Schnittstelle auf den geteilten Puffern.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:98 (`isUsbVcpTransmitBufferEmpty`).
    pub fn new(sh: &'static Shared, clock: C, kick: K) -> Self {
        Self {
            sh,
            clock,
            kick,
            stuck: false,
        }
    }
}

impl<C: Clock, K: Fn()> Serial for RingSerial<C, K> {
    /// N\u00e4chstes Eingangsbyte, oder `None`, wenn nichts wartet.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:117 (`usbVcpRead`).
    fn read(&mut self) -> Option<u8> {
        let result = self.sh.rx.pop();
        if self.sh.rx_blocked.swap(false, Ordering::AcqRel) {
            (self.kick)();
        }
        result
    }

    /// Anzahl wartender Eingangsbytes.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:110 (`usbVcpAvailable`).
    fn available(&self) -> usize {
        self.sh.rx.len()
    }

    /// Nimmt so viel an, wie Platz ist; R\u00fcckgabe: Anzahl angenommener Bytes.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:190 (`usbVcpWrite`).
    fn write(&mut self, data: &[u8]) -> usize {
        if !self.is_connected() {
            return data.len();
        }
        self.sh.tx_idle.store(false, Ordering::Release);
        let n = self.sh.tx.push(data);
        (self.kick)();
        n
    }

    /// Schreibt alles und wartet dabei auf Platz (C: `serialWriteBuf`).
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:128 (`usbVcpWriteBuf`).
    fn write_all(&mut self, data: &[u8]) {
        if !self.is_connected() {
            return;
        }
        if data.is_empty() {
            self.stuck = false;
            return;
        }
        let mut remaining = data;
        let mut start = self.clock.millis();
        loop {
            if remaining.is_empty() {
                self.stuck = false;
                break;
            }
            let n = self.write(remaining);
            if n == 0 {
                if self.stuck {
                    break;
                }
                if self.clock.millis().wrapping_sub(start) > USB_TIMEOUT {
                    self.stuck = true;
                    break;
                }
            } else {
                start = self.clock.millis();
                if let Some(rest) = remaining.get(n..) {
                    remaining = rest;
                } else {
                    self.stuck = false;
                    break;
                }
            }
        }
    }

    /// Freier Platz im Ausgangspuffer.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:98 (`isUsbVcpTransmitBufferEmpty`).
    fn tx_free(&self) -> usize {
        self.sh.tx.free()
    }

    /// Alles gesendet. Ohne Verbindung `true`, damit niemand wartet.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:98 (`isUsbVcpTransmitBufferEmpty`).
    fn is_drained(&self) -> bool {
        !self.is_connected() || (self.sh.tx.is_empty() && self.sh.tx_idle.load(Ordering::Acquire))
    }

    /// Schnittstelle verbunden.
    ///
    /// C: src/platform/STM32/serial_usb_vcp.c:98 (`isUsbVcpTransmitBufferEmpty`).
    fn is_connected(&self) -> bool {
        self.sh.configured.load(Ordering::Acquire)
    }
}
