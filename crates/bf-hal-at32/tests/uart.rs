// SPDX-License-Identifier: GPL-3.0-or-later
//! Serielle Schnittstellen des AT32F435 gegen ein Registermodell nach
//! RM AT32F435/437 Rev 2.06. Registerlagen und Bits von Hand aus
//! `at32f435_437_usart.h` und RM Kapitel 12.12 abgeschrieben; Pins aus
//! `serial_uart_at32f43x.c:100-333`, Taktbits aus `at32f435_437_rcc_periph.h:55-72`.

mod common;

use bf_hal_at32::regs::{CRM_APB1EN, CRM_APB2EN};
use bf_hal_at32::uart::{info, pin_mux, Settings, Uart, UARTS};
use bf_hal_stm32::gpio::Pin;
use bf_hal_stm32::uart::divider;
use common::{Model, Op, Regs};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

// Registerlagen ab Basis (RM 12.12).
const STS: u32 = 0x00;
const DT: u32 = 0x04;
const BAUDR: u32 = 0x08;
const CTRL1: u32 = 0x0C;
const CTRL2: u32 = 0x10;
const CTRL3: u32 = 0x14;

const PERR: u32 = 1 << 0;
const FERR: u32 = 1 << 1;
const NERR: u32 = 1 << 2;
const ROERR: u32 = 1 << 3;
const IDLEF: u32 = 1 << 4;
const RDBF: u32 = 1 << 5;
const TDC: u32 = 1 << 6;
const TDBE: u32 = 1 << 7;

const REN: u32 = 1 << 2;
const TEN: u32 = 1 << 3;
const RDBFIEN: u32 = 1 << 5;
const TDBEIEN: u32 = 1 << 7;
const PEN: u32 = 1 << 10;
const DBN0: u32 = 1 << 12;
const UEN: u32 = 1 << 13;

const STOP_2: u32 = 2 << 12;
const TRPSWAP: u32 = 1 << 15;
const SLBEN: u32 = 1 << 3;

/// APB1 und APB2 laufen je mit 144 MHz (clock.rs: AHB 288 MHz, beide APB durch 2).
const PCLK: u32 = 144_000_000;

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

/// Kleiner USART am Registermodell: DT lesen löscht RDBF und, nach einem
/// STS-Zugriff, die Fehlermerker (RM 12.12.1); DT schreiben löscht TDBE und
/// legt das Byte auf die Leitung.
fn usart_hook(base: u32, line: Rc<RefCell<Vec<u8>>>) -> impl FnMut(&mut Regs, Op) {
    // STS wurde seit dem letzten DT-Zugriff gelesen.
    let sts_gelesen = Cell::new(false);
    move |regs: &mut Regs, op: Op| {
        let sts = base + STS;
        let status = regs.get(&sts).copied().unwrap_or(0);
        match op {
            Op::Read(addr) if addr == sts => {
                sts_gelesen.set(true);
            }
            Op::Read(addr) if addr == base + DT => {
                let mut neu = status & !RDBF;
                if sts_gelesen.get() {
                    neu &= !(PERR | FERR | NERR | ROERR | IDLEF);
                }
                regs.insert(sts, neu);
                sts_gelesen.set(false);
            }
            Op::Write(addr, value) if addr == base + DT => {
                line.borrow_mut().push(value as u8);
                regs.insert(sts, status & !TDBE);
            }
            _ => {}
        }
    }
}

/// Ein Byte trifft ein; ist RDBF noch gesetzt, geht das neue verloren (ROERR),
/// der Inhalt von DT bleibt nach RM 12.12.1 erhalten.
fn arrive(m: &Model, base: u32, byte: u8) {
    let status = m.get(base + STS);
    if status & RDBF != 0 {
        m.set(base + STS, status | ROERR);
    } else {
        m.set(base + DT, u32::from(byte));
        m.set(base + STS, status | RDBF);
    }
}

/// Der Interrupt steht an: RDBF oder ROERR am RDBFIEN, TDBE am TDBEIEN.
fn irq(m: &Model, base: u32) -> bool {
    let ctrl1 = m.get(base + CTRL1);
    let status = m.get(base + STS);
    ctrl1 & RDBFIEN != 0 && status & (RDBF | ROERR) != 0
        || ctrl1 & TDBEIEN != 0 && status & TDBE != 0
}

/// Interrupts bedienen, je eine Byte-Zeit vergeht; bis nichts mehr läuft.
fn run(m: &Model, uart: &Uart<&Model>, base: u32) {
    for _ in 0..1000 {
        // Eine Byte-Zeit vergeht: DT und Schieberegister sind wieder leer.
        m.set(base + STS, m.get(base + STS) | TDBE | TDC);
        if !irq(m, base) {
            return;
        }
        uart.on_irq(0);
    }
    panic!("Interrupt hört nicht auf");
}

/// C: `usart_init` in `at32f435_437_usart.c:128-138`, in u64 gerechnet,
/// damit nichts überläuft.
fn c_teiler(pclk_hz: u32, baud: u32) -> u32 {
    let t = (u64::from(pclk_hz) * 10) / u64::from(baud);
    let gerundet = if t % 10 < 5 { t / 10 } else { t / 10 + 1 };
    gerundet as u32
}

#[test]
fn teiler() {
    // Gleiche Funktion wie der F405-Treiber; 144 MHz PCLK.
    assert_eq!(divider(PCLK, 420_000), Some(343));
    assert_eq!(divider(PCLK, 100_000), Some(1440));
    assert_eq!(divider(PCLK, 115_200), Some(1250));
    assert_eq!(divider(PCLK, 1_870_000), Some(77));
    assert_eq!(divider(PCLK, 0), None);
    assert_eq!(divider(PCLK, 20_000_000), None);
    // C `usart_init` rundet gleich (kaufmännisch auf die nächste ganze
    // Zahl); nur den Bereich 16..=0xFFFF prüft C nicht (RM 12.6.1:
    // DIV >= 16, 16 Bit breit) und schneidet überlange Teiler still ab.
    for baud in [
        100, 1200, 2400, 2250, 9600, 19_200, 38_400, 57_600, 100_000, 115_200, 230_400, 250_000,
        420_000, 500_000, 921_600, 1_000_000, 1_870_000, 2_000_000, 4_000_000, 9_000_000,
        20_000_000,
    ] {
        let c = c_teiler(PCLK, baud);
        let erwartet = if (16..=0xFFFF).contains(&c) {
            Some(c)
        } else {
            None
        };
        assert_eq!(divider(PCLK, baud), erwartet, "Baud {baud}");
    }
}

#[test]
fn schnittstellen() {
    assert_eq!(UARTS, 8);
    // Von Hand abgeschrieben: (id, Basis, Takt-Register, Taktbit)
    // aus at32f435_437.h:470-514 und at32f435_437_rcc_periph.h:55-72.
    for (id, base, enr, bit) in [
        (1, 0x4001_1000, CRM_APB2EN, 1 << 4),
        (2, 0x4000_4400, CRM_APB1EN, 1 << 17),
        (3, 0x4000_4800, CRM_APB1EN, 1 << 18),
        (4, 0x4000_4C00, CRM_APB1EN, 1 << 19),
        (5, 0x4000_5000, CRM_APB1EN, 1 << 20),
        (6, 0x4001_1400, CRM_APB2EN, 1 << 5),
        (7, 0x4000_7800, CRM_APB1EN, 1 << 30),
        (8, 0x4000_7C00, CRM_APB1EN, 1 << 31),
    ] {
        let m = Model::new();
        let inf = info(id).unwrap();
        assert_eq!(inf.base, base, "Basis {id}");
        assert_eq!(inf.apb2, enr == CRM_APB2EN, "APB {id}");
        let uart = Uart::new(&m, inf);
        assert!(uart.start(PCLK, &PLAIN));
        assert_eq!(m.get(enr) & bit, bit, "Taktbit {id}");
        let andere = if enr == CRM_APB2EN {
            CRM_APB1EN
        } else {
            CRM_APB2EN
        };
        assert_eq!(m.get(andere) & bit, 0, "fremdes Takt-Register {id}");
        assert_eq!(m.get(base + BAUDR), 1250, "Teiler {id}");
        assert_eq!(m.get(base + CTRL1), UEN | REN | TEN | RDBFIEN, "CTRL1 {id}");
        assert_eq!((m.get(base + CTRL2), m.get(base + CTRL3)), (0, 0));
    }
    assert!(info(0).is_none() && info(9).is_none());
}

#[test]
fn pins() {
    let p = |port, num| Pin { port, num };
    // Von Hand aus serial_uart_at32f43x.c:100-333 abgeschrieben:
    // (id, TX-Pins, RX-Pins) mit (Port, Nummer, Multiplexer).
    type PinList = &'static [(u8, u8, u8)];
    let list: &[(u8, PinList, PinList)] = &[
        (
            1,
            &[(0, 9, 7), (0, 15, 7), (1, 6, 7)],
            &[(0, 10, 7), (1, 7, 7), (1, 3, 7)],
        ),
        (
            2,
            &[(0, 2, 7), (0, 8, 8), (0, 14, 8)],
            &[(0, 3, 7), (0, 15, 8), (1, 0, 6)],
        ),
        (
            3,
            &[(1, 10, 7), (2, 4, 7), (2, 10, 7)],
            &[(1, 11, 7), (2, 5, 7), (2, 11, 7)],
        ),
        (
            4,
            &[(0, 0, 8), (2, 10, 8), (7, 3, 8)],
            &[(0, 1, 8), (2, 11, 8), (7, 2, 8)],
        ),
        (
            5,
            &[(1, 6, 8), (1, 9, 8), (2, 12, 8), (4, 10, 8)],
            &[(1, 5, 8), (1, 8, 8), (3, 2, 8), (4, 11, 8)],
        ),
        (
            6,
            &[(0, 4, 8), (0, 11, 8), (2, 6, 8), (6, 4, 8)],
            &[(0, 5, 8), (0, 12, 8), (2, 7, 8), (6, 9, 8)],
        ),
        (
            7,
            &[(1, 4, 8), (2, 0, 8), (4, 8, 8), (5, 7, 8)],
            &[(1, 3, 8), (2, 1, 8), (4, 7, 8), (5, 6, 8)],
        ),
        (
            8,
            &[(2, 2, 8), (2, 8, 7), (3, 13, 8), (4, 1, 8)],
            &[(2, 3, 8), (2, 9, 7), (3, 14, 8), (4, 0, 8)],
        ),
    ];
    for &(id, txs, rxs) in list {
        for &(port, num, mux) in txs {
            assert_eq!(
                pin_mux(id, p(port, num), true),
                Some(mux),
                "TX {id} P{port}{num}"
            );
            assert_eq!(
                pin_mux(id, p(port, num), false),
                None,
                "TX {id} P{port}{num} als RX"
            );
        }
        for &(port, num, mux) in rxs {
            assert_eq!(
                pin_mux(id, p(port, num), false),
                Some(mux),
                "RX {id} P{port}{num}"
            );
            assert_eq!(
                pin_mux(id, p(port, num), true),
                None,
                "RX {id} P{port}{num} als TX"
            );
        }
    }
    // Pins, die laut C-Tabelle mehrere Schnittstellen bedienen.
    assert_eq!(pin_mux(1, p(1, 3), false), Some(7), "PB3: USART1 RX");
    assert_eq!(pin_mux(7, p(1, 3), false), Some(8), "PB3: UART7 RX");
    assert_eq!(pin_mux(1, p(1, 6), true), Some(7), "PB6: USART1 TX");
    assert_eq!(pin_mux(5, p(1, 6), true), Some(8), "PB6: UART5 TX");
    assert_eq!(pin_mux(1, p(0, 15), true), Some(7), "PA15: USART1 TX");
    assert_eq!(pin_mux(2, p(0, 15), false), Some(8), "PA15: USART2 RX");
    assert_eq!(pin_mux(3, p(2, 10), true), Some(7), "PC10: USART3 TX");
    assert_eq!(pin_mux(4, p(2, 10), true), Some(8), "PC10: UART4 TX");
    assert_eq!(pin_mux(3, p(2, 11), false), Some(7), "PC11: USART3 RX");
    assert_eq!(pin_mux(4, p(2, 11), false), Some(8), "PC11: UART4 RX");
    // Pins anderer Schnittstellen und ungültige ids.
    assert_eq!(pin_mux(1, p(0, 2), true), None);
    assert_eq!(pin_mux(2, p(0, 9), true), None);
    assert_eq!(pin_mux(0, p(0, 9), true), None);
    assert_eq!(pin_mux(9, p(0, 9), true), None);
}

#[test]
fn start_modi() {
    // 420000 8N1
    let m = Model::new();
    let base = info(1).unwrap().base;
    let uart = Uart::new(&m, info(1).unwrap());
    assert!(uart.start(
        PCLK,
        &Settings {
            baud: 420_000,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base + BAUDR), 343);
    assert_eq!(m.get(base + CTRL1), UEN | REN | TEN | RDBFIEN);
    assert_eq!((m.get(base + CTRL2), m.get(base + CTRL3)), (0, 0));

    // 100000 8E2: nur Empfang, gerade Parität, zwei Stoppbits.
    // Mit Parität hat das Wort 9 Bits (DBN0), die Parität ersetzt das
    // höchste Datenbit (RM 12.4); PSEL bleibt 0 (gerade).
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap());
    let s8e2 = Settings {
        baud: 100_000,
        tx: false,
        two_stop_bits: true,
        even_parity: true,
        ..PLAIN
    };
    assert!(uart.start(PCLK, &s8e2));
    assert_eq!(m.get(base + BAUDR), 1440);
    assert_eq!(m.get(base + CTRL1), UEN | DBN0 | PEN | REN | RDBFIEN);
    assert_eq!(m.get(base + CTRL2), STOP_2);
    assert_eq!(m.get(base + CTRL3), 0);

    // 115200 Eindraht
    let m = Model::new();
    let base2 = info(2).unwrap().base;
    let uart = Uart::new(&m, info(2).unwrap());
    assert!(uart.start(
        PCLK,
        &Settings {
            half_duplex: true,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base2 + BAUDR), 1250);
    assert_eq!(m.get(base2 + CTRL3), SLBEN);
    assert_eq!(m.get(base2 + CTRL1), UEN | REN | TEN | RDBFIEN);

    // 1870000 (CRSF)
    let m = Model::new();
    let uart = Uart::new(&m, info(2).unwrap());
    assert!(uart.start(
        PCLK,
        &Settings {
            baud: 1_870_000,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base2 + BAUDR), 77);
    assert_eq!(m.get(base2 + CTRL1), UEN | REN | TEN | RDBFIEN);

    // RX und TX tauschen
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap());
    assert!(uart.start(
        PCLK,
        &Settings {
            swap: true,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base + CTRL2), TRPSWAP);

    // Sender umschalten
    uart.enable_transmitter(false);
    assert_eq!(m.get(base + CTRL1) & TEN, 0);
    uart.enable_transmitter(true);
    assert_eq!(m.get(base + CTRL1) & TEN, TEN);

    // Unmögliche Baudrate: false, Schnittstelle bleibt aus
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap());
    assert!(!uart.start(PCLK, &Settings { baud: 0, ..PLAIN }));
    assert_eq!(m.get(base + CTRL1), 0, "Schnittstelle bleibt aus");
    assert!(!uart.start(
        PCLK,
        &Settings {
            baud: 20_000_000,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base + CTRL1), 0);

    // Pegelumkehrung kann der Chip nicht: false, kein Registerzugriff.
    let m = Model::new();
    let uart = Uart::new(&m, info(1).unwrap());
    assert!(!uart.start(
        PCLK,
        &Settings {
            invert: true,
            ..PLAIN
        }
    ));
    assert!(m.log().is_empty(), "bei invert bleibt alles unangetastet");
    assert_eq!(m.get(base + CTRL1), 0, "Schnittstelle bleibt aus");
}

#[test]
fn start_schreibreihenfolge() {
    let m = Model::new();
    let base = info(3).unwrap().base;
    let uart = Uart::new(&m, info(3).unwrap());
    let s = Settings {
        two_stop_bits: true,
        even_parity: true,
        half_duplex: true,
        swap: true,
        ..PLAIN
    };
    assert!(uart.start(PCLK, &s));
    let writes = m.writes();
    // Einschalten: der CTRL1-Schreibzugriff mit UEN; danach kommt nichts mehr.
    let on = writes
        .iter()
        .position(|&(a, v)| a == base + CTRL1 && v & UEN != 0)
        .unwrap();
    assert_eq!(
        on,
        writes.len() - 1,
        "nach UEN wird nichts mehr geschrieben"
    );
    // Ausschalten davor.
    let off = writes
        .iter()
        .position(|&(a, v)| a == base + CTRL1 && v == 0)
        .unwrap();
    assert!(off < on);
    // Stoppbits, Tausch, Eindraht und Teiler nimmt der Chip nur bei
    // UEN = 0 an: alle Schreibzugriffe auf CTRL2, CTRL3 und BAUDR liegen
    // dazwischen (RM 12.9, Note zu TRPSWAP).
    let protected: Vec<usize> = writes
        .iter()
        .enumerate()
        .filter(|(_, &(a, _))| a == base + CTRL2 || a == base + CTRL3 || a == base + BAUDR)
        .map(|(i, _)| i)
        .collect();
    assert!(!protected.is_empty());
    for &i in &protected {
        assert!(
            off < i && i < on,
            "Schreibzugriff {i} auf {:#x} ausserhalb der Phase mit UEN = 0",
            writes[i].0
        );
    }
}

#[test]
fn empfangspuffer_und_ueberlauf_der_uhr() {
    let base = info(2).unwrap().base;
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, line));
    let uart = Uart::new(&m, info(2).unwrap());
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
    let uart = Uart::new(&m, info(2).unwrap());
    assert!(uart.start(PCLK, &PLAIN));

    // Byte mit Rahmen-, Rausch- und Paritätsfehler: C übergibt es trotzdem
    // (serial_uart_at32bsp.c:274-283 liest DT ohne die Merker zu prüfen).
    m.set(base + DT, 0x55);
    m.set(base + STS, RDBF | FERR | NERR | PERR);
    uart.on_irq(7);
    assert_eq!(uart.read(7), Some((0x55, 7)));
    assert_eq!(
        m.get(base + STS) & (RDBF | FERR | NERR | PERR),
        0,
        "Merker durch STS lesen, dann DT lesen gelöscht"
    );
    assert_eq!(uart.lost(), 0);

    // ROERR allein ohne RDBF: Merker gelöscht, ein Verlust gezählt,
    // kein endloser Interrupt.
    m.set(base + STS, ROERR);
    assert!(irq(&m, base), "ROERR allein löst aus (hängt am RDBFIEN)");
    uart.on_irq(9);
    assert_eq!(uart.lost(), 1);
    assert_eq!(uart.available(), 0);
    assert_eq!(m.get(base + STS) & ROERR, 0, "ROERR gelöscht");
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
fn paritaetsbit_faellt_weg() {
    // Mit gerader Parität hat das Wort 9 Bits; das Paritätsbit liegt in
    // DT Bit 8 und wird nicht weitergereicht (RM 12.4).
    let base = info(2).unwrap().base;
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, line));
    let uart = Uart::new(&m, info(2).unwrap());
    assert!(uart.start(
        PCLK,
        &Settings {
            even_parity: true,
            ..PLAIN
        }
    ));
    assert_eq!(m.get(base + CTRL1) & (DBN0 | PEN), DBN0 | PEN);
    m.set(base + DT, 0x155); // 0x55 mit Paritätsbit in Bit 8
    m.set(base + STS, RDBF);
    uart.on_irq(3);
    assert_eq!(uart.read(3), Some((0x55, 3)));
}

#[test]
fn senden() {
    let base = info(2).unwrap().base;
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, Rc::clone(&line)));
    let uart = Uart::new(&m, info(2).unwrap());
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
    assert_eq!(m.get(base + CTRL1) & TDBEIEN, TDBEIEN);
    run(&m, &uart, base);
    assert_eq!(*line.borrow(), data, "Folge in DT");
    assert!(uart.tx_empty() && uart.tx_complete());
    assert_eq!(m.get(base + CTRL1) & TDBEIEN, 0, "TDBE-Interrupt aus");
    assert!(!irq(&m, base), "Interrupt hört auf");
    assert_eq!(uart.lost(), 0);
}

#[test]
fn neu_starten_verwirft_puffer() {
    let base = info(2).unwrap().base;
    let line = Rc::new(RefCell::new(Vec::new()));
    let m = Model::with_hook(usart_hook(base, line));
    let uart = Uart::new(&m, info(2).unwrap());
    assert!(uart.start(PCLK, &PLAIN));
    arrive(&m, base, 5);
    uart.on_irq(3);
    uart.queue(&[1, 2, 3]);
    assert!(uart.start(PCLK, &PLAIN));
    assert_eq!(uart.available(), 0);
    assert!(uart.tx_empty());
    assert_eq!(uart.lost(), 0);
}
