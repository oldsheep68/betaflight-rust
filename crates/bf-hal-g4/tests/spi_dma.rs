// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/bus_spi_ll.c

mod common;

use bf_hal_g4::regs::{
    DMA2_CH1_CCR, DMA2_IFCR, DMA2_ISR, DMAMUX_DMA2_CH1_CCR, DMAMUX_SPI1_RX, DMAMUX_SPI1_TX,
    RCC_AHB1ENR, RCC_AHB1ENR_DMA2, RCC_AHB1ENR_DMAMUX1, SPI1_CR2, SPI1_DR, SPI1_SR,
    SPI_CR2_RXDMAEN, SPI_CR2_TXDMAEN, SPI_SR_BSY, SPI_SR_RXNE,
};
use bf_hal_g4::spi_dma::{dma_capable, DmaEvent, SpiDma, RX_CHANNEL, TX_CHANNEL};
use common::{Model, Op, Regs};
use std::cell::Cell;
use std::rc::Rc;

// Kanalregister, aus den öffentlichen Konstanten abgeleitet.
const RX_CCR: u32 = DMA2_CH1_CCR + 0x14 * (RX_CHANNEL - 1);
const TX_CCR: u32 = DMA2_CH1_CCR + 0x14 * (TX_CHANNEL - 1);
const RX_CNDTR: u32 = RX_CCR + 4;
const RX_CPAR: u32 = RX_CCR + 8;
const RX_CMAR: u32 = RX_CCR + 12;
const TX_CNDTR: u32 = TX_CCR + 4;
const TX_CPAR: u32 = TX_CCR + 8;
const TX_CMAR: u32 = TX_CCR + 12;
const RX_SHIFT: u32 = 4 * (RX_CHANNEL - 1);
const TX_SHIFT: u32 = 4 * (TX_CHANNEL - 1);
const RX_MUX: u32 = DMAMUX_DMA2_CH1_CCR + 4 * (RX_CHANNEL - 1);
const TX_MUX: u32 = DMAMUX_DMA2_CH1_CCR + 4 * (TX_CHANNEL - 1);
const TCIF_RX: u32 = 1 << (RX_SHIFT + 1);
const TCIF_TX: u32 = 1 << (TX_SHIFT + 1);
const HTIF_RX: u32 = 1 << (RX_SHIFT + 2);
const TEIF_RX: u32 = 1 << (RX_SHIFT + 3);
const TEIF_TX: u32 = 1 << (TX_SHIFT + 3);

const CH_EN: u32 = 1;
const RX_CCR_WERT: u32 = 0x108A;
const TX_CCR_WERT: u32 = 0x0098;

const TX_BUF: u32 = 0x2000_0000;
const RX_BUF: u32 = 0x2000_1000;
const LEN: u16 = 4;

#[test]
fn init_schreibt_takte_und_routing() {
    let m = Model::new();
    m.set(RCC_AHB1ENR, 1); // Fremdes Bit muss bleiben.
    m.set(RX_MUX, 0xFF80); // Obere Bits müssen bleiben.
    m.set(TX_MUX, 0xFF80);
    let dma = SpiDma { m: &m };
    dma.init();
    assert_eq!(
        m.writes(),
        vec![
            (RCC_AHB1ENR, 1 | RCC_AHB1ENR_DMA2 | RCC_AHB1ENR_DMAMUX1),
            (RX_MUX, 0xFF80 | DMAMUX_SPI1_RX),
            (TX_MUX, 0xFF80 | DMAMUX_SPI1_TX),
        ]
    );
    // Zurücklesen des Taktregisters.
    assert!(m.log().contains(&Op::Read(RCC_AHB1ENR)));
}

#[test]
fn start_schreibt_die_vollstaendige_folge() {
    let m = Model::new();
    m.set(SPI1_CR2, 0x1700); // Zustand nach der SPI-Initialisierung.
    let dma = SpiDma { m: &m };
    assert!(dma.start(TX_BUF, RX_BUF, LEN));
    assert_eq!(
        m.writes(),
        vec![
            (DMA2_IFCR, 0xF << TX_SHIFT),
            (DMA2_IFCR, 0xF << RX_SHIFT),
            (TX_CCR, 0),
            (RX_CCR, 0),
            (TX_CNDTR, u32::from(LEN)),
            (TX_CPAR, SPI1_DR),
            (TX_CMAR, TX_BUF),
            (RX_CNDTR, u32::from(LEN)),
            (RX_CPAR, SPI1_DR),
            (RX_CMAR, RX_BUF),
            (RX_CCR, RX_CCR_WERT),
            (TX_CCR, TX_CCR_WERT),
            (RX_CCR, RX_CCR_WERT | CH_EN),
            (TX_CCR, TX_CCR_WERT | CH_EN),
            (SPI1_CR2, 0x1700 | SPI_CR2_RXDMAEN),
            (SPI1_CR2, 0x1700 | SPI_CR2_RXDMAEN | SPI_CR2_TXDMAEN),
        ]
    );
    // CR2 behält 0x1700, nur die DMA-Anforderungen kommen dazu.
    assert_eq!(m.get(SPI1_CR2), 0x1703);
    assert!(dma.is_running());
}

#[test]
fn start_mit_laenge_null_schreibt_nichts() {
    let m = Model::new();
    let dma = SpiDma { m: &m };
    assert!(!dma.start(TX_BUF, RX_BUF, 0));
    assert!(m.log().is_empty());
}

#[test]
fn start_mit_ccm_puffer_schreibt_nichts() {
    let m = Model::new();
    let dma = SpiDma { m: &m };
    assert!(!dma.start(0x1000_0000, RX_BUF, LEN));
    assert!(!dma.start(TX_BUF, 0x2001_8000, LEN));
    // Puffer, der nur bis in den CCM reicht.
    assert!(!dma.start(0x0FFF_FFFE, RX_BUF, LEN));
    assert!(m.writes().is_empty());
}

#[test]
fn zweites_start_waehrend_uebertragung_schreibt_nichts() {
    let m = Model::new();
    m.set(RX_CCR, RX_CCR_WERT | CH_EN); // Laufende Übertragung.
    let dma = SpiDma { m: &m };
    assert!(!dma.start(TX_BUF, RX_BUF, LEN));
    assert!(m.writes().is_empty());
}

#[test]
fn start_bei_haengendem_busy_bricht_ab() {
    let m = Model::new();
    m.set(SPI1_SR, SPI_SR_BSY);
    let dma = SpiDma { m: &m };
    assert!(!dma.start(TX_BUF, RX_BUF, LEN));
    assert!(m.writes().is_empty());
    // Höchstens 10000 Abfragen.
    let polls = m
        .log()
        .iter()
        .filter(|op| **op == Op::Read(SPI1_SR))
        .count();
    assert_eq!(polls, 10000);
}

#[test]
fn start_wartet_auf_busy_ruecksetzung() {
    let reads = Rc::new(Cell::new(0u32));
    let reads_hook = Rc::clone(&reads);
    let m = Model::with_hook(move |regs: &mut Regs, op| {
        if op == Op::Read(SPI1_SR) {
            reads_hook.set(reads_hook.get() + 1);
            regs.insert(SPI1_SR, if reads_hook.get() < 3 { SPI_SR_BSY } else { 0 });
        }
    });
    m.set(SPI1_SR, SPI_SR_BSY);
    let dma = SpiDma { m: &m };
    assert!(dma.start(TX_BUF, RX_BUF, LEN));
    assert_eq!(reads.get(), 3);
}

#[test]
fn interrupt_bei_fertig_meldet_done() {
    let m = Model::new();
    m.set(SPI1_CR2, 0x1703);
    m.set(RX_CCR, RX_CCR_WERT | CH_EN);
    m.set(TX_CCR, TX_CCR_WERT | CH_EN);
    m.set(DMA2_ISR, TCIF_RX);
    let dma = SpiDma { m: &m };
    assert_eq!(dma.on_rx_interrupt(), DmaEvent::Done);
    assert_eq!(
        m.writes(),
        vec![
            (DMA2_IFCR, 0xF << TX_SHIFT),
            (DMA2_IFCR, 0xF << RX_SHIFT),
            (TX_CCR, 0),
            (RX_CCR, 0),
            (SPI1_CR2, 0x1703 & !SPI_CR2_TXDMAEN),
            (SPI1_CR2, 0x1703 & !SPI_CR2_TXDMAEN & !SPI_CR2_RXDMAEN),
        ]
    );
    // CR2 ist wieder 0x1700.
    assert_eq!(m.get(SPI1_CR2), 0x1700);
    assert!(!dma.is_running());
}

#[test]
fn interrupt_bei_fehler_im_empfangskanal_meldet_failed() {
    let m = Model::new();
    m.set(SPI1_CR2, 0x1703);
    // TEIF hat Vorrang vor TCIF.
    m.set(DMA2_ISR, TEIF_RX | TCIF_RX);
    let dma = SpiDma { m: &m };
    assert_eq!(dma.on_rx_interrupt(), DmaEvent::Failed);
}

#[test]
fn interrupt_bei_fehler_nur_im_sendekanal_meldet_failed() {
    let m = Model::new();
    m.set(SPI1_CR2, 0x1703);
    m.set(DMA2_ISR, TEIF_TX);
    let dma = SpiDma { m: &m };
    assert_eq!(dma.on_rx_interrupt(), DmaEvent::Failed);
    // Der abort-Lauf: Kanäle aus, Anforderungen aus, Merker löschen.
    assert_eq!(
        m.writes(),
        vec![
            (TX_CCR, 0),
            (RX_CCR, 0),
            (SPI1_CR2, 0x1703 & !SPI_CR2_TXDMAEN),
            (SPI1_CR2, 0x1703 & !SPI_CR2_TXDMAEN & !SPI_CR2_RXDMAEN),
            (DMA2_IFCR, 0xF << TX_SHIFT),
            (DMA2_IFCR, 0xF << RX_SHIFT),
        ]
    );
}

#[test]
fn interrupt_mit_fremden_merkern_bleibt_spurious() {
    let m = Model::new();
    m.set(DMA2_ISR, 0xF); // Alle Merker des Kanal 1.
    let dma = SpiDma { m: &m };
    assert_eq!(dma.on_rx_interrupt(), DmaEvent::Spurious);
    assert!(m.writes().is_empty());
}

#[test]
fn interrupt_bei_htif_ist_spurious() {
    let m = Model::new();
    m.set(DMA2_ISR, HTIF_RX);
    let dma = SpiDma { m: &m };
    assert_eq!(dma.on_rx_interrupt(), DmaEvent::Spurious);
    assert!(m.writes().is_empty());
}

#[test]
fn interrupt_bei_fertig_nur_im_sendekanal_ist_spurious() {
    let m = Model::new();
    m.set(DMA2_ISR, TCIF_TX);
    let dma = SpiDma { m: &m };
    assert_eq!(dma.on_rx_interrupt(), DmaEvent::Spurious);
    assert!(m.writes().is_empty());
}

#[test]
fn abort_leert_bei_haengendem_rxne_hoechstens_viermal() {
    // Der Hook hält RXNE gesetzt, damit der Puffer nie leer läuft.
    let m = Model::with_hook(|regs: &mut Regs, op| {
        if op == Op::Read(SPI1_SR) {
            regs.insert(SPI1_SR, SPI_SR_RXNE);
        }
    });
    m.set(SPI1_CR2, 0x1703);
    let dma = SpiDma { m: &m };
    dma.abort();
    // 4-mal Leeren plus das abschliessende Lesen von DR.
    let dr_reads = m
        .log()
        .iter()
        .filter(|op| **op == Op::Read8(SPI1_DR))
        .count();
    assert_eq!(dr_reads, 5);
    assert_eq!(
        m.writes(),
        vec![
            (TX_CCR, 0),
            (RX_CCR, 0),
            (SPI1_CR2, 0x1703 & !SPI_CR2_TXDMAEN),
            (SPI1_CR2, 0x1703 & !SPI_CR2_TXDMAEN & !SPI_CR2_RXDMAEN),
            (DMA2_IFCR, 0xF << TX_SHIFT),
            (DMA2_IFCR, 0xF << RX_SHIFT),
        ]
    );
}

#[test]
fn dma_capable_prueft_den_ganzen_puffer() {
    // Normales SRAM.
    assert!(dma_capable(0x2000_0000, 100));
    // Leerer Puffer berührt kein Byte.
    assert!(dma_capable(0x1000_0000, 0));
    // Direkt vor CCM 1: letztes Byte 0x0FFF_FFFF.
    assert!(dma_capable(0x0FFF_FFFC, 4));
    // Überspannt CCM 1.
    assert!(!dma_capable(0x0FFF_FFFE, 4));
    // In CCM 1.
    assert!(!dma_capable(0x1000_0000, 4));
    assert!(!dma_capable(0x1000_7FFF, 1));
    // Direkt hinter CCM 1.
    assert!(dma_capable(0x1000_8000, 4));
    // Direkt vor CCM 2.
    assert!(dma_capable(0x2001_7FFC, 4));
    // Überspannt CCM 2.
    assert!(!dma_capable(0x2001_7FFE, 4));
    // In CCM 2.
    assert!(!dma_capable(0x2001_8000, 4));
    assert!(!dma_capable(0x2001_FFFF, 1));
    // Direkt hinter CCM 2.
    assert!(dma_capable(0x2002_0000, 4));
    // Adresse läuft über.
    assert!(!dma_capable(0xFFFF_FFFE, 4));
}
