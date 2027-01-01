// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/adc_stm32g4xx.c (`adcInit`)

//! Analogeingänge des G4 aus der Konfiguration, ohne Hardwarezugriff. Anders als auf dem F4 bekommt jeder Eingang
//! den ersten Wandler, der seinen Pin messen kann; Referenz und Temperatur liegen immer auf Wandler 1.

use bf_config::gen_pg::AdcConfig;
use bf_config::pg::Config;
use bf_hal_g4::adc::{channel, Calibration, INPUTS};
use bf_hal_stm32::gpio::{Error, Pin};

use crate::gyro_wiring::tag_to_pin;

/// Wandler 1 und 2; die übrigen benutzt kein unterstütztes Board.
pub const DEVICES: usize = 2;

/// Was ein Wandler misst
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    /// Kanal 1 bis 8 von DMA1
    pub dma_channel: u8,
    /// Pin und Kanal in der Reihenfolge der Messung
    pub inputs: [Option<(Pin, u8)>; INPUTS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdcWiring {
    pub devices: [Option<Device>; DEVICES],
    /// Je Eingang aus `adc::source`: Wandler (ab 0) und Platz in dessen Folge
    pub slots: [Option<(u8, u8)>; INPUTS],
    /// Eingestellte Kalibrierwerte, 0 = die des Herstellers
    pub calibration: Calibration,
}

/// `check` prüft, ob das Board einen Pin freigibt. `None`: Wandler 1 hat keinen DMA-Kanal, dann fehlen auch Referenz
/// und Temperatur.
pub fn adc_wiring(cfg: &Config, check: impl Fn(Pin) -> Result<(), Error>) -> Option<AdcWiring> {
    let c = cfg.get::<AdcConfig>();
    let mut devices = [None; DEVICES];
    for (device, &opt) in devices.iter_mut().zip(&c.dmaopt) {
        // C: `dmaChannelSpec` (dma_reqmap_mcu.c): 0 bis 7 sind die Kanäle 1 bis 8 von DMA1
        *device = u8::try_from(opt).ok().filter(|o| *o < 8).map(|o| Device {
            dma_channel: o + 1,
            inputs: [None; INPUTS],
        });
    }
    if let [Some(first), second] = &mut devices {
        // Zwei Wandler am selben Kanal: Der zweite bekommt in C keinen (`dmaAllocate`).
        if second.is_some_and(|s| s.dma_channel == first.dma_channel) {
            *second = None;
        }
    } else {
        return None;
    }
    let wanted = [
        (c.vbat_enabled, c.vbat_ioTag),
        (c.current_enabled, c.current_ioTag),
        (c.external1_enabled, c.external1_ioTag),
        (c.rssi_enabled, c.rssi_ioTag),
    ];
    let mut slots = [None; INPUTS];
    for (slot, (enabled, tag)) in slots.iter_mut().zip(wanted) {
        let Some(pin) = tag_to_pin(tag).filter(|p| enabled != 0 && check(*p).is_ok()) else {
            continue;
        };
        for (index, device) in (0u8..).zip(devices.iter_mut()) {
            let (Some(device), Some(channel)) = (device, channel(pin, index + 1)) else {
                continue;
            };
            let place = device
                .inputs
                .iter_mut()
                .zip(0u8..)
                .find(|(i, _)| i.is_none());
            if let Some((input, at)) = place {
                *input = Some((pin, channel));
                *slot = Some((index, at));
                break;
            }
        }
    }
    Some(AdcWiring {
        devices,
        slots,
        calibration: Calibration {
            vrefint: c.vrefIntCalibration,
            temperature_30: c.tempSensorCalibration1,
            temperature_110: c.tempSensorCalibration2,
        },
    })
}
