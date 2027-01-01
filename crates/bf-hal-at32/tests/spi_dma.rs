// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/bus_spi_at32bsp.c

mod common;

use bf_hal_at32::regs::{
    CRM_AHBEN1, CRM_AHBEN1_DMA2, DMA2_CH1_CTRL, DMA2_CLR, DMA2_MUXC1CTRL, DMA2_MUXSEL, DMA2_STS,
    DMAMUX_SPI1_RX, DMAMUX_SPI1_TX, SPI1_CTRL2, SPI1_CTRL2_DMAREN, SPI1_CTRL2_DMATEN, SPI1_DT,
    SPI1_STS, SPI_STS_BF, SPI_STS_RDBF,
};
use bf_hal_at32::spi_dma::{DmaEvent, SpiDma, RX_CHANNEL, TX_CHANNEL};
use common::{Model, Op};
use std::cell::Cell;

const TX_ADDR: u32 = 0x2000_0000;
const RX_ADDR: u32 = 0x2000_1000;

/// Register der Kanäle, wie in der Aufgabe: `CTRL = DMA2_CH1_CTRL +
/// 0x14 * (n - 1)`, danach `DTCNT`, `PADDR`, `MADDR` je 4 Byte.
const RX_CTRL_REG: u32 = DMA2_CH1_CTRL + 0x14 * (RX_CHANNEL - 1);
const TX_CTRL_REG: u32 = DMA2_CH1_CTRL + 0x14 * (TX_CHANNEL - 1);
const RX_DTCNT_REG: u32 = RX_CTRL_REG + 4;
const RX_PADDR_REG: u32 = RX_CTRL_REG + 8;
const RX_MADDR_REG: u32 = RX_CTRL_REG + 12;
const TX_DTCNT_REG: u32 = TX_CTRL_REG + 4;
const TX_PADDR_REG: u32 = TX_CTRL_REG + 8;
const TX_MADDR_REG: u32 = TX_CTRL_REG + 12;
/// Verschiebung des 4-Bit-Merkelfelds in `DMA2_STS`/`DMA2_CLR`.
const RX_SHIFT: u32 = 4 * (RX_CHANNEL - 1);
const TX_SHIFT: u32 = 4 * (TX_CHANNEL - 1);
/// `DMA2_MUXC1CTRL` der Kanäle: `+ 4 * (n - 1)`.
const RX_MUX_REG: u32 = DMA2_MUXC1CTRL + 4 * (RX_CHANNEL - 1);
const TX_MUX_REG: u32 = DMA2_MUXC1CTRL + 4 * (TX_CHANNEL - 1);
/// Merkerbits je Kanal: 0 GL, 1 FDT, 2 HDT, 3 DTERR.
const CH_FLAGS: u32 = 0xF;
const FDT_RX: u32 = 1 << (RX_SHIFT + 1);
const FDT_TX: u32 = 1 << (TX_SHIFT + 1);
const DTERR_RX: u32 = 1 << (RX_SHIFT + 3);
const DTERR_TX: u32 = 1 << (TX_SHIFT + 3);
/// `CTRL`-Werte ohne CHEN, wie in der Aufgabe festgelegt.
const RX_CTRL_WERT: u32 = 0x108A;
const TX_CTRL_WERT: u32 = 0x98;
const CHEN: u32 = 1;

fn dma(m: &Model) -> SpiDma<&Model> {
    SpiDma { m }
}

#[test]
fn init_schreibt_takt_und_dmamux() {
    let m = Model::new();
    dma(&m).init();
    assert_eq!(
        m.log(),
        vec![
            Op::Read(CRM_AHBEN1),
            Op::Write(CRM_AHBEN1, CRM_AHBEN1_DMA2),
            Op::Read(DMA2_MUXSEL),
            Op::Write(DMA2_MUXSEL, 1),
            Op::Read(RX_MUX_REG),
            Op::Write(RX_MUX_REG, DMAMUX_SPI1_RX),
            Op::Read(TX_MUX_REG),
            Op::Write(TX_MUX_REG, DMAMUX_SPI1_TX),
        ]
    );
}

#[test]
fn init_laesst_andere_bits_unveraendert() {
    let m = Model::new();
    m.set(CRM_AHBEN1, 1); // Bit 0 muss bleiben.
    m.set(DMA2_MUXSEL, 0x2); // Bit 1 muss bleiben.
    m.set(RX_MUX_REG, 0x80); // Bit 7 oberhalb reqsel muss bleiben.
    m.set(TX_MUX_REG, 0x7F);
    dma(&m).init();
    assert_eq!(m.get(CRM_AHBEN1), 1 | CRM_AHBEN1_DMA2);
    assert_eq!(m.get(DMA2_MUXSEL), 0x2 | 1);
    assert_eq!(m.get(RX_MUX_REG), 0x80 | DMAMUX_SPI1_RX);
    assert_eq!(m.get(TX_MUX_REG), DMAMUX_SPI1_TX);
}

#[test]
fn start_schreibt_vollstaendige_folge() {
    let m = Model::new();
    assert!(dma(&m).start(TX_ADDR, RX_ADDR, 8));
    assert_eq!(
        m.log(),
        vec![
            Op::Read(RX_CTRL_REG), // is_running
            Op::Read(SPI1_STS),    // Warten auf BF = 0
            Op::Write(DMA2_CLR, CH_FLAGS << TX_SHIFT),
            Op::Write(DMA2_CLR, CH_FLAGS << RX_SHIFT),
            Op::Write(TX_CTRL_REG, 0),
            Op::Write(RX_CTRL_REG, 0),
            Op::Write(TX_DTCNT_REG, 8),
            Op::Write(TX_PADDR_REG, SPI1_DT),
            Op::Write(TX_MADDR_REG, TX_ADDR),
            Op::Write(RX_DTCNT_REG, 8),
            Op::Write(RX_PADDR_REG, SPI1_DT),
            Op::Write(RX_MADDR_REG, RX_ADDR),
            Op::Write(RX_CTRL_REG, RX_CTRL_WERT),
            Op::Write(TX_CTRL_REG, TX_CTRL_WERT),
            Op::Write(RX_CTRL_REG, RX_CTRL_WERT | CHEN),
            Op::Write(TX_CTRL_REG, TX_CTRL_WERT | CHEN),
            Op::Read(SPI1_CTRL2),
            Op::Write(SPI1_CTRL2, SPI1_CTRL2_DMAREN),
            Op::Read(SPI1_CTRL2),
            Op::Write(SPI1_CTRL2, SPI1_CTRL2_DMAREN | SPI1_CTRL2_DMATEN),
        ]
    );
    assert_eq!(m.get(RX_CTRL_REG), RX_CTRL_WERT | CHEN);
    assert_eq!(m.get(TX_CTRL_REG), TX_CTRL_WERT | CHEN);
    assert_eq!(m.get(RX_DTCNT_REG), 8);
    assert_eq!(m.get(TX_DTCNT_REG), 8);
    assert_eq!(m.get(RX_PADDR_REG), SPI1_DT);
    assert_eq!(m.get(TX_PADDR_REG), SPI1_DT);
    assert_eq!(m.get(RX_MADDR_REG), RX_ADDR);
    assert_eq!(m.get(TX_MADDR_REG), TX_ADDR);
    assert_eq!(m.get(SPI1_CTRL2), SPI1_CTRL2_DMAREN | SPI1_CTRL2_DMATEN);
    assert!(dma(&m).is_running());
}

#[test]
fn start_mit_len_null_tut_nichts() {
    let m = Model::new();
    assert!(!dma(&m).start(TX_ADDR, RX_ADDR, 0));
    assert!(m.log().is_empty());
    assert!(!dma(&m).is_running());
}

#[test]
fn zweites_start_waehrend_uebertragung_tut_nichts() {
    let m = Model::new();
    assert!(dma(&m).start(TX_ADDR, RX_ADDR, 8));
    m.clear_log();
    assert!(!dma(&m).start(TX_ADDR, RX_ADDR, 8));
    // Nur die Abfrage, ob die Übertragung läuft; keine Schreibzugriffe.
    assert_eq!(m.log(), vec![Op::Read(RX_CTRL_REG)]);
    assert_eq!(m.get(RX_CTRL_REG), RX_CTRL_WERT | CHEN);
}

#[test]
fn start_bricht_ab_wenn_bf_nie_frei_wird() {
    let m = Model::with_hook(|regs, op| {
        if let Op::Read(SPI1_STS) = op {
            regs.insert(SPI1_STS, SPI_STS_BF);
        }
    });
    assert!(!dma(&m).start(TX_ADDR, RX_ADDR, 8));
    let log = m.log();
    // Ein Lesenzugriff für `is_running`, dann 10000 Abfragen auf BF,
    // keine Schreibzugriffe.
    assert_eq!(log[0], Op::Read(RX_CTRL_REG));
    assert_eq!(log.len(), 1 + 10000);
    assert!(log[1..].iter().all(|op| matches!(op, Op::Read(SPI1_STS))));
    assert!(!dma(&m).is_running());
}

#[test]
fn fdt_am_empfang_schliesst_uebertragung_ab() {
    let m = Model::new();
    assert!(dma(&m).start(TX_ADDR, RX_ADDR, 8));
    m.clear_log();
    m.set(DMA2_STS, FDT_RX);
    assert_eq!(dma(&m).on_rx_interrupt(), DmaEvent::Done);
    assert_eq!(
        m.log(),
        vec![
            Op::Read(DMA2_STS),
            Op::Write(DMA2_CLR, CH_FLAGS << TX_SHIFT),
            Op::Write(DMA2_CLR, CH_FLAGS << RX_SHIFT),
            Op::Write(TX_CTRL_REG, 0),
            Op::Write(RX_CTRL_REG, 0),
            Op::Read(SPI1_CTRL2),
            Op::Write(SPI1_CTRL2, SPI1_CTRL2_DMAREN),
            Op::Read(SPI1_CTRL2),
            Op::Write(SPI1_CTRL2, 0),
        ]
    );
    assert_eq!(m.get(RX_CTRL_REG), 0);
    assert_eq!(m.get(TX_CTRL_REG), 0);
    assert_eq!(m.get(SPI1_CTRL2), 0);
    assert!(!dma(&m).is_running());
}

#[test]
fn dterr_am_empfang_loest_abbruch_aus() {
    let m = Model::new();
    assert!(dma(&m).start(TX_ADDR, RX_ADDR, 8));
    m.clear_log();
    m.set(DMA2_STS, DTERR_RX);
    assert_eq!(dma(&m).on_rx_interrupt(), DmaEvent::Failed);
    assert_eq!(
        m.log(),
        vec![
            Op::Read(DMA2_STS),
            Op::Write(TX_CTRL_REG, 0),
            Op::Write(RX_CTRL_REG, 0),
            Op::Read(SPI1_CTRL2),
            Op::Write(SPI1_CTRL2, SPI1_CTRL2_DMAREN),
            Op::Read(SPI1_CTRL2),
            Op::Write(SPI1_CTRL2, 0),
            Op::Read(SPI1_STS), // Warten auf BF = 0
            Op::Read(SPI1_STS), // RDBF aus: Puffer ist leer
            Op::Read8(SPI1_DT),
            Op::Read(SPI1_STS),
            Op::Write(DMA2_CLR, CH_FLAGS << TX_SHIFT),
            Op::Write(DMA2_CLR, CH_FLAGS << RX_SHIFT),
        ]
    );
    assert!(!dma(&m).is_running());
}

#[test]
fn fehler_nur_am_sendekanal_loest_abbruch_aus() {
    let m = Model::new();
    assert!(dma(&m).start(TX_ADDR, RX_ADDR, 8));
    m.clear_log();
    m.set(DMA2_STS, DTERR_TX);
    assert_eq!(dma(&m).on_rx_interrupt(), DmaEvent::Failed);
    // Abbruch lief: beide Kanäle aus, Anforderungen aus.
    assert_eq!(m.get(RX_CTRL_REG), 0);
    assert_eq!(m.get(TX_CTRL_REG), 0);
    assert_eq!(m.get(SPI1_CTRL2), 0);
    assert!(!dma(&m).is_running());
}

#[test]
fn dterr_hat_vorrang_vor_fdt() {
    let m = Model::new();
    assert!(dma(&m).start(TX_ADDR, RX_ADDR, 8));
    m.clear_log();
    // Fehler und Fertig-Meldung zusammen: der Fehler gewinnt, es wird abgebrochen.
    m.set(DMA2_STS, FDT_RX | DTERR_TX);
    assert_eq!(dma(&m).on_rx_interrupt(), DmaEvent::Failed);
    let log = m.log();
    // Nach dem Statuslesen kommt der Abbruch (CTRL = 0), nicht der Done-Zweig,
    // der zuerst die Merker löschen würde.
    assert_eq!(log[0], Op::Read(DMA2_STS));
    assert_eq!(log[1], Op::Write(TX_CTRL_REG, 0));
    assert_eq!(m.get(RX_CTRL_REG), 0);
    assert_eq!(m.get(TX_CTRL_REG), 0);
    assert_eq!(m.get(SPI1_CTRL2), 0);
    assert!(!dma(&m).is_running());
}

#[test]
fn merker_fremder_kanaele_bleiben_unberuehrt() {
    let m = Model::new();
    // Merker der Kanäle 1 und 4 (je alle vier Bits).
    const FOREIGN: u32 = CH_FLAGS | (CH_FLAGS << 12);
    m.set(DMA2_STS, FOREIGN);
    assert!(dma(&m).start(TX_ADDR, RX_ADDR, 8));
    // Das Löschen schreibt nur die Merker der Kanäle 2 und 3.
    const OWN: u32 = (CH_FLAGS << RX_SHIFT) | (CH_FLAGS << TX_SHIFT);
    for (addr, value) in m.writes() {
        if addr == DMA2_CLR {
            assert_eq!(value & !OWN, 0, "fremde Merkerbits nicht schreiben");
        }
    }
    assert_eq!(m.get(DMA2_STS), FOREIGN);
    // Ein Interrupt mit nur fremden Merkern ist spurious.
    m.clear_log();
    assert_eq!(dma(&m).on_rx_interrupt(), DmaEvent::Spurious);
    assert_eq!(m.log(), vec![Op::Read(DMA2_STS)]);
    assert!(dma(&m).is_running());
}

#[test]
fn fdt_nur_am_sendekanal_ist_spurious() {
    let m = Model::new();
    assert!(dma(&m).start(TX_ADDR, RX_ADDR, 8));
    m.clear_log();
    m.set(DMA2_STS, FDT_TX);
    assert_eq!(dma(&m).on_rx_interrupt(), DmaEvent::Spurious);
    assert_eq!(m.log(), vec![Op::Read(DMA2_STS)]);
    assert!(dma(&m).is_running());
}

#[test]
fn gl_am_empfang_ist_spurious() {
    let m = Model::new();
    assert!(dma(&m).start(TX_ADDR, RX_ADDR, 8));
    m.clear_log();
    m.set(DMA2_STS, 1 << RX_SHIFT); // GL des Empfangskanals
    assert_eq!(dma(&m).on_rx_interrupt(), DmaEvent::Spurious);
    assert_eq!(m.log(), vec![Op::Read(DMA2_STS)]);
    assert!(dma(&m).is_running());
}

#[test]
fn abort_raeumt_auf() {
    let m = Model::new();
    assert!(dma(&m).start(TX_ADDR, RX_ADDR, 8));
    m.clear_log();
    dma(&m).abort();
    assert_eq!(
        m.log(),
        vec![
            Op::Write(TX_CTRL_REG, 0),
            Op::Write(RX_CTRL_REG, 0),
            Op::Read(SPI1_CTRL2),
            Op::Write(SPI1_CTRL2, SPI1_CTRL2_DMAREN),
            Op::Read(SPI1_CTRL2),
            Op::Write(SPI1_CTRL2, 0),
            Op::Read(SPI1_STS), // Warten auf BF = 0
            Op::Read(SPI1_STS), // RDBF aus: Puffer ist leer
            Op::Read8(SPI1_DT),
            Op::Read(SPI1_STS),
            Op::Write(DMA2_CLR, CH_FLAGS << TX_SHIFT),
            Op::Write(DMA2_CLR, CH_FLAGS << RX_SHIFT),
        ]
    );
    assert!(!dma(&m).is_running());
}

#[test]
fn abort_wartet_begrenzt_bei_haengendem_bf() {
    let m = Model::with_hook(|regs, op| {
        if let Op::Read(SPI1_STS) = op {
            regs.insert(SPI1_STS, SPI_STS_BF | SPI_STS_RDBF);
        }
    });
    dma(&m).abort();
    let log = m.log();
    let sts_reads = log
        .iter()
        .filter(|op| matches!(op, Op::Read(SPI1_STS)))
        .count();
    let dt_reads = log
        .iter()
        .filter(|op| matches!(op, Op::Read8(SPI1_DT)))
        .count();
    // BF-Warten: 10000 Abfragen; RDBF bleibt gesetzt, also 4 mal DT
    // leeren; danach je ein letztes Lesen von DT und STS.
    assert_eq!(sts_reads, 10000 + 4 + 1);
    assert_eq!(dt_reads, 4 + 1);
    // Zum Schluss löscht abort die Merker beider Kanäle.
    assert_eq!(
        &log[log.len() - 2..],
        &[
            Op::Write(DMA2_CLR, CH_FLAGS << TX_SHIFT),
            Op::Write(DMA2_CLR, CH_FLAGS << RX_SHIFT),
        ]
    );
}

#[test]
fn abort_leert_puffer_nur_bei_rdbf() {
    let reads = Cell::new(0);
    let m = Model::with_hook(move |regs, op| {
        if let Op::Read(SPI1_STS) = op {
            reads.set(reads.get() + 1);
            // BF ist immer frei; RDBF nur bei den ersten zwei Lesen.
            regs.insert(SPI1_STS, if reads.get() <= 2 { SPI_STS_RDBF } else { 0 });
        }
    });
    dma(&m).abort();
    let log = m.log();
    let dt_reads = log
        .iter()
        .filter(|op| matches!(op, Op::Read8(SPI1_DT)))
        .count();
    // Einmal im Leeren (RDBF gesetzt), einmal abschliessend.
    assert_eq!(dt_reads, 2);
}
