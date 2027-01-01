// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/exti.c

use bf_hal_stm32::exti::{irq_for_line, Edge, Exti, ExtiIrq, ExtiRegs};
use bf_hal_stm32::gpio::Pin;
use std::cell::Cell;

/// Register-Modell: PR wird durch Schreiben einer 1 gelöscht,
/// eine 0 ändert nichts.
struct Model {
    exticr: [Cell<u32>; 4],
    imr: Cell<u32>,
    rtsr: Cell<u32>,
    ftsr: Cell<u32>,
    pr: Cell<u32>,
}

impl Model {
    fn new() -> Self {
        Self {
            exticr: [Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0)],
            imr: Cell::new(0),
            rtsr: Cell::new(0),
            ftsr: Cell::new(0),
            pr: Cell::new(0),
        }
    }
}

impl ExtiRegs for Model {
    fn read_exticr(&self, index: usize) -> u32 {
        self.exticr.get(index).map_or(0, Cell::get)
    }
    fn write_exticr(&self, index: usize, v: u32) {
        if let Some(cell) = self.exticr.get(index) {
            cell.set(v);
        }
    }
    fn read_imr(&self) -> u32 {
        self.imr.get()
    }
    fn write_imr(&self, v: u32) {
        self.imr.set(v);
    }
    fn read_rtsr(&self) -> u32 {
        self.rtsr.get()
    }
    fn write_rtsr(&self, v: u32) {
        self.rtsr.set(v);
    }
    fn read_ftsr(&self) -> u32 {
        self.ftsr.get()
    }
    fn write_ftsr(&self, v: u32) {
        self.ftsr.set(v);
    }
    fn read_pr(&self) -> u32 {
        self.pr.get()
    }
    fn write_pr(&self, v: u32) {
        // Hardwareverhalten: Schreiben einer 1 löscht das Bit.
        self.pr.set(self.pr.get() & !v);
    }
}

fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

fn exti() -> Exti<Model> {
    Exti { regs: Model::new() }
}

fn exticr_field(model: &Model, index: usize) -> u32 {
    model.exticr.get(index).map_or(0, |cell| cell.get())
}

#[test]
fn alle_16_leitungen_mit_sechs_ports() {
    // Standard-Build ist F405 (Ports A..F); mit `stm32f411` A..E.
    for line in 0..16u8 {
        for port in 0..=bf_hal_stm32::chip::CHIP.last_port {
            let e = exti();
            assert!(e.configure(pin(port, line), Edge::Rising));
            let index = (line / 4) as usize;
            let shift = u32::from(line % 4) * 4;
            let v = exticr_field(&e.regs, index);
            assert_eq!(
                (v >> shift) & 0xF,
                u32::from(port),
                "Leitung {line}, Port {port}"
            );
            // Nachbarfelder im selben EXTICR bleiben 0.
            for field in 0..4 {
                if field != (line % 4) as usize {
                    assert_eq!((v >> (field * 4)) & 0xF, 0);
                }
            }
            assert_eq!(
                e.regs.read_imr() & (1u32 << line),
                0,
                "Leitung bleibt gesperrt"
            );
            assert_eq!(e.regs.read_pr() & (1u32 << line), 0);
            assert_eq!(e.regs.read_rtsr() & (1u32 << line), 1u32 << line);
            assert_eq!(e.regs.read_ftsr() & (1u32 << line), 0);
        }
    }
}

#[test]
fn configure_bleibt_nachbarleitungen_unveraendert() {
    let e = exti();
    // Vorbelegte Register: nur das eigene Feld/Bits dürfen sich ändern.
    e.regs.write_exticr(0, 0xFEDC_BA98);
    e.regs.write_exticr(1, 0x7654_3210);
    e.regs.write_exticr(2, 0x1357_2468);
    e.regs.write_exticr(3, 0x0246_8135);
    e.regs.write_rtsr(0xFFFF);
    e.regs.write_ftsr(0xFFFF);
    e.regs.write_imr(0xFFFF);
    e.regs.write_pr(0xFFFF); // PR-Modell: Schreiben löscht; danach direkt setzen
    e.regs.pr.set(0xFFFF);
    assert!(e.configure(pin(5, 9), Edge::Rising));
    // EXTICR[2], Feld 1 (Leitung 9): Port 5; andere Felder unverändert.
    let v = exticr_field(&e.regs, 2);
    assert_eq!((v >> 4) & 0xF, 5);
    assert_eq!(v & !(0xF << 4), 0x1357_2468 & !(0xF << 4));
    assert_eq!(exticr_field(&e.regs, 0), 0xFEDC_BA98);
    assert_eq!(exticr_field(&e.regs, 1), 0x7654_3210);
    assert_eq!(exticr_field(&e.regs, 3), 0x0246_8135);
    // RTSR unverändert (alle gesetzt), FTSR: nur Bit 9 gelöscht.
    assert_eq!(e.regs.read_rtsr(), 0xFFFF);
    assert_eq!(e.regs.read_ftsr(), 0xFFFF & !(1u32 << 9));
    // disable zuerst: IMR Bit 9 gesperrt, Merker Bit 9 gelöscht.
    assert_eq!(e.regs.read_imr(), 0xFFFF & !(1u32 << 9));
    assert_eq!(e.regs.read_pr(), 0xFFFF & !(1u32 << 9));
}

#[test]
fn alle_flanken_und_wechsel_von_both_auf_rising() {
    let e = exti();
    assert!(e.configure(pin(0, 3), Edge::Both));
    assert_eq!(e.regs.read_rtsr() & (1u32 << 3), 1u32 << 3);
    assert_eq!(e.regs.read_ftsr() & (1u32 << 3), 1u32 << 3);
    // Wechsel Both -> Rising: FTSR-Bit muss gelöscht werden.
    assert!(e.configure(pin(0, 3), Edge::Rising));
    assert_eq!(e.regs.read_rtsr() & (1u32 << 3), 1u32 << 3);
    assert_eq!(e.regs.read_ftsr() & (1u32 << 3), 0);
    // Falling: RTSR-Bit gelöscht, FTSR-Bit gesetzt.
    assert!(e.configure(pin(0, 3), Edge::Falling));
    assert_eq!(e.regs.read_rtsr() & (1u32 << 3), 0);
    assert_eq!(e.regs.read_ftsr() & (1u32 << 3), 1u32 << 3);
    // Rising danach wieder: FTSR-Bit gelöscht.
    assert!(e.configure(pin(0, 3), Edge::Rising));
    assert_eq!(e.regs.read_rtsr() & (1u32 << 3), 1u32 << 3);
    assert_eq!(e.regs.read_ftsr() & (1u32 << 3), 0);
    // Nachbarleitung 4 bleibt unverändert.
    assert_eq!(e.regs.read_rtsr() & (1u32 << 4), 0);
    assert_eq!(e.regs.read_ftsr() & (1u32 << 4), 0);
}

#[test]
fn flanke_loescht_nachbarbits_nicht() {
    let e = exti();
    e.regs.write_rtsr(0xFFFF);
    e.regs.write_ftsr(0xFFFF);
    assert!(e.configure(pin(1, 7), Edge::Falling));
    assert_eq!(e.regs.read_rtsr(), 0xFFFF & !(1u32 << 7));
    assert_eq!(e.regs.read_ftsr(), 0xFFFF);
}

#[test]
fn enable_disable_erhalten_nachbarleitungen() {
    let e = exti();
    e.regs.write_imr(0b1010_0010); // Bit 3 ist zunächst nicht freigegeben
    e.regs.pr.set(0xFFFF);
    e.enable(3);
    assert_eq!(e.regs.read_imr(), 0b1010_1010);
    e.disable(3);
    assert_eq!(e.regs.read_imr(), 0b1010_0010);
    // disable löscht nur den eigenen Merker.
    assert_eq!(e.regs.read_pr(), 0xFFFF & !(1u32 << 3));
    e.enable(3);
    assert_eq!(e.regs.read_imr(), 0b1010_1010);
}

#[test]
fn ungültige_pins_und_leitung_über_15_tun_nichts() {
    let e = exti();
    e.regs.write_exticr(0, 0x1111);
    e.regs.write_imr(0xFFFF);
    e.regs.pr.set(0xFFFF);
    for p in [pin(6, 0), pin(0, 16), pin(255, 255), pin(7, 15)] {
        assert!(!e.configure(p, Edge::Rising));
    }
    assert_eq!(exticr_field(&e.regs, 0), 0x1111);
    assert_eq!(e.regs.read_imr(), 0xFFFF);
    assert_eq!(e.regs.read_pr(), 0xFFFF);
    e.enable(16);
    e.enable(255);
    e.disable(16);
    e.disable(255);
    assert_eq!(e.regs.read_imr(), 0xFFFF);
    assert_eq!(e.regs.read_pr(), 0xFFFF);
}

#[test]
fn irq_zuordnung() {
    let expected = [
        ExtiIrq::Exti0,
        ExtiIrq::Exti1,
        ExtiIrq::Exti2,
        ExtiIrq::Exti3,
        ExtiIrq::Exti4,
        ExtiIrq::Exti9_5,
        ExtiIrq::Exti9_5,
        ExtiIrq::Exti9_5,
        ExtiIrq::Exti9_5,
        ExtiIrq::Exti9_5,
        ExtiIrq::Exti15_10,
        ExtiIrq::Exti15_10,
        ExtiIrq::Exti15_10,
        ExtiIrq::Exti15_10,
        ExtiIrq::Exti15_10,
        ExtiIrq::Exti15_10,
    ];
    for (line, want) in expected.iter().enumerate() {
        assert_eq!(irq_for_line(line as u8), Some(*want));
    }
    assert_eq!(irq_for_line(16), None);
    assert_eq!(irq_for_line(255), None);
}

#[test]
fn take_pending_lässt_fremde_und_gesperrte_stehen() {
    let e = exti();
    e.regs.write_imr(0b0101); // Leitungen 0, 2 freigegeben
    e.regs.pr.set(0b1111); // Leitungen 0..3 anstehend
                           // mask 0b0101: nur 0 und 2 quittieren.
    assert_eq!(e.take_pending(0b0101), 0b0101);
    assert_eq!(e.regs.read_pr(), 0b1010); // 1 und 3 stehen
                                          // mask 0: nichts quittieren.
    assert_eq!(e.take_pending(0), 0);
    assert_eq!(e.regs.read_pr(), 0b1010);
    // Gesperrte Leitungen 1 und 3 (IMR=0) werden trotz mask und PR
    // nicht quittiert.
    assert_eq!(e.take_pending(0b1111), 0);
    assert_eq!(e.regs.read_pr(), 0b1010);
    // Nach Freigabe von Leitung 1 quittiert mask nur diese.
    e.enable(1);
    assert_eq!(e.take_pending(0b0010), 0b0010);
    assert_eq!(e.regs.read_pr(), 0b1000);
    // Leitung 3 bleibt gesperrt und anstehend; erst nach enable geht sie.
    assert_eq!(e.take_pending(0xFFFF), 0);
    assert_eq!(e.regs.read_pr(), 0b1000);
    e.enable(3);
    assert_eq!(e.take_pending(0xFFFF), 0b1000);
    assert_eq!(e.regs.read_pr(), 0);
}
