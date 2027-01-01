// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/adc_stm32f4xx.c
//! Analogwandler der STM32F4: bis zu vier Eingänge laufen ohne CPU im Kreis über DMA2 in einen Puffer.
//! Interne Spannungsreferenz und Temperatur werden dazwischen einzeln auf ADC1 gemessen.

use crate::gpio::Pin;
use crate::mmio::Mmio;

const RCC_AHB1ENR: u32 = 0x4002_3830;
const RCC_APB2ENR: u32 = 0x4002_3844;
const AHB1ENR_DMA2: u32 = 1 << 22;

const ADC_BASE: u32 = 0x4001_2000;
const ADC_CCR: u32 = 0x4001_2304;
/// Teiler 8: 10,5 MHz bei 84 MHz auf APB2
const CCR_ADCPRE_DIV8: u32 = 3 << 16;
const CCR_TSVREFE: u32 = 1 << 23;

const SR: u32 = 0x00;
const CR1: u32 = 0x04;
const CR2: u32 = 0x08;
const SMPR1: u32 = 0x0C;
const SMPR2: u32 = 0x10;
const SQR1: u32 = 0x2C;
const SQR2: u32 = 0x30;
const SQR3: u32 = 0x34;
const JSQR: u32 = 0x38;
const JDR1: u32 = 0x3C;
const JDR2: u32 = 0x40;
const DR: u32 = 0x4C;

const SR_JEOC: u32 = 1 << 2;
const SR_OVR: u32 = 1 << 5;
const CR1_SCAN: u32 = 1 << 8;
const CR2_ADON: u32 = 1 << 0;
const CR2_CONT: u32 = 1 << 1;
const CR2_DMA: u32 = 1 << 8;
const CR2_DDS: u32 = 1 << 9;
const CR2_JSWSTART: u32 = 1 << 22;
const CR2_SWSTART: u32 = 1 << 30;

/// Interne Eingänge an ADC1, gültig für F405 und F411
const CHANNEL_TEMPERATURE: u32 = 16;
const CHANNEL_VREFINT: u32 = 17;

const DMA2: u32 = 0x4002_6400;
const DMA_CR_EN: u32 = 1 << 0;
const DMA_CR_CIRC: u32 = 1 << 8;
const DMA_CR_MINC: u32 = 1 << 10;
const DMA_CR_PSIZE_16: u32 = 1 << 11;
const DMA_CR_MSIZE_16: u32 = 1 << 13;
const DMA_CR_PL_HIGH: u32 = 2 << 16;

/// Kalibrierwerte des Herstellers, je 16 Bit. C: `VREFINT_CAL_ADDR`, `TS_CAL1_ADDR`, `TS_CAL2_ADDR`
const CAL_VREFINT_WORD: u32 = 0x1FFF_7A28;
const CAL_TEMPERATURE_WORD: u32 = 0x1FFF_7A2C;

/// Eingänge im Kreis. C: `ADC_EXTERNAL_COUNT`
pub const INPUTS: usize = 4;

/// Abfragen, bis ein DMA-Strom steht; ein laufender Transfer dauert höchstens einige Takte.
const STOP_POLLS: u32 = 10_000;

/// Kanal von `pin` an Wandler `device` (1..3); `None`: Der Pin hat dort keinen Eingang.
/// C: `adcTagMap` in src/platform/STM32/adc_stm32f4xx.c:77
pub fn channel(pin: Pin, device: u8) -> Option<u8> {
    let (channel, on_adc3) = match (pin.port, pin.num) {
        (0, n @ 0..=3) => (n, true),
        (0, n @ 4..=7) => (n, false),
        (1, n @ 0..=1) => (8 + n, false),
        (2, n @ 0..=3) => (10 + n, true),
        (2, n @ 4..=5) => (10 + n, false),
        _ => return None,
    };
    match device {
        1 | 2 => Some(channel),
        3 if on_adc3 => Some(channel),
        _ => None,
    }
}

/// Strom von DMA2 und Anforderungskanal für Wandler `device` und Einstellung `opt`.
/// C: `dmaPeripheralMapping` in src/platform/STM32/dma_reqmap_mcu.c, Teil STM32F4
pub fn dma_stream(device: u8, opt: i8) -> Option<(u8, u8)> {
    Some(match (device, opt) {
        (1, 0) => (0, 0),
        (1, 1) => (4, 0),
        (2, 0) => (2, 1),
        (2, 1) => (3, 1),
        (3, 0) => (0, 2),
        (3, 1) => (1, 2),
        _ => return None,
    })
}

/// Kalibrierwerte von Referenz und Temperatursensor (30 °C und 110 °C)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Calibration {
    pub vrefint: u16,
    pub temperature_30: u16,
    pub temperature_110: u16,
}

/// Liest die Werte aus dem Systemspeicher.
pub fn factory_calibration(mmio: &impl Mmio) -> Calibration {
    let temperature = mmio.read(CAL_TEMPERATURE_WORD);
    Calibration {
        vrefint: (mmio.read(CAL_VREFINT_WORD) >> 16) as u16,
        temperature_30: temperature as u16,
        temperature_110: (temperature >> 16) as u16,
    }
}

/// Wandler mit bis zu [`INPUTS`] Eingängen und den internen Messungen auf ADC1.
pub struct Adc<M> {
    mmio: M,
    device: u8,
    stream: u8,
    dma_channel: u8,
    /// Adresse des Puffers mit [`INPUTS`] Werten zu 16 Bit
    buffer: u32,
    count: u8,
    internal_running: bool,
    /// Neustarts, weil der DMA einen Wert verpasst hat
    pub overruns: u32,
}

impl<M: Mmio> Adc<M> {
    /// Startet die laufende Messung. `channels` landen in dieser Reihenfolge ab `buffer`; der Puffer muss im SRAM
    /// liegen (nicht CCM) und so lange leben wie der Wandler. Ohne Kanäle laufen nur die internen Messungen.
    /// `settle` wartet mindestens 10 µs, bis Wandler und Referenz bereit sind.
    ///
    /// C: `adcInit`
    pub fn start(
        mmio: M,
        device: u8,
        dma: (u8, u8),
        channels: &[u8],
        buffer: u32,
        settle: impl FnOnce(),
    ) -> Option<Self> {
        if !(1..=3).contains(&device)
            || dma.0 > 7
            || dma.1 > 7
            || channels.len() > INPUTS
            || channels.iter().any(|c| *c > 15)
        {
            return None;
        }
        let adc = Self {
            mmio,
            device,
            stream: dma.0,
            dma_channel: dma.1,
            buffer,
            count: channels.len() as u8,
            internal_running: false,
            overruns: 0,
        };
        let internal_only = adc.count == 0 || device != 1;
        let m = &adc.mmio;
        m.modify(RCC_AHB1ENR, 0, AHB1ENR_DMA2);
        let mut clocks = 1 << 8;
        if adc.count > 0 {
            clocks |= 1 << (7 + device);
        }
        m.modify(RCC_APB2ENR, 0, clocks);
        m.write(ADC_CCR, CCR_ADCPRE_DIV8 | CCR_TSVREFE);

        if internal_only {
            m.write(ADC_BASE + CR1, CR1_SCAN);
            m.write(ADC_BASE + CR2, CR2_ADON);
        }
        // Zwei Messungen: mit JL = 1 zählen die Plätze 3 und 4; das Ergebnis des ersten steht in JDR1.
        m.write(
            ADC_BASE + JSQR,
            1 << 20 | CHANNEL_VREFINT << 10 | CHANNEL_TEMPERATURE << 15,
        );
        adc.sample_longest(ADC_BASE, CHANNEL_VREFINT);
        adc.sample_longest(ADC_BASE, CHANNEL_TEMPERATURE);

        if adc.count > 0 {
            let base = adc.base();
            m.write(base + CR2, 0);
            m.write(base + CR1, CR1_SCAN);
            let mut sequence = 0;
            for (i, c) in channels.iter().enumerate() {
                adc.sample_longest(base, u32::from(*c));
                sequence |= u32::from(*c) << (5 * i);
            }
            m.write(base + SQR3, sequence);
            m.write(base + SQR2, 0);
            m.write(base + SQR1, u32::from(adc.count - 1) << 20);
            if !adc.start_dma() {
                return None;
            }
            m.write(base + CR2, CR2_ADON | CR2_CONT | CR2_DMA | CR2_DDS);
        }
        settle();
        if adc.count > 0 {
            adc.mmio.modify(adc.base() + CR2, 0, CR2_SWSTART);
        }
        Some(adc)
    }

    fn base(&self) -> u32 {
        ADC_BASE + 0x100 * u32::from(self.device - 1)
    }

    fn stream_register(&self, offset: u32) -> u32 {
        DMA2 + 0x10 + 0x18 * u32::from(self.stream) + offset
    }

    /// 480 Takte Abtastzeit
    fn sample_longest(&self, base: u32, channel: u32) {
        if channel < 10 {
            self.mmio.modify(base + SMPR2, 0, 7 << (3 * channel));
        } else {
            self.mmio.modify(base + SMPR1, 0, 7 << (3 * (channel - 10)));
        }
    }

    /// `false`: Der Strom lässt sich nicht anhalten.
    fn start_dma(&self) -> bool {
        let m = &self.mmio;
        let cr = self.stream_register(0);
        m.write(cr, 0);
        if !m.wait(cr, DMA_CR_EN, 0, STOP_POLLS) {
            return false;
        }
        // Merker des Stroms in LIFCR oder HIFCR
        let shift = [0, 6, 16, 22][usize::from(self.stream & 3)];
        m.write(DMA2 + 0x08 + 4 * u32::from(self.stream >> 2), 0x3D << shift);
        m.write(self.stream_register(0x04), self.count.into());
        m.write(self.stream_register(0x08), self.base() + DR);
        m.write(self.stream_register(0x0C), self.buffer);
        m.write(self.stream_register(0x14), 0);
        let increment = if self.count > 1 { DMA_CR_MINC } else { 0 };
        let settings = u32::from(self.dma_channel) << 25
            | DMA_CR_PL_HIGH
            | DMA_CR_MSIZE_16
            | DMA_CR_PSIZE_16
            | DMA_CR_CIRC
            | increment;
        m.write(cr, settings);
        m.write(cr, settings | DMA_CR_EN);
        true
    }

    /// Hält Wandler und DMA-Strom an, damit der Strom wieder frei ist. Ohne Gegenstück in C: Dort
    /// bleibt der Strom bis zum Neustart belegt.
    pub fn stop(self) {
        if self.count > 0 {
            self.mmio.write(self.base() + CR2, 0);
            let cr = self.stream_register(0);
            self.mmio.write(cr, 0);
            // Begrenzt warten; mit abgeschaltetem Wandler kommt keine Anforderung mehr.
            self.mmio.wait(cr, DMA_CR_EN, 0, STOP_POLLS);
        }
        self.mmio.write(ADC_BASE + CR2, 0);
    }

    /// Setzt die Messung fort, wenn der DMA einen Wert verpasst hat: Der Wandler hält dann von selbst an.
    /// Bei 47 µs je Wert ist das nur im Debugger zu erwarten; C prüft es nicht.
    pub fn supervise(&mut self) {
        let base = self.base();
        if self.count == 0 || self.mmio.read(base + SR) & SR_OVR == 0 {
            return;
        }
        self.overruns = self.overruns.wrapping_add(1);
        self.mmio.modify(base + CR2, CR2_DMA, 0);
        if self.start_dma() {
            // Merker löscht man, indem man ihn mit 0 und alle übrigen mit 1 schreibt.
            self.mmio.write(base + SR, !SR_OVR);
            self.mmio.modify(base + CR2, 0, CR2_DMA);
            self.mmio.modify(base + CR2, 0, CR2_SWSTART);
        }
    }

    /// C: `adcInternalIsBusy`
    pub fn internal_busy(&mut self) -> bool {
        if self.internal_running && self.mmio.read(ADC_BASE + SR) & SR_JEOC != 0 {
            self.internal_running = false;
        }
        self.internal_running
    }

    /// C: `adcInternalStartConversion`
    pub fn start_internal(&mut self) {
        self.mmio.write(ADC_BASE + SR, !SR_JEOC);
        self.mmio.modify(ADC_BASE + CR2, 0, CR2_JSWSTART);
        self.internal_running = true;
    }

    /// Letzte Rohwerte der Referenz und des Temperatursensors. C: `adcInternalRead`
    pub fn internal(&self) -> (u16, u16) {
        (
            self.mmio.read(ADC_BASE + JDR1) as u16,
            self.mmio.read(ADC_BASE + JDR2) as u16,
        )
    }
}
