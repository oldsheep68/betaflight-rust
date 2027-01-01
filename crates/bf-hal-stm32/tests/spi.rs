// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/bus_spi_stdperiph.c
//! Host-Test fuer T-610: Einrichten, blockierende Ubertragung und
//! Zeitueberschreitung gegen ein Registermodell, Teiler fuer alle
//! Takte. Das Modell bildet ab: TXE erst nach n Abfragen, RXNE erst
//! nach dem Senden, Schreiben ohne SPE oder ohne TXE ist ein
//! Testfehler, Lesen von DR loescht RXNE, zweites Senden vor dem
//! Lesen setzt OVR. Es antwortet mit `gesendet ^ 0xA5`.

use bf_hal_stm32::chip::{F405, F411};
use bf_hal_stm32::spi::{br_bits, bus_clock, divisor, Spi, SpiError, SpiRegs};

const SR_RXNE: u32 = 0x01;
const SR_TXE: u32 = 0x02;
const SR_OVR: u32 = 0x40;
const CR1_SPE: u32 = 0x0040;

#[derive(Debug, PartialEq)]
enum Op {
    WriteCr2(u32),
    WriteCr1(u32),
}

/// Registermodell fuer SPI1.
struct Model {
    cr1: u32,
    cr2: u32,
    sr: u32,
    dr_rx: u8,
    log: Vec<Op>,
    sent: Vec<u8>,
    /// `read_sr`-Aufrufe, bis TXE nach einem Schreiben wieder steht.
    txe_delay: u32,
    /// `read_sr`-Aufrufe, bis RXNE nach einem Schreiben steht.
    rxne_delay: u32,
    txe_pending: u32,
    rxne_pending: u32,
    /// TXE wird nie gesetzt (Zeitueberschreitung bei TXE).
    block_txe: bool,
    /// RXNE wird nie gesetzt (Zeitueberschreitung bei RXNE).
    block_rxne: bool,
    cycles: u32,
}

impl Model {
    fn new() -> Self {
        Self {
            cr1: 0,
            cr2: 0,
            sr: 0,
            dr_rx: 0,
            log: Vec::new(),
            sent: Vec::new(),
            txe_delay: 2,
            rxne_delay: 2,
            txe_pending: 0,
            rxne_pending: 0,
            block_txe: false,
            block_rxne: false,
            cycles: 0,
        }
    }
}

impl SpiRegs for Model {
    fn read_cr1(&mut self) -> u32 {
        self.cr1
    }

    fn write_cr1(&mut self, v: u32) {
        let was_spe = (self.cr1 & CR1_SPE) != 0;
        self.cr1 = v;
        self.log.push(Op::WriteCr1(v));
        if !was_spe && (v & CR1_SPE) != 0 {
            self.sr |= SR_TXE;
        }
    }

    fn read_cr2(&mut self) -> u32 {
        self.cr2
    }

    fn write_cr2(&mut self, v: u32) {
        self.cr2 = v;
        self.log.push(Op::WriteCr2(v));
    }

    fn read_sr(&mut self) -> u32 {
        if self.txe_pending > 0 {
            self.txe_pending -= 1;
            if self.txe_pending == 0 && !self.block_txe {
                self.sr |= SR_TXE;
            }
        }
        if self.rxne_pending > 0 {
            self.rxne_pending -= 1;
            if self.rxne_pending == 0 && !self.block_rxne {
                self.sr |= SR_RXNE;
            }
        }
        self.sr
    }

    fn read_dr(&mut self) -> u8 {
        let v = self.dr_rx;
        self.sr &= !SR_RXNE;
        v
    }

    fn write_dr(&mut self, v: u8) {
        if (self.cr1 & CR1_SPE) == 0 {
            panic!("Schreiben ohne SPE ist ein Testfehler");
        }
        if (self.sr & SR_TXE) == 0 {
            panic!("Schreiben ohne TXE ist ein Testfehler");
        }
        self.sr &= !SR_TXE;
        if (self.sr & SR_RXNE) != 0 {
            self.sr |= SR_OVR;
        }
        self.sent.push(v);
        self.dr_rx = v ^ 0xA5;
        self.txe_pending = self.txe_delay;
        self.rxne_pending = self.rxne_delay;
    }

    fn cycles(&mut self) -> u32 {
        self.cycles = self.cycles.wrapping_add(16);
        self.cycles
    }

    fn cycles_per_us(&self) -> u32 {
        168
    }
}

fn init_spi() -> Spi<Model> {
    let mut spi = Spi::new(Model::new());
    spi.init();
    spi
}

#[test]
fn init_register_sequence() {
    let mut spi = Spi::new(Model::new());
    spi.init();
    let model = spi.regs();
    assert_eq!(
        model.log,
        vec![Op::WriteCr2(0), Op::WriteCr1(0x0317), Op::WriteCr1(0x0357),]
    );
    assert_eq!(model.cr2, 0);
    assert_eq!(model.cr1, 0x0357);
}

#[test]
fn set_divisor_preserves_other_bits() {
    let mut spi = init_spi();
    spi.set_divisor(4);
    let model = spi.regs();
    assert_eq!(
        model.log,
        vec![
            Op::WriteCr2(0),
            Op::WriteCr1(0x0317),
            Op::WriteCr1(0x0357),
            Op::WriteCr1(0x0317),
            Op::WriteCr1(0x030F),
            Op::WriteCr1(0x034F),
        ]
    );
    // Teiler 128: BR = 48 (0x30), andere Bits wie vorher.
    spi.set_divisor(128);
    let model = spi.regs();
    assert_eq!(model.cr1, 0x0377);
}

#[test]
fn br_bits_for_all_divisors() {
    for d in 0..=300u16 {
        let expected = if d <= 2 {
            0
        } else if d <= 4 {
            8
        } else if d <= 8 {
            16
        } else if d <= 16 {
            24
        } else if d <= 32 {
            32
        } else if d <= 64 {
            40
        } else if d <= 128 {
            48
        } else {
            56
        };
        assert_eq!(br_bits(d), expected, "divisor {d}");
    }
}

#[test]
fn bus_clock_and_divisor_targets() {
    assert_eq!(bus_clock(&F405, 1, 168_000_000), 84_000_000);
    assert_eq!(bus_clock(&F405, 2, 168_000_000), 42_000_000);
    assert_eq!(bus_clock(&F405, 3, 168_000_000), 42_000_000);
    assert_eq!(bus_clock(&F405, 4, 168_000_000), 84_000_000);
    assert_eq!(bus_clock(&F411, 1, 96_000_000), 96_000_000);
    assert_eq!(bus_clock(&F411, 3, 96_000_000), 48_000_000);

    assert_eq!(divisor(84_000_000, 24_000_000), 4);
    assert_eq!(divisor(84_000_000, 20_000_000), 8);
    assert_eq!(divisor(84_000_000, 10_000_000), 16);
    assert_eq!(divisor(84_000_000, 1_000_000), 128);
    assert_eq!(divisor(42_000_000, 24_000_000), 2);
    assert_eq!(divisor(42_000_000, 10_000_000), 8);
    assert_eq!(divisor(96_000_000, 24_000_000), 4);
    assert_eq!(divisor(96_000_000, 20_000_000), 8);
    assert_eq!(divisor(96_000_000, 1_000_000), 128);
    assert_eq!(divisor(84_000_000, 0), 256);
    assert_eq!(divisor(96_000_000, 0), 256);
}

/// C-Formel nachgebaut: `spiCalculateDivider` rechnet mit
/// `SystemCoreClock / 2`, `spiDivisorToBRbits` halbiert den Teiler
/// fuer SPI2 und SPI3 nachtraeglich.
fn c_divisor(spi: u8, freq: u32) -> u16 {
    let mut spi_clk = 168_000_000 / 2;
    let mut d: u16 = 2;
    spi_clk >>= 1;
    while spi_clk > freq && d < 256 {
        d <<= 1;
        spi_clk >>= 1;
    }
    if spi == 2 || spi == 3 {
        d /= 2;
    }
    d
}

#[test]
fn f405_divisor_matches_c_formula_for_all_boundaries() {
    for freq in (500_000..=30_000_000).step_by(500_000) {
        for spi in [1u8, 2, 3, 4] {
            let bus = bus_clock(&F405, spi, 168_000_000);
            assert_eq!(
                divisor(bus, freq),
                c_divisor(spi, freq),
                "SPI{spi} bei {freq} Hz"
            );
        }
    }
}

fn expected_after_transfer(data: &[u8]) -> Vec<u8> {
    data.iter().map(|b| b ^ 0xA5).collect()
}

#[test]
fn transfer_sizes() {
    for len in [0usize, 1, 15, 329] {
        let mut spi = init_spi();
        let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
        let mut buf = data.clone();
        assert_eq!(spi.transfer(&mut buf), Ok(()), "len {len}");
        assert_eq!(buf, expected_after_transfer(&data), "len {len}");
        assert_eq!(spi.regs().sent, data, "len {len}");
    }
}

#[test]
fn write_sends_and_drains_rx() {
    let mut spi = init_spi();
    let data = [0x55u8, 0x00, 0xFF, 0x42];
    assert_eq!(spi.write(&data), Ok(()));
    assert_eq!(spi.regs().sent, data);
    assert_eq!(spi.regs().sr & SR_RXNE, 0);
}

#[test]
fn second_send_before_read_sets_ovr() {
    let mut spi = init_spi();
    spi.regs().write_dr(0x01);
    // TXE steht wieder nach zwei Abfragen; RXNE noch ungelesen.
    let _ = spi.regs().read_sr();
    let _ = spi.regs().read_sr();
    spi.regs().write_dr(0x02);
    assert_eq!(spi.regs().sr & SR_OVR, SR_OVR);
}

#[test]
fn timeout_on_txe_then_reusable() {
    let mut spi = init_spi();
    spi.regs().block_txe = true;
    spi.regs().sr &= !SR_TXE;
    let mut buf = [0x12u8];
    assert_eq!(spi.transfer(&mut buf), Err(SpiError::Timeout));
    // Wieder benutzbar: TXE wieder freigeben.
    spi.regs().block_txe = false;
    spi.regs().sr |= SR_TXE;
    assert_eq!(spi.transfer(&mut buf), Ok(()));
    assert_eq!(buf, [0x12u8 ^ 0xA5]);
}

#[test]
fn timeout_on_rxne_then_reusable() {
    let mut spi = init_spi();
    spi.regs().block_rxne = true;
    let mut buf = [0x34u8];
    assert_eq!(spi.transfer(&mut buf), Err(SpiError::Timeout));
    // Wieder benutzbar: RXNE darf wieder kommen.
    spi.regs().block_rxne = false;
    spi.regs().rxne_pending = 1;
    assert_eq!(spi.transfer(&mut buf), Ok(()));
    assert_eq!(buf, [0x34u8 ^ 0xA5]);
}
