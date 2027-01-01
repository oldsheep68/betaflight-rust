// SPDX-License-Identifier: GPL-3.0-or-later
//! Serielle Schnittstellen des G4 gegen ein Registermodell nach RM0440.
//! Registerlagen und Bits von Hand aus stm32-metapac 21.0.0 (`usart_v4`, `rcc_g4`)
//! und stm32g474xx.h abgeschrieben; Pins aus serial_uart_stm32g4xx.c:86-220.

mod common;

use bf_hal_g4::regs::{RCC_APB1ENR1, RCC_APB2ENR, RCC_CCIPR, RCC_CCIPR_CLK48SEL};
use bf_hal_g4::uart::{info, pin_af, Settings, Uart, UARTS};
use bf_hal_stm32::gpio::Pin;
use bf_hal_stm32::uart::divider;
use common::{Model, Op, Regs};
use std::cell::RefCell;
use std::rc::Rc;

// Registerlagen ab Basis.
const CR1: u32 = 0x00;
const CR2: u32 = 0x04;
const CR3: u32 = 0x08;
const BRR: u32 = 0x0C;
const ISR: u32 = 0x1C;
const ICR: u32 = 0x20;
const RDR: u32 = 0x24;
const TDR: u32 = 0x28;

const UE: u32 = 1 << 0;
const RE: u32 = 1 << 2;
const TE: u32 = 1 << 3;
const RXNEIE: u32 = 1 << 5;
const TXEIE: u32 = 1 << 7;
const PCE: u32 = 1 << 10;
const M0: u32 = 1 << 12;
const FIFOEN: u32 = 1 << 29;

const STOP_2: u32 = 2 << 12;
const SWAP: u32 = 1 << 15;
const RXINV: u32 = 1 << 16;
const TXINV: u32 = 1 << 17;
const HDSEL: u32 = 1 << 3;

const PE: u32 = 1 << 0;
const FE: u32 = 1 << 1;
const NE: u32 = 1 << 2;
const ORE: u32 = 1 << 3;
const IDLE: u32 = 1 << 4;
const RXNE: u32 = 1 << 5;
const TC: u32 = 1 << 6;
const TXE: u32 = 1 << 7;

/// Systemtakt 168 MHz, ohne APB-Teiler (clock.rs); PCLK1 = PCLK2 = 168 MHz.
const PCLK: u32 = 168_000_000;

const PLAIN: Settings = Settings {
    baud: 115_200,
    rx: true,
    tx: true,
    two_stop_bits: false,
    even_parity: false,
    half_duplex: false,
    invert: false,
    swap: false,
};

/// Kleiner USART am Registermodell: RDR lesen löscht RXNE, TDR schreiben löscht
/// TXE und TC und legt das Byte auf die Leitung, ICR löscht die geschriebenen
/// Merker in ISR.
fn usart_hook(base: u32, line: Rc<RefCell<Vec<u8>>>) -> impl FnMut(&mut Regs, Op) {
    move |regs: &mut Regs, op: Op| {
        let isr = base + ISR;
        let status = regs.get(&isr).copied().unwrap_or(0);
        match op {
            Op::Read(addr) if addr == base + RDR => {
                regs.insert(isr, status & !RXNE);
            }
            Op::Write(addr, value) if addr == base + TDR => {
                line.borrow_mut().push(value as u8);
                regs.insert(isr, status & !(TXE | TC));
            }
            Op::Write(addr, value) if addr == base + ICR => {
                regs.insert(isr, status & !value);
            }
            _ => {}
        }
    }
}

/// Ein Byte trifft ein; ist RXNE noch gesetzt, geht das neue verloren (ORE).
fn arrive(m: &Model, base: u32, byte: u8) {
    let status = m.get(base + ISR);
    if status & RXNE != 0 {
        m.set(base + ISR, status | ORE);
    } else {
        m.set(base + RDR, u32::from(byte));
        m.set(base + ISR, status | RXNE);
    }
}

/// Der Interrupt steht an: RXNE oder ORE am RXNEIE, TXE am TXEIE.
fn irq(m: &Model, base: u32) -> bool {
    let cr1 = m.get(base + CR1);
    let status = m.get(base + ISR);
    cr1 & RXNEIE != 0 && status & (RXNE | ORE) != 0 || cr1 & TXEIE != 0 && status & TXE != 0
}

/// Interrupts bedienen, je eine Byte-Zeit vergeht; bis nichts mehr läuft.
fn run(m: &Model, uart: &Uart<&Model>, base: u32) {
    for _ in 0..2000 {
        // Eine Byte-Zeit vergeht: TDR und Schieberegister sind wieder leer.
        m.set(base + ISR, m.get(base + ISR) | TXE | TC);
        if !irq(m, base) {
            return;
        }
        uart.on_irq(0);
    }
    panic!("Interrupt hört nicht auf");
}

#[test]
fn teiler() {
    // Gleiche Funktion wie der F405-Treiber; 168 MHz PCLK.
    assert_eq!(divider(PCLK, 420_000), Some(400));
    assert_eq!(divider(PCLK, 100_000), Some(1680));
    assert_eq!(divider(PCLK, 115_200), Some(1458));
    assert_eq!(divider(PCLK, 1_870_000), Some(90));
    assert_eq!(divider(PCLK, 0), None);
    assert_eq!(divider(PCLK, 20_000_000), None);
}

#[test]
fn schnittstellen() {
    assert_eq!(UARTS, 5);
    // Von Hand abgeschrieben: (id, Basis, Takt-Register, Taktbit, CCIPR-Maske)
    for (id, base, enr, bit, sel) in [
        (1, 0x4001_3800, RCC_APB2ENR, 1 << 14, 3),
        (2, 0x4000_4400, RCC_APB1ENR1, 1 << 17, 3 << 2),
        (3, 0x4000_4800, RCC_APB1ENR1, 1 << 18, 3 << 4),
        (4, 0x4000_4C00, RCC_APB1ENR1, 1 << 19, 3 << 6),
        (5, 0x4000_5000, RCC_APB1ENR1, 1 << 20, 3 << 8),
    ] {
        let m = Model::new();
        // Fremde Taktquellen und die eigene Auswahl stehen auf etwas anderem.
        let foreign = RCC_CCIPR_CLK48SEL | 3 << 10;
        m.set(RCC_CCIPR, foreign | sel);
        let inf = info(id).unwrap();
        assert_eq!(inf.base, base, "Basis {id}");
        assert_eq!(inf.apb2, id == 1, "APB {id}");
        let uart = Uart::new(&m, inf, Box::leak(Box::default()));
        assert!(uart.start(PCLK, &PLAIN));
        assert_eq!(m.get(enr) & bit, bit, "Taktbit {id}");
        assert_eq!(
            m.get(RCC_CCIPR),
            foreign,
            "CCIPR {id}: eigene Auswahl 0, übrige Bits bleiben"
        );
        assert_eq!(m.get(base + BRR), 1458, "Teiler {id}");
        assert_eq!(
            m.get(base + CR1),
            FIFOEN | UE | RE | TE | RXNEIE,
            "CR1 {id}"
        );
        assert_eq!((m.get(base + CR2), m.get(base + CR3)), (0, 0));
    }
    assert!(info(0).is_none() && info(6).is_none());
}

#[test]
fn pins() {
    let p = |port, num| Pin { port, num };
    // Von Hand aus serial_uart_stm32g4xx.c:86-220 abgeschrieben:
    // (id, TX-Pins, RX-Pins, AF)
    type PinList = &'static [(u8, u8)];
    let list: &[(u8, PinList, PinList, u8)] = &[
        (1, &[(0, 9), (1, 6), (2, 4)], &[(0, 10), (1, 7), (2, 5)], 7),
        (2, &[(0, 2), (0, 14), (1, 3)], &[(0, 3), (0, 15), (1, 4)], 7),
        (
            3,
            &[(1, 9), (1, 10), (2, 10)],
            &[(1, 8), (1, 11), (2, 11)],
            7,
        ),
        (4, &[(2, 10)], &[(2, 11)], 5),
        (5, &[(2, 12)], &[(3, 2)], 5),
    ];
    for &(id, txs, rxs, af) in list {
        for &(port, num) in txs {
            assert_eq!(
                pin_af(id, p(port, num), true),
                Some(af),
                "TX {id} P{port}{num}"
            );
            assert_eq!(
                pin_af(id, p(port, num), false),
                None,
                "TX {id} P{port}{num} als RX"
            );
        }
        for &(port, num) in rxs {
            assert_eq!(
                pin_af(id, p(port, num), false),
                Some(af),
                "RX {id} P{port}{num}"
            );
            assert_eq!(
                pin_af(id, p(port, num), true),
                None,
                "RX {id} P{port}{num} als TX"
            );
        }
    }
    // PC10 und PC11 dienen laut C-Tabelle sowohl USART3 (AF7) als auch UART4 (AF5).
    assert_eq!(pin_af(3, p(2, 10), true), Some(7));
    assert_eq!(pin_af(4, p(2, 10), true), Some(5));
    assert_eq!(pin_af(3, p(2, 11), false), Some(7));
    assert_eq!(pin_af(4, p(2, 11), false), Some(5));
    // Pins anderer Schnittstellen und ungültige ids.
    assert_eq!(pin_af(1, p(0, 2), true), None);
    assert_eq!(pin_af(2, p(0, 9), true), None);
    assert_eq!(pin_af(0, p(0, 9), true), None);
    assert_eq!(pin_af(6, p(0, 9), true), None);
}

#[test]
fn start_modi() {
    // 420000 8N1
    let m = Model::new();
    let base = info(1).unwrap().base;
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(
        PCLK,
        &Settings {
            baud: 420_000,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base + BRR), 400);
    assert_eq!(m.get(base + CR1), FIFOEN | UE | RE | TE | RXNEIE);
    assert_eq!((m.get(base + CR2), m.get(base + CR3)), (0, 0));

    // 100000 8E2 umgekehrt (SBUS): nur Empfang, gerade Parität, zwei Stoppbits
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    let sbus = Settings {
        baud: 100_000,
        tx: false,
        two_stop_bits: true,
        even_parity: true,
        invert: true,
        ..PLAIN
    };
    assert!(uart.start(PCLK, &sbus));
    assert_eq!(m.get(base + BRR), 1680);
    // 9-Bit-Wort (M0) mit Parität, nur RX.
    assert_eq!(m.get(base + CR1), FIFOEN | UE | M0 | PCE | RE | RXNEIE);
    // Zwei Stoppbits, RX-Pegel umgekehrt; TXINV bleibt aus, weil kein TX benutzt wird.
    assert_eq!(m.get(base + CR2), STOP_2 | RXINV);
    assert_eq!(m.get(base + CR2) & TXINV, 0);
    assert_eq!(m.get(base + CR3), 0);

    // 115200 Eindraht
    let m = Model::new();
    let base2 = info(2).unwrap().base;
    let uart = Uart::new(&m, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(
        PCLK,
        &Settings {
            half_duplex: true,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base2 + BRR), 1458);
    assert_eq!(m.get(base2 + CR3), HDSEL);
    assert_eq!(m.get(base2 + CR1), FIFOEN | UE | RE | TE | RXNEIE);

    // 1870000 (CRSF)
    let m = Model::new();
    let uart = Uart::new(&m, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(
        PCLK,
        &Settings {
            baud: 1_870_000,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base2 + BRR), 90);
    assert_eq!(m.get(base2 + CR1), FIFOEN | UE | RE | TE | RXNEIE);

    // RX und TX tauschen
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(
        PCLK,
        &Settings {
            swap: true,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base + CR2), SWAP);

    // Sender umschalten
    uart.enable_transmitter(false);
    assert_eq!(m.get(base + CR1) & TE, 0);
    uart.enable_transmitter(true);
    assert_eq!(m.get(base + CR1) & TE, TE);

    // Unmögliche Baudrate: false, Schnittstelle bleibt aus
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    assert!(!uart.start(PCLK, &Settings { baud: 0, ..PLAIN }));
    assert_eq!(m.get(base + CR1), 0, "Schnittstelle bleibt aus");
    assert!(!uart.start(
        PCLK,
        &Settings {
            baud: 20_000_000,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base + CR1), 0);
}

#[test]
fn start_schreibreihenfolge() {
    let m = Model::new();
    let base = info(3).unwrap().base;
    let uart = Uart::new(&m, info(3).unwrap(), Box::leak(Box::default()));
    let s = Settings {
        two_stop_bits: true,
        even_parity: true,
        half_duplex: true,
        invert: true,
        swap: true,
        ..PLAIN
    };
    assert!(uart.start(PCLK, &s));
    let writes = m.writes();
    // Einschalten: der CR1-Schreibzugriff mit UE; danach kommt nichts mehr.
    let on = writes
        .iter()
        .position(|&(a, v)| a == base + CR1 && v & UE != 0)
        .unwrap();
    assert_eq!(on, writes.len() - 1, "nach UE wird nichts mehr geschrieben");
    // Ausschalten davor.
    let off = writes
        .iter()
        .position(|&(a, v)| a == base + CR1 && v == 0)
        .unwrap();
    assert!(off < on);
    // Umkehrung, Tausch, Stoppbits, Eindraht und Teiler nimmt der Chip nur bei
    // UE = 0 an: alle Schreibzugriffe auf CR2, CR3 und BRR liegen dazwischen.
    let protected: Vec<usize> = writes
        .iter()
        .enumerate()
        .filter(|(_, &(a, _))| a == base + CR2 || a == base + CR3 || a == base + BRR)
        .map(|(i, _)| i)
        .collect();
    assert!(!protected.is_empty());
    for &i in &protected {
        assert!(
            off < i && i < on,
            "Schreibzugriff {i} auf {:#x} ausserhalb der Phase mit UE = 0",
            writes[i].0
        );
    }
}

#[test]
fn empfangspuffer_und_ueberlauf_der_uhr() {
    let base = info(2).unwrap().base;
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, line));
    let uart = Uart::new(&m, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(PCLK, &PLAIN));
    // 300 Bytes ohne Lesen; die Uhr läuft dabei über.
    let start = 0xFFFF_0000u32;
    for i in 0..300u32 {
        arrive(&m, base, i as u8);
        uart.on_irq(start.wrapping_add(i * 1000));
    }
    assert_eq!((uart.available(), uart.lost()), (256, 44));
    // Reihenfolge und Zeitstempel, auch über den Überlauf der Uhr hinweg.
    let now = start.wrapping_add(300 * 1000);
    for i in 0..256u32 {
        assert_eq!(
            uart.read(now),
            Some((i as u8, start.wrapping_add(i * 1000))),
            "Byte {i}"
        );
    }
    assert_eq!((uart.read(now), uart.available()), (None, 0));
}

#[test]
fn fehlermerker_und_overrun() {
    let base = info(2).unwrap().base;
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, line));
    let uart = Uart::new(&m, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(PCLK, &PLAIN));

    // Byte mit Rahmen-, Rausch- und Paritätsfehler: C übergibt es trotzdem
    // (serial_uart_ll.c:446-454 liest RDR ohne die Merker zu prüfen).
    m.set(base + RDR, 0x55);
    m.set(base + ISR, RXNE | FE | NE | PE);
    uart.on_irq(7);
    assert_eq!(uart.read(7), Some((0x55, 7)));
    assert_eq!(
        m.get(base + ISR) & (RXNE | FE | NE | PE),
        0,
        "Merker über ICR gelöscht"
    );
    assert_eq!(uart.lost(), 0);

    // ORE allein ohne RXNE: Merker gelöscht, ein Verlust gezählt, kein endloser Interrupt.
    m.set(base + ISR, ORE);
    assert!(irq(&m, base), "ORE allein löst aus (hängt am RXNEIE)");
    uart.on_irq(9);
    assert_eq!(uart.lost(), 1);
    assert_eq!(uart.available(), 0);
    assert_eq!(m.get(base + ISR) & ORE, 0, "ORE gelöscht");
    assert!(!irq(&m, base), "Interrupt hört auf");

    // Überschriebenes Byte: das ältere bleibt, der Verlust zählt.
    arrive(&m, base, 1);
    arrive(&m, base, 2);
    uart.on_irq(11);
    assert_eq!(uart.read(11), Some((1, 11)));
    assert_eq!(uart.read(11), None);
    assert_eq!(uart.lost(), 2);
    assert!(!irq(&m, base));
}

#[test]
fn senden() {
    let base = info(2).unwrap().base;
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, Rc::clone(&line)));
    let uart = Uart::new(&m, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(PCLK, &PLAIN));
    // Vor `kick` sendet auch ein Empfangs-Interrupt nichts.
    arrive(&m, base, 9);
    uart.on_irq(0);
    assert!(line.borrow().is_empty());
    assert_eq!(uart.read(0), Some((9, 0)));

    let data: Vec<u8> = (0..100u32).map(|i| (i * 7 + 3) as u8).collect();
    assert_eq!(uart.queue(&data), 100);
    assert!(!uart.tx_empty());
    uart.kick();
    assert_eq!(m.get(base + CR1) & TXEIE, TXEIE);
    run(&m, &uart, base);
    assert_eq!(*line.borrow(), data, "Folge in TDR");
    assert!(uart.tx_empty() && uart.tx_complete());
    assert_eq!(m.get(base + CR1) & TXEIE, 0, "TXE-Interrupt aus");
    assert!(!irq(&m, base), "Interrupt hört auf");
    assert_eq!(uart.lost(), 0);
}

#[test]
fn neu_starten_verwirft_puffer() {
    let base = info(2).unwrap().base;
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, line));
    let uart = Uart::new(&m, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(PCLK, &PLAIN));
    arrive(&m, base, 5);
    uart.on_irq(3);
    uart.queue(&[1, 2, 3]);
    assert!(uart.start(PCLK, &PLAIN));
    assert_eq!(uart.available(), 0);
    assert!(uart.tx_empty());
    assert_eq!(uart.lost(), 0);
}

#[test]
fn sendepuffer_limit() {
    // Wie F405-Test `transmit_buffer_limit`: TX_LIMIT = 1280 - 1.
    let base = info(2).unwrap().base;
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, Rc::clone(&line)));
    let uart = Uart::new(&m, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(PCLK, &PLAIN));
    assert_eq!(uart.tx_free(), 1279);
    // `kick` ohne Daten setzt TXEIE nicht.
    uart.kick();
    assert_eq!(m.get(base + CR1) & TXEIE, 0, "nichts zu senden");
    assert_eq!(uart.queue(&[7; 1000]), 1000);
    assert_eq!(uart.queue(&[8; 1000]), 279);
    assert_eq!((uart.queue(&[9]), uart.tx_free()), (0, 0));
    assert!(!uart.tx_complete());
    uart.kick();
    run(&m, &uart, base);
    assert_eq!(line.borrow().len(), 1279);
    assert_eq!(uart.tx_free(), 1279);
    assert!(uart.tx_empty() && uart.tx_complete());
    // Neu einrichten verwirft Ungesendetes.
    uart.queue(&[1, 2, 3]);
    assert!(uart.start(PCLK, &PLAIN));
    assert!(uart.tx_empty());
}

#[test]
fn umkehrung_richtungen() {
    // C `usartConfigurePinInversion` (serial_uart_ll.c:67-78) setzt RXINV/TXINV
    // je Richtung nur, wenn die Richtung benutzt wird.
    let base = info(1).unwrap().base;

    // Nur TX umgekehrt: TXINV gesetzt, RXINV nicht.
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(
        PCLK,
        &Settings {
            rx: false,
            invert: true,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base + CR2) & RXINV, 0, "RXINV aus bei nur TX");
    assert_eq!(m.get(base + CR2) & TXINV, TXINV, "TXINV an bei nur TX");
    assert_eq!(m.get(base + CR1) & RE, 0, "RE aus");

    // Nur RX umgekehrt: RXINV gesetzt, TXINV nicht.
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(
        PCLK,
        &Settings {
            tx: false,
            invert: true,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base + CR2) & RXINV, RXINV, "RXINV an bei nur RX");
    assert_eq!(m.get(base + CR2) & TXINV, 0, "TXINV aus bei nur RX");

    // Beide Richtungen umgekehrt.
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(
        PCLK,
        &Settings {
            invert: true,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base + CR2) & (RXINV | TXINV), RXINV | TXINV);

    // Keine Umkehrung: beide Bits aus.
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(PCLK, &PLAIN));
    assert_eq!(m.get(base + CR2) & (RXINV | TXINV), 0);
}

#[test]
fn byte_juenger_als_uhr() {
    // Wie F405-Test `byte_newer_than_the_clock_reading`: Zwischen dem Lesen der
    // Uhr und dem Abholen kann ein Interrupt liegen; das Byte ist dann jünger
    // als der Uhr-Stand des Aufrufers. Der Zeitstempel muss trotzdem stimmen.
    let base = info(2).unwrap().base;
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, line));
    let uart = Uart::new(&m, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(PCLK, &PLAIN));
    for (now, at) in [
        (1_000u32, 1_003u32),
        (0xFF_FFFF, 0x100_0002),
        (u32::MAX, 1),
        (0, u32::MAX),
        (7, 7),
    ] {
        arrive(&m, base, 9);
        uart.on_irq(at);
        assert_eq!(uart.read(now), Some((9, at)), "now={now} at={at}");
    }
}

#[test]
fn pintabellen_f405_f411() {
    // `has_pin` des F405-Treibers vollständig gegen serial_uart_stm32f4xx.c:58-207
    // (`uartHardware`) geprüft: jeder Pin der Ports A..G (0..6), Nummern 0..15,
    // je Schnittstelle und Richtung. PG9/PG14 (USART6 am F405) lässt der Treiber
    // wie kommentiert weg, weil kein unterstütztes Gehäuse Port G hat.
    use bf_hal_stm32::chip::{F405, F411};
    use bf_hal_stm32::uart::has_pin;
    let p = |port: u8, num: u8| Pin { port, num };
    type Table = &'static [(u8, &'static [(u8, u8)], &'static [(u8, u8)])];
    // (id, TX-Pins, RX-Pins); Port A=0, B=1, C=2, D=3.
    let f405: Table = &[
        (1, &[(0, 9), (1, 6)], &[(0, 10), (1, 7)]),
        (2, &[(0, 2), (3, 5)], &[(0, 3), (3, 6)]),
        (3, &[(1, 10), (2, 10), (3, 8)], &[(1, 11), (2, 11), (3, 9)]),
        (4, &[(0, 0), (2, 10)], &[(0, 1), (2, 11)]),
        (5, &[(2, 12)], &[(3, 2)]),
        (6, &[(2, 6)], &[(2, 7)]),
    ];
    // F411: nur USART1 und USART6 haben laut C `#ifdef STM32F411xE`-Zusatzpins,
    // USART2 bleibt wie am F405. USART3..5 führt der Treiber am F411 nicht
    // (Bestand seit T-1440, vom Bestands-Test so festgelegt, s. Bericht).
    let f411: Table = &[
        (1, &[(0, 9), (1, 6), (0, 15)], &[(0, 10), (1, 7), (1, 3)]),
        (2, &[(0, 2), (3, 5)], &[(0, 3), (3, 6)]),
        (6, &[(2, 6), (0, 11)], &[(2, 7), (0, 12)]),
    ];
    for (chip, table, name) in [(&F405, f405, "F405"), (&F411, f411, "F411")] {
        for &(id, txs, rxs) in table {
            for port in 0..=6u8 {
                for num in 0..16u8 {
                    let pin = p(port, num);
                    assert_eq!(
                        has_pin(chip, id, pin, true),
                        txs.contains(&(port, num)),
                        "{name} TX {id} P{port}{num}"
                    );
                    assert_eq!(
                        has_pin(chip, id, pin, false),
                        rxs.contains(&(port, num)),
                        "{name} RX {id} P{port}{num}"
                    );
                }
            }
        }
    }
}

#[test]
fn register_konstanten_gegen_cmsis() {
    // Registeradressen und Bits aus `regs.rs` gegen stm32g474xx.h geprüft
    // (ref/betaflight/lib/main/STM32G4/Drivers/CMSIS/Device/ST/STM32G4xx/Include).
    // Sie stehen in diesem Test, weil die Gegenprüfung T-5740 nur tests/uart.rs
    // schreiben darf; die Bestands-Tests der anderen Module benutzen die
    // Konstanten selbst in ihren Erwartungen und bemerken so keine Fehler.
    use bf_hal_g4::regs::{
        CRS_CR_CEN, FLASH_ACR_ICRST, FLASH_CR_STRT, FLASH_SR_WRPERR, RCC_APB1_RTCAPB,
        USB_EPR_CTR_RX, USB_ISTR_SUSP,
    };
    assert_eq!(CRS_CR_CEN, 1 << 5, "stm32g474xx.h:2676 CRS_CR_CEN_Pos");
    assert_eq!(RCC_APB1_RTCAPB, 1 << 10, "stm32g474xx.h:12191 RTCAPBEN_Pos");
    assert_eq!(FLASH_ACR_ICRST, 1 << 11, "stm32g474xx.h:5103 ICRST_Pos");
    assert_eq!(FLASH_SR_WRPERR, 1 << 4, "stm32g474xx.h:5129 WRPERR_Pos");
    assert_eq!(FLASH_CR_STRT, 1 << 16, "stm32g474xx.h:5176 STRT_Pos");
    assert_eq!(
        USB_EPR_CTR_RX,
        1 << 15,
        "stm32g474xx.h:16179 USB_EP_CTR_RX 0x8000"
    );
    assert_eq!(
        USB_ISTR_SUSP,
        1 << 11,
        "stm32g474xx.h:16255 USB_ISTR_SUSP 0x0800"
    );
    // Adressen: RCC_BASE 0x4002_1000 (stm32g474xx.h:1249) plus Offset aus RCC_TypeDef.
    assert_eq!(RCC_APB1ENR1, 0x4002_1058, "RCC_TypeDef Offset 0x58");
    assert_eq!(RCC_APB2ENR, 0x4002_1060, "RCC_TypeDef Offset 0x60");
    assert_eq!(RCC_CCIPR, 0x4002_1088, "RCC_TypeDef Offset 0x88");
    assert_eq!(
        RCC_CCIPR_CLK48SEL,
        3 << 26,
        "stm32g474xx.h:12566 CLK48SEL_Pos"
    );
}

#[test]
fn fehlermerker_einzeln_mit_byte() {
    // Vorgabe T-1740: jeder Fehlermerker einzeln und zusammen mit einem neuen
    // Byte. PE/FE/NE reicht der Treiber wie C unverändert durch
    // (serial_uart_ll.c:446-454 liest RDR ohne die Merker zu prüfen) und löscht
    // den Merker über ICR; ORE zählt ein verlorenes Byte.
    let base = info(2).unwrap().base;
    for (flag, verloren) in [(PE, 0u32), (FE, 0), (NE, 0), (ORE, 1)] {
        let line = Rc::new(RefCell::new(Vec::new()));
        let m = Model::with_hook(usart_hook(base, line));
        let uart = Uart::new(&m, info(2).unwrap(), Box::leak(Box::default()));
        assert!(uart.start(PCLK, &PLAIN));
        m.set(base + RDR, 0xA5);
        m.set(base + ISR, RXNE | flag);
        uart.on_irq(42);
        assert_eq!(uart.read(42), Some((0xA5, 42)), "Merker {flag:#x}");
        assert_eq!(uart.lost(), verloren, "Merker {flag:#x}");
        assert_eq!(
            m.get(base + ISR) & (RXNE | flag),
            0,
            "Merker {flag:#x} über ICR gelöscht"
        );
        assert!(!irq(&m, base), "Merker {flag:#x}: Interrupt hört auf");
    }
    // Alle vier Merker zusammen mit einem neuen Byte.
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, line));
    let uart = Uart::new(&m, info(2).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(PCLK, &PLAIN));
    m.set(base + RDR, 0x5A);
    m.set(base + ISR, RXNE | PE | FE | NE | ORE);
    uart.on_irq(43);
    assert_eq!(uart.read(43), Some((0x5A, 43)));
    assert_eq!(uart.lost(), 1, "nur ORE zählt als Verlust");
    assert_eq!(m.get(base + ISR) & (RXNE | PE | FE | NE | ORE), 0);
    assert!(!irq(&m, base), "Interrupt hört auf");
}

#[test]
fn start_loescht_alle_merker() {
    // `start` löscht vor dem Einschalten alle sechs Merker über ICR (Vorgabe
    // T-1740: "Merker löschen"); Bitlagen mit eigenen Literalen gegen
    // stm32g474xx.h geprüft (ISR/ICR: PE 0, FE 1, NE 2, ORE 3, IDLE 4, TC 6).
    let m = Model::new();
    let base = info(1).unwrap().base;
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(PCLK, &PLAIN));
    let icr = m
        .writes()
        .into_iter()
        .find(|&(a, _)| a == base + ICR)
        .map(|(_, v)| v);
    assert_eq!(icr, Some(PE | FE | NE | ORE | IDLE | TC));
}

#[test]
fn register_konstanten_takt_reset_flash_gegen_cmsis() {
    // Zweite Gruppe von Konstanten aus `regs.rs`, mit Literalen gegen
    // stm32g474xx.h geprüft (ref/betaflight/lib/main/STM32G4/Drivers/CMSIS/
    // Device/ST/STM32G4xx/Include). Wie `register_konstanten_gegen_cmsis`:
    // die Tests der benutzenden Module (clock, persistent, flash) benutzen
    // die Konstanten selbst in ihren Erwartungen und bemerken so keine
    // falschen Werte.
    use bf_hal_g4::regs::{
        CRS_CR_AUTOTRIMEN, FLASH_OPTR_DBANK, PWR_CR3_UCPD_DBDIS, RCC_APB1_CRS, RCC_APB1_PWR,
        RCC_CSR_RMVF, RCC_CSR_SFTRSTF,
    };
    assert_eq!(
        CRS_CR_AUTOTRIMEN, 0x0000_0040,
        "stm32g474xx.h:2679 CRS_CR_AUTOTRIMEN_Pos 6"
    );
    assert_eq!(
        PWR_CR3_UCPD_DBDIS, 0x0000_4000,
        "stm32g474xx.h:10591 PWR_CR3_UCPD_DBDIS_Pos 14"
    );
    assert_eq!(
        RCC_APB1_CRS, 0x0000_0100,
        "stm32g474xx.h:12188 RCC_APB1ENR1_CRSEN_Pos 8"
    );
    assert_eq!(
        RCC_APB1_PWR, 0x1000_0000,
        "stm32g474xx.h:12227 RCC_APB1ENR1_PWREN_Pos 28"
    );
    assert_eq!(
        RCC_CSR_RMVF, 0x0080_0000,
        "stm32g474xx.h:12635 RCC_CSR_RMVF_Pos 23"
    );
    assert_eq!(
        RCC_CSR_SFTRSTF, 0x1000_0000,
        "stm32g474xx.h:12647 RCC_CSR_SFTRSTF_Pos 28"
    );
    assert_eq!(
        FLASH_OPTR_DBANK, 0x0040_0000,
        "stm32g474xx.h:5272 FLASH_OPTR_DBANK_Pos 22"
    );
}

#[test]
fn sender_ausschalten_laesst_ue_unveraendert() {
    // `enable_transmitter` darf ausser TE nichts am CR1 ändern: `modify`
    // schreibt (alt & !TE) | set, `set` wird dabei nicht maskiert. Ein
    // falsches `set` im Aus-Zweig (z. B. 1 statt 0) setzt Bit 0 (UE) und
    // schaltet so eine abgeschaltete Schnittstelle ein; bei laufender
    // Schnittstelle (UE = 1) fällt das nicht auf.
    let base = info(1).unwrap().base;
    // Nie gestartet: CR1 liest 0 und muss 0 bleiben.
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    uart.enable_transmitter(false);
    assert_eq!(m.get(base + CR1), 0, "nie gestartet: UE bleibt aus");
    // Nach fehlgeschlagenem `start` (Baudrate 0) wurde CR1 auf 0 geschrieben.
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    assert!(!uart.start(PCLK, &Settings { baud: 0, ..PLAIN }));
    uart.enable_transmitter(false);
    assert_eq!(
        m.get(base + CR1),
        0,
        "nach fehlgeschlagenem start: UE bleibt aus"
    );
    // Laufend: nur TE kippt, alle anderen Bits bleiben erhalten.
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap(), Box::leak(Box::default()));
    assert!(uart.start(
        PCLK,
        &Settings {
            even_parity: true,
            ..PLAIN
        }
    ));
    let vorher = m.get(base + CR1);
    uart.enable_transmitter(false);
    assert_eq!(m.get(base + CR1), vorher & !TE, "nur TE cleared");
    uart.enable_transmitter(true);
    assert_eq!(m.get(base + CR1), vorher, "nur TE gesetzt");
}
