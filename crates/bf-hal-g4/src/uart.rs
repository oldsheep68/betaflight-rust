// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/serial_uart_ll.c und serial_uart_stm32g4xx.c

//! Serielle Schnittstellen USART1..3, UART4 und UART5 des STM32G473/G474 mit Interrupts.
//! Gleiche Bedienung wie der F405-Treiber `bf_hal_stm32::uart`; der G4 hat andere Register:
//! getrennte ISR, ICR, RDR und TDR, und Fehlermerker löscht nur ein Schreibzugriff auf ICR.
//! DMA und LPUART1 bleiben ausserhalb, wie in der Aufgabe vorgesehen.
//!
//! Registerlage aus stm32-metapac 21.0.0, Chip `stm32g473ce`:
//! `src/chips/stm32g473ce/pac.rs` (Modul `usart`), `src/peripherals/usart_v4.rs`
//! (Registerlagen) und `src/registers/usart_v4.rs` sowie `src/registers/rcc_g4.rs` (Bits),
//! gegengeprüft mit `stm32g474xx.h`. UART5 fehlt in der Peripherieliste des
//! metapac-Chips; die Basis steht in `stm32g474xx.h:1187`.

use core::sync::atomic::{AtomicU32, Ordering};

use bf_hal_stm32::gpio::Pin;
use bf_hal_stm32::mmio::Mmio;
use bf_hal_stm32::uart::divider;
use bf_hal_stm32::uart_ring::RxRing;
use bf_hal_stm32::usb_ring::Ring;

use crate::regs::{
    RCC_APB1ENR1, RCC_APB1ENR1_UART4, RCC_APB1ENR1_UART5, RCC_APB1ENR1_USART2, RCC_APB1ENR1_USART3,
    RCC_APB2ENR, RCC_APB2ENR_USART1, RCC_CCIPR, RCC_CCIPR_UART4SEL, RCC_CCIPR_UART5SEL,
    RCC_CCIPR_USART1SEL, RCC_CCIPR_USART2SEL, RCC_CCIPR_USART3SEL,
};

/// Anzahl der Schnittstellen
pub const UARTS: usize = 5;
/// C: `UART_TX_BUFFER_SIZE` mit `USE_MSP_DISPLAYPORT`; davon ist ein Platz nie belegt.
const TX_LIMIT: usize = 1280 - 1;

// Registerlagen ab Basis, aus `src/peripherals/usart_v4.rs`.
const CR1: u32 = 0x00;
const CR2: u32 = 0x04;
const CR3: u32 = 0x08;
const BRR: u32 = 0x0C;
const ISR: u32 = 0x1C;
const ICR: u32 = 0x20;
const RDR: u32 = 0x24;
const TDR: u32 = 0x28;

const CR1_UE: u32 = 1 << 0;
const CR1_RE: u32 = 1 << 2;
const CR1_TE: u32 = 1 << 3;
const CR1_RXNEIE: u32 = 1 << 5;
const CR1_TXEIE: u32 = 1 << 7;
const CR1_PCE: u32 = 1 << 10;
/// 9-Bit-Wort bei gerader Parität (M1:M0 = 01).
const CR1_M0: u32 = 1 << 12;
/// Je acht Byte Puffer im Chip. C: `USART_CR1_FIFOEN`
const CR1_FIFOEN: u32 = 1 << 29;

const CR2_STOP: u32 = 3 << 12;
const CR2_STOP_2: u32 = 2 << 12;
const CR2_SWAP: u32 = 1 << 15;
const CR2_RXINV: u32 = 1 << 16;
const CR2_TXINV: u32 = 1 << 17;

const CR3_HDSEL: u32 = 1 << 3;

const ISR_PE: u32 = 1 << 0;
const ISR_FE: u32 = 1 << 1;
const ISR_NE: u32 = 1 << 2;
const ISR_ORE: u32 = 1 << 3;
const ISR_IDLE: u32 = 1 << 4;
const ISR_RXNE: u32 = 1 << 5;
const ISR_TC: u32 = 1 << 6;
const ISR_TXE: u32 = 1 << 7;

/// ICR benutzt für PE, FE, NE, ORE, IDLE und TC dieselben Bitlagen wie ISR.
/// Alle Merker, die `start` vor dem Einschalten löscht.
const ICR_FLAGS: u32 = ISR_PE | ISR_FE | ISR_NE | ISR_ORE | ISR_IDLE | ISR_TC;

/// Lage einer Schnittstelle im Chip
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub base: u32,
    /// Am APB2, sonst APB1
    pub apb2: bool,
    /// Freigabebit im RCC-APB-Register
    clock_bit: u32,
    /// Maske der Taktquelle in `RCC_CCIPR`
    sel_mask: u32,
}

/// Schnittstelle 1..=5. C: `uartHardware` in `serial_uart_stm32g4xx.c:78`
pub const fn info(id: u8) -> Option<Info> {
    let (base, apb2, clock_bit, sel_mask) = match id {
        1 => (0x4001_3800, true, RCC_APB2ENR_USART1, RCC_CCIPR_USART1SEL),
        2 => (0x4000_4400, false, RCC_APB1ENR1_USART2, RCC_CCIPR_USART2SEL),
        3 => (0x4000_4800, false, RCC_APB1ENR1_USART3, RCC_CCIPR_USART3SEL),
        4 => (0x4000_4C00, false, RCC_APB1ENR1_UART4, RCC_CCIPR_UART4SEL),
        // UART5 fehlt in der metapac-Peripherieliste; Basis aus stm32g474xx.h:1187.
        5 => (0x4000_5000, false, RCC_APB1ENR1_UART5, RCC_CCIPR_UART5SEL),
        _ => return None,
    };
    Some(Info {
        base,
        apb2,
        clock_bit,
        sel_mask,
    })
}

/// `Some(af)`: `pin` kann TX (`tx`) oder RX von Schnittstelle `id` sein.
/// Bei `swap` vertauscht der Chip die Richtungen am Pin; der Aufrufer fragt
/// dann die andere Richtung ab. C: `txPins`/`rxPins` in `serial_uart_stm32g4xx.c:86-220`
pub fn pin_af(id: u8, pin: Pin, tx: bool) -> Option<u8> {
    /// (Port, Nummer, Alternativfunktion)
    type Pins = &'static [(u8, u8, u8)];
    let (tx_pins, rx_pins): (Pins, Pins) = match id {
        1 => (
            &[(0, 9, 7), (1, 6, 7), (2, 4, 7)],
            &[(0, 10, 7), (1, 7, 7), (2, 5, 7)],
        ),
        2 => (
            &[(0, 2, 7), (0, 14, 7), (1, 3, 7)],
            &[(0, 3, 7), (0, 15, 7), (1, 4, 7)],
        ),
        3 => (
            &[(1, 9, 7), (1, 10, 7), (2, 10, 7)],
            &[(1, 8, 7), (1, 11, 7), (2, 11, 7)],
        ),
        4 => (&[(2, 10, 5)], &[(2, 11, 5)]),
        5 => (&[(2, 12, 5)], &[(3, 2, 5)]),
        _ => (&[], &[]),
    };
    let pins = if tx { tx_pins } else { rx_pins };
    pins.iter()
        .find(|&&(port, num, _)| port == pin.port && num == pin.num)
        .map(|&(_, _, af)| af)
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
    /// Pegel an RX und TX umkehren (SBUS). C: `usartConfigurePinInversion`
    pub invert: bool,
    /// RX und TX am Pin tauschen. C: `uartConfigurePinSwap`
    pub swap: bool,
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
        let base = self.info.base;
        let enr = if self.info.apb2 {
            RCC_APB2ENR
        } else {
            RCC_APB1ENR1
        };
        // Takt ein; die Taktquelle der eigenen Schnittstelle bleibt PCLK (Auswahl 0),
        // die übrigen Bits in CCIPR bleiben unverändert.
        self.m.modify(enr, 0, self.info.clock_bit);
        self.m.modify(RCC_CCIPR, self.info.sel_mask, 0);
        // Umkehrung, Tausch, Eindraht und Teiler nimmt der Chip nur bei UE = 0 an.
        self.m.write(base + CR1, 0);
        while self.b.rx.pop(0).is_some() {}
        self.b.tx.discard(usize::MAX);
        let Some(div) = divider(pclk_hz, s.baud) else {
            return false;
        };
        let bit = |on: bool, mask: u32| if on { mask } else { 0 };
        // Umkehrung und Tausch; C setzt die Umkehrung je Richtung nur, wenn sie benutzt wird
        // (`usartConfigurePinInversion`, serial_uart_ll.c:67-78).
        self.m.write(
            base + CR2,
            bit(s.invert && s.rx, CR2_RXINV)
                | bit(s.invert && s.tx, CR2_TXINV)
                | bit(s.swap, CR2_SWAP),
        );
        self.m
            .modify(base + CR2, CR2_STOP, bit(s.two_stop_bits, CR2_STOP_2));
        self.m.write(base + CR3, bit(s.half_duplex, CR3_HDSEL));
        self.m.write(base + BRR, div);
        // Reste aus der Zeit davor: alle Merker über ICR löschen; ein Lesen wie am F405 gibt es nicht.
        self.m.write(base + ICR, ICR_FLAGS);
        // Mit Parität hat das Wort 9 Bits (M0), sonst fehlt das oberste Datenbit.
        // Abweichung von C, das den FIFO ausschaltet (`LL_USART_DisableFIFO`), aber über DMA empfängt: Ohne DMA hält der
        // Chip so acht Byte vor, während USB oder Gyro den Interrupt aufhalten. Am BETAFPVG473 gingen sonst Bytes verloren.
        self.m.write(
            base + CR1,
            CR1_UE
                | CR1_FIFOEN
                | bit(s.even_parity, CR1_M0 | CR1_PCE)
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
        self.b.tx.is_empty() && self.m.read(self.info.base + ISR) & ISR_TC != 0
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

    /// Interrupt der Schnittstelle. C: `uartIrqHandler` (serial_uart_ll.c:440)
    pub fn on_irq(&self, now_us: u32) {
        let base = self.info.base;
        // Alle anstehenden Bytes lesen, mit FIFO bis zu acht.
        // C übergibt auch Bytes mit Rahmen- oder Paritätsfehler unverändert:
        // serial_uart_ll.c:446-454 liest RDR, ohne die Fehlermerker zu prüfen.
        while self.m.read(base + ISR) & ISR_RXNE != 0 {
            let byte = self.m.read(base + RDR) as u8;
            if !self.b.rx.push(byte, now_us) {
                self.b.lost.fetch_add(1, Ordering::Relaxed);
            }
        }
        let status = self.m.read(base + ISR);
        if status & ISR_ORE != 0 {
            // Überlauf: das verworfene Byte zählt als verloren.
            self.b.lost.fetch_add(1, Ordering::Relaxed);
        }
        // Fehlermerker sind nur über ICR löschbar, sonst feuert der Interrupt
        // endlos (ORE hängt am RXNEIE). C löscht sie einzeln (serial_uart_ll.c:461-476).
        let errors = status & (ISR_PE | ISR_FE | ISR_NE | ISR_ORE);
        if errors != 0 {
            self.m.write(base + ICR, errors);
        }
        if status & ISR_TXE != 0 && self.m.read(base + CR1) & CR1_TXEIE != 0 {
            match self.b.tx.pop() {
                Some(byte) => self.m.write(base + TDR, u32::from(byte)),
                None => self.m.modify(base + CR1, CR1_TXEIE, 0),
            }
        }
    }
}
