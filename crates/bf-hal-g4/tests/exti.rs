// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/exti.c

mod common;

use bf_hal_g4::exti::{configure, enable_syscfg, G4Exti};
use bf_hal_g4::gpio::{Pin, LAST_PORT};
use bf_hal_g4::regs::{
    EXTI_FTSR1, EXTI_IMR1, EXTI_PR1, EXTI_RTSR1, RCC_APB2ENR, RCC_APB2_SYSCFG, SYSCFG_EXTICR1,
};
use bf_hal_stm32::exti::{Edge, Exti, ExtiRegs};
use common::{Model, Op};
use std::cell::Cell;
use std::rc::Rc;

fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

fn exti(m: &Model) -> Exti<G4Exti<&Model>> {
    Exti { regs: G4Exti(m) }
}

/// Hook, der `EXTI_PR1` als Write-1-to-Clear bildet: Geschriebenes
/// Bit wird im Schattenwert gelöscht, eine 0 ändert nichts.
fn w1c_hook(pr: Rc<Cell<u32>>) -> impl FnMut(&mut common::Regs, Op) {
    move |regs, op| match op {
        Op::Write(EXTI_PR1, v) => {
            pr.set(pr.get() & !v);
            regs.insert(EXTI_PR1, pr.get());
        }
        Op::Read(EXTI_PR1) => {
            regs.insert(EXTI_PR1, pr.get());
        }
        _ => {}
    }
}

#[test]
fn enable_syscfg_setzt_bit_und_liest_zurueck() {
    let m = Model::new();
    enable_syscfg(&m);
    assert_eq!(m.get(RCC_APB2ENR) & RCC_APB2_SYSCFG, RCC_APB2_SYSCFG);
    // Nach dem Schreiben kommt das Zurücklesen.
    assert_eq!(m.log().last(), Some(&Op::Read(RCC_APB2ENR)));
}

#[test]
fn enable_syscfg_laesst_andere_bits() {
    let m = Model::new();
    m.set(RCC_APB2ENR, 1); // Bit 0 gesetzt, muss bleiben.
    enable_syscfg(&m);
    assert_eq!(m.get(RCC_APB2ENR) & 1, 1, "Bit 0 muss unveraendert bleiben");
    assert_eq!(
        m.get(RCC_APB2ENR) & RCC_APB2_SYSCFG,
        RCC_APB2_SYSCFG,
        "SYSCFG-Bit gesetzt"
    );
}

#[test]
fn alle_16_leitungen_ports_a_bis_g_alle_flanken() {
    for port in 0..=LAST_PORT {
        for line in 0..16u8 {
            for edge in [Edge::Rising, Edge::Falling, Edge::Both] {
                let m = Model::new();
                let e = exti(&m);
                assert!(configure(&e, pin(port, line), edge));
                let index = (line / 4) as usize;
                let shift = u32::from(line % 4) * 4;
                let v = m.get(SYSCFG_EXTICR1 + 4 * index as u32);
                assert_eq!(
                    (v >> shift) & 0xF,
                    u32::from(port),
                    "Port {port} für Leitung {line}"
                );
                let bit = 1u32 << line;
                let rising = m.get(EXTI_RTSR1) & bit;
                let falling = m.get(EXTI_FTSR1) & bit;
                match edge {
                    Edge::Rising => {
                        assert_eq!(rising, bit);
                        assert_eq!(falling, 0);
                    }
                    Edge::Falling => {
                        assert_eq!(rising, 0);
                        assert_eq!(falling, bit);
                    }
                    Edge::Both => {
                        assert_eq!(rising, bit);
                        assert_eq!(falling, bit);
                    }
                }
                // Leitung bleibt gesperrt.
                assert_eq!(m.get(EXTI_IMR1) & bit, 0);
            }
        }
    }
}

#[test]
fn pc4_pc15_und_pg2() {
    let m = Model::new();
    let e = exti(&m);

    // PC4: Port C = 2, Leitung 4 -> EXTICR2 Feld 0.
    assert!(configure(&e, pin(2, 4), Edge::Rising));
    assert_eq!(
        m.get(SYSCFG_EXTICR1 + 4) & 0xF,
        2,
        "Port C in EXTICR2 Feld 0"
    );
    assert_eq!(m.get(EXTI_RTSR1) & (1 << 4), 1 << 4);

    // PC15: Port C = 2, Leitung 15 -> EXTICR4 Feld 3.
    assert!(configure(&e, pin(2, 15), Edge::Falling));
    let v = m.get(SYSCFG_EXTICR1 + 12);
    assert_eq!((v >> 12) & 0xF, 2, "Port C in EXTICR4 Feld 3");
    assert_eq!(m.get(EXTI_FTSR1) & (1 << 15), 1 << 15);

    // PG2: Port G = 6, Leitung 2 -> EXTICR1 Feld 2.
    assert!(configure(&e, pin(6, 2), Edge::Both));
    let v = m.get(SYSCFG_EXTICR1);
    assert_eq!((v >> 8) & 0xF, 6, "Port G in EXTICR1 Feld 2");
    assert_eq!(m.get(EXTI_RTSR1) & (1 << 2), 1 << 2);
    assert_eq!(m.get(EXTI_FTSR1) & (1 << 2), 1 << 2);
}

#[test]
fn port_7_und_nummer_16_werden_abgelehnt() {
    let m = Model::new();
    let e = exti(&m);
    assert!(!configure(&e, pin(7, 0), Edge::Rising));
    assert!(!configure(&e, pin(0, 16), Edge::Rising));
    assert!(!configure(&e, pin(255, 255), Edge::Rising));
    assert!(
        m.log().is_empty(),
        "kein Registerzugriff bei ungueltigem Pin"
    );
}

#[test]
fn exticr_index_ab_4_liest_0_ohne_zugriff() {
    let m = Model::new();
    let regs = G4Exti(&m);
    assert_eq!(regs.read_exticr(4), 0);
    assert_eq!(regs.read_exticr(5), 0);
    assert_eq!(regs.read_exticr(100), 0);
    assert!(
        m.log().is_empty(),
        "kein Registerzugriff bei ungueltigem Index"
    );
}

#[test]
fn exticr_index_ab_4_schreibt_nichts() {
    let m = Model::new();
    let regs = G4Exti(&m);
    regs.write_exticr(4, 0xFFFF_FFFF);
    regs.write_exticr(5, 0xFFFF_FFFF);
    regs.write_exticr(100, 0xFFFF_FFFF);
    assert!(
        m.log().is_empty(),
        "kein Schreibzugriff bei ungueltigem Index"
    );
    for i in 0..4u32 {
        assert_eq!(
            m.get(SYSCFG_EXTICR1 + 4 * i),
            0,
            "gueltiges Register {i} bleibt 0"
        );
    }
}

#[test]
fn nachbarbits_bleiben() {
    let pr = Rc::new(Cell::new(0xFFFFu32));
    let m = Model::with_hook(w1c_hook(pr));
    m.set(SYSCFG_EXTICR1, 0xFFFF_FFFF);
    m.set(SYSCFG_EXTICR1 + 4, 0xFFFF_FFFF);
    m.set(SYSCFG_EXTICR1 + 8, 0xFFFF_FFFF);
    m.set(SYSCFG_EXTICR1 + 12, 0xFFFF_FFFF);
    m.set(EXTI_RTSR1, 0xFFFF);
    m.set(EXTI_FTSR1, 0xFFFF);
    m.set(EXTI_IMR1, 0xFFFF);

    let e = exti(&m);
    assert!(configure(&e, pin(3, 9), Edge::Rising));
    // EXTICR[2] Feld 1 (Leitung 9): Port 3, alle anderen Felder bleiben.
    let v = m.get(SYSCFG_EXTICR1 + 8);
    assert_eq!((v >> 4) & 0xF, 3);
    assert_eq!(v & !(0xF << 4), !(0xF << 4));
    // RTSR: Bit 9 gesetzt (war schon), FTSR: Bit 9 gelöscht.
    assert_eq!(m.get(EXTI_RTSR1), 0xFFFF);
    assert_eq!(m.get(EXTI_FTSR1), 0xFFFF & !(1 << 9));
    // IMR: Bit 9 gesperrt (disable).
    assert_eq!(m.get(EXTI_IMR1), 0xFFFF & !(1 << 9));
    // PR1: Bit 9 durch Schreiben einer 1 gelöscht, andere Merker bleiben.
    assert_eq!(m.get(EXTI_PR1), 0xFFFF & !(1 << 9));
}

#[test]
fn enable_und_take_pending_ueber_imr_und_pr() {
    let pr = Rc::new(Cell::new(0u32));
    let m = Model::with_hook(w1c_hook(pr.clone()));
    let e = exti(&m);

    e.enable(5);
    assert_eq!(m.get(EXTI_IMR1) & (1 << 5), 1 << 5, "Leitung 5 freigegeben");

    // Hardware setzt den Merker.
    pr.set(1 << 5);
    assert_eq!(e.take_pending(0xFFFF), 1 << 5);
    // Quittiert: das Bit ist im Schattenwert gelöscht.
    assert_eq!(pr.get(), 0);

    // Eine gesperrte Leitung mit Merker wird nicht gemeldet.
    e.disable(5);
    pr.set(1 << 5);
    assert_eq!(e.take_pending(0xFFFF), 0);
}
