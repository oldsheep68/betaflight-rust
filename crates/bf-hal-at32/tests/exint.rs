// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/exti_at32.c

mod common;

use bf_hal_at32::exint::{configure, enable_scfg, AtExint};
use bf_hal_at32::gpio::Pin;
use bf_hal_at32::regs::{
    CRM_APB2EN, CRM_APB2EN_SCFG, EXINT_INTEN, EXINT_INTSTS, EXINT_POLCFG1, EXINT_POLCFG2,
    SCFG_EXINTC1,
};
use bf_hal_stm32::exti::{Edge, Exti};
use common::{Model, Op};

fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

fn exti(m: &Model) -> Exti<AtExint<&Model>> {
    Exti { regs: AtExint(m) }
}

#[test]
fn enable_scfg_setzt_bit() {
    let m = Model::new();
    enable_scfg(&m);
    assert_eq!(m.get(CRM_APB2EN) & CRM_APB2EN_SCFG, CRM_APB2EN_SCFG);
}

#[test]
fn alle_16_leitungen_alle_flanken() {
    for line in 0..16u8 {
        for edge in [Edge::Rising, Edge::Falling, Edge::Both] {
            let m = Model::new();
            let e = exti(&m);
            assert!(configure(&e, pin(0, line), edge));
            let index = (line / 4) as usize;
            let shift = u32::from(line % 4) * 4;
            let v = m.get(SCFG_EXINTC1 + 4 * index as u32);
            assert_eq!((v >> shift) & 0xF, 0, "Port A für Leitung {line}");
            let bit = 1u32 << line;
            let rising = m.get(EXINT_POLCFG1) & bit;
            let falling = m.get(EXINT_POLCFG2) & bit;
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
            assert_eq!(m.get(EXINT_INTEN) & bit, 0);
        }
    }
}

#[test]
fn ph2_und_pc14() {
    let m = Model::new();
    let e = exti(&m);
    // PH2: Port H = 7, Leitung 2.
    assert!(configure(&e, pin(7, 2), Edge::Rising));
    let v = m.get(SCFG_EXINTC1);
    assert_eq!((v >> 8) & 0xF, 7, "Port H in EXTICR1 Feld 2");
    assert_eq!(m.get(EXINT_POLCFG1) & (1 << 2), 1 << 2);

    // PC14: Port C = 2, Leitung 14.
    assert!(configure(&e, pin(2, 14), Edge::Falling));
    let index = (14u8 / 4) as usize; // 3
    let shift = u32::from(14u8 % 4) * 4; // 8
    let v = m.get(SCFG_EXINTC1 + 4 * index as u32);
    assert_eq!((v >> shift) & 0xF, 2, "Port C in EXTICR4 Feld 2");
    assert_eq!(m.get(EXINT_POLCFG2) & (1 << 14), 1 << 14);
}

#[test]
fn port_8_wird_abgelehnt() {
    let m = Model::new();
    let e = exti(&m);
    assert!(!configure(&e, pin(8, 0), Edge::Rising));
    assert!(!configure(&e, pin(255, 255), Edge::Rising));
    // Kein Registerzugriff.
    assert!(m.log().is_empty());
}

#[test]
fn exticr_index_ab_4_liest_0_ohne_zugriff() {
    use bf_hal_stm32::exti::ExtiRegs;
    let m = Model::new();
    let regs = AtExint(&m);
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
    use bf_hal_stm32::exti::ExtiRegs;
    let m = Model::new();
    let regs = AtExint(&m);
    regs.write_exticr(4, 0xFFFF_FFFF);
    regs.write_exticr(5, 0xFFFF_FFFF);
    regs.write_exticr(100, 0xFFFF_FFFF);
    assert!(
        m.log().is_empty(),
        "kein Schreibzugriff bei ungueltigem Index"
    );
    for i in 0..4u32 {
        assert_eq!(
            m.get(SCFG_EXINTC1 + 4 * i),
            0,
            "gueltiges Register {i} bleibt 0"
        );
    }
}

#[test]
fn enable_scfg_laesst_andere_bits() {
    let m = Model::new();
    m.set(CRM_APB2EN, 1); // Bit 0 gesetzt, muss bleiben.
    enable_scfg(&m);
    assert_eq!(m.get(CRM_APB2EN) & 1, 1, "Bit 0 muss unveraendert bleiben");
    assert_eq!(
        m.get(CRM_APB2EN) & CRM_APB2EN_SCFG,
        CRM_APB2EN_SCFG,
        "SCFG-Bit gesetzt"
    );
}

#[test]
fn configure_lehnt_pin_nummer_16_ab() {
    let m = Model::new();
    let e = exti(&m);
    assert!(!configure(&e, pin(0, 16), Edge::Rising));
    assert!(!configure(&e, pin(7, 16), Edge::Rising));
    assert!(!configure(&e, pin(0, 255), Edge::Rising));
    assert!(
        m.log().is_empty(),
        "kein Registerzugriff bei ungueltigem Pin"
    );
}

#[test]
fn nachbarbits_bleiben() {
    // INTSTS ist Write-1-to-Clear: Eine 1 schreiben loescht das Bit,
    // eine 0 aendert nichts. `Model::write` ueberschreibt das Register;
    // der Hook bildet das Hardwareverhalten ab (Schattenwert in `intsts`).
    let mut intsts = 0xFFFFu32;
    let m = Model::with_hook(move |regs, op| match op {
        Op::Write(EXINT_INTSTS, v) => {
            intsts &= !v;
            regs.insert(EXINT_INTSTS, intsts);
        }
        Op::Read(EXINT_INTSTS) => {
            regs.insert(EXINT_INTSTS, intsts);
        }
        _ => {}
    });
    m.set(SCFG_EXINTC1, 0xFFFF_FFFF);
    m.set(SCFG_EXINTC1 + 4, 0xFFFF_FFFF);
    m.set(SCFG_EXINTC1 + 8, 0xFFFF_FFFF);
    m.set(SCFG_EXINTC1 + 12, 0xFFFF_FFFF);
    m.set(EXINT_POLCFG1, 0xFFFF);
    m.set(EXINT_POLCFG2, 0xFFFF);
    m.set(EXINT_INTEN, 0xFFFF);
    m.set(EXINT_INTSTS, 0xFFFF);

    let e = exti(&m);
    assert!(configure(&e, pin(3, 9), Edge::Rising));
    // EXTICR[2] Feld 1 (Leitung 9): Port 3.
    let v = m.get(SCFG_EXINTC1 + 8);
    assert_eq!((v >> 4) & 0xF, 3);
    assert_eq!(v & !(0xF << 4), !(0xF << 4));
    // RTSR: Bit 9 gesetzt (war schon), FTSR: Bit 9 gelöscht.
    assert_eq!(m.get(EXINT_POLCFG1), 0xFFFF);
    assert_eq!(m.get(EXINT_POLCFG2), 0xFFFF & !(1 << 9));
    // IMR: Bit 9 gesperrt (disable).
    assert_eq!(m.get(EXINT_INTEN), 0xFFFF & !(1 << 9));
    // INTSTS: Bit 9 gelöscht durch Schreiben von 1.
    assert_eq!(m.get(EXINT_INTSTS), 0xFFFF & !(1 << 9));
}
