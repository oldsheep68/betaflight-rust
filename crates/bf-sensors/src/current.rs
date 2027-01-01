// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/current.c

//! Strom aus ADC-Rohwerten und aus dem virtuellen Zähler: Centiampere,
//! PT1-Filter und die seit Start entnommene Kapazität in mAh.

use bf_common::filter::{pt1_filter_gain, Pt1Filter};
use bf_config::gen_pg::{BatteryConfig, CurrentSensorADCConfig, CurrentSensorVirtualConfig};

/// C: src/main/sensors/battery.h:43
/// #define GET_BATTERY_LPF_FREQUENCY(period) (1 / (period / 10.0f))
fn get_battery_lpf_frequency(period: u8) -> f32 {
    1.0 / (period as f32 / 10.0)
}

/// C: src/main/common/maths.h:73
/// #define HZ_TO_INTERVAL(x) (1.0f / (x))
fn hz_to_interval(hz: u32) -> f32 {
    1.0 / hz as f32
}

/// C: src/main/sensors/current.h:41 (currentMeter_t)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CurrentMeter {
    /// C: amperageLatest — Strom in 0,01 A (ungefiltert)
    pub latest: i32,
    /// C: amperage — Strom in 0,01 A (gefiltert)
    pub amperage: i32,
    /// C: mAhDrawn — seit Start entnommene Kapazität in mAh
    pub mah: i32,
}

/// C: src/main/sensors/current.h:52 (currentMeterMAhDrawnState_t)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MahDrawnState {
    /// C: mAhDrawn — milliampere hours drawn from the battery since start
    mah: i32,
    /// C: mAhDrawnF
    mah_f: f32,
}

impl MahDrawnState {
    /// C: src/main/sensors/current.c:128 (updateCurrentmAhDrawnState)
    fn update(&mut self, amperage_latest: i32, delta_us: i32) {
        // Das Produkt in i32, der Zuwachs in f32.
        // C: state->mAhDrawnF = state->mAhDrawnF + (amperageLatest * lastUpdateAt / (100.0f * 1000 * 3600));
        let product = amperage_latest.wrapping_mul(delta_us);
        self.mah_f += product as f32 / (100.0 * 1000.0 * 3600.0);
        self.mah = self.mah_f as i32;
    }
}

/// C: src/main/sensors/current.c:112 (currentMeterADCToCentiamps)
///
/// y=x/m+b: m ist die Skala in (mV/10A), b der Offset in (mA).
/// Returns Centiamps to maintain compatability with the rest of the code
fn adc_to_centiamp(raw: u16, cfg: &CurrentSensorADCConfig, vref_mv: u16) -> i32 {
    let millivolts = (u32::from(raw) * u32::from(vref_mv) / 4096) as i32;
    if cfg.scale != 0 {
        (millivolts
            .wrapping_mul(10000)
            .wrapping_div(i32::from(cfg.scale))
            .wrapping_add(i32::from(cfg.offset)))
            / 10
    } else {
        0
    }
}

/// C: src/main/sensors/current.c:91 (adciBatFilter), :139 (currentMeterADCState),
/// :179 (currentMeterVirtualState)
pub struct CurrentSensor {
    /// C: adciBatFilter
    adc_filter: Pt1Filter,
    /// C: currentMeterADCState.amperageLatest
    adc_latest: i32,
    /// C: currentMeterADCState.amperage
    adc_amperage: i32,
    /// C: currentMeterADCState.mahDrawnState
    adc_mah: MahDrawnState,
    /// C: currentMeterVirtualState.amperage
    virtual_amperage: i32,
    /// C: currentMeterVirtualState.mahDrawnState
    virtual_mah: MahDrawnState,
}

impl CurrentSensor {
    /// C: src/main/sensors/current.c:141 (currentMeterADCInit) und :181 (currentMeterVirtualInit)
    pub fn new(bat: &BatteryConfig) -> Self {
        Self {
            adc_filter: Pt1Filter::new(pt1_filter_gain(
                get_battery_lpf_frequency(bat.ibatLpfPeriod),
                hz_to_interval(50),
            )),
            adc_latest: 0,
            adc_amperage: 0,
            adc_mah: MahDrawnState::default(),
            virtual_amperage: 0,
            virtual_mah: MahDrawnState::default(),
        }
    }

    /// C: src/main/sensors/current.c:147 (currentMeterADCRefresh, Zweig mit USE_ADC)
    /// und :164 (currentMeterADCRead)
    ///
    /// Gerechnet wird mit dem Rohwert, erst danach die Umrechnung; das Ergebnis
    /// des Filters wird nach `u16` abgeschnitten.
    pub fn adc(
        &mut self,
        raw: u16,
        cfg: &CurrentSensorADCConfig,
        vref_mv: u16,
        delta_us: i32,
    ) -> CurrentMeter {
        self.adc_latest = adc_to_centiamp(raw, cfg, vref_mv);
        let filtered = self.adc_filter.apply(raw as f32) as u16;
        self.adc_amperage = adc_to_centiamp(filtered, cfg, vref_mv);
        self.adc_mah.update(self.adc_latest, delta_us);
        CurrentMeter {
            latest: self.adc_latest,
            amperage: self.adc_amperage,
            mah: self.adc_mah.mah,
        }
    }

    /// C: src/main/sensors/current.c:186 (currentMeterVirtualRefresh)
    /// und :200 (currentMeterVirtualRead)
    pub fn virtual_meter(
        &mut self,
        cfg: &CurrentSensorVirtualConfig,
        armed: bool,
        low_and_stop: bool,
        throttle_permille: i32,
        delta_us: i32,
    ) -> CurrentMeter {
        self.virtual_amperage = i32::from(cfg.offset);
        if armed {
            let throttle = if low_and_stop { 0 } else { throttle_permille };
            // FIXME magic number 50. Possibly use thrustLinearization if configured.
            let throttle_factor = throttle.wrapping_add(throttle.wrapping_mul(throttle) / 50);
            self.virtual_amperage = self
                .virtual_amperage
                .wrapping_add(throttle_factor.wrapping_mul(i32::from(cfg.scale)) / 1000);
        }
        self.virtual_mah.update(self.virtual_amperage, delta_us);
        CurrentMeter {
            latest: self.virtual_amperage,
            amperage: self.virtual_amperage,
            mah: self.virtual_mah.mah,
        }
    }
}
