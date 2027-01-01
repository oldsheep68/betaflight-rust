// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/bus_spi_at32bsp.c
//! SPI1 mit DMA2 und DMAMUX des AT32F435/F437.
//!
//! Der Gyro wird ohne Warten der CPU gelesen: `start` legt die
//! Übertragung an, `on_rx_interrupt` behandelt das Ende.

use crate::mmio::Mmio;
use crate::regs::{
    CRM_AHBEN1, CRM_AHBEN1_DMA2, DMA2_CH1_CTRL, DMA2_CLR, DMA2_MUXC1CTRL, DMA2_MUXSEL, DMA2_STS,
    DMAMUX_SPI1_RX, DMAMUX_SPI1_TX, SPI1_CTRL2, SPI1_CTRL2_DMAREN, SPI1_CTRL2_DMATEN, SPI1_DT,
    SPI1_STS, SPI_STS_BF, SPI_STS_RDBF,
};

pub use bf_hal_stm32::spi_dma::DmaEvent;

/// DMA2-Kanal des Empfangs (Zählung ab 1).
pub const RX_CHANNEL: u32 = 2;
/// DMA2-Kanal des Sendens (Zählung ab 1).
pub const TX_CHANNEL: u32 = 3;

/// Bit 0 in `CTRL`: Kanal einschalten (CHEN).
const CHEN: u32 = 1;
/// Bits 0–6 in `DMA2_MUXC1CTRL`: Anfrageauswahl (reqsel).
const REQSEL: u32 = 0x7F;
/// Alle vier Merkerbits eines Kanals in `DMA2_STS`/`DMA2_CLR`.
const CH_FLAGS: u32 = 0xF;
/// Höchstens so oft auf `BF` = 0 abfragen.
const BF_POLLS: u32 = 10000;
/// Höchstens so oft `DT` leeren, solange `RDBF` gesetzt ist.
const DRAIN_POLLS: u32 = 4;

/// Empfang `CTRL` ohne CHEN: mittlere Priorität, MINCM, FDTIEN, DTERRIEN.
const RX_CTRL_WERT: u32 = 0x108A;
/// Senden `CTRL` ohne CHEN: tiefe Priorität, MINCM, DTD, DTERRIEN.
const TX_CTRL_WERT: u32 = 0x98;

/// `CTRL` des Empfangskanals: `DMA2_CH1_CTRL + 0x14 * (n - 1)`.
const RX_CTRL_REG: u32 = DMA2_CH1_CTRL + 0x14 * (RX_CHANNEL - 1);
/// `CTRL` des Sendekanals.
const TX_CTRL_REG: u32 = DMA2_CH1_CTRL + 0x14 * (TX_CHANNEL - 1);
/// `DTCNT`, `PADDR`, `MADDR` folgen je 4 Byte auf `CTRL`.
const RX_DTCNT_REG: u32 = RX_CTRL_REG + 4;
const RX_PADDR_REG: u32 = RX_CTRL_REG + 8;
const RX_MADDR_REG: u32 = RX_CTRL_REG + 12;
const TX_DTCNT_REG: u32 = TX_CTRL_REG + 4;
const TX_PADDR_REG: u32 = TX_CTRL_REG + 8;
const TX_MADDR_REG: u32 = TX_CTRL_REG + 12;
/// Verschiebung des 4-Bit-Merkelfelds des Kanals in `DMA2_STS`/`DMA2_CLR`.
const RX_SHIFT: u32 = 4 * (RX_CHANNEL - 1);
const TX_SHIFT: u32 = 4 * (TX_CHANNEL - 1);
/// `DMA2_MUXC1CTRL` des Kanals: `+ 4 * (n - 1)`.
const RX_MUX_REG: u32 = DMA2_MUXC1CTRL + 4 * (RX_CHANNEL - 1);
const TX_MUX_REG: u32 = DMA2_MUXC1CTRL + 4 * (TX_CHANNEL - 1);
/// Merkerbits je Kanal: 0 GL, 1 FDT (fertig), 2 HDT, 3 DTERR (Fehler).
const FDT_RX: u32 = 1 << (RX_SHIFT + 1);
const DTERR_RX: u32 = 1 << (RX_SHIFT + 3);
const DTERR_TX: u32 = 1 << (TX_SHIFT + 3);

/// DMA-Übertragung von SPI1 über DMA2 mit DMAMUX.
///
/// C: `spiInternalStartDMA`, `spiInternalStopDMA` und
/// `spiInternalAbortDMA` in `src/platform/AT32/bus_spi_at32bsp.c:201-315`.
pub struct SpiDma<M: Mmio> {
    pub m: M,
}

impl<M: Mmio> SpiDma<M> {
    /// Schaltet den Takt von DMA2 und das DMAMUX-Routing für SPI1 ein,
    /// einmalig beim Start. Die übrigen Bits der Register bleiben.
    ///
    /// C: AT32-spezifisch; die Anforderungsnummern stehen in
    /// `lib/main/AT32F43x/drivers/inc/at32f435_437_dma.h:202-203`
    /// (`DMAMUX_DMAREQ_ID_SPI1_RX` = 0x0A, `DMAMUX_DMAREQ_ID_SPI1_TX` = 0x0B).
    pub fn init(&self) {
        self.m.modify(CRM_AHBEN1, 0, CRM_AHBEN1_DMA2);
        self.m.modify(DMA2_MUXSEL, 0, 1);
        self.m.modify(RX_MUX_REG, REQSEL, DMAMUX_SPI1_RX);
        self.m.modify(TX_MUX_REG, REQSEL, DMAMUX_SPI1_TX);
    }

    /// Startet eine Übertragung. `len == 0` oder eine laufende
    /// Übertragung: nichts tun, `false`. Sonst höchstens 10000-mal auf
    /// `BF` = 0 warten (`false`, wenn nie): Merker beider Kanäle
    /// löschen (je ein Schreibzugriff auf `DMA2_CLR`), beide `CTRL` =
    /// 0, `DTCNT`, `PADDR` = `SPI1_DT` und `MADDR` je Kanal, `CTRL`
    /// ohne CHEN (Empfang 0x108A, Senden 0x0098), CHEN erst am
    /// Empfang, dann am Senden, `SPI1_CTRL2` erst `DMAREN`, dann
    /// `DMATEN`. `true` bei Start.
    ///
    /// C: `spiInternalStartDMA` in `src/platform/AT32/bus_spi_at32bsp.c:201-263`
    /// mit `dma_init` in `lib/main/AT32F43x/drivers/src/at32f435_437_dma.c:314-329`.
    pub fn start(&self, tx: u32, rx: u32, len: u16) -> bool {
        if len == 0 || self.is_running() {
            return false;
        }
        if !self.m.wait(SPI1_STS, SPI_STS_BF, 0, BF_POLLS) {
            return false;
        }
        // Merker löschen; `DMA2_CLR` direkt schreiben, nie
        // lesen-ändern-schreiben.
        self.m.write(DMA2_CLR, CH_FLAGS << TX_SHIFT);
        self.m.write(DMA2_CLR, CH_FLAGS << RX_SHIFT);
        // Beide Kanäle aus, damit sich die Register ändern lassen.
        self.m.write(TX_CTRL_REG, 0);
        self.m.write(RX_CTRL_REG, 0);
        // Zähler und Adressen je Kanal, Senden zuerst wie im C-Original.
        self.m.write(TX_DTCNT_REG, u32::from(len));
        self.m.write(TX_PADDR_REG, SPI1_DT);
        self.m.write(TX_MADDR_REG, tx);
        self.m.write(RX_DTCNT_REG, u32::from(len));
        self.m.write(RX_PADDR_REG, SPI1_DT);
        self.m.write(RX_MADDR_REG, rx);
        // `CTRL` ohne CHEN: Empfang zuerst, dann Senden.
        self.m.write(RX_CTRL_REG, RX_CTRL_WERT);
        self.m.write(TX_CTRL_REG, TX_CTRL_WERT);
        // CHEN erst am Empfang, dann am Senden.
        self.m.write(RX_CTRL_REG, RX_CTRL_WERT | CHEN);
        self.m.write(TX_CTRL_REG, TX_CTRL_WERT | CHEN);
        // Anforderungen: erst Empfang, dann Senden.
        self.m.modify(SPI1_CTRL2, 0, SPI1_CTRL2_DMAREN);
        self.m.modify(SPI1_CTRL2, 0, SPI1_CTRL2_DMATEN);
        true
    }

    /// Läuft die Übertragung (CHEN am Empfangskanal gesetzt)?
    ///
    /// C: EN-Abfrage der Ströme in `spiInternalStartDMA`
    /// (`src/platform/AT32/bus_spi_at32bsp.c:201-263`).
    pub fn is_running(&self) -> bool {
        self.m.read(RX_CTRL_REG) & CHEN != 0
    }

    /// Behandelt den Interrupt des DMA2-Empfangskanals. DTERR am
    /// Empfangs- oder Sendekanal: `abort`, `Failed`. FDT am
    /// Empfangskanal: Merker löschen, beide `CTRL` = 0, `DMATEN` und
    /// `DMAREN` aus, `Done`. Sonst `Spurious` ohne Schreibzugriff.
    ///
    /// C: Interrupt-Behandlung zu `spiInternalStopDMA` und
    /// `spiInternalAbortDMA` in `src/platform/AT32/bus_spi_at32bsp.c:265-315`.
    pub fn on_rx_interrupt(&self) -> DmaEvent {
        let sts = self.m.read(DMA2_STS);
        if sts & (DTERR_RX | DTERR_TX) != 0 {
            self.abort();
            return DmaEvent::Failed;
        }
        if sts & FDT_RX != 0 {
            self.m.write(DMA2_CLR, CH_FLAGS << TX_SHIFT);
            self.m.write(DMA2_CLR, CH_FLAGS << RX_SHIFT);
            self.m.write(TX_CTRL_REG, 0);
            self.m.write(RX_CTRL_REG, 0);
            self.m.modify(SPI1_CTRL2, SPI1_CTRL2_DMATEN, 0);
            self.m.modify(SPI1_CTRL2, SPI1_CTRL2_DMAREN, 0);
            return DmaEvent::Done;
        }
        DmaEvent::Spurious
    }

    /// Bricht die Übertragung ab. Beide `CTRL` = 0, Anforderungen aus,
    /// höchstens 10000-mal auf `BF` = 0 warten, solange `RDBF` gesetzt
    /// ist `SPI1_DT` lesen (höchstens 4-mal), danach `SPI1_DT` und
    /// `SPI1_STS` je einmal lesen (löscht `ROERR`), Merker beider
    /// Kanäle löschen.
    ///
    /// C: `spiInternalAbortDMA` in `src/platform/AT32/bus_spi_at32bsp.c:301-315`
    /// mit `spiInternalStopDMA` (`265-299`).
    pub fn abort(&self) {
        self.m.write(TX_CTRL_REG, 0);
        self.m.write(RX_CTRL_REG, 0);
        self.m.modify(SPI1_CTRL2, SPI1_CTRL2_DMATEN, 0);
        self.m.modify(SPI1_CTRL2, SPI1_CTRL2_DMAREN, 0);
        let _ = self.m.wait(SPI1_STS, SPI_STS_BF, 0, BF_POLLS);
        // Empfangspuffer leeren: `DT` ist ein Byte-Register.
        for _ in 0..DRAIN_POLLS {
            if self.m.read(SPI1_STS) & SPI_STS_RDBF == 0 {
                break;
            }
            self.m.read8(SPI1_DT);
        }
        // Ein letztes Mal `DT` und `STS` lesen; das löscht `ROERR`.
        self.m.read8(SPI1_DT);
        self.m.read(SPI1_STS);
        self.m.write(DMA2_CLR, CH_FLAGS << TX_SHIFT);
        self.m.write(DMA2_CLR, CH_FLAGS << RX_SHIFT);
    }
}
