// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/adc_stm32g4xx.c und src/main/sensors/adcinternal.c

//! Analogwandler des G4: Puffer für den DMA, Pins und die internen Messungen.

use core::sync::atomic::{AtomicU16, Ordering};

use bf_hal_api::clock::Clock;
use bf_hal_g4::adc::{factory_calibration, Adc, INPUTS};
use bf_hal_g4::gpio::Mode;
use bf_hal_g4::mmio::HwMmio;
use bf_hal_g4::time::Stm32Clock;
use bf_sensors::adc_internal::{AdcInternal, Factory};

use crate::adc_g4::{AdcWiring, DEVICES};
use crate::hal::Gpio;

/// C: `TASK_ADC_INTERNAL`, 1 Hz
const INTERNAL_PERIOD_US: u32 = 1_000_000;
/// Bis dahin hat jeder Wandler seine Folge mehrmals gemessen.
const FIRST_VALUES_US: u32 = 2_000;
/// Eingänge, dazu Temperatur und Referenz
const LEN: usize = INPUTS + 2;

/// Liegt mit allen `static` unterhalb des CCM, das der DMA nicht erreicht; `Adc::new` prüft es.
static BUFFERS: [[AtomicU16; LEN]; DEVICES] =
    [const { [const { AtomicU16::new(0) }; LEN] }; DEVICES];

pub struct AdcHw {
    devices: [Option<Adc<HwMmio>>; DEVICES],
    wiring: AdcWiring,
    pub internal: AdcInternal,
    due_us: u32,
}

impl AdcHw {
    /// C: `adcInit` und `adcInternalInit`. `None`: Wandler 1 läuft nicht.
    pub fn new(gpio: &Gpio, wiring: AdcWiring) -> Option<Self> {
        let mut devices = [const { None }; DEVICES];
        for (i, (slot, plan)) in devices.iter_mut().zip(&wiring.devices).enumerate() {
            let Some(plan) = plan else { continue };
            let mut channels = [0; INPUTS];
            let mut count = 0;
            for (slot, (pin, channel)) in channels.iter_mut().zip(plan.inputs.iter().flatten()) {
                gpio.configure(*pin, Mode::Analog).ok()?;
                *slot = *channel;
                count += 1;
            }
            // Wandler 2 ohne Eingänge bleibt aus
            if i > 0 && count == 0 {
                continue;
            }
            let buffer = core::ptr::from_ref(BUFFERS.get(i)?).addr() as u32;
            let channels = channels.get(..count)?;
            let mut adc = Adc::new(HwMmio, i as u8 + 1, plan.dma_channel, channels, buffer)?;
            if adc.start(&Stm32Clock) {
                *slot = Some(adc);
            }
        }
        let first = devices.first()?.as_ref()?;
        let factory = factory_calibration(&HwMmio);
        let pick = |set: u16, factory: u16| if set != 0 { set } else { factory };
        let set = wiring.calibration;
        let mut internal = AdcInternal::new(Factory {
            vrefint: pick(set.vrefint, factory.vrefint),
            low: pick(set.temperature_30, factory.temperature_30),
            high: pick(set.temperature_110, factory.temperature_110),
            // C: `VREFINT_CAL_VREF` (stm32g4xx_ll_adc.h:342)
            cal_mv: 3000,
        });
        let start = Stm32Clock.micros();
        while Stm32Clock.micros().wrapping_sub(start) < FIRST_VALUES_US {
            core::hint::spin_loop();
        }
        for _ in 0..8 {
            let (vrefint, temperature) = first.internal();
            internal.update(vrefint, temperature);
        }
        Some(Self {
            devices,
            wiring,
            internal,
            due_us: Stm32Clock.micros().wrapping_add(INTERNAL_PERIOD_US),
        })
    }

    /// Rohwert 0..4095 eines Eingangs aus `adc::source`; 0, wenn er fehlt. C: `adcGetValue`
    pub fn raw(&self, source: usize) -> u16 {
        let Some((device, at)) = self.wiring.slots.get(source).copied().flatten() else {
            return 0;
        };
        let (device, at) = (usize::from(device), usize::from(at));
        if !matches!(self.devices.get(device), Some(Some(_))) {
            return 0;
        }
        BUFFERS
            .get(device)
            .and_then(|b| b.get(at))
            .map_or(0, |v| v.load(Ordering::Relaxed))
    }

    /// In jedem Durchlauf der Hauptschleife; rechnet einmal je Sekunde Versorgung und Temperatur aus.
    pub fn step(&mut self, now_us: u32) {
        for adc in self.devices.iter_mut().flatten() {
            adc.supervise();
        }
        if (now_us.wrapping_sub(self.due_us) as i32) < 0 {
            return;
        }
        self.due_us = now_us.wrapping_add(INTERNAL_PERIOD_US);
        if let Some(Some(first)) = self.devices.first() {
            let (vrefint, temperature) = first.internal();
            self.internal.update(vrefint, temperature);
        }
    }

    pub fn overruns(&self) -> u32 {
        self.devices.iter().flatten().map(|adc| adc.overruns).sum()
    }
}
