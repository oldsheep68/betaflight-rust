// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/bus_spi_at32bsp.c

mod common;

use bf_hal_at32::regs::{
    CRM_APB2EN, CRM_APB2EN_SPI1, CRM_APB2RST, SPI1_CPOLY, SPI1_CTRL1, SPI1_CTRL2, SPI1_DT,
    SPI1_I2SCTRL, SPI1_STS, SPI_STS_RDBF, SPI_STS_TDBE,
};
use bf_hal_at32::spi::{divisor, enable_spi1, AtSpi1, MAX_SPI_HZ};
use bf_hal_stm32::spi::{Spi, SpiError};
use common::{Model, Op, TestClock};

const CR1_SPE: u32 = 0x0040;

#[test]
fn enable_spi1_sequenz() {
    let m = Model::new();
    enable_spi1(&m);
    // Takt an.
    assert_eq!(m.get(CRM_APB2EN) & CRM_APB2EN_SPI1, CRM_APB2EN_SPI1);
    // Reset wurde gesetzt und gelöscht: letzter Wert 0.
    assert_eq!(m.get(CRM_APB2RST) & CRM_APB2EN_SPI1, 0);
    // I2S aus (Bit 11 gelöscht).
    assert_eq!(m.get(SPI1_I2SCTRL) & (1 << 11), 0);
    // CPOLY = 7.
    assert_eq!(m.get(SPI1_CPOLY), 7);
}

#[test]
fn enable_spi1_laesst_andere_apb2en_bits() {
    let m = Model::new();
    m.set(CRM_APB2EN, 1); // Bit 0 gesetzt, muss bleiben.
    enable_spi1(&m);
    assert_eq!(m.get(CRM_APB2EN) & 1, 1, "Bit 0 muss unveraendert bleiben");
    assert_eq!(
        m.get(CRM_APB2EN) & CRM_APB2EN_SPI1,
        CRM_APB2EN_SPI1,
        "SPI1-Bit gesetzt"
    );
}

#[test]
fn enable_spi1_reset_behandelt_nur_spi1_bit() {
    // Bit 0 gesetzt: muss nach Setzen und Loeschen des SPI1-Bits bleiben.
    let m = Model::new();
    m.set(CRM_APB2RST, 1);
    enable_spi1(&m);
    assert_eq!(m.get(CRM_APB2RST) & 1, 1, "Bit 0 muss bleiben");
    assert_eq!(
        m.get(CRM_APB2RST) & CRM_APB2EN_SPI1,
        0,
        "SPI1-Bit am Ende geloescht"
    );

    // Bit 0 geloescht: muss 0 bleiben.
    let m = Model::new();
    m.set(CRM_APB2RST, 0);
    enable_spi1(&m);
    assert_eq!(m.get(CRM_APB2RST) & 1, 0, "Bit 0 muss 0 bleiben");
}

#[test]
fn enable_spi1_loescht_nur_i2s_bit_11() {
    let m = Model::new();
    // Alle Bits gesetzt ausser Bit 0; Bit 11 ist gesetzt.
    m.set(SPI1_I2SCTRL, 0xFFFF_FFFE);
    enable_spi1(&m);
    let v = m.get(SPI1_I2SCTRL);
    assert_eq!(v & (1 << 11), 0, "Bit 11 muss geloescht sein");
    assert_eq!(v & 1, 0, "Bit 0 muss 0 bleiben");
    assert_eq!(
        v & !(1 << 11),
        0xFFFF_FFFE & !(1 << 11),
        "alle anderen Bits bleiben"
    );
}

#[test]
fn divisor_grenzen() {
    // Bei 144 MHz PCLK2:
    assert_eq!(divisor(144_000_000, 24_000_000), 8);
    assert_eq!(divisor(144_000_000, 36_000_000), 4);
    assert_eq!(divisor(144_000_000, 100_000_000), 4); // begrenzt auf MAX_SPI_HZ
    assert_eq!(divisor(144_000_000, 1_000_000), 256);
    assert_eq!(divisor(144_000_000, 0), 256);
    assert_eq!(MAX_SPI_HZ, 36_000_000);
}

#[test]
fn init_ergibt_ctrl1_0x0357() {
    let m = Model::new();
    let clock = TestClock::default();
    let mut spi = Spi::new(AtSpi1 { m: &m, clock });
    spi.init();
    assert_eq!(m.get(SPI1_CTRL1), 0x0357);
    assert_eq!(m.get(SPI1_CTRL2), 0);
}

#[test]
fn transfer_drei_bytes_mit_hook() {
    let m = Model::with_hook(|regs, op| {
        // Nach jedem Schreiben von DT: TDBE und RDBF setzen, Antwort legen.
        if let Op::Write8(SPI1_DT, v) = op {
            regs.insert(SPI1_STS, SPI_STS_TDBE | SPI_STS_RDBF);
            regs.insert(SPI1_DT, u32::from(v ^ 0xA5));
        }
        // Nach dem Enable (SPE setzen): TDBE setzen.
        if let Op::Write(SPI1_CTRL1, v) = op {
            if v & CR1_SPE != 0 {
                regs.insert(SPI1_STS, SPI_STS_TDBE);
            }
        }
    });

    let clock = TestClock::default();
    let mut spi = Spi::new(AtSpi1 { m: &m, clock });
    spi.init();

    let mut buf = [0x11u8, 0x22, 0x33];
    assert_eq!(spi.transfer(&mut buf), Ok(()));
    assert_eq!(buf, [0x11 ^ 0xA5, 0x22 ^ 0xA5, 0x33 ^ 0xA5]);
}

#[test]
fn timeout_bei_fehlendem_tdbe() {
    let m = Model::new(); // Kein Hook: TDBE wird nie gesetzt.
    let clock = TestClock::default();
    let mut spi = Spi::new(AtSpi1 { m: &m, clock });
    spi.init();
    // STS ist 0 (nie geschrieben), TDBE bleibt aus.

    let mut buf = [0x12u8];
    assert_eq!(spi.transfer(&mut buf), Err(SpiError::Timeout));
}
