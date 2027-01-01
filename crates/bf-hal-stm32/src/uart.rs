// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/serial_uart_stdperiph.c und serial_uart_stm32f4xx.c

//! Serielle Schnittstellen USART1..6 mit Interrupts. DMA (`dma UART_TX`) wird nicht benutzt, wie in der Vorgabe von C.

use core::sync::atomic::{AtomicU32, Ordering};

use crate::chip::Chip;
use crate::gpio::Pin;
use crate::mmio::Mmio;
use crate::uart_ring::RxRing;
use crate::usb_ring::Ring;

/// Anzahl der Schnittstellen
pub const UARTS: usize = 6;
/// C: `UART_TX_BUFFER_SIZE` mit `USE_MSP_DISPLAYPORT`; davon ist ein Platz nie belegt.
const TX_LIMIT: usize = 1280 - 1;

const RCC_APB1ENR: u32 = 0x4002_3840;
const RCC_APB2ENR: u32 = 0x4002_3844;

const SR: u32 = 0x00;
const DR: u32 = 0x04;
const BRR: u32 = 0x08;
const CR1: u32 = 0x0C;
const CR2: u32 = 0x10;
const CR3: u32 = 0x14;

const SR_ORE: u32 = 1 << 3;
const SR_RXNE: u32 = 1 << 5;
const SR_TC: u32 = 1 << 6;
const SR_TXE: u32 = 1 << 7;

const CR1_RE: u32 = 1 << 2;
const CR1_TE: u32 = 1 << 3;
const CR1_RXNEIE: u32 = 1 << 5;
const CR1_TXEIE: u32 = 1 << 7;
const CR1_PCE: u32 = 1 << 10;
const CR1_M: u32 = 1 << 12;
const CR1_UE: u32 = 1 << 13;
const CR2_STOP_2: u32 = 2 << 12;
const CR3_HDSEL: u32 = 1 << 3;

/// Lage einer Schnittstelle im Chip
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub base: u32,
    /// Am APB2, sonst APB1
    pub apb2: bool,
    clock_bit: u32,
    /// Alternativfunktion aller ihrer Pins
    pub af: u8,
}

/// Schnittstelle 1..=6. C: `uartHardware`
pub const fn info(id: u8) -> Option<Info> {
    let (base, apb2, bit, af) = match id {
        1 => (0x4001_1000, true, 4, 7),
        2 => (0x4000_4400, false, 17, 7),
        3 => (0x4000_4800, false, 18, 7),
        4 => (0x4000_4C00, false, 19, 8),
        5 => (0x4000_5000, false, 20, 8),
        6 => (0x4001_1400, true, 5, 8),
        _ => return None,
    };
    Some(Info {
        base,
        apb2,
        clock_bit: 1 << bit,
        af,
    })
}

/// `true`: `pin` kann TX (`tx`) oder RX von Schnittstelle `id` sein. C: `txPins`, `rxPins`
pub fn has_pin(chip: &Chip, id: u8, pin: Pin, tx: bool) -> bool {
    let f411 = chip.name == "STM32F411";
    type Pins = &'static [(u8, u8)];
    let (tx_pins, rx_pins): (Pins, Pins) = match (id, f411) {
        (1, false) => (&[(0, 9), (1, 6)], &[(0, 10), (1, 7)]),
        (1, true) => (&[(0, 9), (1, 6), (0, 15)], &[(0, 10), (1, 7), (1, 3)]),
        (2, _) => (&[(0, 2), (3, 5)], &[(0, 3), (3, 6)]),
        (3, false) => (&[(1, 10), (2, 10), (3, 8)], &[(1, 11), (2, 11), (3, 9)]),
        (4, false) => (&[(0, 0), (2, 10)], &[(0, 1), (2, 11)]),
        (5, false) => (&[(2, 12)], &[(3, 2)]),
        // PG9 und PG14 fehlen: Port G gibt es bei keinem unterstützten Gehäuse.
        (6, false) => (&[(2, 6)], &[(2, 7)]),
        (6, true) => (&[(2, 6), (0, 11)], &[(2, 7), (0, 12)]),
        _ => (&[], &[]),
    };
    if tx { tx_pins } else { rx_pins }.contains(&(pin.port, pin.num))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub baud: u32,
    pub rx: bool,
    pub tx: bool,
    pub two_stop_bits: bool,
    pub even_parity: bool,
    /// Eindraht: Die Schnittstelle hört am TX-Pin, auch sich selbst.
    pub half_duplex: bool,
}

/// Teiler für 16-fache Abtastung, gerundet; `None` ausserhalb des Bereichs. C: `USART_Init`
pub fn divider(pclk_hz: u32, baud: u32) -> Option<u32> {
    let value = pclk_hz.checked_add(baud / 2)?.checked_div(baud)?;
    (16..=0xFFFF).contains(&value).then_some(value)
}

/// Eine Schnittstelle, geteilt zwischen Hauptschleife und ihrem Interrupt.
pub struct Uart<'b, M> {
    m: M,
    info: Info,
    b: &'b Buffers,
}

/// Puffer einer Schnittstelle. Getrennt von [`Uart`], weil sie mit lauter Nullen beginnen und so keinen Platz
/// im Flash brauchen.
pub struct Buffers {
    rx: RxRing,
    tx: Ring<2048>,
    /// Verlorene Bytes: vom Chip überschrieben oder kein Platz im Puffer
    lost: AtomicU32,
}

impl Buffers {
    pub const fn new() -> Self {
        Self {
            rx: RxRing::new(),
            tx: Ring::new(),
            lost: AtomicU32::new(0),
        }
    }
}

impl Default for Buffers {
    fn default() -> Self {
        Self::new()
    }
}

impl<'b, M: Mmio> Uart<'b, M> {
    pub const fn new(m: M, info: Info, b: &'b Buffers) -> Self {
        Self { m, info, b }
    }

    /// Schnittstelle einrichten und einschalten; verwirft beide Puffer. Nur bei gesperrtem Interrupt.
    /// `false`: Baudrate nicht möglich, die Schnittstelle bleibt aus. C: `uartReconfigure`
    pub fn start(&self, pclk_hz: u32, s: &Settings) -> bool {
        let enr = if self.info.apb2 {
            RCC_APB2ENR
        } else {
            RCC_APB1ENR
        };
        self.m.modify(enr, 0, self.info.clock_bit);
        self.m.write(self.info.base + CR1, 0);
        while self.b.rx.pop(0).is_some() {}
        self.b.tx.discard(usize::MAX);
        let Some(divider) = divider(pclk_hz, s.baud) else {
            return false;
        };
        let bit = |on: bool, mask: u32| if on { mask } else { 0 };
        self.m
            .write(self.info.base + CR2, bit(s.two_stop_bits, CR2_STOP_2));
        self.m
            .write(self.info.base + CR3, bit(s.half_duplex, CR3_HDSEL));
        self.m.write(self.info.base + BRR, divider);
        // Reste aus der Zeit davor: SR, dann DR lesen löscht alle Empfangsmerker.
        self.m.read(self.info.base + SR);
        self.m.read(self.info.base + DR);
        // Mit Parität hat das Wort 9 Bits, sonst fehlt das oberste Datenbit.
        self.m.write(
            self.info.base + CR1,
            CR1_UE
                | bit(s.even_parity, CR1_M | CR1_PCE)
                | bit(s.rx, CR1_RE | CR1_RXNEIE)
                | bit(s.tx, CR1_TE),
        );
        true
    }

    /// Sender am Pin ein oder aus. Nur bei gesperrtem Interrupt.
    pub fn enable_transmitter(&self, on: bool) {
        let set = if on { CR1_TE } else { 0 };
        self.m.modify(self.info.base + CR1, CR1_TE, set);
    }

    /// Nimmt Bytes zum Senden an, so viele, wie Platz ist. Danach [`kick`](Self::kick).
    pub fn queue(&self, data: &[u8]) -> usize {
        let n = data.len().min(self.tx_free());
        self.b.tx.push(data.get(..n).unwrap_or(&[]))
    }

    /// Senden anstossen. Nur bei gesperrtem Interrupt. C: `uartEnableTxInterrupt`
    pub fn kick(&self) {
        if !self.b.tx.is_empty() {
            self.m.modify(self.info.base + CR1, 0, CR1_TXEIE);
        }
    }

    /// C: `uartTotalTxBytesFree`
    pub fn tx_free(&self) -> usize {
        TX_LIMIT.saturating_sub(self.b.tx.len())
    }

    /// C: `isUartTransmitBufferEmpty`; das letzte Byte kann noch unterwegs sein.
    pub fn tx_empty(&self) -> bool {
        self.b.tx.is_empty()
    }

    /// Auch das letzte Byte hat den Pin verlassen.
    pub fn tx_complete(&self) -> bool {
        self.b.tx.is_empty() && self.m.read(self.info.base + SR) & SR_TC != 0
    }

    pub fn available(&self) -> usize {
        self.b.rx.len() as usize
    }

    /// Nächstes Byte und wann es eintraf. Es darf höchstens 8 s alt sein.
    pub fn read(&self, now_us: u32) -> Option<(u8, u32)> {
        self.b.rx.pop(now_us)
    }

    pub fn lost(&self) -> u32 {
        self.b.lost.load(Ordering::Relaxed)
    }

    /// Interrupt der Schnittstelle. C: `uartIrqHandler`
    pub fn on_irq(&self, now_us: u32) {
        let base = self.info.base;
        let status = self.m.read(base + SR);
        if status & (SR_RXNE | SR_ORE) != 0 {
            // Das Lesen löscht auch Überlauf-, Rahmen- und Paritätsfehler; C übergibt solche Bytes ebenfalls.
            let byte = self.m.read(base + DR) as u8;
            let stored = status & SR_RXNE == 0 || self.b.rx.push(byte, now_us);
            if status & SR_ORE != 0 || !stored {
                self.b.lost.fetch_add(1, Ordering::Relaxed);
            }
        }
        if status & SR_TXE != 0 && self.m.read(base + CR1) & CR1_TXEIE != 0 {
            match self.b.tx.pop() {
                Some(byte) => self.m.write(base + DR, byte.into()),
                None => self.m.modify(base + CR1, CR1_TXEIE, 0),
            }
        }
    }
}
