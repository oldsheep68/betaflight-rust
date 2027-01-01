// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/adc_stm32g4xx.c

mod common;

use bf_hal_api::clock::Clock;
use bf_hal_g4::adc::{
    channel, dma_request, factory_calibration, Adc, Calibration, CHANNEL_TEMPSENSOR,
    CHANNEL_VREFINT,
};
use bf_hal_g4::gpio::Pin;
use bf_hal_g4::regs::*;
use common::{Model, Op, Regs, TestClock};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Basisadressen der Wandler, aus `regs` abgeleitet.
const BASES: [u32; 5] = [ADC1_BASE, ADC2_BASE, ADC3_BASE, ADC4_BASE, ADC5_BASE];
const ADC1: u32 = ADC1_BASE;
const ADC2: u32 = ADC2_BASE;
const CCR12: u32 = ADC12_COMMON + ADC_COMMON_CCR;
const CH1_CCR: u32 = DMA1_CH1_CCR;
const CH2_CCR: u32 = DMA1_CH1_CCR + 0x14;
const MUX1: u32 = DMAMUX_DMA1_CH1_CCR;
const MUX2: u32 = DMAMUX_DMA1_CH1_CCR + 4;
const BUF_A: u32 = 0x2000_0000;
const BUF_B: u32 = 0x2000_1000;

/// `CCR` des DMA-Kanals ohne EN und `CFGR` nach der Konfiguration, wie im Treiber.
const DMA_CCR_WERT: u32 =
    DMA_CR_PL_MEDIUM | DMA_CR_MSIZE_16 | DMA_CR_PSIZE_16 | DMA_CR_MINC | DMA_CR_CIRC;
const CFGR_WERT: u32 = ADC_CFGR_DMACFG | ADC_CFGR_OVRMOD | ADC_CFGR_CONT;

fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

fn is_cr(addr: u32) -> bool {
    BASES.iter().any(|base| addr == base + ADC_CR)
}

fn is_isr(addr: u32) -> bool {
    BASES.iter().any(|base| addr == base + ADC_ISR)
}

/// Setzt ein Halbwort in das byteweise Modell: `read8(addr)` sieht das
/// niederwertige Byte der Zelle `addr`, `read8(addr + 1)` die Zelle danach.
fn set_u16(m: &Model, addr: u32, value: u16) {
    m.set(addr, u32::from(value & 0xFF));
    m.set(addr + 1, u32::from(value >> 8));
}

/// Protokoll der Schreibzugriffe: (Adresse, Wert, µs)
type WriteLog = Rc<RefCell<Vec<(u32, u32, u32)>>>;

/// Baut ein Registermodell, das die Bereit-Bits und Merker wie der Chip setzt:
/// der Abgleich endet von selbst (ausser `cal_stuck`), mit ADEN kommt ADRDY
/// (ausser `rdy_stuck`), ADDIS schaltet aus, und ISR-Merker löschen mit einer
/// geschriebenen 1. Weil das Modell beim Schreiben den alten Wert
/// überschreibt, merkt sich der Hook den letzten gelesenen ISR-Stand.
/// Liefert das Modell, die Uhr und das Protokoll der Schreibzugriffe mit Zeit.
fn chip_model(cal_stuck: bool, rdy_stuck: bool) -> (Model, Rc<TestClock>, WriteLog) {
    let clock = Rc::new(TestClock::default());
    let writes: WriteLog = Rc::new(RefCell::new(Vec::new()));
    let seen: Rc<RefCell<BTreeMap<u32, u32>>> = Rc::new(RefCell::new(BTreeMap::new()));
    let hook_clock = clock.clone();
    let hook_writes = writes.clone();
    let hook_seen = seen.clone();
    let model = Model::with_hook(move |regs: &mut Regs, op: Op| match op {
        Op::Read(addr) => {
            if is_isr(addr) {
                hook_seen
                    .borrow_mut()
                    .insert(addr, regs.get(&addr).copied().unwrap_or(0));
            }
        }
        Op::Write(addr, value) => {
            hook_writes
                .borrow_mut()
                .push((addr, value, hook_clock.micros()));
            if is_cr(addr) {
                let mut cr = value;
                if value & ADC_CR_ADCAL != 0 && !cal_stuck {
                    // Der Abgleich ist sofort fertig.
                    cr &= !ADC_CR_ADCAL;
                }
                if value & ADC_CR_ADDIS != 0 {
                    // Der Chip schaltet aus.
                    cr &= !(ADC_CR_ADEN | ADC_CR_ADDIS);
                }
                if value & ADC_CR_ADSTP != 0 {
                    // Der Chip hält die Messung an.
                    cr &= !(ADC_CR_ADSTART | ADC_CR_ADSTP);
                }
                regs.insert(addr, cr);
                if value & ADC_CR_ADEN != 0 && !rdy_stuck {
                    let isr = addr - ADC_CR + ADC_ISR;
                    let mut ready = regs.get(&isr).copied().unwrap_or(0);
                    ready |= ADC_ISR_ADRDY;
                    regs.insert(isr, ready);
                    hook_seen.borrow_mut().insert(isr, ready);
                }
            } else if is_isr(addr) {
                // rc_w1: eine geschriebene 1 löscht, eine 0 lässt den Stand.
                let old = hook_seen.borrow().get(&addr).copied().unwrap_or(0);
                let new = old & !value;
                regs.insert(addr, new);
                hook_seen.borrow_mut().insert(addr, new);
            }
        }
        _ => {}
    });
    (model, clock, writes)
}

/// Position des ersten Schreibzugriffs `(addr, value)` im Protokoll.
fn at(log: &[(u32, u32, u32)], addr: u32, value: u32) -> usize {
    log.iter()
        .position(|(a, v, _)| *a == addr && *v == value)
        .unwrap_or_else(|| panic!("Schreibzugriff {addr:#x} = {value:#x} fehlt"))
}

#[test]
fn zuordnung_aller_pins() {
    // Von Hand aus der C-Tabelle abgeschrieben (adc_stm32g4xx.c:123-173):
    // (Port, Pin, Kanal an Wandler 1..5; 0 = dort kein Eingang), Port 0 = A.
    let want: &[(u8, u8, [u8; 5])] = &[
        (0, 0, [1, 1, 0, 0, 0]),
        (0, 1, [2, 2, 0, 0, 0]),
        (0, 2, [3, 0, 0, 0, 0]),
        (0, 3, [4, 0, 0, 0, 0]),
        (0, 4, [0, 17, 0, 0, 0]),
        (0, 5, [0, 13, 0, 0, 0]),
        (0, 6, [0, 3, 0, 0, 0]),
        (0, 7, [0, 4, 0, 0, 0]),
        (0, 8, [0, 0, 0, 0, 1]),
        (0, 9, [0, 0, 0, 0, 2]),
        (1, 0, [15, 0, 12, 0, 0]),
        (1, 1, [12, 0, 1, 0, 0]),
        (1, 2, [0, 12, 0, 0, 0]),
        (1, 11, [14, 14, 0, 0, 0]),
        (1, 12, [11, 0, 0, 3, 0]),
        (1, 13, [0, 0, 0, 0, 3]),
        (1, 14, [5, 0, 0, 4, 0]),
        (1, 15, [0, 15, 0, 5, 0]),
        (2, 0, [6, 6, 0, 0, 0]),
        (2, 1, [7, 7, 0, 0, 0]),
        (2, 2, [8, 8, 0, 0, 0]),
        (2, 3, [9, 9, 0, 0, 0]),
        (2, 4, [0, 5, 0, 0, 0]),
        (2, 5, [0, 11, 0, 0, 0]),
        (3, 8, [0, 15, 0, 12, 0]),
        (3, 9, [0, 0, 0, 12, 13]),
        (3, 10, [0, 0, 7, 7, 7]),
        (3, 11, [0, 0, 8, 8, 8]),
        (3, 12, [0, 0, 9, 9, 9]),
        (3, 13, [0, 0, 10, 10, 10]),
        (3, 14, [0, 0, 11, 11, 11]),
        (4, 7, [0, 0, 4, 0, 0]),
        (4, 8, [0, 0, 6, 6, 6]),
        (4, 9, [0, 0, 2, 0, 0]),
        (4, 10, [0, 0, 14, 14, 14]),
        (4, 11, [0, 0, 15, 15, 15]),
        (4, 12, [0, 0, 16, 16, 16]),
        (4, 13, [0, 0, 3, 0, 0]),
        (4, 14, [0, 0, 0, 1, 0]),
        (4, 15, [0, 0, 0, 2, 0]),
    ];
    for (port, num, channels) in want {
        for (index, expected) in channels.iter().enumerate() {
            let device = index as u8 + 1;
            assert_eq!(
                channel(pin(*port, *num), device),
                (*expected != 0).then_some(*expected),
                "Port {port} Pin {num} an Wandler {device}"
            );
        }
    }
    // Pins ohne Eingang und Wandler ausserhalb 1..=5
    for p in [
        pin(0, 10),
        pin(1, 3),
        pin(2, 6),
        pin(3, 0),
        pin(4, 0),
        pin(5, 1),
        pin(6, 2),
    ] {
        for device in 1..=5 {
            assert_eq!(channel(p, device), None, "Pin an Wandler {device}");
        }
    }
    assert_eq!(channel(pin(0, 0), 0), None);
    assert_eq!(channel(pin(0, 0), 6), None);
    assert_eq!(channel(pin(7, 0), 1), None);
}

#[test]
fn dmamux_anforderungen() {
    // stm32g4xx_hal_dma.h:187-238
    assert_eq!(dma_request(1), Some(5));
    assert_eq!(dma_request(2), Some(36));
    assert_eq!(dma_request(3), Some(37));
    assert_eq!(dma_request(4), Some(38));
    assert_eq!(dma_request(5), Some(39));
    assert_eq!(dma_request(0), None);
    assert_eq!(dma_request(6), None);
}

#[test]
fn einschaltfolge_und_wartezeit() {
    let (m, clock, writes) = chip_model(false, false);
    m.set(ADC1 + ADC_CR, ADC_CR_DEEPPWD); // Zustand nach dem Reset
    let mut adc = Adc::new(&m, 1, 1, &[1, 2], BUF_A).unwrap();
    assert!(adc.start(clock.as_ref()));

    // Reihenfolge der Zugriffe beim Einschalten
    let log = writes.borrow();
    let order = [
        at(&log, RCC_AHB2ENR, RCC_AHB2ENR_ADC12),
        at(&log, RCC_AHB1ENR, RCC_AHB1ENR_DMA1 | RCC_AHB1ENR_DMAMUX1),
        at(&log, ADC1 + ADC_CR, 0), // Tiefschlaf aus
        at(&log, ADC1 + ADC_CR, ADC_CR_ADVREGEN),
        at(&log, CCR12, ADC_CCR_PRESC_DIV4),
        at(&log, ADC1 + ADC_CFGR, CFGR_WERT),
        at(&log, ADC1 + ADC_CR, ADC_CR_ADVREGEN | ADC_CR_ADCAL),
        at(&log, MUX1, 5), // DMAMUX-Anforderung von ADC1
        at(&log, CH1_CCR, 0),
        at(&log, ADC1 + ADC_CR, ADC_CR_ADVREGEN | ADC_CR_ADEN),
        at(
            &log,
            ADC1 + ADC_ISR,
            ADC_ISR_EOC | ADC_ISR_EOS | ADC_ISR_OVR,
        ),
        at(&log, ADC1 + ADC_CFGR, CFGR_WERT | ADC_CFGR_DMAEN),
        at(&log, CH1_CCR, DMA_CCR_WERT | DMA_CR_EN),
        at(
            &log,
            ADC1 + ADC_CR,
            ADC_CR_ADVREGEN | ADC_CR_ADEN | ADC_CR_ADSTART,
        ),
    ];
    assert!(order.is_sorted(), "{order:?}");

    // Zwischen Spannungsregler ein und Abgleich liegen mindestens 20 µs.
    let time_of = |value: u32| {
        log.iter()
            .find(|(a, v, _)| *a == ADC1 + ADC_CR && *v == value)
            .map(|(_, _, t)| *t)
            .unwrap()
    };
    let waited = time_of(ADC_CR_ADVREGEN | ADC_CR_ADCAL) - time_of(ADC_CR_ADVREGEN);
    assert!(waited >= 20, "nur {waited} µs gewartet");

    // Der Wandler läuft
    assert_eq!(m.get(ADC1 + ADC_CR) & ADC_CR_ADEN, ADC_CR_ADEN);
    assert_eq!(
        m.get(ADC1 + ADC_CFGR) & (ADC_CFGR_DMAEN | ADC_CFGR_CONT),
        ADC_CFGR_DMAEN | ADC_CFGR_CONT
    );
    assert_eq!(m.get(CH1_CCR) & DMA_CR_EN, DMA_CR_EN);
    assert_eq!(m.get(ADC1 + ADC_ISR) & ADC_ISR_ADRDY, ADC_ISR_ADRDY);
}

#[test]
fn register_zweier_wandler() {
    let (m, clock, _writes) = chip_model(false, false);
    // Vier Eingänge an zwei Wandlern: PA0/PA1 an ADC1, PA4/PA5 an ADC2.
    let mut adc1 = Adc::new(&m, 1, 1, &[1, 2], BUF_A).unwrap();
    assert!(adc1.start(clock.as_ref()));
    let mut adc2 = Adc::new(&m, 2, 2, &[17, 13], BUF_B).unwrap();
    assert!(adc2.start(clock.as_ref()));

    // ADC1: Folge [1, 2, Temperatursensor 16, Referenz 18], L = 3
    assert_eq!(
        m.get(ADC1 + ADC_SQR1),
        3 | 1 << 6
            | 2 << 12
            | u32::from(CHANNEL_TEMPSENSOR) << 18
            | u32::from(CHANNEL_VREFINT) << 24
    );
    // Abtastzeit 640,5 Takte (7): Kanal 1, 2 in SMPR1; 16, 18 in SMPR2
    assert_eq!(m.get(ADC1 + ADC_SMPR1), 7 << 3 | 7 << 6);
    assert_eq!(m.get(ADC1 + ADC_SMPR2), 7 << 18 | 7 << 24);
    // Gemeinsamer Takt durch 4 und interne Messpfade
    assert_eq!(
        m.get(CCR12) & (ADC_CCR_PRESC | ADC_CCR_VREFEN | ADC_CCR_VSENSEEN),
        ADC_CCR_PRESC_DIV4 | ADC_CCR_VREFEN | ADC_CCR_VSENSEEN
    );
    // DMA1 Kanal 1: 4 Werte vom Datenregister in den Puffer, im Kreis
    assert_eq!(m.get(CH1_CCR + 4), 4);
    assert_eq!(m.get(CH1_CCR + 8), ADC1 + ADC_DR);
    assert_eq!(m.get(CH1_CCR + 12), BUF_A);
    assert_eq!(m.get(CH1_CCR), DMA_CCR_WERT | DMA_CR_EN);
    assert_eq!(m.get(MUX1) & 0x7F, 5);

    // ADC2: Folge [17, 13] ohne interne Kanäle, DMAMUX-Anforderung 36
    assert_eq!(m.get(ADC2 + ADC_SQR1), 1 | 17 << 6 | 13 << 12);
    assert_eq!(m.get(ADC2 + ADC_SMPR2), 7 << 21 | 7 << 9);
    assert_eq!(m.get(CH2_CCR + 4), 2);
    assert_eq!(m.get(CH2_CCR + 8), ADC2 + ADC_DR);
    assert_eq!(m.get(CH2_CCR + 12), BUF_B);
    assert_eq!(m.get(CH2_CCR), DMA_CCR_WERT | DMA_CR_EN);
    assert_eq!(m.get(MUX2) & 0x7F, 36);
    // Der Takt der Wandler 1 und 2 ist gemeinsam; ADC2 lässt die
    // internen Pfade unverändert.
    assert_eq!(m.get(RCC_AHB2ENR) & RCC_AHB2ENR_ADC12, RCC_AHB2ENR_ADC12);
    assert_eq!(
        m.get(CCR12) & (ADC_CCR_VREFEN | ADC_CCR_VSENSEEN),
        ADC_CCR_VREFEN | ADC_CCR_VSENSEEN
    );
}

#[test]
fn zeitgrenze_je_bereit_bit() {
    // Der Abgleich endet nicht.
    let (m, clock, _writes) = chip_model(true, false);
    m.set(ADC1 + ADC_CR, ADC_CR_DEEPPWD);
    let mut adc = Adc::new(&m, 1, 1, &[1], BUF_A).unwrap();
    let start = clock.micros();
    assert!(!adc.start(clock.as_ref()));
    let elapsed = clock.micros().wrapping_sub(start);
    assert!(elapsed <= 2_000, "{elapsed} µs vergangen");
    // Der Wandler ist nie eingeschaltet worden.
    assert_eq!(m.get(ADC1 + ADC_CR) & ADC_CR_ADEN, 0);
    let aden_written = m.log().iter().any(|op| match op {
        Op::Write(a, v) => *a == ADC1 + ADC_CR && v & ADC_CR_ADEN != 0,
        _ => false,
    });
    assert!(!aden_written, "ADEN wurde trotz Zeitgrenze geschrieben");

    // Die Bereitschaft bleibt aus.
    let (m, clock, _writes) = chip_model(false, true);
    m.set(ADC1 + ADC_CR, ADC_CR_DEEPPWD);
    let mut adc = Adc::new(&m, 1, 1, &[1], BUF_A).unwrap();
    let start = clock.micros();
    assert!(!adc.start(clock.as_ref()));
    let elapsed = clock.micros().wrapping_sub(start);
    assert!(elapsed <= 2_000, "{elapsed} µs vergangen");
    // ADDIS hat den Wandler wieder ausgeschaltet.
    assert_eq!(m.get(ADC1 + ADC_CR) & ADC_CR_ADEN, 0);
}

#[test]
fn overrun_startet_neu() {
    let (m, clock, _writes) = chip_model(false, false);
    m.set(ADC1 + ADC_CR, ADC_CR_DEEPPWD);
    let mut adc = Adc::new(&m, 1, 1, &[1, 2], BUF_A).unwrap();
    assert!(adc.start(clock.as_ref()));
    // Werte im Puffer: zwei externe, dann Temperatur und Referenz.
    set_u16(&m, BUF_A, 100);
    set_u16(&m, BUF_A + 2, 200);
    set_u16(&m, BUF_A + 4, 300);
    set_u16(&m, BUF_A + 6, 400);
    assert_eq!(adc.value(0), 100);
    assert_eq!(adc.value(1), 200);
    assert_eq!(adc.value(2), 0, "nur zwei externe Eingänge");
    assert_eq!(adc.internal(), (400, 300));

    // Ohne OVR tut `supervise` nichts.
    m.clear_log();
    adc.supervise();
    assert!(m.writes().is_empty(), "keine Schreibzugriffe");
    assert_eq!(adc.overruns, 0);

    // OVR: Neustart in der Reihenfolge des F405-Treibers.
    m.set(ADC1 + ADC_ISR, ADC_ISR_OVR);
    adc.supervise();
    assert_eq!(adc.overruns, 1);
    assert_eq!(m.get(ADC1 + ADC_ISR) & ADC_ISR_OVR, 0, "Merker gelöscht");
    let log = m.log();
    let at = |addr: u32, value: u32| {
        log.iter()
            .position(|op| matches!(op, Op::Write(a, v) if *a == addr && *v == value))
            .unwrap_or_else(|| panic!("Schreibzugriff {addr:#x} = {value:#x} fehlt"))
    };
    let running = ADC_CR_ADVREGEN | ADC_CR_ADEN | ADC_CR_ADSTART;
    let order = [
        at(ADC1 + ADC_CR, running | ADC_CR_ADSTP), // erst anhalten
        at(ADC1 + ADC_CFGR, CFGR_WERT),            // DMA-Anforderung aus
        at(CH1_CCR, 0),
        at(CH1_CCR + 4, 4),
        at(CH1_CCR, DMA_CCR_WERT),
        at(ADC1 + ADC_ISR, ADC_ISR_EOC | ADC_ISR_EOS | ADC_ISR_OVR),
        at(ADC1 + ADC_CFGR, CFGR_WERT | ADC_CFGR_DMAEN),
        at(CH1_CCR, DMA_CCR_WERT | DMA_CR_EN),
        at(
            ADC1 + ADC_CR,
            ADC_CR_ADVREGEN | ADC_CR_ADEN | ADC_CR_ADSTART,
        ),
    ];
    assert!(order.is_sorted(), "{order:?}");

    // Danach wieder richtige Werte, und kein zweiter Neustart ohne neues OVR.
    set_u16(&m, BUF_A, 111);
    assert_eq!(adc.value(0), 111);
    adc.supervise();
    assert_eq!(adc.overruns, 1);
}

#[test]
fn interne_kanaele_und_werksabgleich() {
    // Werksabgleich an den Adressen aus stm32g4xx_ll_adc.h:341-345.
    let m = Model::new();
    set_u16(&m, CAL_VREFINT, 1500);
    set_u16(&m, CAL_TEMPERATURE_30, 930);
    set_u16(&m, CAL_TEMPERATURE_110, 1200);
    assert_eq!(
        factory_calibration(&m),
        Calibration {
            vrefint: 1500,
            temperature_30: 930,
            temperature_110: 1200
        }
    );

    // Wandler 1 ohne externe Eingänge: nur die internen Kanäle.
    let (m, clock, _writes) = chip_model(false, false);
    m.set(ADC1 + ADC_CR, ADC_CR_DEEPPWD);
    let mut adc = Adc::new(&m, 1, 1, &[], BUF_A).unwrap();
    assert!(adc.start(clock.as_ref()));
    // Folge: Temperatursensor (16), dann Referenz (18).
    assert_eq!(
        m.get(ADC1 + ADC_SQR1),
        1 | u32::from(CHANNEL_TEMPSENSOR) << 6 | u32::from(CHANNEL_VREFINT) << 12
    );
    assert_eq!(m.get(CH1_CCR + 4), 2, "zwei Werte im Kreis");
    assert_eq!(
        m.get(CCR12) & (ADC_CCR_VREFEN | ADC_CCR_VSENSEEN),
        ADC_CCR_VREFEN | ADC_CCR_VSENSEEN
    );
    set_u16(&m, BUF_A, 700); // Temperatur
    set_u16(&m, BUF_A + 2, 1500); // Referenz
    assert_eq!(adc.internal(), (1500, 700));
    assert_eq!(adc.value(0), 0, "kein externer Eingang");

    // Wie im C-Original gibt es keine einzelne interne Messung.
    assert!(!adc.internal_busy());
    m.clear_log();
    adc.start_internal();
    assert!(m.log().is_empty());

    // Andere Wandler haben keine internen Kanäle.
    assert!(Adc::new(&m, 2, 2, &[], BUF_B).is_none());
    let mut adc2 = Adc::new(&m, 2, 2, &[3], BUF_B).unwrap();
    assert!(adc2.start(clock.as_ref()));
    assert_eq!(adc2.internal(), (0, 0));
}

#[test]
fn unbrauchbare_angaben_abgelehnt() {
    let m = Model::new();
    // Puffer im CCM oder bis in den CCM reichend.
    assert!(Adc::new(&m, 1, 1, &[1], 0x1000_0000).is_none());
    assert!(Adc::new(&m, 1, 1, &[1], 0x2001_8000).is_none());
    assert!(Adc::new(&m, 1, 1, &[1, 2], 0x1000_7FFC).is_none());
    // Wandler, DMA-Kanal und Kanäle ausserhalb des Erlaubten.
    assert!(Adc::new(&m, 0, 1, &[1], BUF_A).is_none());
    assert!(Adc::new(&m, 6, 1, &[1], BUF_A).is_none());
    assert!(Adc::new(&m, 1, 0, &[1], BUF_A).is_none());
    assert!(Adc::new(&m, 1, 9, &[1], BUF_A).is_none());
    assert!(Adc::new(&m, 1, 1, &[1, 2, 3, 4, 5], BUF_A).is_none());
    assert!(Adc::new(&m, 1, 1, &[19], BUF_A).is_none());
    // Wandler ohne jeden Kanal (interne Kanäle gibt es nur auf Wandler 1).
    assert!(Adc::new(&m, 2, 1, &[], BUF_A).is_none());
    // Der Wandler nimmt nur Kanäle von DMA1 (1..=8), nie DMA2.
    assert!(Adc::new(&m, 1, 8, &[1], BUF_A).is_some());
    // Abgelehnte Angaben schreiben keine Register.
    assert!(m.log().is_empty());
}

#[test]
fn start_bei_laufender_messung_abgelehnt() {
    let (m, clock, _writes) = chip_model(false, false);
    let mut adc = Adc::new(&m, 1, 1, &[1], BUF_A).unwrap();
    assert!(adc.start(clock.as_ref()));
    m.clear_log();
    assert!(!adc.start(clock.as_ref()));
    assert!(m.writes().is_empty(), "keine Schreibzugriffe");
}

/// Ohne gewählte Quelle hat der Wandler keinen Takt; fremde Felder bleiben.
#[test]
fn taktquelle_sysclk() {
    for (device, field, sysclk) in [
        (1, 3u32 << 28, 2u32 << 28),
        (2, 3 << 28, 2 << 28),
        (3, 3 << 30, 2 << 30),
        (5, 3 << 30, 2 << 30),
    ] {
        let (m, clock, writes) = chip_model(false, false);
        m.set(0x4002_1088, u32::MAX);
        let mut adc = Adc::new(&m, device, 1, &[1], BUF_A).unwrap();
        assert!(adc.start(clock.as_ref()));
        assert_eq!(m.get(0x4002_1088), !field | sysclk);
        let log = writes.borrow();
        let select = log.iter().position(|w| w.0 == 0x4002_1088).unwrap();
        let first = log.iter().position(|w| is_cr(w.0)).unwrap();
        assert!(
            select < first,
            "Takt vor dem ersten Zugriff auf den Wandler"
        );
    }
}

/// Hält der Wandler nicht an, ändert `supervise` nichts und versucht es später wieder.
#[test]
fn neustart_wartet_auf_das_anhalten() {
    let m = Model::with_hook(|_: &mut Regs, _: Op| {});
    let mut adc = Adc::new(&m, 1, 1, &[1, 2], BUF_A).unwrap();
    m.set(ADC1 + ADC_CR, ADC_CR_ADEN | ADC_CR_ADSTART);
    m.set(ADC1 + ADC_ISR, ADC_ISR_OVR);
    adc.supervise();
    assert_eq!(m.get(ADC1 + ADC_ISR) & ADC_ISR_OVR, ADC_ISR_OVR);
    assert!(m.writes().iter().all(|w| w.0 == ADC1 + ADC_CR));
}
