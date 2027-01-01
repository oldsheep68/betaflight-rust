// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/voltage.c

//! Akkuspannung aus ADC-Rohwerten: Umrechnung in 0,01-V-Schritten, PT1-Filter
//! für Anzeige und Sag-Kompensation sowie die Stabilitätsprüfung.

use bf_common::filter::{pt1_filter_gain, Pt1Filter};
use bf_config::gen_pg::{BatteryConfig, VoltageSensorADCConfig};

/// C: src/main/sensors/voltage.h:25
pub const SLOW_VOLTAGE_TASK_FREQ_HZ: u32 = 50;
/// C: src/main/sensors/voltage.h:26
pub const FAST_VOLTAGE_TASK_FREQ_HZ: u32 = 200;

/// C: src/main/sensors/voltage.h:28
pub const VOLTAGE_STABLE_TICK_MS: u32 = 100;
/// C: src/main/sensors/voltage.h:29
/// number of samples to test
pub const VOLTAGE_STABLE_BITS_TOTAL: u32 = 11;
/// C: src/main/sensors/voltage.h:30
/// number of samples tham must be within delta (~1s)
pub const VOLTAGE_STABLE_BITS_THRESHOLD: u32 = 10;
/// C: src/main/sensors/voltage.h:31
/// 100mV
pub const VOLTAGE_STABLE_MAX_DELTA: i32 = 10;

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

/// C: src/main/sensors/voltage.h:50 (voltageMeter_t)
///
/// `lowVoltageCutoff` aus dem C-Original ist nicht Teil dieser Schnittstelle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VoltageMeter {
    /// C: displayFiltered — Spannung in 0,01-V-Schritten (gefiltert)
    pub display: u16,
    /// C: unfiltered — Spannung in 0,01-V-Schritten (ungefiltert)
    pub unfiltered: u16,
    /// C: sagFiltered — Spannung in 0,01-V-Schritten (gefiltert für Sag-Kompensation)
    pub sag: u16,
    /// C: voltageStablePrevFiltered — letzter gefilterter Spannungswert der Stabilitätsprüfung
    pub stable_prev_filtered: u16,
    /// C: voltageStableLastUpdate
    pub stable_last_update_ms: u32,
    /// C: voltageStableBits — rollierende Bitmaske, Bit 1 wenn die Differenz innerhalb der Schwelle lag
    pub stable_bits: u16,
}

impl VoltageMeter {
    /// C: src/main/sensors/voltage.c:89 (voltageMeterReset)
    pub fn reset(&mut self) {
        self.display = 0;
        self.stable_prev_filtered = 0;
        self.stable_last_update_ms = 0;
        self.stable_bits = 0;
        self.unfiltered = 0;
        self.sag = 0;
    }

    /// C: src/main/sensors/voltage.c:367 (voltageStableUpdate)
    ///
    /// new 1 bit (= stable) is shifted in every VOLTAGE_STABLE_TICK_MS
    /// when difference is larger than VOLTAGE_STABLE_MAX_DELTA, LSB of shift register is
    ///   reset to 0 (logical AND) and voltageStablePrevFiltered is updated with new voltage value
    pub fn stable_update(&mut self, now_ms: u32) {
        // Spannung bei jedem Aufruf prüfen
        if (self.stable_prev_filtered as i32 - self.display as i32).abs() > VOLTAGE_STABLE_MAX_DELTA
        {
            // stabilen Referenzwert zurücksetzen
            self.stable_prev_filtered = self.display;
            // Schwelle in dieser Periode überschritten, LSB/BIT(0) löschen
            self.stable_bits &= !1;
        }
        // C: cmp32(now, last) = (int32_t)(now - last)
        if now_ms.wrapping_sub(self.stable_last_update_ms) as i32 >= VOLTAGE_STABLE_TICK_MS as i32 {
            // mit 'stabil' beginnen
            self.stable_bits = (self.stable_bits << 1) | 1;
            self.stable_last_update_ms = now_ms;
        }
    }

    /// C: src/main/sensors/voltage.c:383 (voltageIsStable)
    ///
    /// voltage is stable when it was within VOLTAGE_STABLE_MAX_DELTA for 10 update periods
    pub fn is_stable(&self) -> bool {
        let mask = ((1u32 << (VOLTAGE_STABLE_BITS_TOTAL + 1)) - 1) as u16;
        (self.stable_bits & mask).count_ones() >= VOLTAGE_STABLE_BITS_THRESHOLD
    }
}

/// C: src/main/sensors/voltage.c:161 (voltageAdcToVoltage)
///
/// calculate battery voltage based on ADC reading
/// result is Vbatt in 0.01V steps. 3.3V = ADC Vref, 0xFFF = 12bit adc,
/// 110 = 10:1 voltage divider (10k:1k) * 100 for 0.01V
///
/// Teiler 0 (`vbatresdivval`, `vbatresdivmultiplier`) kommt nur in beschädigten
/// Konfigurationen vor: Wie die Division auf dem Cortex-M ist das Ergebnis 0.
pub fn adc_to_voltage(raw: u16, cfg: &VoltageSensorADCConfig, vref_mv: u16) -> u16 {
    let product = u32::from(raw)
        .wrapping_mul(u32::from(cfg.vbatscale))
        .wrapping_mul(u32::from(vref_mv));
    let numerator = (product / 10).wrapping_add(0xFFF * 5);
    let divider = 0xFFF * u32::from(cfg.vbatresdivval);
    numerator
        .checked_div(divider)
        .unwrap_or(0)
        .checked_div(u32::from(cfg.vbatresdivmultiplier))
        .unwrap_or(0) as u16
}

/// C: src/main/sensors/voltage.c:100 (voltageMeterADCState_t)
pub struct VoltageAdc {
    /// C: displayFilter
    display_filter: Pt1Filter,
    /// C: sagFilter
    sag_filter: Pt1Filter,
    /// C: isSagCompensationConfigured()
    sag_compensation: bool,
}

impl VoltageAdc {
    /// C: src/main/sensors/voltage.c:220 (voltageMeterADCInit)
    ///
    /// `sag` ist `isSagCompensationConfigured()`: Dann läuft die Aufgabe mit
    /// FAST_VOLTAGE_TASK_FREQ_HZ, sonst mit SLOW_VOLTAGE_TASK_FREQ_HZ.
    pub fn new(bat: &BatteryConfig, sag: bool) -> Self {
        let task_freq_hz = if sag {
            FAST_VOLTAGE_TASK_FREQ_HZ
        } else {
            SLOW_VOLTAGE_TASK_FREQ_HZ
        };
        let display_filter = Pt1Filter::new(pt1_filter_gain(
            get_battery_lpf_frequency(bat.vbatDisplayLpfPeriod),
            hz_to_interval(task_freq_hz),
        ));
        // Ohne Sag-Kompensation bleibt der Filter wie nach memset auf 0.
        let sag_filter = if sag {
            Pt1Filter::new(pt1_filter_gain(
                get_battery_lpf_frequency(bat.vbatSagLpfPeriod),
                hz_to_interval(FAST_VOLTAGE_TASK_FREQ_HZ),
            ))
        } else {
            Pt1Filter::default()
        };
        Self {
            display_filter,
            sag_filter,
            sag_compensation: sag,
        }
    }

    /// C: src/main/sensors/voltage.c:168 (voltageMeterADCRefresh, Zweig mit USE_ADC)
    ///
    /// Gerechnet wird mit dem Rohwert, erst danach die Umrechnung; das Ergebnis
    /// des Filters wird nach `u16` abgeschnitten. Ohne Sag-Kompensation bleibt
    /// `out.sag` unverändert.
    pub fn refresh(
        &mut self,
        raw: u16,
        cfg: &VoltageSensorADCConfig,
        vref_mv: u16,
        out: &mut VoltageMeter,
    ) {
        // always calculate the latest voltage, see getLatestVoltage() which does the calculation on demand.
        let filtered_display = self.display_filter.apply(raw as f32) as u16;
        out.display = adc_to_voltage(filtered_display, cfg, vref_mv);
        out.unfiltered = adc_to_voltage(raw, cfg, vref_mv);
        if self.sag_compensation {
            let filtered_sag = self.sag_filter.apply(raw as f32) as u16;
            out.sag = adc_to_voltage(filtered_sag, cfg, vref_mv);
        }
    }
}
