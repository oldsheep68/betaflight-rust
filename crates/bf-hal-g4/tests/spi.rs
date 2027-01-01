// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/bus_spi_stdperiph.c

mod common;

use bf_hal_g4::regs::{
    RCC_APB2ENR, RCC_APB2RSTR, RCC_APB2_SPI1, SPI1_CR1, SPI1_CR2, SPI1_DR, SPI1_SR, SPI_CR2_FRXTH,
    SPI_SR_RXNE, SPI_SR_TXE,
};
use bf_hal_g4::spi::{divisor, enable_spi1, enable_spi23, G4Spi};
use bf_hal_stm32::spi::{Spi, SpiError, SpiRegs};
use common::{Model, Op, TestClock};

const CR1_SPE: u32 = 0x0040;

#[test]
fn enable_spi1_sequenz() {
    let m = Model::new();
    enable_spi1(&m);
    // Takt an.
    assert_eq!(m.get(RCC_APB2ENR) & RCC_APB2_SPI1, RCC_APB2_SPI1);
    // Reset wurde gesetzt und gelöscht: letzter Wert 0.
    assert_eq!(m.get(RCC_APB2RSTR) & RCC_APB2_SPI1, 0);
    // Zurücklesen nach Takt und nach Reset setzen.
    let log = m.log();
    assert!(log.contains(&Op::Read(RCC_APB2ENR)));
    assert!(log.contains(&Op::Read(RCC_APB2RSTR)));
}

#[test]
fn enable_spi1_laesst_andere_bits() {
    let m = Model::new();
    m.set(RCC_APB2ENR, 1); // Bit 0 gesetzt, muss bleiben.
    m.set(RCC_APB2RSTR, 1);
    enable_spi1(&m);
    assert_eq!(m.get(RCC_APB2ENR) & 1, 1, "Bit 0 in ENR muss bleiben");
    assert_eq!(
        m.get(RCC_APB2ENR) & RCC_APB2_SPI1,
        RCC_APB2_SPI1,
        "SPI1-Bit gesetzt"
    );
    assert_eq!(m.get(RCC_APB2RSTR) & 1, 1, "Bit 0 in RSTR muss bleiben");
    assert_eq!(
        m.get(RCC_APB2RSTR) & RCC_APB2_SPI1,
        0,
        "SPI1-Bit am Ende geloescht"
    );
}

#[test]
fn divisor_am_vollen_systemtakt() {
    // SPI1 haengt am vollen Systemtakt (168 MHz, kein APB-Teiler).
    assert_eq!(divisor(168_000_000, 24_000_000), 8, "21 MHz");
    assert_eq!(divisor(168_000_000, 1_000_000), 256);
    assert_eq!(divisor(168_000_000, 0), 256);
}

#[test]
fn init_ergibt_cr2_0x1700_und_cr1_0x0357() {
    let m = Model::new();
    let clock = TestClock::default();
    let mut spi = Spi::new(G4Spi::new(&m, clock, 1));
    spi.init();
    // CR2: FRXTH (Bit 12) | DS = 8 Bit (7 << 8).
    assert_eq!(m.get(SPI1_CR2), 0x1700);
    assert_eq!(m.get(SPI1_CR1), 0x0357);
}

#[test]
fn cr2_immer_mit_frxth() {
    let m = Model::new();
    let clock = TestClock::default();
    let mut spi = Spi::new(G4Spi::new(&m, clock, 1));
    {
        let regs = spi.regs();
        regs.write_cr2(0);
        regs.write_cr2(0xFFFF_FFFF);
    }
    assert_eq!(
        m.get(SPI1_CR2) & SPI_CR2_FRXTH,
        SPI_CR2_FRXTH,
        "FRXTH muss auch bei allen Einsen gesetzt sein"
    );
    // read_cr2 liefert den Wert unveraendert.
    assert_eq!(spi.regs().read_cr2(), m.get(SPI1_CR2));
}

/// Hook, der die Hardware spielt: Nach dem Enable (SPE) ist TXE
/// bereit; nach jedem Byte in DR wird RXNE nur gesetzt, wenn `FRXTH`
/// in CR2 steht, und die Antwort liegt in DR.
fn frxth_hook(regs: &mut common::Regs, op: Op) {
    if let Op::Write(SPI1_CR1, v) = op {
        if v & CR1_SPE != 0 {
            regs.insert(SPI1_SR, SPI_SR_TXE);
        }
    }
    if let Op::Write8(SPI1_DR, v) = op {
        let frxth = regs.get(&SPI1_CR2).copied().unwrap_or(0) & SPI_CR2_FRXTH != 0;
        if frxth {
            regs.insert(SPI1_SR, SPI_SR_TXE | SPI_SR_RXNE);
            regs.insert(SPI1_DR, u32::from(v ^ 0xA5));
        }
    }
}

#[test]
fn transfer_drei_bytes_mit_hook() {
    let m = Model::with_hook(frxth_hook);
    let clock = TestClock::default();
    let mut spi = Spi::new(G4Spi::new(&m, clock, 1));
    spi.init();
    assert_ne!(m.get(SPI1_CR2) & SPI_CR2_FRXTH, 0, "FRXTH gesetzt");

    let mut buf = [0x11u8, 0x22, 0x33];
    assert_eq!(spi.transfer(&mut buf), Ok(()));
    assert_eq!(buf, [0x11 ^ 0xA5, 0x22 ^ 0xA5, 0x33 ^ 0xA5]);
}

#[test]
fn rxne_ohne_frxth_laeuft_in_zeitgrenze() {
    let m = Model::with_hook(frxth_hook);
    let clock = TestClock::default();
    let mut spi = Spi::new(G4Spi::new(&m, clock, 1));
    spi.init();
    // CR2 ohne FRXTH (Hardwarezustand): Der Hook setzt RXNE nie.
    m.set(SPI1_CR2, 0x0700);

    let mut buf = [0x12u8];
    assert_eq!(spi.transfer(&mut buf), Err(SpiError::Timeout));
}

#[test]
fn timeout_bei_fehlendem_txe() {
    let m = Model::new(); // Kein Hook: TXE wird nie gesetzt.
    let clock = TestClock::default();
    let mut spi = Spi::new(G4Spi::new(&m, clock, 1));
    spi.init();

    let mut buf = [0x12u8];
    assert_eq!(spi.transfer(&mut buf), Err(SpiError::Timeout));
}

/// SPI2 und SPI3 liegen an eigenen Adressen mit eigenem Takt am APB1. C: stm32g474xx.h (SPI2_BASE, SPI3_BASE,
/// RCC_APB1ENR1_SPI2EN, RCC_APB1ENR1_SPI3EN)
#[test]
fn spi2_und_spi3_haben_eigene_register() {
    use bf_hal_g4::regs::{RCC_APB1ENR1, RCC_APB1RSTR1};

    for (bus, base, bit) in [(2, 0x4000_3800, 1 << 14), (3, 0x4000_3C00, 1 << 15)] {
        let m = Model::new();
        m.set(RCC_APB1ENR1, 1 << 28);
        enable_spi23(&m, bus);
        assert_eq!(m.get(RCC_APB1ENR1), 1 << 28 | bit);
        assert_eq!(m.get(RCC_APB1RSTR1), 0);
        assert!(
            m.log().contains(&Op::Write(RCC_APB1RSTR1, bit)),
            "Reset fehlt"
        );
        let clock = TestClock::default();
        let mut regs = G4Spi::new(&m, clock, bus);
        regs.write_cr1(0x44);
        regs.write_cr2(0);
        m.set(base + 8, 3);
        assert_eq!(regs.read_sr(), 3);
        assert_eq!((m.get(base), m.get(base + 4)), (0x44, 1 << 12 | 7 << 8));
    }
}
