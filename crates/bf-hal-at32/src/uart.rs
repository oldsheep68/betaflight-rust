// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/serial_uart_at32bsp.c und serial_uart_at32f43x.c

//! Serielle Schnittstellen USART1..3, UART4, UART5, USART6, UART7 und UART8 des
//! AT32F435/F437 mit Interrupts. Gleiche Bedienung wie der F405-Treiber
//! `bf_hal_stm32::uart` und `bf_hal_g4::uart`; der AT32 hat wie der F4 ein
//! gemeinsames STS und DT, dazu den Pin-Tausch (TRPSWAP), aber keine
//! Pegelumkehrung und eine eigene Kodierung der Datenbits (DBN1/DBN0).
//! DMA und NVIC bleiben ausserhalb, wie in der Aufgabe vorgesehen.
//!
//! Registerlagen und Bits aus `at32f435_437_usart.h` (Registerstruktur
//! `usart_type`) und aus dem RM AT32F435/437 Rev 2.06, Kapitel 12.12
//! (USART_Register), gegengeprüft mit `at32f4xx-pac` 0.4.0. Taktbits aus
//! `at32f435_437_rcc_periph.h:55-72` und den RM-Registern `CRM_APB1EN`/`CRM_APB2EN`.
//! Basen aus `cmsis/cm4/device_support/at32f435_437.h:470-514`.

use core::sync::atomic::{AtomicU32, Ordering};

use bf_hal_stm32::uart::divider;
use bf_hal_stm32::uart_ring::RxRing;
use bf_hal_stm32::usb_ring::Ring;

use crate::gpio::Pin;
use crate::mmio::Mmio;
use crate::regs::{
    CRM_APB1EN, CRM_APB1EN_UART4, CRM_APB1EN_UART5, CRM_APB1EN_UART7, CRM_APB1EN_UART8,
    CRM_APB1EN_USART2, CRM_APB1EN_USART3, CRM_APB2EN, CRM_APB2EN_USART1, CRM_APB2EN_USART6,
};

/// Anzahl der Schnittstellen
pub const UARTS: usize = 8;
/// C: `UART_TX_BUFFER_SIZE` mit `USE_MSP_DISPLAYPORT`; davon ist ein Platz nie belegt.
const TX_LIMIT: usize = 1280 - 1;

// Registerlagen ab Basis, aus `usart_type` in `at32f435_437_usart.h` und
// RM AT32F435/437 Rev 2.06, Kapitel 12.12.
const STS: u32 = 0x00;
const DT: u32 = 0x04;
const BAUDR: u32 = 0x08;
const CTRL1: u32 = 0x0C;
const CTRL2: u32 = 0x10;
const CTRL3: u32 = 0x14;

// STS, RM 12.12.1 (Status register USART_STS).
const STS_PERR: u32 = 1 << 0;
const STS_FERR: u32 = 1 << 1;
const STS_NERR: u32 = 1 << 2;
const STS_ROERR: u32 = 1 << 3;
const STS_RDBF: u32 = 1 << 5;
const STS_TDC: u32 = 1 << 6;
const STS_TDBE: u32 = 1 << 7;

// CTRL1, RM 12.12.4 (Control register 1 USART_CTRL1).
const CTRL1_REN: u32 = 1 << 2;
const CTRL1_TEN: u32 = 1 << 3;
const CTRL1_RDBFIEN: u32 = 1 << 5;
const CTRL1_TDBEIEN: u32 = 1 << 7;
const CTRL1_PEN: u32 = 1 << 10;
/// Low-Bit der Datenbitzahl; mit DBN1 (Bit 28) kodiert DBN[1:0] die Wortlänge:
/// 00 = 8 Bit, 01 = 9 Bit, 10 = 7 Bit (RM 12.4 und 12.12.4).
const CTRL1_DBN0: u32 = 1 << 12;
const CTRL1_UEN: u32 = 1 << 13;

// CTRL2, RM 12.12.5 (Control register 2 USART_CTRL2).
const CTRL2_STOP_2: u32 = 2 << 12;
const CTRL2_TRPSWAP: u32 = 1 << 15;

// CTRL3, RM 12.12.6 (Control register 3 USART_CTRL3).
const CTRL3_SLBEN: u32 = 1 << 3;

/// Lage einer Schnittstelle im Chip
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub base: u32,
    /// Am APB2, sonst APB1
    pub apb2: bool,
    /// Freigabebit im CRM-APB-Register
    clock_bit: u32,
}

/// Schnittstelle 1..=8. C: `uartHardware` in `serial_uart_at32f43x.c:88`;
/// Basen aus `at32f435_437.h:470-514`, Taktbits aus `at32f435_437_rcc_periph.h:55-72`.
/// USART1 und USART6 hängen am APB2, die übrigen am APB1
/// (C: `usart_init`, `at32f435_437_usart.c:122-129`).
pub const fn info(id: u8) -> Option<Info> {
    let (base, apb2, clock_bit) = match id {
        1 => (0x4001_1000, true, CRM_APB2EN_USART1),
        2 => (0x4000_4400, false, CRM_APB1EN_USART2),
        3 => (0x4000_4800, false, CRM_APB1EN_USART3),
        4 => (0x4000_4C00, false, CRM_APB1EN_UART4),
        5 => (0x4000_5000, false, CRM_APB1EN_UART5),
        6 => (0x4001_1400, true, CRM_APB2EN_USART6),
        7 => (0x4000_7800, false, CRM_APB1EN_UART7),
        8 => (0x4000_7C00, false, CRM_APB1EN_UART8),
        _ => return None,
    };
    Some(Info {
        base,
        apb2,
        clock_bit,
    })
}

/// `Some(mux)`: `pin` kann TX (`tx`) oder RX von Schnittstelle `id` sein.
/// Bei `swap` vertauscht der Chip die Richtungen am Pin; der Aufrufer fragt
/// dann die andere Richtung ab. C: `txPins`/`rxPins` in `serial_uart_at32f43x.c`.
pub fn pin_mux(id: u8, pin: Pin, tx: bool) -> Option<u8> {
    /// (Port, Nummer, Multiplexer)
    type Pins = &'static [(u8, u8, u8)];
    let (tx_pins, rx_pins): (Pins, Pins) = match id {
        // C: serial_uart_at32f43x.c:100-108
        1 => (
            &[(0, 9, 7), (0, 15, 7), (1, 6, 7)],
            &[(0, 10, 7), (1, 7, 7), (1, 3, 7)],
        ),
        // C: serial_uart_at32f43x.c:131-139
        2 => (
            &[(0, 2, 7), (0, 8, 8), (0, 14, 8)],
            &[(0, 3, 7), (0, 15, 8), (1, 0, 6)],
        ),
        // C: serial_uart_at32f43x.c:162-170
        3 => (
            &[(1, 10, 7), (2, 4, 7), (2, 10, 7)],
            &[(1, 11, 7), (2, 5, 7), (2, 11, 7)],
        ),
        // C: serial_uart_at32f43x.c:193-201
        4 => (
            &[(0, 0, 8), (2, 10, 8), (7, 3, 8)],
            &[(0, 1, 8), (2, 11, 8), (7, 2, 8)],
        ),
        // C: serial_uart_at32f43x.c:224-234
        5 => (
            &[(1, 6, 8), (1, 9, 8), (2, 12, 8), (4, 10, 8)],
            &[(1, 5, 8), (1, 8, 8), (3, 2, 8), (4, 11, 8)],
        ),
        // C: serial_uart_at32f43x.c:257-267
        6 => (
            &[(0, 4, 8), (0, 11, 8), (2, 6, 8), (6, 4, 8)],
            &[(0, 5, 8), (0, 12, 8), (2, 7, 8), (6, 9, 8)],
        ),
        // C: serial_uart_at32f43x.c:290-300
        7 => (
            &[(1, 4, 8), (2, 0, 8), (4, 8, 8), (5, 7, 8)],
            &[(1, 3, 8), (2, 1, 8), (4, 7, 8), (5, 6, 8)],
        ),
        // C: serial_uart_at32f43x.c:323-333
        8 => (
            &[(2, 2, 8), (2, 8, 7), (3, 13, 8), (4, 1, 8)],
            &[(2, 3, 8), (2, 9, 7), (3, 14, 8), (4, 0, 8)],
        ),
        _ => (&[], &[]),
    };
    let pins = if tx { tx_pins } else { rx_pins };
    pins.iter()
        .find(|&&(port, num, _)| port == pin.port && num == pin.num)
        .map(|&(_, _, mux)| mux)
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
    /// Pegel an RX und TX umkehren (SBUS). Der AT32F435 kann das nicht:
    /// CTRL2 hat keine Umkehr-Bits (`reserved2 [27:16]` in `at32f435_437_usart.h`,
    /// RM 12.12.5); C benutzt einen externen Inverter
    /// (serial_uart_at32bsp.c:87-88, Kommentar "no internal pin inversion
    /// available"). `start` liefert dafür `false`.
    pub invert: bool,
    /// RX und TX am Pin tauschen. C: `uartConfigurePinSwap` (TRPSWAP)
    pub swap: bool,
}

/// Eine Schnittstelle, geteilt zwischen Hauptschleife und ihrem Interrupt.
pub struct Uart<M> {
    m: M,
    info: Info,
    rx: RxRing,
    tx: Ring<2048>,
    /// Verlorene Bytes: vom Chip überschrieben oder kein Platz im Puffer
    lost: AtomicU32,
}

impl<M: Mmio> Uart<M> {
    pub const fn new(m: M, info: Info) -> Self {
        Self {
            m,
            info,
            rx: RxRing::new(),
            tx: Ring::new(),
            lost: AtomicU32::new(0),
        }
    }

    /// Schnittstelle einrichten und einschalten; verwirft beide Puffer. Nur bei gesperrtem Interrupt.
    /// `false`: Baudrate nicht möglich oder `invert` verlangt; die Schnittstelle bleibt aus.
    /// C: `uartReconfigure` (serial_uart_at32bsp.c:60)
    pub fn start(&self, pclk_hz: u32, s: &Settings) -> bool {
        // Pegelumkehrung kann der Chip nicht (siehe `Settings::invert`); ohne
        // externen Inverter bleibt die Schnittstelle aus, bevor ein Register
        // angerührt wird.
        if s.invert {
            return false;
        }
        let base = self.info.base;
        let enr = if self.info.apb2 {
            CRM_APB2EN
        } else {
            CRM_APB1EN
        };
        // Takt ein. Eine Taktquellenwahl wie im RCC_CCIPR des G4 gibt es am
        // AT32 nicht; die Schnittstelle läuft immer mit ihrem APB-Takt
        // (C: `usart_init` rechnet mit `apb1_freq`/`apb2_freq`,
        // at32f435_437_usart.c:122-129).
        self.m.modify(enr, 0, self.info.clock_bit);
        // Tausch, Eindraht, Stoppbits und Teiler nimmt der Chip nur bei
        // UEN = 0 an (RM 12.9: "The SWAP (USART_CTRL2[15]) can be modified
        // only when the USART is disabled (UEN=0)").
        self.m.write(base + CTRL1, 0);
        while self.rx.pop(0).is_some() {}
        self.tx.discard(usize::MAX);
        // Teiler wie der F405: gerundet auf die nächste ganze Zahl, Bereich
        // 16..=0xFFFF (RM 12.6.1: DIV >= 16, 16 Bit breit). C `usart_init`
        // (at32f435_437_usart.c:128-138) rundet gleich: es wertet die erste
        // Nachkommastelle von 10 * Takt / Baud aus und rundet ab 5 auf, das
        // ist genau „kaufmännisch auf die nächste ganze Zahl" wie
        // `(pclk + baud / 2) / baud`. C prüft den Bereich nicht und schneidet
        // überlange Teiler still auf 16 Bit ab; der F405-`divider` meldet
        // stattdessen `None`, daraus wird hier `false`.
        let Some(div) = divider(pclk_hz, s.baud) else {
            return false;
        };
        let bit = |on: bool, mask: u32| if on { mask } else { 0 };
        self.m.write(
            base + CTRL2,
            bit(s.two_stop_bits, CTRL2_STOP_2) | bit(s.swap, CTRL2_TRPSWAP),
        );
        self.m.write(base + CTRL3, bit(s.half_duplex, CTRL3_SLBEN));
        self.m.write(base + BAUDR, div);
        // Reste aus der Zeit davor: STS lesen, dann DT lesen löscht RDBF und
        // die Fehlermerker PERR, FERR, NERR, ROERR und IDLEF (RM 12.12.1;
        // C: `usart_flag_clear`, at32f435_437_usart.c:637-648).
        self.m.read(base + STS);
        self.m.read(base + DT);
        // C-FIX(F-134): Mit gerader Parität hat das Wort 9 Bits: die Parität ersetzt das
        // höchste Datenbit („the MSB of the data bit will be replaced with
        // parity bit", RM 12.4), darum DBN[1:0] = 01 (9 Bit) statt 00.
        // PSEL = 0 wählt gerade Parität. Empfangen wird das Byte ohne
        // Paritätsbit weitergegeben (`on_irq` liest DT als u8, das Paritätsbit
        // liegt in Bit 8).
        self.m.write(
            base + CTRL1,
            CTRL1_UEN
                | bit(s.even_parity, CTRL1_DBN0 | CTRL1_PEN)
                | bit(s.rx, CTRL1_REN | CTRL1_RDBFIEN)
                | bit(s.tx, CTRL1_TEN),
        );
        true
    }

    /// Sender am Pin ein oder aus. Nur bei gesperrtem Interrupt.
    pub fn enable_transmitter(&self, on: bool) {
        let set = if on { CTRL1_TEN } else { 0 };
        self.m.modify(self.info.base + CTRL1, CTRL1_TEN, set);
    }

    /// Nimmt Bytes zum Senden an, so viele, wie Platz ist. Danach [`kick`](Self::kick).
    pub fn queue(&self, data: &[u8]) -> usize {
        let n = data.len().min(self.tx_free());
        self.tx.push(data.get(..n).unwrap_or(&[]))
    }

    /// Senden anstossen. Nur bei gesperrtem Interrupt. C: `uartEnableTxInterrupt`
    pub fn kick(&self) {
        if !self.tx.is_empty() {
            self.m.modify(self.info.base + CTRL1, 0, CTRL1_TDBEIEN);
        }
    }

    /// C: `uartTotalTxBytesFree`
    pub fn tx_free(&self) -> usize {
        TX_LIMIT.saturating_sub(self.tx.len())
    }

    /// C: `isUartTransmitBufferEmpty`; das letzte Byte kann noch unterwegs sein.
    pub fn tx_empty(&self) -> bool {
        self.tx.is_empty()
    }

    /// Auch das letzte Byte hat den Pin verlassen.
    pub fn tx_complete(&self) -> bool {
        self.tx.is_empty() && self.m.read(self.info.base + STS) & STS_TDC != 0
    }

    pub fn available(&self) -> usize {
        self.rx.len() as usize
    }

    /// Nächstes Byte und wann es eintraf. Es darf höchstens 8 s alt sein.
    pub fn read(&self, now_us: u32) -> Option<(u8, u32)> {
        self.rx.pop(now_us)
    }

    pub fn lost(&self) -> u32 {
        self.lost.load(Ordering::Relaxed)
    }

    /// Interrupt der Schnittstelle. C: `uartIrqHandler` (serial_uart_at32bsp.c:271)
    pub fn on_irq(&self, now_us: u32) {
        let base = self.info.base;
        let status = self.m.read(base + STS);
        if status & (STS_RDBF | STS_PERR | STS_FERR | STS_NERR | STS_ROERR) != 0 {
            // STS ist gelesen, jetzt DT lesen: das löscht RDBF und die
            // Fehlermerker PERR, FERR, NERR, ROERR (RM 12.12.1). Ohne diesen
            // Zugriff bliebe ein Überlauf ohne neues Byte stehen und der
            // Interrupt feuerte endlos. C übergibt auch Bytes mit Rahmen-
            // oder Paritätsfehler unverändert (serial_uart_at32bsp.c:274-283
            // liest DT, ohne die Merker zu prüfen); das Paritätsbit in Bit 8
            // fällt durch die Umwandlung nach u8 weg.
            let byte = self.m.read(base + DT) as u8;
            let stored = status & STS_RDBF == 0 || self.rx.push(byte, now_us);
            if status & STS_ROERR != 0 || !stored {
                // Überlauf: das verworfene Byte zählt als verloren; der
                // Inhalt von DT bleibt nach RM 12.12.1 erhalten.
                self.lost.fetch_add(1, Ordering::Relaxed);
            }
        }
        if status & STS_TDBE != 0 && self.m.read(base + CTRL1) & CTRL1_TDBEIEN != 0 {
            match self.tx.pop() {
                Some(byte) => self.m.write(base + DT, u32::from(byte)),
                None => self.m.modify(base + CTRL1, CTRL1_TDBEIEN, 0),
            }
        }
    }
}
