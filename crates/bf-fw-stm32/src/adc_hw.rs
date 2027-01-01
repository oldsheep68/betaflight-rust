// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/adc_stm32f4xx.c und src/main/sensors/adcinternal.c

//! Analogwandler der Firmware: Puffer für den DMA, Pins und die internen Messungen.

use core::cell::UnsafeCell;

use bf_hal_api::clock::Clock;
use bf_hal_stm32::adc::{factory_calibration, Adc, INPUTS};
use bf_hal_stm32::gpio::{Gpio, Mode};
use bf_hal_stm32::mmio::HwMmio;
use bf_hal_stm32::time::Stm32Clock;
use bf_sensors::adc_internal::{AdcInternal, Factory};

use crate::adc::AdcWiring;

/// C: `ADC_INTERNAL_INIT_TIMEOUT_US`
const INTERNAL_TIMEOUT_US: u32 = 10_000;
/// C: `TASK_ADC_INTERNAL`, 1 Hz
const INTERNAL_PERIOD_US: u32 = 1_000_000;

struct Buffer(UnsafeCell<[u16; INPUTS]>);

// SAFETY: Nur der DMA schreibt; gelesen wird mit `read_volatile` je ein ausgerichtetes Halbwort.
unsafe impl Sync for Buffer {}

/// Liegt mit allen `static` im SRAM, das DMA2 erreicht.
static BUFFER: Buffer = Buffer(UnsafeCell::new([0; INPUTS]));

fn wait_us(us: u32) {
    let start = Stm32Clock.micros();
    while Stm32Clock.micros().wrapping_sub(start) <= us {
        core::hint::spin_loop();
    }
}

pub struct AdcHw {
    adc: Adc<HwMmio>,
    wiring: AdcWiring,
    pub internal: AdcInternal,
    due_us: u32,
}

impl AdcHw {
    /// C: `adcInit` und `adcInternalInit`; dauert unter 2 ms.
    pub fn new(gpio: &Gpio, wiring: AdcWiring) -> Option<Self> {
        let mut channels = [0; INPUTS];
        let mut count = 0;
        for (slot, input) in channels.iter_mut().zip(wiring.inputs.iter().flatten()) {
            gpio.configure(input.pin, Mode::Analog).ok()?;
            *slot = input.channel;
            count += 1;
        }
        let mut adc = Adc::start(
            HwMmio,
            wiring.device,
            wiring.dma,
            channels.get(..count)?,
            BUFFER.0.get() as u32,
            || wait_us(20),
        )?;
        let factory = factory_calibration(&HwMmio);
        let pick = |set: u16, factory: u16| if set != 0 { set } else { factory };
        let mut internal = AdcInternal::new(Factory {
            vrefint: pick(wiring.calibration.vrefint, factory.vrefint),
            low: pick(wiring.calibration.temperature_30, factory.temperature_30),
            high: pick(wiring.calibration.temperature_110, factory.temperature_110),
            // C: `VREFINT_CAL_VREF` des F4 (adc_impl.h:221)
            cal_mv: 3300,
        });
        let start = Stm32Clock.micros();
        for _ in 0..8 {
            adc.start_internal();
            while adc.internal_busy() {
                if Stm32Clock.micros().wrapping_sub(start) >= INTERNAL_TIMEOUT_US {
                    // Sonst liefe der DMA weiter, während der Strom als frei gilt (Motorausgabe)
                    adc.stop();
                    return None;
                }
            }
            let (vrefint, temperature) = adc.internal();
            internal.update(vrefint, temperature);
        }
        adc.start_internal();
        Some(Self {
            adc,
            wiring,
            internal,
            due_us: Stm32Clock.micros().wrapping_add(INTERNAL_PERIOD_US),
        })
    }

    /// Rohwert 0..4095 eines Eingangs aus `adc::source`; 0, wenn er fehlt. C: `adcGetValue`
    pub fn raw(&self, source: usize) -> u16 {
        let Some(slot) = self.wiring.slot(source).filter(|s| *s < INPUTS) else {
            return 0;
        };
        // SAFETY: `slot` liegt im Puffer; der DMA schreibt ganze Halbworte.
        unsafe { BUFFER.0.get().cast::<u16>().add(slot).read_volatile() }
    }

    /// In jedem Durchlauf der Hauptschleife; misst einmal je Sekunde Referenz und Temperatur.
    pub fn step(&mut self, now_us: u32) {
        self.adc.supervise();
        if (now_us.wrapping_sub(self.due_us) as i32) < 0 || self.adc.internal_busy() {
            return;
        }
        self.due_us = now_us.wrapping_add(INTERNAL_PERIOD_US);
        let (vrefint, temperature) = self.adc.internal();
        self.internal.update(vrefint, temperature);
        self.adc.start_internal();
    }

    pub fn overruns(&self) -> u32 {
        self.adc.overruns
    }
}
