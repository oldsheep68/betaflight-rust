// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/bus_spi_ll.c
//! SPI1 mit DMA2 und DMAMUX des STM32G474.
//!
//! Der Gyro wird ohne Warten der CPU gelesen: `start` legt die
//! Übertragung an, `on_rx_interrupt` behandelt das Ende.

use crate::mmio::Mmio;
use crate::regs::{
    DMA2_CH1_CCR, DMA2_IFCR, DMA2_ISR, DMAMUX_DMA2_CH1_CCR, DMAMUX_SPI1_RX, DMAMUX_SPI1_TX,
    RCC_AHB1ENR, RCC_AHB1ENR_DMA2, RCC_AHB1ENR_DMAMUX1, SPI1_CR2, SPI1_DR, SPI1_SR,
    SPI_CR2_RXDMAEN, SPI_CR2_TXDMAEN, SPI_SR_BSY, SPI_SR_RXNE,
};

pub use bf_hal_stm32::spi_dma::DmaEvent;

/// DMA2-Kanal des Empfangs (Zählung ab 1); wie `SPI1_RX_DMA_OPT` 13 des BETAFPVG473.
pub const RX_CHANNEL: u32 = 6;
/// DMA2-Kanal des Sendens (Zählung ab 1); wie `SPI1_TX_DMA_OPT` 14 des BETAFPVG473.
pub const TX_CHANNEL: u32 = 7;

/// Bit 0 in `CCR`: Kanal einschalten (EN).
const CH_EN: u32 = 1;
/// Bits 0–6 in `DMAMUX_DMA2_CH1_CCR`: Anfrageauswahl (DMAREQ_ID).
const REQSEL: u32 = 0x7F;
/// Alle vier Merkerbits eines Kanals in `DMA2_ISR`/`DMA2_IFCR`.
const CH_FLAGS: u32 = 0xF;
/// Höchstens so oft auf `BSY` = 0 abfragen.
const BSY_POLLS: u32 = 10000;
/// Höchstens so oft `DR` leeren, solange `RXNE` gesetzt ist.
const DRAIN_POLLS: u32 = 4;

/// Empfang `CCR` ohne EN: mittlere Priorität, MINC, TCIE, TEIE.
const RX_CCR_WERT: u32 = 0x108A;
/// Senden `CCR` ohne EN: tiefe Priorität, MINC, DIR, TEIE.
const TX_CCR_WERT: u32 = 0x0098;

/// `CCR` des Empfangskanals: `DMA2_CH1_CCR + 0x14 * (n - 1)`.
const RX_CCR_REG: u32 = DMA2_CH1_CCR + 0x14 * (RX_CHANNEL - 1);
/// `CCR` des Sendekanals.
const TX_CCR_REG: u32 = DMA2_CH1_CCR + 0x14 * (TX_CHANNEL - 1);
/// `CNDTR`, `CPAR`, `CMAR` folgen je 4 Byte auf `CCR`.
const RX_CNDTR_REG: u32 = RX_CCR_REG + 4;
const RX_CPAR_REG: u32 = RX_CCR_REG + 8;
const RX_CMAR_REG: u32 = RX_CCR_REG + 12;
const TX_CNDTR_REG: u32 = TX_CCR_REG + 4;
const TX_CPAR_REG: u32 = TX_CCR_REG + 8;
const TX_CMAR_REG: u32 = TX_CCR_REG + 12;
/// Verschiebung des 4-Bit-Merkelfelds des Kanals in `DMA2_ISR`/`DMA2_IFCR`.
const RX_SHIFT: u32 = 4 * (RX_CHANNEL - 1);
const TX_SHIFT: u32 = 4 * (TX_CHANNEL - 1);
/// `DMAMUX_DMA2_CH1_CCR` des Kanals: `+ 4 * (n - 1)`.
const RX_MUX_REG: u32 = DMAMUX_DMA2_CH1_CCR + 4 * (RX_CHANNEL - 1);
const TX_MUX_REG: u32 = DMAMUX_DMA2_CH1_CCR + 4 * (TX_CHANNEL - 1);
/// Merkerbits je Kanal: 0 GIF, 1 TCIF (fertig), 2 HTIF, 3 TEIF (Fehler).
const TCIF_RX: u32 = 1 << (RX_SHIFT + 1);
const TEIF_RX: u32 = 1 << (RX_SHIFT + 3);
const TEIF_TX: u32 = 1 << (TX_SHIFT + 3);

/// CCM-Bereiche, die DMA1/2 auf dem G4 nicht erreichen.
const CCM1_START: u32 = 0x1000_0000;
const CCM1_END: u32 = 0x1000_7FFF;
const CCM2_START: u32 = 0x2001_8000;
const CCM2_END: u32 = 0x2001_FFFF;

/// Ganzen Puffer auf CCM-Freiheit prüfen.
///
/// `false`, wenn ein Byte des Puffers in 0x1000_0000–0x1000_7FFF oder
/// 0x2001_8000–0x2001_FFFF liegt oder die Adresse überläuft.
///
/// C: `IS_CCM` in `src/platform/STM32/bus_spi_ll.c:79` prüft nur die
/// Startadresse, die Prüfung steht in `spiSequenceStart` (`:932-940`);
/// hier muss der ganze Puffer ausserhalb liegen.
pub fn dma_capable(addr: u32, len: u16) -> bool {
    if len == 0 {
        return true;
    }
    let Some(last) = addr.checked_add(u32::from(len) - 1) else {
        return false;
    };
    let touches_ccm =
        (addr <= CCM1_END && last >= CCM1_START) || (addr <= CCM2_END && last >= CCM2_START);
    !touches_ccm
}

/// DMA-Übertragung von SPI1 über DMA2 mit DMAMUX.
///
/// C: `spiInternalStartDMA`, `spiInternalStopDMA` und
/// `spiInternalAbortDMA` in `src/platform/STM32/bus_spi_ll.c:512-642,714-834`.
pub struct SpiDma<M: Mmio> {
    pub m: M,
}

impl<M: Mmio> SpiDma<M> {
    /// Schaltet den Takt von DMA2 und DMAMUX1 ein und legt das Routing
    /// für SPI1 fest, einmalig beim Start. Die übrigen Bits der Register
    /// bleiben.
    ///
    /// C: G4-spezifisch ohne direktes Pendant in `bus_spi_ll.c`; die
    /// Anforderungsnummern stehen in `stm32g474xx.h`
    /// (`DMAMUX_REQUEST_SPI1_RX` = 10, `DMAMUX_REQUEST_SPI1_TX` = 11).
    pub fn init(&self) {
        self.m
            .modify(RCC_AHB1ENR, 0, RCC_AHB1ENR_DMA2 | RCC_AHB1ENR_DMAMUX1);
        // Zurücklesen: Der Takt braucht Zeit, bevor DMA2 annimmt.
        let _ = self.m.read(RCC_AHB1ENR);
        self.m.modify(RX_MUX_REG, REQSEL, DMAMUX_SPI1_RX);
        self.m.modify(TX_MUX_REG, REQSEL, DMAMUX_SPI1_TX);
    }

    /// Startet eine Übertragung. `len == 0`, ein Puffer im CCM oder eine
    /// laufende Übertragung: nichts schreiben, `false`. Sonst höchstens
    /// 10000-mal auf `BSY` = 0 warten (`false`, wenn nie): Merker beider
    /// Kanäle löschen (je ein Schreibzugriff auf `DMA2_IFCR`), beide
    /// `CCR` = 0, `CNDTR`, `CPAR` = `SPI1_DR` und `CMAR` je Kanal,
    /// `CCR` ohne EN (Empfang 0x108A, Senden 0x0098), EN erst am
    /// Empfang, dann am Senden, `SPI1_CR2` erst `RXDMAEN`, dann
    /// `TXDMAEN`. `true` bei Start.
    ///
    /// C: `spiInternalStartDMA` in `src/platform/STM32/bus_spi_ll.c:512-642`;
    /// die Pufferprüfung steht im C in `spiSequenceStart` (`:932-940`).
    /// Das C schaltet die Kanäle in der Reihenfolge Senden, Empfang ein
    /// und setzt beide Anforderungen mit einem Schreibzugriff; hier
    /// gilt die Reihenfolge dieser Aufgabe.
    pub fn start(&self, tx: u32, rx: u32, len: u16) -> bool {
        if len == 0 || !dma_capable(tx, len) || !dma_capable(rx, len) || self.is_running() {
            return false;
        }
        if !self.m.wait(SPI1_SR, SPI_SR_BSY, 0, BSY_POLLS) {
            return false;
        }
        // Merker löschen; `DMA2_IFCR` direkt schreiben, nie
        // lesen-ändern-schreiben.
        self.m.write(DMA2_IFCR, CH_FLAGS << TX_SHIFT);
        self.m.write(DMA2_IFCR, CH_FLAGS << RX_SHIFT);
        // Beide Kanäle aus, damit sich die Register ändern lassen.
        self.m.write(TX_CCR_REG, 0);
        self.m.write(RX_CCR_REG, 0);
        // Zähler und Adressen je Kanal, Senden zuerst wie im C-Original.
        self.m.write(TX_CNDTR_REG, u32::from(len));
        self.m.write(TX_CPAR_REG, SPI1_DR);
        self.m.write(TX_CMAR_REG, tx);
        self.m.write(RX_CNDTR_REG, u32::from(len));
        self.m.write(RX_CPAR_REG, SPI1_DR);
        self.m.write(RX_CMAR_REG, rx);
        // `CCR` ohne EN: Empfang zuerst, dann Senden.
        self.m.write(RX_CCR_REG, RX_CCR_WERT);
        self.m.write(TX_CCR_REG, TX_CCR_WERT);
        // EN erst am Empfang, dann am Senden.
        self.m.write(RX_CCR_REG, RX_CCR_WERT | CH_EN);
        self.m.write(TX_CCR_REG, TX_CCR_WERT | CH_EN);
        // Anforderungen: erst Empfang, dann Senden.
        self.m.modify(SPI1_CR2, 0, SPI_CR2_RXDMAEN);
        self.m.modify(SPI1_CR2, 0, SPI_CR2_TXDMAEN);
        true
    }

    /// Läuft die Übertragung (EN am Empfangskanal gesetzt)?
    ///
    /// C: EN-Abfrage der Kanäle in `spiInternalStartDMA`
    /// (`src/platform/STM32/bus_spi_ll.c:512-642`).
    pub fn is_running(&self) -> bool {
        self.m.read(RX_CCR_REG) & CH_EN != 0
    }

    /// Behandelt den Interrupt des DMA2-Empfangskanals. TEIF am
    /// Empfangs- oder Sendekanal: `abort`, `Failed`. TCIF am
    /// Empfangskanal: Merker löschen, beide `CCR` = 0, `TXDMAEN` und
    /// `RXDMAEN` aus, `Done`. Sonst `Spurious` ohne Schreibzugriff.
    ///
    /// C: Interrupt-Behandlung zu `spiInternalStopDMA` und
    /// `spiInternalAbortDMA` in `src/platform/STM32/bus_spi_ll.c:714-834`.
    pub fn on_rx_interrupt(&self) -> DmaEvent {
        let isr = self.m.read(DMA2_ISR);
        if isr & (TEIF_RX | TEIF_TX) != 0 {
            self.abort();
            return DmaEvent::Failed;
        }
        if isr & TCIF_RX != 0 {
            self.m.write(DMA2_IFCR, CH_FLAGS << TX_SHIFT);
            self.m.write(DMA2_IFCR, CH_FLAGS << RX_SHIFT);
            self.m.write(TX_CCR_REG, 0);
            self.m.write(RX_CCR_REG, 0);
            self.m.modify(SPI1_CR2, SPI_CR2_TXDMAEN, 0);
            self.m.modify(SPI1_CR2, SPI_CR2_RXDMAEN, 0);
            return DmaEvent::Done;
        }
        DmaEvent::Spurious
    }

    /// Bricht die Übertragung ab. Beide `CCR` = 0, Anforderungen aus,
    /// höchstens 10000-mal auf `BSY` = 0 warten, solange `RXNE` gesetzt
    /// ist `SPI1_DR` lesen (höchstens 4-mal), danach `SPI1_DR` und
    /// `SPI1_SR` je einmal lesen (löscht `OVR`), Merker beider Kanäle
    /// löschen.
    ///
    /// C: `spiInternalAbortDMA` in `src/platform/STM32/bus_spi_ll.c:812-834`
    /// mit `spiInternalStopDMA` (`:714-810`); die C-Schleifen auf `BSY`
    /// und `RXNE` sind nicht begrenzt, hier höchstens 10000 bzw. 4
    /// Abfragen.
    pub fn abort(&self) {
        self.m.write(TX_CCR_REG, 0);
        self.m.write(RX_CCR_REG, 0);
        self.m.modify(SPI1_CR2, SPI_CR2_TXDMAEN, 0);
        self.m.modify(SPI1_CR2, SPI_CR2_RXDMAEN, 0);
        let _ = self.m.wait(SPI1_SR, SPI_SR_BSY, 0, BSY_POLLS);
        // Empfangspuffer leeren: `DR` ist ein Byte-Register.
        for _ in 0..DRAIN_POLLS {
            if self.m.read(SPI1_SR) & SPI_SR_RXNE == 0 {
                break;
            }
            self.m.read8(SPI1_DR);
        }
        // Ein letztes Mal `DR` und `SR` lesen; das löscht `OVR`.
        self.m.read8(SPI1_DR);
        let _ = self.m.read(SPI1_SR);
        self.m.write(DMA2_IFCR, CH_FLAGS << TX_SHIFT);
        self.m.write(DMA2_IFCR, CH_FLAGS << RX_SHIFT);
    }
}
