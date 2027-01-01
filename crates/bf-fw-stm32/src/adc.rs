// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/adc_stm32f4xx.c (`adcInit`) und src/main/pg/adc.c

//! Analogeingänge aus der Konfiguration, ohne Hardwarezugriff.

use bf_config::gen_pg::AdcConfig;
use bf_config::pg::Config;
use bf_hal_stm32::adc::{channel, dma_stream, Calibration, INPUTS};
use bf_hal_stm32::gpio::{Gpio, Pin};

use crate::gyro_wiring::tag_to_pin;

/// Nummern der Eingänge. C: `adcSource_e`
pub mod source {
    pub const BATTERY: usize = 0;
    pub const CURRENT: usize = 1;
    pub const EXTERNAL1: usize = 2;
    pub const RSSI: usize = 3;
}

/// Strom von DMA2, auf dem der Gyro an SPI1 empfängt (D-14)
const GYRO_RX_STREAM: u8 = 2;

/// Ein Eingang: Pin und Kanal
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    pub pin: Pin,
    pub channel: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdcWiring {
    /// 1..3
    pub device: u8,
    /// Strom von DMA2, Kanal
    pub dma: (u8, u8),
    /// Index aus [`source`]
    pub inputs: [Option<Input>; INPUTS],
    /// Eingestellte Kalibrierwerte, 0 = die des Herstellers
    pub calibration: Calibration,
}

impl AdcWiring {
    /// Platz von Eingang `source` im Puffer; die Eingänge liegen dort lückenlos.
    pub fn slot(&self, source: usize) -> Option<usize> {
        (*self.inputs.get(source)?)?;
        Some(self.inputs.iter().take(source).flatten().count())
    }
}

/// Eingänge, die eingeschaltet, freigegeben und am Wandler vorhanden sind; ein unbrauchbarer entfällt wie in C allein.
/// `None`: kein Wandler eingestellt oder auf seinem DMA-Strom empfängt der Gyro.
pub fn adc_wiring(cfg: &Config, gpio: &Gpio) -> Option<AdcWiring> {
    let c = cfg.get::<AdcConfig>();
    let device = u8::try_from(c.device)
        .ok()
        .filter(|d| (1..=3).contains(d))?;
    let opt = c.dmaopt.get(usize::from(device - 1)).copied()?;
    let dma = dma_stream(device, opt).filter(|(stream, _)| *stream != GYRO_RX_STREAM)?;
    let input = |enabled: u8, tag: u8| {
        let pin = tag_to_pin(tag).filter(|p| enabled != 0 && gpio.check(*p).is_ok())?;
        Some(Input {
            pin,
            channel: channel(pin, device)?,
        })
    };
    Some(AdcWiring {
        device,
        dma,
        inputs: [
            input(c.vbat_enabled, c.vbat_ioTag),
            input(c.current_enabled, c.current_ioTag),
            input(c.external1_enabled, c.external1_ioTag),
            input(c.rssi_enabled, c.rssi_ioTag),
        ],
        calibration: Calibration {
            vrefint: c.vrefIntCalibration,
            temperature_30: c.tempSensorCalibration1,
            temperature_110: c.tempSensorCalibration2,
        },
    })
}

/// Strom von DMA2, auf dem der Gyro sendet: 3, oder 5, wenn der Analogwandler Strom 3 hat. In C bekommt ihn der
/// Wandler ebenfalls zuerst, weil `adcInit` vor `spiInitBusDMA` läuft.
///
/// C: src/platform/STM32/dma_reqmap_mcu.c:989, src/platform/common/stm32/bus_spi_hw.c:255
pub fn gyro_tx_stream(adc: Option<&AdcWiring>) -> u8 {
    if adc.is_some_and(|w| w.dma.0 == 3) {
        5
    } else {
        3
    }
}
