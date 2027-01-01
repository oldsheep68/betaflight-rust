// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/dshot_bitbang.c und
// src/platform/STM32/dshot_bitbang_ll.c (STM32G4-Fassung)
//! T-1790: DShot über GPIO-Ports am STM32G474 gegen das Registermodell.
//! Der DMA-Hook behandelt EN, CNDTR und die Merker wie der Chip; ein
//! Schreibzugriff auf CNDTR, CPAR oder CMAR bei EN = 1 lässt den Test
//! scheitern. Alle erwarteten Registerwerte sind von Hand aus
//! `stm32g474xx.h` und `stm32g4xx_hal_dma.h` berechnet, nicht aus dem
//! Treiber übernommen.
mod common;

use bf_drivers::dshot::packet;
use bf_drivers::dshot_bitbang::Decoder;
use bf_hal_g4::dshot_port::{
    dmamux_request, Buffers, DmaChannel, DshotPort, Pacer, Protocol, Setup, MAX_MOTORS, MAX_PORTS,
};
use bf_hal_g4::gpio::Pin;
use common::{Model, Op, Regs};
use std::cell::Cell;
use std::rc::Rc;

/// Systemtakt des BETAFPVG473
const CLK: u32 = 168_000_000;

// GPIO-Ports an AHB2 (stm32g474xx.h:1297-1299) und Registeroffsets
// (`GPIO_TypeDef`, stm32g474xx.h:534-546)
const GPIOA: u32 = 0x4800_0000;
const GPIOB: u32 = 0x4800_0400;
const GPIOC: u32 = 0x4800_0800;
const GPIOD: u32 = 0x4800_0C00;
const MODER: u32 = 0x00;
const OTYPER: u32 = 0x04;
const OSPEEDR: u32 = 0x08;
const PUPDR: u32 = 0x0C;
const IDR: u32 = 0x10;
const BSRR: u32 = 0x18;

// Timer 1 und 8 (stm32g474xx.h:1223,1225) und Registeroffsets
// (`TIM_TypeDef`, stm32g474xx.h:862-894)
const TIM1: u32 = 0x4001_2C00;
const TIM8: u32 = 0x4001_3400;
const CR1: u32 = 0x00;
const CR2: u32 = 0x04;
const DIER: u32 = 0x0C;
const EGR: u32 = 0x14;
const CCMR1: u32 = 0x18;
const CCER: u32 = 0x20;
const PSC: u32 = 0x28;
const ARR: u32 = 0x2C;
const RCR: u32 = 0x30;
const CCR1: u32 = 0x34;

// DMA1/2 und DMAMUX (stm32g474xx.h:1245-1270,1291-1306)
const DMA1_ISR: u32 = 0x4002_0000;
const DMA1_IFCR: u32 = 0x4002_0004;
const DMA1_CH1: u32 = 0x4002_0008;
const DMA2_ISR: u32 = 0x4002_0400;
const DMA2_IFCR: u32 = 0x4002_0404;
const DMA2_CH1: u32 = 0x4002_0408;
const MUX1_CH0: u32 = 0x4002_0800;
const MUX2_CH8: u32 = 0x4002_0820;

// RCC (stm32g474xx.h:12095-12126,12252-12259)
const RCC_AHB1ENR: u32 = 0x4002_1048;
const RCC_AHB2ENR: u32 = 0x4002_104C;
const RCC_APB2ENR: u32 = 0x4002_1060;

/// CCR der Ausgabe von Hand gerechnet: DIR (1<<4) | MINC (1<<7) |
/// PSIZE 32 (2<<8) | MSIZE 32 (2<<10) | PL sehr hoch (3<<12) |
/// TCIE (1<<1) | TEIE (1<<3) = 0x3A9A (stm32g474xx.h:3419-3461)
const OUT_CCR: u32 = 0x3A9A;
/// CCR des Empfangs: MINC | PSIZE 16 (1<<8) | MSIZE 16 (1<<10) |
/// PL hoch (2<<12) | TCIE | TEIE = 0x258A
const IN_CCR: u32 = 0x258A;

/// CCR eines Kanals: Kanal 1 ab DMA1_CH1/DMA2_CH1, je Kanal 0x14 weiter.
fn ccr_of(d: DmaChannel) -> u32 {
    let base = if d.controller == 1 {
        DMA1_CH1
    } else {
        DMA2_CH1
    };
    base + 0x14 * u32::from(d.channel - 1)
}

fn isr_of(d: DmaChannel) -> u32 {
    if d.controller == 1 {
        DMA1_ISR
    } else {
        DMA2_ISR
    }
}

fn shift_of(d: DmaChannel) -> u32 {
    4 * u32::from(d.channel - 1)
}

/// DMA-Hook, der den Chip nachspielt: Ein Schreibzugriff auf CNDTR, CPAR
/// oder CMAR bei EN = 1 scheitert; ein Schreibzugriff auf IFCR löscht die
/// Merker im ISR; mit `refuse_stop` bleibt EN beim Ausschalten gesetzt
/// (der Kanal hält nicht an).
fn dma_hook(refuse_stop: Rc<Cell<bool>>) -> impl FnMut(&mut Regs, Op) {
    move |regs: &mut Regs, op| {
        let Op::Write(addr, value) = op else { return };
        // IFCR: eine geschriebene 1 löscht den Merker im ISR.
        for (isr, ifcr) in [(DMA1_ISR, DMA1_IFCR), (DMA2_ISR, DMA2_IFCR)] {
            if addr == ifcr {
                let cur = regs.get(&isr).copied().unwrap_or(0);
                regs.insert(isr, cur & !value);
            }
        }
        for base in [DMA1_CH1, DMA2_CH1] {
            for n in 0..8u32 {
                let ccr = base + 0x14 * n;
                if addr == ccr + 4 || addr == ccr + 8 || addr == ccr + 12 {
                    let en = regs.get(&ccr).copied().unwrap_or(0) & 1;
                    assert_eq!(en, 0, "Schreibzugriff auf {addr:#010x} bei EN = 1");
                }
                if addr == ccr && value & 1 == 0 && refuse_stop.get() {
                    // Der Kanal hält nicht an: EN bleibt gesetzt.
                    let cur = regs.get(&ccr).copied().unwrap_or(0);
                    regs.insert(ccr, cur | 1);
                }
            }
        }
    }
}

/// Transfer abschliessen, wie der Chip es tut: TCIF setzen, EN und CNDTR
/// räumen (Normalbetrieb: der Kanal schaltet sich selbst ab).
fn complete(m: &Model, d: DmaChannel) {
    let shift = shift_of(d);
    let isr = isr_of(d);
    m.set(isr, m.get(isr) | (0b0010 << shift));
    let ccr = ccr_of(d);
    m.set(ccr, m.get(ccr) & !1);
    m.set(ccr + 4, 0);
}

/// Übertragungsfehler melden: TEIF setzen.
fn fail_transfer(m: &Model, d: DmaChannel) {
    let shift = shift_of(d);
    let isr = isr_of(d);
    m.set(isr, m.get(isr) | (0b1000 << shift));
}

/// Treiber an ein Modell mit frischen Puffern binden. Gibt den Treiber, einen
/// Zeiger auf die Puffer (nur für die Prüfung im Test) und die Pufferadressen
/// zurück, wie sie in CMAR stehen müssen.
fn fit<'a>(
    model: &'a Model,
    setup: &Setup,
) -> (
    DshotPort<&'a Model>,
    *mut Buffers,
    [u32; MAX_PORTS],
    [u32; MAX_PORTS],
) {
    let leaked: &'static mut Buffers = Box::leak(Box::default());
    let ptr: *mut Buffers = leaked;
    let mut out = [0u32; MAX_PORTS];
    let mut inp = [0u32; MAX_PORTS];
    for i in 0..MAX_PORTS {
        out[i] = leaked.output[i].as_ptr() as u32;
        inp[i] = leaked.input[i].as_ptr() as u32;
    }
    let d = DshotPort::new(model, setup, leaked).expect("Treiber");
    (d, ptr, out, inp)
}

/// Pufferinhalte lesen. SAFETY: Der Kasten wurde mit `Box::leak` erzeugt und
/// lebt bis zum Ende des Tests; gelesen wird nur, wenn kein Treiberaufruf
/// läuft, und der Test ist single-threaded.
fn buffers<'a>(ptr: *mut Buffers) -> &'a Buffers {
    unsafe { &*ptr }
}

/// Abtastwerte in den Empfangspuffer schreiben. SAFETY: wie bei `buffers`;
/// geschrieben wird nur zwischen zwei Treiberaufrufen.
fn fill_input(ptr: *mut Buffers, row: usize, samples: [u16; 140]) {
    unsafe { (*ptr).input[row] = samples }
}

/// Setup mit `n` Ports: Motor i an Port i mit Pin i, Taktgeber TIM1 Kanal i
/// an DMA1 Kanal i + 1. Alle Taktgeber hängen am selben Timer mit
/// verschiedenen Kanälen, das ist erlaubt.
fn setup_n(n: usize, protocol: Protocol, bidir: bool) -> Setup {
    let mut pins = [None; MAX_MOTORS];
    let mut pacers = [None; MAX_PORTS];
    for i in 0..n {
        pins[i] = Some(Pin {
            port: i as u8,
            num: i as u8,
        });
        pacers[i] = Some(Pacer {
            port: i as u8,
            tim: 1,
            channel: i as u8,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: i as u8 + 1,
            },
        });
    }
    Setup {
        pins,
        protocol,
        bidirectional: bidir,
        pacers,
    }
}

/// Ein Port an GPIOB mit TIM1 Kanal 1 an DMA1 Kanal 1.
fn setup_b(protocol: Protocol, bidir: bool, pins: &[(u8, u8)]) -> Setup {
    let mut setup = setup_n(0, protocol, bidir);
    for (i, &(port, num)) in pins.iter().enumerate() {
        setup.pins[i] = Some(Pin { port, num });
    }
    setup.pacers[0] = Some(Pacer {
        port: 1,
        tim: 1,
        channel: 0,
        clock_hz: CLK,
        dma: DmaChannel {
            controller: 1,
            channel: 1,
        },
    });
    setup
}

/// GCR-Kodierung: Umkehrung der Tabelle `decode`
/// (C: dshot_bitbang_decode.c:83).
const GCR_ENCODE: [u8; 16] = [
    25, 27, 18, 19, 29, 21, 22, 23, 26, 9, 10, 11, 30, 13, 14, 15,
];

/// Abtastwerte einer erfundenen Reglerantwort auf `bit`: 20 Werte Ruhepegel
/// 1, dann die 21 Bits (Startbit 0, vier GCR-Codes zu 5 Bit, höchstwertiges
/// Nibble zuerst) je drei Werte, NRZI mit Wechsel bei jeder 1; der Rest des
/// Puffers bleibt Ruhepegel 1. Aufbau wie im Test von `bf-drivers`.
fn escape_samples(value: u16, bit: u8) -> [u16; 140] {
    let n1 = (value & 0xf) as u8;
    let n2 = ((value >> 4) & 0xf) as u8;
    let n3 = ((value >> 8) & 0xf) as u8;
    // Quersumme der vier Nibbles umgekehrt: das XOR aller vier ist 0xf.
    let n0 = 0xf ^ n1 ^ n2 ^ n3;
    let mut bits = [0u8; 21];
    for (group, nibble) in [n3, n2, n1, n0].iter().enumerate() {
        let code = GCR_ENCODE[*nibble as usize];
        for j in 0..5 {
            bits[1 + group * 5 + j] = (code >> (4 - j)) & 1;
        }
    }
    // Pegel auf der Leitung: Startbit zieht auf 0, danach NRZI.
    let mut levels = [0u8; 21];
    let mut level = 0u8;
    for i in 1..21 {
        if bits[i] == 1 {
            level ^= 1;
        }
        levels[i] = level;
    }
    let mask = 1u16 << bit;
    let mut samples = [0u16; 140];
    let mut i = 0;
    for _ in 0..20 {
        samples[i] = mask;
        i += 1;
    }
    for level in levels {
        for _ in 0..3 {
            samples[i] = if level == 1 { mask } else { 0 };
            i += 1;
        }
    }
    while i < 140 {
        samples[i] = mask;
        i += 1;
    }
    samples
}

/// Wörter im Ausgabepuffer gegen eine im Test unabhängig aus dem Paket
/// berechnete Folge: je Bit drei Abschnitte (setzen, abhängig vom Bit
/// löschen, löschen; mit Telemetrie umgekehrt), danach das Haltebit.
fn check_words(setup: &Setup, packets: &[u16; MAX_MOTORS], ptr: *mut Buffers, text: &str) {
    let buffers = buffers(ptr);
    // Portzeilen in der Reihenfolge der ersten Begegnung, wie der Treiber
    // sie in `new` bildet.
    let mut port_order: Vec<u8> = Vec::new();
    for pin in setup.pins.iter().flatten() {
        if !port_order.contains(&pin.port) {
            port_order.push(pin.port);
        }
    }
    for (row, port) in port_order.iter().enumerate() {
        let mut expected = [0u32; 51];
        for (i, pin) in setup.pins.iter().enumerate() {
            let Some(pin) = pin else { continue };
            if pin.port != *port {
                continue;
            }
            let (set_mask, middle, reset_mask) = if setup.bidirectional {
                (1u32 << (pin.num + 16), 1u32 << pin.num, 1u32 << pin.num)
            } else {
                (
                    1u32 << pin.num,
                    1u32 << (pin.num + 16),
                    1u32 << (pin.num + 16),
                )
            };
            let mut value = packets[i];
            for pos in 0..16usize {
                expected[pos * 3] |= set_mask;
                if value & 0x8000 == 0 {
                    expected[pos * 3 + 1] |= middle;
                }
                expected[pos * 3 + 2] |= reset_mask;
                value <<= 1;
            }
            expected[48] |= reset_mask;
        }
        assert_eq!(
            &buffers.output[row][..],
            &expected[..],
            "{text}: Wörter der Portzeile {row}"
        );
    }
}

#[test]
fn puffer_worte_gegen_unabhaengige_folge() {
    for protocol in [Protocol::Dshot150, Protocol::Dshot300, Protocol::Dshot600] {
        // ARR von Hand: 168 MHz / (Rate * 3) - 1
        let arr = match protocol {
            Protocol::Dshot150 => 372,
            Protocol::Dshot300 => 185,
            Protocol::Dshot600 => 92,
            Protocol::Proshot1000 => unreachable!("Proshot wird abgelehnt"),
        };
        for n in 1..=4usize {
            for bidir in [false, true] {
                let setup = setup_n(n, protocol, bidir);
                let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
                let (mut d, ptr, _, _) = fit(&model, &setup);
                let mut packets = [0u16; MAX_MOTORS];
                for (i, p) in packets.iter_mut().enumerate().take(n) {
                    *p = packet(100 + i as u16, false, bidir);
                }
                d.write(&packets, 1000);
                let text = format!("{protocol:?} {n} Ports bidir={bidir}");
                check_words(&setup, &packets, ptr, &text);
                // Zeitbasis nach `new` und `write`: ARR der Ausgabe.
                assert_eq!(model.get(TIM1 + ARR), arr, "{text}: ARR");
            }
        }
        // Zwei Motoren an einem Port: die Wörter ergänzen sich.
        for bidir in [false, true] {
            let setup = setup_b(protocol, bidir, &[(1, 0), (1, 1)]);
            let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
            let (mut d, ptr, _, _) = fit(&model, &setup);
            let packets = [
                packet(300, false, bidir),
                packet(1000, true, bidir),
                0,
                0,
                0,
                0,
                0,
                0,
            ];
            d.write(&packets, 1000);
            let text = format!("{protocol:?} ein Port zwei Motoren bidir={bidir}");
            check_words(&setup, &packets, ptr, &text);
        }
    }
}

#[test]
fn register_nach_new_betafpvg473() {
    // Board BETAFPVG473: MOTOR1 PB0, MOTOR2 PB1, MOTOR3 PB6, MOTOR4 PC13.
    // Port B (1) an TIM1 CH1 mit DMA1 Kanal 1, Port C (2) an TIM8 CH1 mit
    // DMA2 Kanal 1. DShot600 bei 168 MHz: ARR Ausgabe 92, Empfang 73.
    let mut pins = [None; MAX_MOTORS];
    pins[0] = Some(Pin { port: 1, num: 0 });
    pins[1] = Some(Pin { port: 1, num: 1 });
    pins[2] = Some(Pin { port: 1, num: 6 });
    pins[3] = Some(Pin { port: 2, num: 13 });
    let mut pacers = [None; MAX_PORTS];
    pacers[0] = Some(Pacer {
        port: 1,
        tim: 1,
        channel: 0,
        clock_hz: CLK,
        dma: DmaChannel {
            controller: 1,
            channel: 1,
        },
    });
    pacers[1] = Some(Pacer {
        port: 2,
        tim: 8,
        channel: 0,
        clock_hz: CLK,
        dma: DmaChannel {
            controller: 2,
            channel: 1,
        },
    });
    let setup = Setup {
        pins,
        protocol: Protocol::Dshot600,
        bidirectional: false,
        pacers,
    };
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    // Fremde Bits, die bleiben müssen.
    model.set(RCC_AHB2ENR, 1 << 13); // ADC12 bleibt an
    model.set(RCC_APB2ENR, 1 << 0); // SYSCFG bleibt an
    model.set(RCC_AHB1ENR, 1 << 5); // fremdes Bit
    for port in [GPIOB, GPIOC] {
        for offset in [MODER, OTYPER, OSPEEDR, PUPDR] {
            model.set(port + offset, 0xFFFF_FFFF);
        }
    }
    let leaked: &'static mut Buffers = Box::leak(Box::default());
    let out0 = leaked.output[0].as_ptr() as u32;
    let out1 = leaked.output[1].as_ptr() as u32;
    DshotPort::hold_low(&model, &setup);
    let mut d = DshotPort::new(&model, &setup, leaked).expect("Treiber");

    // Takte: GPIOB/GPIOC (Bits 1, 2) zu ADC12 (Bit 13),
    // TIM1EN (Bit 11) und TIM8EN (Bit 13) zu SYSCFG (Bit 0),
    // DMA1EN | DMA2EN | DMAMUX1EN (Bits 0-2) zum fremden Bit 5.
    assert_eq!(model.get(RCC_AHB2ENR), (1 << 13) | (1 << 1) | (1 << 2));
    assert_eq!(model.get(RCC_APB2ENR), (1 << 0) | (1 << 11) | (1 << 13));
    assert_eq!(model.get(RCC_AHB1ENR), (1 << 5) | 0x7);

    // Timer: CEN | ARPE = 0x81, OIS1 = 0x100, PWM1 | Preload = 0x68,
    // CC1E | CC1P = 0x3, Vergleichswert 10, PSC 0, ARR 92, RCR 0, EGR 1,
    // DIER noch ohne Anforderung.
    for tim in [TIM1, TIM8] {
        assert_eq!(model.get(tim + CR1), 0x81, "CR1 {tim:#x}");
        assert_eq!(model.get(tim + CR2), 0x100, "CR2 {tim:#x}");
        assert_eq!(model.get(tim + DIER), 0, "DIER {tim:#x}");
        assert_eq!(model.get(tim + EGR), 1, "EGR {tim:#x}");
        assert_eq!(model.get(tim + CCMR1), 0x68, "CCMR1 {tim:#x}");
        assert_eq!(model.get(tim + CCER), 0x3, "CCER {tim:#x}");
        assert_eq!(model.get(tim + PSC), 0, "PSC {tim:#x}");
        assert_eq!(model.get(tim + ARR), 92, "ARR {tim:#x}");
        assert_eq!(model.get(tim + RCR), 0, "RCR {tim:#x}");
        assert_eq!(model.get(tim + CCR1), 10, "CCR1 {tim:#x}");
    }

    // Kanäle nach `new`: die Ausgabe steht im Kanal (EN = 0), 51 Wörter
    // nach BSRR des Ports, Anforderung 42 (TIM1_CH1) bzw. 49 (TIM8_CH1).
    assert_eq!(model.get(DMA1_CH1), OUT_CCR, "CCR DMA1 Kanal 1");
    assert_eq!(model.get(DMA1_CH1 + 4), 51, "CNDTR DMA1 Kanal 1");
    assert_eq!(model.get(DMA1_CH1 + 8), GPIOB + BSRR, "CPAR DMA1 Kanal 1");
    assert_eq!(model.get(DMA1_CH1 + 12), out0, "CMAR DMA1 Kanal 1");
    assert_eq!(model.get(MUX1_CH0), 42, "DMAMUX Kanal 0");
    assert_eq!(model.get(DMA2_CH1), OUT_CCR, "CCR DMA2 Kanal 1");
    assert_eq!(model.get(DMA2_CH1 + 4), 51, "CNDTR DMA2 Kanal 1");
    assert_eq!(model.get(DMA2_CH1 + 8), GPIOC + BSRR, "CPAR DMA2 Kanal 1");
    assert_eq!(model.get(DMA2_CH1 + 12), out1, "CMAR DMA2 Kanal 1");
    assert_eq!(model.get(MUX2_CH8), 49, "DMAMUX Kanal 8");

    // GPIO: Motorpins Ausgang (01), übrige Bits unverändert (vorher 1).
    // Port B Pins 0, 1, 6: Maske 0x300F, Wert 0x1005.
    assert_eq!(model.get(GPIOB + MODER), 0xFFFF_DFF5, "MODER GPIOB");
    assert_eq!(model.get(GPIOB + OTYPER), 0xFFFF_FFBC, "OTYPER GPIOB");
    assert_eq!(model.get(GPIOB + OSPEEDR), 0xFFFF_CFF0, "OSPEEDR GPIOB");
    assert_eq!(model.get(GPIOB + PUPDR), 0xFFFF_DFF5, "PUPDR GPIOB");
    // Ruhepegel low: BR-Bits der Pins 0, 1, 6 = 0x430000.
    assert_eq!(model.get(GPIOB + BSRR), 0x0043_0000, "BSRR GPIOB");
    // Port C Pin 13: Maske 3<<26, Wert 1<<26.
    assert_eq!(model.get(GPIOC + MODER), 0xF7FF_FFFF, "MODER GPIOC");
    assert_eq!(model.get(GPIOC + OTYPER), 0xFFFF_DFFF, "OTYPER GPIOC");
    assert_eq!(model.get(GPIOC + OSPEEDR), 0xF3FF_FFFF, "OSPEEDR GPIOC");
    assert_eq!(model.get(GPIOC + PUPDR), 0xF7FF_FFFF, "PUPDR GPIOC");
    assert_eq!(model.get(GPIOC + BSRR), 1 << 29, "BSRR GPIOC");

    // Erstes Paket: ohne Telemetrie lädt der G4 den Kanal neu (EN = 1),
    // die Anforderungen der Taktgeber gehen an (CC1DE = 1<<9).
    let packets = [packet(500, false, false); MAX_MOTORS];
    d.write(&packets, 1000);
    assert_eq!(model.get(DMA1_CH1), OUT_CCR | 1, "EN DMA1 Kanal 1");
    assert_eq!(model.get(DMA1_CH1 + 4), 51, "CNDTR nach write");
    assert_eq!(model.get(DMA2_CH1), OUT_CCR | 1, "EN DMA2 Kanal 1");
    assert_eq!(model.get(TIM1 + DIER), 1 << 9, "DIER TIM1");
    assert_eq!(model.get(TIM8 + DIER), 1 << 9, "DIER TIM8");
}

#[test]
fn dmamux_anforderungen_aus_dem_header() {
    // stm32g4xx_hal_dma.h:249-260
    assert_eq!(dmamux_request(1, 0), Some(42), "TIM1_CH1");
    assert_eq!(dmamux_request(1, 1), Some(43), "TIM1_CH2");
    assert_eq!(dmamux_request(1, 2), Some(44), "TIM1_CH3");
    assert_eq!(dmamux_request(1, 3), Some(45), "TIM1_CH4");
    assert_eq!(dmamux_request(8, 0), Some(49), "TIM8_CH1");
    assert_eq!(dmamux_request(8, 1), Some(50), "TIM8_CH2");
    assert_eq!(dmamux_request(8, 2), Some(51), "TIM8_CH3");
    assert_eq!(dmamux_request(8, 3), Some(52), "TIM8_CH4");
    assert_eq!(dmamux_request(2, 0), None, "unbekannter Timer");
    assert_eq!(dmamux_request(1, 4), None, "Kanal ausserhalb");
    assert_eq!(dmamux_request(8, 7), None, "Kanal ausserhalb");
    assert_eq!(dmamux_request(0, 0), None, "Timer 0");
}

#[test]
fn empfang_und_wieder_senden() {
    // Ein Motor an PB0, TIM1 CH1 an DMA1 Kanal 1, DShot600 mit Telemetrie.
    let setup = setup_b(Protocol::Dshot600, true, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    let (mut d, ptr, out, inp) = fit(&model, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let ccr = ccr_of(dma);
    let packets = [packet(200, true, true); MAX_MOTORS];

    // Senden: der Kanal läuft mit den Ausgabe-Werten.
    d.write(&packets, 1000);
    assert_eq!(model.get(ccr), OUT_CCR | 1, "EN nach write");
    assert_eq!(model.get(ccr + 4), 51, "CNDTR Ausgabe");
    assert_eq!(model.get(ccr + 8), GPIOB + BSRR, "CPAR Ausgabe");
    assert_eq!(model.get(ccr + 12), out[0], "CMAR Ausgabe");
    assert_eq!(model.get(TIM1 + DIER), 1 << 9, "Anforderung an");

    // Ausgabe fertig: der Interrupt schaltet auf Empfang um.
    complete(&model, dma);
    d.on_interrupt(dma);
    assert_eq!(model.get(ccr), IN_CCR | 1, "CCR Empfang");
    assert_eq!(model.get(ccr + 4), 140, "CNDTR Empfang");
    assert_eq!(model.get(ccr + 8), GPIOB + IDR, "CPAR Empfang");
    assert_eq!(model.get(ccr + 12), inp[0], "CMAR Empfang");
    assert_eq!(model.get(TIM1 + ARR), 73, "ARR Empfang");
    assert_eq!(model.get(GPIOB + MODER) & 0x3, 0, "Pin ist Eingang");
    assert_eq!(model.get(TIM1 + DIER), 1 << 9, "Anforderung bleibt an");

    // Antwort eines erfundenen Reglers einspeisen und empfangen.
    fill_input(ptr, 0, escape_samples(0x123, 0));
    complete(&model, dma);
    d.on_interrupt(dma);
    assert_eq!(model.get(ccr), IN_CCR, "Kanal nach Empfang aus");
    assert!(d.ready(0), "Empfang ist fertig");
    let (werte, bit) = d.reply(0).expect("Antwort");
    assert_eq!(bit, 0, "Bitnummer");
    let mut decoder = Decoder::default();
    assert_eq!(decoder.decode(2000, werte, bit), 0x123, "Rohwert");

    // Danach wieder senden: zurück auf Ausgabe.
    d.write(&packets, 3000);
    assert_eq!(model.get(ccr), OUT_CCR | 1, "EN nach zweitem write");
    assert_eq!(model.get(ccr + 4), 51, "CNDTR wieder Ausgabe");
    assert_eq!(model.get(ccr + 8), GPIOB + BSRR, "CPAR wieder Ausgabe");
    assert_eq!(model.get(TIM1 + ARR), 92, "ARR wieder Ausgabe");
    assert_eq!(model.get(GPIOB + MODER) & 0x3, 1, "Pin ist wieder Ausgang");
    // Ruhepegel mit Telemetrie ist high (BS-Bit).
    assert_eq!(model.get(GPIOB + BSRR), 1, "Ruhepegel high");
}

#[test]
fn haengendes_paket_wird_neu_geladen() {
    // Ein Port mit Telemetrie; die Fertigmeldung bleibt aus.
    let setup = setup_b(Protocol::Dshot600, true, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    let (mut d, _ptr, _, _) = fit(&model, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let ccr = ccr_of(dma);
    let packets = [packet(100, false, true); MAX_MOTORS];

    d.write(&packets, 1000);
    assert_eq!(model.get(ccr) & 1, 1, "erster Rahmen läuft");
    // Nach Ablauf der Zeit (DShot600: 56 µs) gibt `write` den Rahmen auf,
    // zählt genau einen Fehler und lädt den Kanal neu.
    d.write(&packets, 1057);
    assert_eq!(d.failures(), 1, "ein gescheiterter Rahmen");
    assert_eq!(model.get(ccr) & 1, 1, "sendet wieder");
    assert_eq!(model.get(ccr + 4), 51, "CNDTR neu geladen");
    // Danach geht es normal weiter: Fertigmeldung schaltet auf Empfang.
    complete(&model, dma);
    d.on_interrupt(dma);
    assert_eq!(model.get(ccr + 4), 140, "Empfang läuft");
}

#[test]
fn uebertragungsfehler_wird_gezaehlt_und_neu_geladen() {
    for bidir in [false, true] {
        let setup = setup_b(Protocol::Dshot600, bidir, &[(1, 0)]);
        let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
        let (mut d, _ptr, _, _) = fit(&model, &setup);
        let dma = DmaChannel {
            controller: 1,
            channel: 1,
        };
        let ccr = ccr_of(dma);
        let packets = [packet(100, false, bidir); MAX_MOTORS];
        let text = format!("bidir={bidir}");

        d.write(&packets, 1000);
        fail_transfer(&model, dma);
        d.on_interrupt(dma);
        assert_eq!(d.failures(), 0, "{text}: noch nicht gezählt");
        // Nächstes Paket zählt den Fehler und lädt den Kanal neu.
        d.write(&packets, 1030);
        assert_eq!(d.failures(), 1, "{text}: ein Fehler");
        assert_eq!(model.get(ccr) & 1, 1, "{text}: sendet wieder");
        assert_eq!(model.get(ccr + 4), 51, "{text}: CNDTR neu geladen");
        // Danach geht es normal weiter.
        complete(&model, dma);
        d.on_interrupt(dma);
        if bidir {
            assert_eq!(model.get(ccr + 4), 140, "{text}: Empfang läuft");
        } else {
            assert_eq!(model.get(ccr) & 1, 0, "{text}: Kanal steht");
        }
    }
}

#[test]
fn kanal_der_nicht_anhaelt() {
    // Ein Port mit Telemetrie; nach einem Übertragungsfehler hält der
    // Kanal nicht an.
    let refuse = Rc::new(Cell::new(false));
    let setup = setup_b(Protocol::Dshot600, true, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::clone(&refuse)));
    let (mut d, _ptr, _, _) = fit(&model, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let ccr = ccr_of(dma);
    let packets = [packet(100, false, true); MAX_MOTORS];

    d.write(&packets, 1000);
    fail_transfer(&model, dma);
    d.on_interrupt(dma);
    // Der Kanal hält nicht an: nichts umschreiben, einmal zählen.
    refuse.set(true);
    model.clear_log();
    d.write(&packets, 1030);
    assert_eq!(d.failures(), 1, "einmal gezählt");
    // Einzige Schreibzugriffe: der Stopwunsch am CCR und die Anforderung
    // am Taktgeber. Kanalregister, BSRR und MODER bleiben unangetastet.
    assert_eq!(
        model.writes(),
        vec![(ccr, OUT_CCR), (TIM1 + DIER, 1 << 9)],
        "nichts umgeschrieben"
    );
    // Der nächste Aufruf versucht es wieder und zählt nicht noch einmal.
    refuse.set(false);
    d.write(&packets, 1060);
    assert_eq!(d.failures(), 1, "nicht doppelt gezählt");
    assert_eq!(model.get(ccr) & 1, 1, "sendet wieder");
    assert_eq!(model.get(ccr + 4), 51, "CNDTR neu geladen");
    // Danach geht es normal weiter.
    complete(&model, dma);
    d.on_interrupt(dma);
    assert_eq!(model.get(ccr + 4), 140, "Empfang läuft");
}

#[test]
fn ausbleibende_antwort_wird_abgebrochen() {
    // Ein Port mit Telemetrie; der Regler antwortet nicht.
    let setup = setup_b(Protocol::Dshot600, true, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    let (mut d, ptr, _, _) = fit(&model, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let ccr = ccr_of(dma);
    let packets = [packet(100, false, true); MAX_MOTORS];

    d.write(&packets, 1000);
    complete(&model, dma);
    d.on_interrupt(dma);
    assert_eq!(model.get(ccr + 4), 140, "Empfang läuft");
    // Keine Antwort: `ready` wartet bis zur Zeitgrenze (DShot600: 77 µs)
    // und bricht den Empfang ab.
    let mut waited = 0u32;
    while !d.ready(waited) {
        waited += 1;
        assert!(waited < 1000, "ready kommt nicht zur Ruhe");
    }
    assert_eq!(waited, 78, "Wartezeit");
    assert!(d.reply(0).is_none(), "reply nach Abbruch");
    // Das nächste Paket zählt den Abbruch und sendet wieder.
    d.write(&packets, 2000);
    assert_eq!(d.failures(), 1, "ein abgebrochener Empfang");
    assert_eq!(model.get(ccr) & 1, 1, "sendet wieder");
    assert_eq!(model.get(ccr + 4), 51, "CNDTR Ausgabe");
    assert_eq!(model.get(TIM1 + ARR), 92, "ARR Ausgabe");
    // Danach geht es normal weiter: Antwort einspeisen und lesen.
    complete(&model, dma);
    d.on_interrupt(dma);
    fill_input(ptr, 0, escape_samples(0x45, 0));
    complete(&model, dma);
    d.on_interrupt(dma);
    assert!(d.ready(0), "Empfang ist fertig");
    let (werte, bit) = d.reply(0).expect("Antwort");
    let mut decoder = Decoder::default();
    assert_eq!(decoder.decode(3000, werte, bit), 0x45, "Rohwert");
}

#[test]
fn fremde_pins_bleiben_unveraendert() {
    // Zwei Ports (B und C) mit fremder Belegung aller GPIO-Register.
    let mut pins = [None; MAX_MOTORS];
    pins[0] = Some(Pin { port: 1, num: 0 });
    pins[1] = Some(Pin { port: 1, num: 1 });
    pins[2] = Some(Pin { port: 2, num: 13 });
    let mut pacers = [None; MAX_PORTS];
    pacers[0] = Some(Pacer {
        port: 1,
        tim: 1,
        channel: 0,
        clock_hz: CLK,
        dma: DmaChannel {
            controller: 1,
            channel: 1,
        },
    });
    pacers[1] = Some(Pacer {
        port: 2,
        tim: 8,
        channel: 0,
        clock_hz: CLK,
        dma: DmaChannel {
            controller: 2,
            channel: 1,
        },
    });
    let setup = Setup {
        pins,
        protocol: Protocol::Dshot600,
        bidirectional: false,
        pacers,
    };
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    // Zufällige fremde Belegung (LCG).
    let mut state = 0x1234_5678u32;
    let mut next = move || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        state
    };
    let ports = [GPIOA, GPIOB, GPIOC, GPIOD];
    let offsets = [MODER, OTYPER, OSPEEDR, PUPDR];
    let mut before = [[0u32; 4]; 4];
    for (p, port) in ports.iter().enumerate() {
        for (o, offset) in offsets.iter().enumerate() {
            let value = next();
            model.set(port + offset, value);
            before[p][o] = value;
        }
    }
    let leaked: &'static mut Buffers = Box::leak(Box::default());
    DshotPort::hold_low(&model, &setup);
    let mut d = DshotPort::new(&model, &setup, leaked).expect("Treiber");
    d.write(&[packet(500, false, false); MAX_MOTORS], 1000);

    // Alle Bits ausserhalb der Motorpins sind unverändert. Motorpins:
    // Port B Pins 0 und 1, Port C Pin 13.
    for (p, port) in ports.iter().enumerate() {
        let (pair_mask, otyper_mask) = match p {
            1 => (0xFu32, 0x3u32),         // Port B, Pins 0 und 1
            2 => (3u32 << 26, 1u32 << 13), // Port C, Pin 13
            _ => (0, 0),
        };
        for (o, offset) in offsets.iter().enumerate() {
            let mask = if *offset == OTYPER {
                otyper_mask
            } else {
                pair_mask
            };
            assert_eq!(
                model.get(port + offset) & !mask,
                before[p][o] & !mask,
                "Port {p} Register {offset:#x}: fremde Bits verändert"
            );
        }
    }
    // Schreibzugriffe erreichen nur die Motorports und dort nur MODER,
    // OTYPER, OSPEEDR, PUPDR und BSRR; BSRR nur mit Motorbits.
    for op in model.log() {
        let Op::Write(addr, value) = op else { continue };
        if !(0x4800_0000..0x4800_1C00).contains(&addr) {
            continue;
        }
        let port = (addr - 0x4800_0000) / 0x400;
        let offset = (addr - 0x4800_0000) % 0x400;
        assert!(port == 1 || port == 2, "Schreibzugriff auf Port {port}");
        assert!(
            matches!(offset, MODER | OTYPER | OSPEEDR | PUPDR | BSRR),
            "Schreibzugriff auf Offset {offset:#x}"
        );
        if offset == BSRR {
            let mask = if port == 1 { 0x0003_0003 } else { 0x2000_2000 };
            assert_eq!(value & !mask, 0, "BSRR mit fremden Bits");
        }
    }
}

#[test]
fn verbotene_pins_und_doppelte_kanaele() {
    // Verbotene Pins: USB (PA11, PA12) und SWD (PA13, PA14).
    for num in [11u8, 12, 13, 14] {
        let mut setup = setup_b(Protocol::Dshot600, false, &[(0, num)]);
        setup.pacers[0] = Some(Pacer {
            port: 0,
            tim: 1,
            channel: 0,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        });
        let model = Model::new();
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        assert!(
            DshotPort::new(&model, &setup, leaked).is_none(),
            "PA{num} muss abgelehnt werden"
        );
        assert!(model.log().is_empty(), "PA{num}: kein Registerzugriff");
        DshotPort::hold_low(&model, &setup);
        assert!(model.log().is_empty(), "PA{num}: hold_low fasst nicht an");
    }
    // Pin ausserhalb des Chips.
    for pin in [Pin { port: 7, num: 0 }, Pin { port: 0, num: 16 }] {
        let mut setup = setup_b(Protocol::Dshot600, false, &[(pin.port, pin.num)]);
        setup.pacers[0] = Some(Pacer {
            port: pin.port,
            tim: 1,
            channel: 0,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        });
        let model = Model::new();
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        assert!(DshotPort::new(&model, &setup, leaked).is_none(), "{pin:?}");
        assert!(model.log().is_empty(), "{pin:?}: kein Registerzugriff");
    }

    // Zwei Ports mit demselben DMA-Kanal.
    {
        let mut pins = [None; MAX_MOTORS];
        pins[0] = Some(Pin { port: 1, num: 0 });
        pins[1] = Some(Pin { port: 2, num: 0 });
        let mut pacers = [None; MAX_PORTS];
        for (i, port) in [1u8, 2].iter().enumerate() {
            pacers[i] = Some(Pacer {
                port: *port,
                tim: if i == 0 { 1 } else { 8 },
                channel: 0,
                clock_hz: CLK,
                dma: DmaChannel {
                    controller: 1,
                    channel: 1,
                },
            });
        }
        let setup = Setup {
            pins,
            protocol: Protocol::Dshot600,
            bidirectional: false,
            pacers,
        };
        let model = Model::new();
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        assert!(
            DshotPort::new(&model, &setup, leaked).is_none(),
            "DMA-Kanal"
        );
        assert!(model.log().is_empty(), "doppelter DMA-Kanal: kein Zugriff");
    }
    // Zwei Ports mit demselben Timerkanal.
    {
        let mut pins = [None; MAX_MOTORS];
        pins[0] = Some(Pin { port: 1, num: 0 });
        pins[1] = Some(Pin { port: 2, num: 0 });
        let mut pacers = [None; MAX_PORTS];
        for (i, port) in [1u8, 2].iter().enumerate() {
            pacers[i] = Some(Pacer {
                port: *port,
                tim: 1,
                channel: 0,
                clock_hz: CLK,
                dma: DmaChannel {
                    controller: 1,
                    channel: i as u8 + 1,
                },
            });
        }
        let setup = Setup {
            pins,
            protocol: Protocol::Dshot600,
            bidirectional: false,
            pacers,
        };
        let model = Model::new();
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        assert!(
            DshotPort::new(&model, &setup, leaked).is_none(),
            "Timerkanal"
        );
        assert!(model.log().is_empty(), "doppelter Timerkanal: kein Zugriff");
    }
    // Port ohne Taktgeber.
    {
        let mut setup = setup_n(1, Protocol::Dshot600, false);
        setup.pacers[0] = None;
        let model = Model::new();
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        assert!(
            DshotPort::new(&model, &setup, leaked).is_none(),
            "ohne Taktgeber"
        );
        assert!(model.log().is_empty(), "ohne Taktgeber: kein Zugriff");
    }
    // Proshot.
    {
        let setup = setup_n(1, Protocol::Proshot1000, false);
        let model = Model::new();
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        assert!(DshotPort::new(&model, &setup, leaked).is_none(), "Proshot");
        assert!(model.log().is_empty(), "Proshot: kein Zugriff");
    }
    // Ungültige Taktgeber.
    for pacer in [
        Pacer {
            port: 1,
            tim: 2,
            channel: 0,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        },
        Pacer {
            port: 1,
            tim: 1,
            channel: 4,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        },
        Pacer {
            port: 1,
            tim: 1,
            channel: 0,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 3,
                channel: 1,
            },
        },
        Pacer {
            port: 1,
            tim: 1,
            channel: 0,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: 0,
            },
        },
        Pacer {
            port: 1,
            tim: 1,
            channel: 0,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: 9,
            },
        },
    ] {
        let mut setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
        setup.pacers[0] = Some(pacer);
        let model = Model::new();
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        assert!(
            DshotPort::new(&model, &setup, leaked).is_none(),
            "Taktgeber {pacer:?}"
        );
        assert!(model.log().is_empty(), "Taktgeber {pacer:?}: kein Zugriff");
    }
}

// ===========================================================================
// Tests gegen typische eingebauen Fehler (Mutationstests)
// ===========================================================================

#[test]
fn gif_alone_loest_keinen_interrupt_aus() {
    // DMA_EVENTS muss 0xA (TCIF|TEIF) sein. Mit 0xB wäre auch GIF (Bit 0)
    // dabei und jeder Interrupt würde bearbeitet.
    let setup = setup_b(Protocol::Dshot600, true, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    let (mut d, _ptr, _, _) = fit(&model, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let packets = [packet(100, false, true); MAX_MOTORS];
    d.write(&packets, 1000);
    model.clear_log();
    // Nur GIF (Bit 0) gesetzt, kein TCIF/TEIF.
    let shift = shift_of(dma);
    model.set(isr_of(dma), 0b0001 << shift);
    d.on_interrupt(dma);
    assert!(model.writes().is_empty(), "GIF allein darf nichts auslösen");
}

#[test]
fn interrupt_ohne_merker_tut_nichts() {
    // on_interrupt muss bei ISR = 0 früh zurückkehren (Bedingung == 0).
    // Mit == 1 würde die Prüfung fehlschlagen und der Handler weiterlaufen.
    let setup = setup_b(Protocol::Dshot600, true, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    let (mut d, _ptr, _, _) = fit(&model, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let packets = [packet(100, false, true); MAX_MOTORS];
    d.write(&packets, 1000);
    model.clear_log();
    model.set(isr_of(dma), 0);
    d.on_interrupt(dma);
    assert!(model.writes().is_empty(), "ISR = 0 darf nichts auslösen");
}

#[test]
fn dmamux_adresse_fuer_hoehere_kanaele() {
    // DMAMUX-Kanalregister: DMA1 Kanal n an DMAMUX n-1, DMA2 Kanal n an 8+n-1.
    // Je Kanal 4 Byte weiter. Fehler: + statt -, oder sub(2) statt sub(1).
    // Kanal 1 allein deckt beide Fehler nicht auf (sub(1)=sub(2)=0, +0=-0).
    for (controller, channel, mux_addr) in [
        (1u8, 2u8, MUX1_CH0 + 4),
        (1, 3, MUX1_CH0 + 8),
        (1, 8, MUX1_CH0 + 28),
        (2, 2, MUX2_CH8 + 4),
        (2, 5, MUX2_CH8 + 16),
        (2, 8, MUX2_CH8 + 28),
    ] {
        let mut setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
        setup.pacers[0] = Some(Pacer {
            port: 1,
            tim: 1,
            channel: 0,
            clock_hz: CLK,
            dma: DmaChannel {
                controller,
                channel,
            },
        });
        let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        DshotPort::new(&model, &setup, leaked).expect("Treiber");
        assert_eq!(
            model.get(mux_addr),
            42,
            "DMAMUX controller={controller} channel={channel} Adresse {mux_addr:#x}"
        );
    }
}

#[test]
fn puffer_default_ist_ueberall_null() {
    // Buffers::default() muss in output und input überall 0 stehen haben.
    let b = Buffers::default();
    for row in b.output.iter() {
        for w in row.iter() {
            assert_eq!(*w, 0, "output nicht 0");
        }
    }
    for row in b.input.iter() {
        for w in row.iter() {
            assert_eq!(*w, 0, "input nicht 0");
        }
    }
}

#[test]
fn dier_bits_fuer_alle_timer_kanaele() {
    // dma_source: Kanal 0→Bit 9, 1→Bit 10, 2→Bit 11, 3→Bit 12.
    // Fehler: 9 - channel statt 9 + channel.
    for channel in 0..4u8 {
        let mut setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
        setup.pacers[0] = Some(Pacer {
            port: 1,
            tim: 1,
            channel,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        });
        let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        let mut d = DshotPort::new(&model, &setup, leaked).expect("Treiber");
        let packets = [packet(100, false, false); MAX_MOTORS];
        d.write(&packets, 1000);
        let expected = 1u32 << (9 + u32::from(channel));
        assert_eq!(
            model.get(TIM1 + DIER),
            expected,
            "DIER für Kanal {channel}: erwartet {expected:#x}"
        );
    }
}

#[test]
fn pacer_register_fuer_alle_vier_kanaele() {
    // pacer_channel für Kanal 0..3: CCER, CCMR, CCR, CR2 müssen je Kanal
    // an der richtigen Stelle stehen. Fehler: channel & 4 statt & 3,
    // oder ch % 3 statt ch % 2 beim Preload-Bit und bei der OCxM-Position.
    for channel in 0..4u8 {
        let mut setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
        setup.pacers[0] = Some(Pacer {
            port: 1,
            tim: 1,
            channel,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        });
        let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        DshotPort::new(&model, &setup, leaked).expect("Treiber");

        let ch = u32::from(channel);
        let shift = 4 * ch;
        // CCER: CCxE (Bit 0) | CCxP (Bit 1) an Position 4*ch
        assert_eq!(
            model.get(TIM1 + CCER),
            0x3u32 << shift,
            "CCER Kanal {channel}"
        );
        // CCRx: Vergleichswert 10
        assert_eq!(
            model.get(TIM1 + CCR1 + 4 * ch),
            10,
            "CCR{} Kanal {channel}",
            ch + 1
        );
        // CR2: OISx an Bit 8+2*ch, OISxN bleibt 0
        assert_eq!(
            model.get(TIM1 + CR2),
            1u32 << (8 + 2 * ch),
            "CR2 Kanal {channel}"
        );
        // CCMR: PWM1 (OCxM = 110) und Preload (OCxPE) an der Kanalposition.
        // Kanal 0/1 in CCMR1, Kanal 2/3 in CCMR2; unterer/oberer Kanalhälfte.
        let ccmr_addr = TIM1 + CCMR1 + 4 * (ch / 2);
        let half = 8 * (ch % 2);
        let expected_ccmr = (0x6u32 << (4 + half)) | (1u32 << (3 + half));
        assert_eq!(
            model.get(ccmr_addr),
            expected_ccmr,
            "CCMR Kanal {channel} Adresse {ccmr_addr:#x}"
        );
    }
}

#[test]
fn hold_low_moder_und_portgrenze() {
    // hold_low: MODER-Bits per << an der richtigen Stelle.
    // Fehler: >> statt <<, oder >= statt > bei der Portgrenze.
    let mut pins = [None; MAX_MOTORS];
    // Pin an Port 6 (LAST_PORT) muss akzeptiert werden.
    pins[0] = Some(Pin { port: 6, num: 3 });
    // Pin an Port 7 (über LAST_PORT) muss übersprungen werden.
    pins[1] = Some(Pin { port: 7, num: 0 });
    // Pin mit num 16 (über 15) muss übersprungen werden.
    pins[2] = Some(Pin { port: 1, num: 16 });
    // Normaler Pin zum Vergleich.
    pins[3] = Some(Pin { port: 1, num: 5 });
    let setup = Setup {
        pins,
        protocol: Protocol::Dshot600,
        bidirectional: false,
        pacers: [None; MAX_PORTS],
    };
    let model = Model::new();
    DshotPort::hold_low(&model, &setup);

    // Port 6, Pin 3: MODER Bits 6-7 = 01 (Ausgang)
    let gpio6 = GPIOA + 6 * 0x400;
    assert_eq!(model.get(gpio6 + MODER) & 0xC0, 0x40, "MODER Port 6 Pin 3");
    // Port 7 darf nicht angefasst werden.
    let gpio7 = GPIOA + 7 * 0x400;
    assert_eq!(model.get(gpio7 + MODER), 0, "Port 7 unverändert");
    // Port 1, Pin 16 (ungültig) darf nicht angefasst werden;
    // Pin 5 (Bits 10-11) muss gesetzt sein.
    assert_eq!(
        model.get(GPIOB + MODER) & 0xC00,
        0x400,
        "MODER Port 1 Pin 5"
    );
    // BSRR: Pin 3 an Port 6 auf low (BR-Bit 19), Pin 5 an Port 1 auf low (BR-Bit 21)
    assert_eq!(model.get(gpio6 + BSRR), 1 << (3 + 16), "BSRR Port 6 Pin 3");
    assert_eq!(model.get(GPIOB + BSRR), 1 << (5 + 16), "BSRR Port 1 Pin 5");
}

#[test]
fn psc_wird_an_richtiger_adresse_geschrieben() {
    // TIM_PSC muss 0x28 sein. Der Test prüft das Schreibprotokoll,
    // nicht eine eigene Konstante, die denselben Fehler haben könnte.
    let setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    let leaked: &'static mut Buffers = Box::leak(Box::default());
    DshotPort::new(&model, &setup, leaked).expect("Treiber");
    // PSC (Offset 0x28) muss geschrieben worden sein, mit Wert 0.
    let psc_addr = TIM1 + 0x28;
    let found = model.writes().iter().any(|&(addr, _)| addr == psc_addr);
    assert!(found, "PSC bei {psc_addr:#x} wurde nicht geschrieben");
    assert_eq!(model.get(psc_addr), 0, "PSC-Wert");
    // Kein Schreibzugriff darf bei TIM1 + 0x29 landen (um ein Bit verschoben).
    let wrong_addr = TIM1 + 0x29;
    let wrong = model.writes().iter().any(|&(addr, _)| addr == wrong_addr);
    assert!(
        !wrong,
        "Schreibzugriff auf falsche PSC-Adresse {wrong_addr:#x}"
    );
}

#[test]
fn output_pending_bleibt_false_nach_fehlgeschlagener_reinit() {
    // Nach TEIF mit anschliessend fehlgeschlagenem switch_to_output muss
    // output_pending false bleiben. Sonst würde ein späterer TCIF fälschlich
    // den Wechsel zum Empfang auslösen (C: bbCheckLastFrame/bbDMAIrqHandler).
    let refuse = Rc::new(Cell::new(false));
    let setup = setup_b(Protocol::Dshot600, true, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::clone(&refuse)));
    let (mut d, _ptr, _, _) = fit(&model, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let ccr = ccr_of(dma);
    let packets = [packet(100, false, true); MAX_MOTORS];

    d.write(&packets, 1000);
    // Übertragungsfehler: reinit_required = true
    fail_transfer(&model, dma);
    d.on_interrupt(dma);
    // Kanal hält nicht an: switch_to_output schlägt fehl, continue überspringt
    // das-setzen von output_pending = true weiter unten in write().
    refuse.set(true);
    d.write(&packets, 1030);
    assert_eq!(d.failures(), 1, "Fehler gezählt");
    refuse.set(false);
    model.clear_log();
    // Jetzt ein TCIF (als wäre die Ausgabe fertig). Da output_pending false
    // ist, muss on_interrupt nach dem Merker-Bedienen früh zurückkehren.
    complete(&model, dma);
    d.on_interrupt(dma);
    // Der Kanal darf nicht auf Empfang umgeschaltet worden sein.
    assert_eq!(
        model.get(ccr) & !1,
        OUT_CCR & !1,
        "CCR unverändert (kein Wechsel zum Empfang)"
    );
    assert_eq!(
        model.get(ccr + 8),
        GPIOB + BSRR,
        "CPAR bleibt BSRR (Ausgabe)"
    );
}

#[test]
fn dier_behalt_fremde_bits_beim_wechsel_zum_empfang() {
    // on_interrupt schaltet nach abgeschlossener Ausgabe auf Empfang und
    // setzt die DMA-Anforderung mit modify(DIER, 0, source). Ein Fehler
    // modify(DIER, 1, source) würde Bit 0 (UIE) löschen.
    let setup = setup_b(Protocol::Dshot600, true, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    let (mut d, _ptr, _, _) = fit(&model, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let packets = [packet(100, false, true); MAX_MOTORS];

    d.write(&packets, 1000);
    // Fremdes Bit 0 (UIE) in DIER setzen, das bleiben muss.
    model.set(TIM1 + DIER, (1 << 9) | 1);
    complete(&model, dma);
    d.on_interrupt(dma);
    // Nach dem Wechsel zum Empfang: Bit 9 (CC1DE) an, Bit 0 (UIE) unverändert an.
    assert_eq!(
        model.get(TIM1 + DIER),
        (1 << 9) | 1,
        "DIER nach Wechsel zum Empfang"
    );
}

// ===========================================================================
// Grenzwerttests für die in T-1790 gemeldeten, bisher unbemerkten Fehler.
// Jeder Test benennt die Stelle, die er absichert.
// ===========================================================================

#[test]
fn dma_kanalregister_aller_kanaele_an_richtiger_adresse() {
    // dshot_port.rs:123 (ccr): CCR, CNDTR, CPAR und CMAR liegen je Kanal
    // 0x14 weiter (DMA_Channel_TypeDef, stm32g474xx.h:391-397). Ein
    // Schritt von 0x15 statt 0x14 legt ab Kanal 2 alles falsch ab; Kanal 1
    // allein deckt das nicht auf.
    for controller in [1u8, 2] {
        for channel in 1u8..=8 {
            let mut setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
            setup.pacers[0] = Some(Pacer {
                port: 1,
                tim: 1,
                channel: 0,
                clock_hz: CLK,
                dma: DmaChannel {
                    controller,
                    channel,
                },
            });
            let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
            let leaked: &'static mut Buffers = Box::leak(Box::default());
            let out0 = leaked.output[0].as_ptr() as u32;
            DshotPort::new(&model, &setup, leaked).expect("Treiber");
            let base = if controller == 1 { DMA1_CH1 } else { DMA2_CH1 };
            let ccr = base + 0x14 * u32::from(channel - 1);
            let text = format!("DMA{controller} Kanal {channel}");
            assert_eq!(model.get(ccr), OUT_CCR, "{text}: CCR bei {ccr:#010x}");
            assert_eq!(model.get(ccr + 4), 51, "{text}: CNDTR");
            assert_eq!(model.get(ccr + 8), GPIOB + BSRR, "{text}: CPAR");
            assert_eq!(model.get(ccr + 12), out0, "{text}: CMAR");
        }
    }
}

#[test]
fn pa10_und_pa15_sind_erlaubt() {
    // dshot_port.rs:318 (forbidden): Gesperrt sind nur PA11 bis PA14 (USB
    // und SWD). PA10 darunter und PA15 darüber müssen erlaubt bleiben; ein
    // Bereich 11..=15 würde PA15 fälschlich ablehnen. Der bestehende Test
    // prüft nur die Ablehnung von PA11..PA14, nicht die Annahme der
    // Nachbarpins.
    for num in [10u8, 15] {
        let mut setup = setup_b(Protocol::Dshot600, false, &[(0, num)]);
        setup.pacers[0] = Some(Pacer {
            port: 0,
            tim: 1,
            channel: 0,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        });
        let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        let pair = 2 * u32::from(num);
        DshotPort::hold_low(&model, &setup);
        assert_eq!(
            model.get(GPIOA + MODER) & (3 << pair),
            1 << pair,
            "PA{num}: hold_low muss den Pin als Ausgang setzen"
        );
        assert_eq!(
            model.get(GPIOA + BSRR),
            1 << (u32::from(num) + 16),
            "PA{num}: hold_low muss den Pin auf low legen"
        );
        DshotPort::new(&model, &setup, leaked).expect("PA10 und PA15 muessen erlaubt sein");
        assert_eq!(
            model.get(GPIOA + MODER) & (3 << pair),
            1 << pair,
            "PA{num}: new muss den Pin als Ausgang lassen"
        );
        assert_eq!(model.get(RCC_AHB2ENR) & 1, 1, "PA{num}: Takt GPIOA an");
    }
}

#[test]
fn cr2_oisn_bits_trotz_vorbelegter_fremder_bits() {
    // dshot_port.rs:404 (pacer_channel): OISx steht bei Bit 8 + 2*ch, OISxN
    // bei Bit 9 + 2*ch (stm32g474xx.h:15137-15146). Ausgehend von CR2 = 0
    // fällt ein falscher Schritt (9 + 3*ch) beim Löschen nicht auf, weil
    // das Löschen auf 0 wirkungslos ist. Darum ist CR2 hier mit fremden
    // Bits vorbelegt.
    for channel in 0..4u8 {
        let mut setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
        setup.pacers[0] = Some(Pacer {
            port: 1,
            tim: 1,
            channel,
            clock_hz: CLK,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        });
        let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
        // Gemischtes Muster: Gesetzte wie gelöschte Fremd-Bits müssen
        // erhalten bleiben, nur OISx/OISxN des Kanals ändern sich.
        model.set(TIM1 + CR2, 0xAAAA_AAAA);
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        DshotPort::new(&model, &setup, leaked).expect("Treiber");
        let ch = u32::from(channel);
        let ois = 1u32 << (8 + 2 * ch);
        let oisn = 1u32 << (9 + 2 * ch);
        let expected = (0xAAAA_AAAAu32 & !(ois | oisn)) | ois;
        assert_eq!(model.get(TIM1 + CR2), expected, "CR2 für Kanal {channel}");
    }
}

#[test]
fn ahb2enr_fremde_taktbits_bleiben_stehen() {
    // dshot_port.rs:467 (hold_low) und :601 (new): Das Einschalten des
    // Port-Takts muss mit Löschmaske 0 erfolgen. Eine Löschmaske 1 würde
    // GPIOAEN (Bit 0) löschen, sobald ein anderer Port drankommt.
    let setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    model.set(RCC_AHB2ENR, 0xFFFF_FFFF);
    let leaked: &'static mut Buffers = Box::leak(Box::default());
    DshotPort::hold_low(&model, &setup);
    assert_eq!(
        model.get(RCC_AHB2ENR),
        0xFFFF_FFFF,
        "hold_low löscht fremde Taktbits"
    );
    DshotPort::new(&model, &setup, leaked).expect("Treiber");
    assert_eq!(
        model.get(RCC_AHB2ENR),
        0xFFFF_FFFF,
        "new löscht fremde Taktbits"
    );
}

#[test]
fn ruhepegel_bsrr_nach_new_auch_fuer_hoehere_pins() {
    // dshot_port.rs:579/581 (new): Ruhepegel mit Telemetrie als BS-Bit
    // (1 << pin), ohne als BR-Bit (1 << (pin + 16)). Bei Pin 0 ist
    // 1 >> 0 == 1 << 0, darum decken die bisherigen Tests (Pin 0) ein
    // >> statt << nicht auf.
    for (bidir, num, expected) in [
        (true, 5u8, 1u32 << 5),
        (true, 15u8, 1u32 << 15),
        (false, 5u8, 1u32 << 21),
        (false, 15u8, 1u32 << 31),
    ] {
        let setup = setup_b(Protocol::Dshot600, bidir, &[(1, num)]);
        let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        DshotPort::new(&model, &setup, leaked).expect("Treiber");
        assert_eq!(
            model.get(GPIOB + BSRR),
            expected,
            "bidir={bidir} Pin {num}: Ruhepegel"
        );
    }
}

#[test]
fn ausgabepuffer_stimmt_schon_nach_new() {
    // dshot_port.rs:668 (new): new() stellt je Symbolgruppe das mittlere
    // Wort auf 0 (C: bbOutputDataInit). write() löscht diese Wörter vor
    // dem Setzen nochmals, darum bliebe ein *w = 1 statt *w = 0 in new()
    // in den bisherigen Tests unsichtbar. Der Pufferzustand nach new()
    // entspricht einem Paket aus lauter Eins-Bits (kein Mittelwort wird
    // gesetzt).
    for bidir in [false, true] {
        for n in 1..=4usize {
            let setup = setup_n(n, Protocol::Dshot600, bidir);
            let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
            let (_d, ptr, _, _) = fit(&model, &setup);
            let packets = [0xFFFFu16; MAX_MOTORS];
            let text = format!("nach new: n={n} bidir={bidir}");
            check_words(&setup, &packets, ptr, &text);
        }
    }
}

#[test]
fn ifcr_loescht_merker_auch_bei_hoeheren_kanaelen() {
    // dshot_port.rs:979 (switch_to_output) und :925 (on_interrupt): Die
    // Kanalmerker werden mit DMA_FLAGS << shift gelöscht. Bei Kanal 1 ist
    // shift = 0, darum decken die bisherigen Tests ein >> statt << nicht
    // auf.
    for channel in [2u8, 8] {
        let dma = DmaChannel {
            controller: 1,
            channel,
        };
        let shift = shift_of(dma);
        let mut setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
        setup.pacers[0] = Some(Pacer {
            port: 1,
            tim: 1,
            channel: 0,
            clock_hz: CLK,
            dma,
        });
        // (a) new() endet mit switch_to_output und muss die vorher
        // gesetzten Merker genau dieses Kanals löschen, alle anderen
        // stehen lassen. Gemischtes Muster, damit auch gelöschte
        // Fremd-Bits geprüft sind.
        let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
        model.set(DMA1_ISR, 0xAAAA_AAAA);
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        DshotPort::new(&model, &setup, leaked).expect("Treiber");
        let expected = 0xAAAA_AAAAu32 & !(0xEu32 << shift);
        assert_eq!(
            model.get(DMA1_ISR),
            expected,
            "Kanal {channel}: Merker nach new"
        );
        // (b) on_interrupt nach abgeschlossener Ausgabe räumt ebenso ab.
        let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
        let (mut d, _ptr, _, _) = fit(&model, &setup);
        let packets = [packet(100, false, false); MAX_MOTORS];
        d.write(&packets, 1000);
        complete(&model, dma);
        d.on_interrupt(dma);
        assert_eq!(
            model.get(DMA1_ISR) & (0xFu32 << shift),
            0,
            "Kanal {channel}: Merker nach Interrupt"
        );
    }
}

#[test]
fn write_nach_abbruch_meldet_den_empfang_ab() {
    // dshot_port.rs:981 (switch_to_output): Der Wechsel zur Ausgabe meldet
    // den Empfang ab (telemetry_pending = false, C: bbDMAWaitStopped).
    // Nach einem zeitüberschrittenen Empfang und dem nächsten write darf
    // ready(0) sofort true sein; bliebe der Merker stehen (false -> true),
    // liefe die Wartezeit erneut ab und zählte einen zweiten Fehler.
    let setup = setup_b(Protocol::Dshot600, true, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    let (mut d, ptr, _, _) = fit(&model, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let packets = [packet(100, false, true); MAX_MOTORS];

    d.write(&packets, 1000);
    complete(&model, dma);
    d.on_interrupt(dma);
    assert!(!d.ready(0), "Empfang läuft noch");
    let mut waited = 0u32;
    while !d.ready(waited) {
        waited += 1;
        assert!(waited < 1000, "ready kommt nicht zur Ruhe");
    }
    assert!(d.reply(0).is_none(), "Empfang abgebrochen");
    d.write(&packets, 2000);
    assert_eq!(d.failures(), 1, "ein abgebrochener Empfang");
    assert!(d.ready(0), "nach write läuft kein Empfang mehr");
    // Danach geht es normal weiter, ohne einen zweiten Fehler zu zählen.
    complete(&model, dma);
    d.on_interrupt(dma);
    assert!(!d.ready(0), "neuer Empfang läuft");
    fill_input(ptr, 0, escape_samples(0x45, 0));
    complete(&model, dma);
    d.on_interrupt(dma);
    assert!(d.ready(0), "Empfang fertig");
    let (werte, bit) = d.reply(0).expect("Antwort");
    let mut decoder = Decoder::default();
    assert_eq!(decoder.decode(3000, werte, bit), 0x45, "Rohwert");
    d.write(&packets, 3000);
    assert_eq!(d.failures(), 1, "kein zweiter Fehler");
}

#[test]
fn tim_dier_cc1de_gegen_den_header() {
    // regs.rs:179: TIM_DIER_CC1DE liegt bei Bit 9 (stm32g474xx.h:14778).
    // Der Treiber rechnet die DIER-Bits derzeit in dma_source selbst und
    // benutzt die Konstante nicht, darum steht der Vergleich gegen den
    // Header hier direkt.
    assert_eq!(bf_hal_g4::regs::TIM_DIER_CC1DE, 1 << 9);
}

/// Reste einer früheren Belegung verschwinden, auch das vierte Modusbit:
/// Bit 16 im unteren, Bit 24 im oberen Kanal. C: `TIM_CCMR1_OC1M_Msk` und
/// `TIM_CCMR1_OC2M_Msk` (stm32g474xx.h:14916,14941)
#[test]
fn viertes_modusbit_wird_geloescht() {
    for channel in 0..4u8 {
        let mut setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
        if let Some(p) = setup.pacers[0].as_mut() {
            p.tim = 1;
            p.channel = channel;
        }
        let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
        let ccmr = TIM1 + CCMR1 + 4 * (u32::from(channel) / 2);
        model.set(ccmr, 0x0110_7373);
        let leaked: &'static mut Buffers = Box::leak(Box::default());
        DshotPort::new(&model, &setup, leaked).expect("Treiber");
        let expected = if channel % 2 == 0 {
            0x0110_7368
        } else {
            0x0010_6873
        };
        assert_eq!(model.get(ccmr), expected, "Kanal {channel}");
    }
}

/// Gegenprüfung T-5790: Das Anforderungsfeld im DMAMUX-Kanalregister ist
/// 8 Bit breit (DMAMUX_CxCR_DMAREQ_ID = 0xFF, stm32g474xx.h:3488-3498), und
/// C löscht es beim Routing ganz: `MODIFY_REG(CxCR, DMAMUX_CxCR_DMAREQ_ID,
/// Anforderung)` in LL_DMA_SetPeriphRequest (stm32g4xx_ll_dma.h:1434).
/// Ein Rest aus einer früheren Belegung (Anforderung ab 128, Bit 7) muss
/// verschwinden; die Bits über dem Feld (SOIE ab Bit 8) bleiben stehen.
#[test]
fn dmamux_loescht_das_ganze_anforderungsfeld() {
    let setup = setup_b(Protocol::Dshot600, false, &[(1, 0)]);
    let model = Model::with_hook(dma_hook(Rc::new(Cell::new(false))));
    // Frühere Belegung: Bit 7 des Anforderungsfelds gesetzt, dazu SOIE
    // (Bit 8), das unverändert bleiben muss.
    model.set(MUX1_CH0, 0x80 | 0x100);
    let leaked: &'static mut Buffers = Box::leak(Box::default());
    DshotPort::new(&model, &setup, leaked).expect("Treiber");
    // C rechnet: (0x180 & !0xFF) | 42 = 0x12A.
    assert_eq!(
        model.get(MUX1_CH0),
        0x100 | 42,
        "Anforderungsfeld muss ganz gelöscht werden"
    );
}
