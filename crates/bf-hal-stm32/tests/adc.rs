// SPDX-License-Identifier: GPL-3.0-or-later
//! Analogwandler gegen ein Registermodell nach RM0090, Kapitel 13 und 10.

use bf_hal_stm32::adc::{channel, dma_stream, factory_calibration, Adc, Calibration};
use bf_hal_stm32::gpio::Pin;
use bf_hal_stm32::mmio::Mmio;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

const ADC1: u32 = 0x4001_2000;
const DMA2: u32 = 0x4002_6400;
const EN: u32 = 1;

#[derive(Default)]
struct Chip {
    regs: RefCell<HashMap<u32, u32>>,
    log: RefCell<Vec<(u32, u32)>>,
    /// EN lässt sich nicht löschen
    stuck: Cell<bool>,
}

impl Chip {
    fn get(&self, addr: u32) -> u32 {
        self.regs.borrow().get(&addr).copied().unwrap_or(0)
    }
    fn set(&self, addr: u32, value: u32) {
        self.regs.borrow_mut().insert(addr, value);
    }
    fn stream(&self, n: u32, offset: u32) -> u32 {
        self.get(DMA2 + 0x10 + 0x18 * n + offset)
    }
}

impl Mmio for Chip {
    fn read(&self, addr: u32) -> u32 {
        self.get(addr)
    }
    fn write(&self, addr: u32, value: u32) {
        self.log.borrow_mut().push((addr, value));
        let is_adc_sr = (ADC1..ADC1 + 0x300).contains(&addr) && addr & 0xFF == 0;
        let is_cr =
            (DMA2 + 0x10..DMA2 + 0xD0).contains(&addr) && (addr - DMA2 - 0x10).is_multiple_of(0x18);
        if is_adc_sr {
            self.set(addr, self.get(addr) & value);
        } else if is_cr && self.stuck.get() {
            self.set(addr, value | EN);
        } else {
            self.set(addr, value);
        }
    }
    fn read8(&self, addr: u32) -> u8 {
        self.get(addr) as u8
    }
    fn write8(&self, addr: u32, value: u8) {
        self.set(addr, value.into());
    }
}

fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

#[test]
fn channels_and_streams() {
    // Datenblatt STM32F405, Tabelle 7
    let want = [
        (pin(0, 0), 0, true),
        (pin(0, 3), 3, true),
        (pin(0, 4), 4, false),
        (pin(0, 7), 7, false),
        (pin(1, 0), 8, false),
        (pin(1, 1), 9, false),
        (pin(2, 0), 10, true),
        (pin(2, 3), 13, true),
        (pin(2, 4), 14, false),
        (pin(2, 5), 15, false),
    ];
    for (p, c, adc3) in want {
        assert_eq!(channel(p, 1), Some(c));
        assert_eq!(channel(p, 2), Some(c));
        assert_eq!(channel(p, 3), adc3.then_some(c));
        assert_eq!((channel(p, 0), channel(p, 4)), (None, None));
    }
    for p in [pin(0, 8), pin(1, 2), pin(2, 6), pin(3, 0), pin(5, 3)] {
        assert_eq!(channel(p, 1), None);
    }
    // RM0090, Tabelle 43
    assert_eq!(dma_stream(1, 0), Some((0, 0)));
    assert_eq!(dma_stream(1, 1), Some((4, 0)));
    assert_eq!(dma_stream(2, 0), Some((2, 1)));
    assert_eq!(dma_stream(2, 1), Some((3, 1)));
    assert_eq!(dma_stream(3, 0), Some((0, 2)));
    assert_eq!(dma_stream(3, 1), Some((1, 2)));
    assert_eq!(
        [
            dma_stream(0, 0),
            dma_stream(1, 2),
            dma_stream(1, -1),
            dma_stream(4, 0)
        ],
        [None; 4]
    );
}

#[test]
fn start_on_adc1() {
    let chip = Chip::default();
    let settled = Cell::new(false);
    let adc = Adc::start(&chip, 1, (0, 0), &[13, 12, 10], 0x2000_0100, || {
        // Zu diesem Zeitpunkt sind Wandler und DMA bereit, die Messung läuft noch nicht.
        assert_eq!(chip.get(ADC1 + 0x08), 0x303);
        assert_eq!(chip.stream(0, 0) & EN, EN);
        settled.set(true);
    });
    assert!(adc.is_some() && settled.get());
    assert_eq!(chip.get(0x4002_3830), 1 << 22);
    assert_eq!(chip.get(0x4002_3844), 1 << 8);
    assert_eq!(chip.get(0x4001_2304), 1 << 23 | 3 << 16);
    assert_eq!(chip.get(ADC1 + 0x04), 1 << 8, "SCAN, 12 Bit");
    assert_eq!(chip.get(ADC1 + 0x08), 1 << 30 | 0x303);
    assert_eq!(chip.get(ADC1 + 0x34), 13 | 12 << 5 | 10 << 10);
    assert_eq!(chip.get(ADC1 + 0x2C), 2 << 20);
    assert_eq!(chip.get(ADC1 + 0x38), 1 << 20 | 17 << 10 | 16 << 15);
    // 480 Takte für 10, 12, 13, 16, 17
    let longest = |c: u32| 7 << (3 * (c - 10));
    assert_eq!(
        chip.get(ADC1 + 0x0C),
        longest(10) | longest(12) | longest(13) | longest(16) | longest(17)
    );
    // Kanal 0, hohe Priorität, 16 Bit, Speicher zählt, im Kreis
    assert_eq!(
        chip.stream(0, 0),
        2 << 16 | 1 << 13 | 1 << 11 | 1 << 10 | 1 << 8 | EN
    );
    assert_eq!(chip.stream(0, 4), 3);
    assert_eq!(chip.stream(0, 8), 0x4001_204C);
    assert_eq!(chip.stream(0, 0xC), 0x2000_0100);
    assert_eq!(chip.get(DMA2 + 8), 0x3D);
}

#[test]
fn start_on_other_devices() {
    let chip = Chip::default();
    assert!(Adc::start(&chip, 3, (1, 2), &[3], 0x2000_0000, || ()).is_some());
    let adc3 = ADC1 + 0x200;
    assert_eq!(chip.get(0x4002_3844), 1 << 8 | 1 << 10);
    // Ein einzelner Kanal: Der Speicherzeiger bleibt stehen.
    assert_eq!(
        chip.stream(1, 0),
        2 << 25 | 2 << 16 | 1 << 13 | 1 << 11 | 1 << 8 | EN
    );
    assert_eq!(chip.stream(1, 8), adc3 + 0x4C);
    assert_eq!(chip.get(DMA2 + 8), 0x3D << 6);
    assert_eq!(chip.get(adc3 + 0x10), 7 << 9);
    assert_eq!(chip.get(adc3 + 0x08), 1 << 30 | 0x303);
    assert_eq!(chip.get(ADC1 + 0x08), 1, "ADC1 nur für die internen Werte");

    let chip = Chip::default();
    assert!(Adc::start(&chip, 1, (4, 0), &[0, 1], 0x2000_0000, || ()).is_some());
    assert_eq!(chip.get(DMA2 + 0xC), 0x3D, "Strom 4 in HIFCR");

    let chip = Chip::default();
    assert!(Adc::start(&chip, 1, (0, 0), &[], 0, || ()).is_some());
    assert_eq!(chip.get(ADC1 + 0x08), 1);
    assert_eq!(chip.stream(0, 0), 0);
}

#[test]
fn refuses_bad_arguments() {
    let start = |device, dma, channels: &[u8]| {
        Adc::start(Chip::default(), device, dma, channels, 0, || ()).is_some()
    };
    assert!(start(1, (0, 0), &[1, 2, 3, 4]));
    assert!(!start(0, (0, 0), &[1]));
    assert!(!start(4, (0, 0), &[1]));
    assert!(!start(1, (8, 0), &[1]));
    assert!(!start(1, (0, 8), &[1]));
    assert!(!start(1, (0, 0), &[1, 2, 3, 4, 5]));
    assert!(!start(1, (0, 0), &[16]));
    let chip = Chip::default();
    chip.stuck.set(true);
    assert!(Adc::start(&chip, 1, (0, 0), &[1], 0, || ()).is_none());
}

#[test]
fn internal_channels() {
    let chip = Chip::default();
    let mut adc = Adc::start(&chip, 1, (0, 0), &[13], 0, || ()).unwrap();
    assert!(!adc.internal_busy());
    chip.set(ADC1, 0x3F);
    adc.start_internal();
    assert_eq!(chip.get(ADC1), 0x3B, "nur JEOC gelöscht");
    assert_eq!(chip.get(ADC1 + 8) & 1 << 22, 1 << 22);
    assert!(adc.internal_busy());
    chip.set(ADC1, 1 << 2);
    chip.set(ADC1 + 0x3C, 1500);
    chip.set(ADC1 + 0x40, 950);
    assert!(!adc.internal_busy());
    chip.set(ADC1, 0);
    assert!(!adc.internal_busy());
    assert_eq!(adc.internal(), (1500, 950));

    chip.set(0x1FFF_7A28, 0x05DC_1234);
    chip.set(0x1FFF_7A2C, 0x04B0_03A2);
    assert_eq!(
        factory_calibration(&chip),
        Calibration {
            vrefint: 1500,
            temperature_30: 930,
            temperature_110: 1200
        }
    );
}

#[test]
fn overrun_restarts() {
    let chip = Chip::default();
    let mut adc = Adc::start(&chip, 1, (0, 0), &[13, 12], 0x2000_0000, || ()).unwrap();
    chip.log.borrow_mut().clear();
    adc.supervise();
    assert!(chip.log.borrow().is_empty());
    assert_eq!(adc.overruns, 0);

    chip.set(ADC1, 1 << 5 | 1 << 2);
    chip.set(ADC1 + 8, 0x303);
    adc.supervise();
    assert_eq!(adc.overruns, 1);
    assert_eq!(chip.get(ADC1), 1 << 2);
    assert_eq!(chip.get(ADC1 + 8), 1 << 30 | 0x303);
    assert_eq!(chip.stream(0, 4), 2);
    // Reihenfolge: DMA-Bit aus, Strom neu, Merker löschen, DMA-Bit an, Start
    let log = chip.log.borrow();
    let at = |addr: u32, value: u32| {
        log.iter()
            .position(|e| *e == (addr, value))
            .unwrap_or_else(|| panic!("{addr:x} {value:x}"))
    };
    let order = [
        at(ADC1 + 8, 0x203),
        at(DMA2 + 0x14, 2),
        at(ADC1, !(1 << 5)),
        at(ADC1 + 8, 0x303),
        at(ADC1 + 8, 1 << 30 | 0x303),
    ];
    assert!(order.is_sorted(), "{order:?}");
}

/// Nach `stop` ist der Strom frei und kein Wandler fordert ihn mehr an, auch wenn EN hängt.
#[test]
fn stop_releases_the_stream() {
    for (device, stream, nr) in [(1u8, 0u8, 0u32), (1, 4, 4), (2, 2, 2), (3, 1, 1)] {
        let base = ADC1 + 0x100 * (u32::from(device) - 1);
        let chip = Chip::default();
        let adc = Adc::start(&chip, device, (stream, 0), &[13, 12], 0x2000_0000, || ()).unwrap();
        assert_eq!(chip.stream(nr, 0) & EN, EN);
        chip.log.borrow_mut().clear();
        adc.stop();
        assert_eq!(chip.stream(nr, 0), 0, "ADC{device} Strom {stream}");
        assert_eq!(chip.get(base + 8), 0, "ADC{device}");
        assert_eq!(chip.get(ADC1 + 8), 0, "interne Messung");
        // Zuerst der Wandler, dann der Strom
        assert_eq!(chip.log.borrow()[0], (base + 8, 0));
        assert_eq!(chip.log.borrow()[1], (DMA2 + 0x10 + 0x18 * nr, 0));
    }
    // Ohne Eingänge gehört kein Strom dem Wandler; er bleibt unberührt.
    let chip = Chip::default();
    let adc = Adc::start(&chip, 1, (0, 0), &[], 0, || ()).unwrap();
    chip.set(DMA2 + 0x10, 0x55);
    adc.stop();
    assert_eq!((chip.stream(0, 0), chip.get(ADC1 + 8)), (0x55, 0));

    let chip = Chip::default();
    let adc = Adc::start(&chip, 1, (0, 0), &[13], 0, || ()).unwrap();
    chip.stuck.set(true);
    adc.stop();
    assert_eq!(chip.get(ADC1 + 8), 0);
}
