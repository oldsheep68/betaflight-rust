// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/adcinternal.c und src/main/drivers/adc.c
//! Versorgungsspannung und Chiptemperatur aus den internen Messungen des Analogwandlers.

/// Temperaturen, bei denen der Hersteller kalibriert. C: `TEMPSENSOR_CAL1_TEMP`, `TEMPSENSOR_CAL2_TEMP`
const CAL_LOW_C: i32 = 30;
const CAL_HIGH_C: i32 = 110;

/// Mittel über acht Werte. C: `movingAverageStateUint16_t`
#[derive(Clone, Copy, Debug, Default)]
struct Average {
    sum: u32,
    values: [u16; 8],
    pos: u8,
}

impl Average {
    /// C: src/main/sensors/adcinternal.c:47 (`updateMovingAverageUint16`)
    fn update(&mut self, value: u16) -> u16 {
        if let Some(slot) = self.values.get_mut(usize::from(self.pos)) {
            self.sum = self.sum - u32::from(*slot) + u32::from(value);
            *slot = value;
        }
        self.pos = (self.pos + 1) % 8;
        (self.sum / 8) as u16
    }
}

/// Kalibrierwerte: Referenz, Temperatursensor bei 30 °C und bei 110 °C
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Factory {
    pub vrefint: u16,
    pub low: u16,
    pub high: u16,
    /// Versorgung bei der Kalibrierung in mV: F4 und F7 3300, G4 3000. C: `VREFINT_CAL_VREF`,
    /// `TEMPSENSOR_CAL_VREFANALOG`
    pub cal_mv: u16,
}

impl Default for Factory {
    /// Ohne Kalibrierwerte
    fn default() -> Self {
        Self {
            vrefint: 0,
            low: 0,
            high: 0,
            cal_mv: 3300,
        }
    }
}

/// Umrechnung über einen Punkt und eine Steigung, wie C sie auf jedem Chip benutzt
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scale {
    /// Rohwert der Referenz bei `cal_mv`. C: `adcVREFINTCAL`
    pub vrefint: u16,
    /// Rohwert des Temperatursensors bei `base_c` und `cal_mv`. C: `adcTSCAL1`
    pub base: u16,
    /// °C. C: `TEMPSENSOR_CAL1_TEMP`
    pub base_c: i32,
    /// Tausendstel °C je Rohwert. C: `adcTSSlopeK`
    pub slope_mk: i32,
    /// mV. C: `VREFINT_CAL_VREF`, `TEMPSENSOR_CAL_VREFANALOG`
    pub cal_mv: u16,
}

impl From<Factory> for Scale {
    /// Zwei Messpunkte ab Werk (F4, F7, G4); ohne Kalibrierwerte Steigung 0 wie auf dem Cortex-M
    fn from(f: Factory) -> Self {
        Self {
            vrefint: f.vrefint,
            base: f.low,
            base_c: CAL_LOW_C,
            slope_mk: ((CAL_HIGH_C - CAL_LOW_C) * 1000)
                .checked_div(i32::from(f.high) - i32::from(f.low))
                .unwrap_or(0),
            cal_mv: f.cal_mv,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AdcInternal {
    scale: Scale,
    vrefint: Average,
    temperature: Average,
    /// Versorgungsspannung in mV. C: `getVrefMv`
    pub vref_mv: u16,
    /// °C. C: `getCoreTemperatureCelsius`
    pub core_c: i16,
}

impl AdcInternal {
    /// `Factory` für Chips mit zwei Messpunkten, `Scale` für den AT32F435 mit festen Werten
    pub fn new(scale: impl Into<Scale>) -> Self {
        Self {
            scale: scale.into(),
            vrefint: Average::default(),
            temperature: Average::default(),
            vref_mv: 0,
            core_c: 0,
        }
    }

    /// Neue Rohwerte. C: src/main/sensors/adcinternal.c:86 (`adcInternalProcess`)
    pub fn update(&mut self, vrefint: u16, temperature: u16) {
        let vrefint = self.vrefint.update(vrefint);
        let temperature = self.temperature.update(temperature);
        self.vref_mv = self.vref(vrefint);
        self.core_c = self.celsius(temperature, self.vref_mv);
    }

    /// C: src/main/drivers/adc.c:52 (`adcInternalCompensateVref`)
    fn vref(&self, vrefint: u16) -> u16 {
        let cal_mv = u32::from(self.scale.cal_mv);
        (u32::from(self.scale.vrefint) * cal_mv)
            .checked_div(vrefint.into())
            .unwrap_or(cal_mv) as u16
    }

    /// C: src/main/drivers/adc.c:64 (`adcInternalComputeTemperature`)
    fn celsius(&self, raw: u16, vref_mv: u16) -> i16 {
        let at_cal_mv = (u32::from(raw) * u32::from(vref_mv))
            .checked_div(self.scale.cal_mv.into())
            .unwrap_or(0) as i32;
        (((at_cal_mv - i32::from(self.scale.base))
            .wrapping_mul(self.scale.slope_mk)
            .wrapping_add(500))
            / 1000
            + self.scale.base_c) as i16
    }
}
