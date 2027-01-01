// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/sensors/current.c

//! Vergleichstests der Strommessung. Der ADC-Teil fehlt im Orakel (dort ohne
//! `USE_ADC` übersetzt, `currentMeterADCToCentiamps` ist nicht aufrufbar); seine
//! Beispiele sind von Hand nachgerechnet, die Rechnung steht im Test.
//! Der virtuelle Zähler läuft gegen `currentMeterVirtualRefresh` über 10 Minuten.

use bf_config::gen_pg::{BatteryConfig, CurrentSensorADCConfig, CurrentSensorVirtualConfig};
use bf_oracle_fc::Fc;
use bf_sensors::current::CurrentSensor;

/// C: src/main/sensors/current.h:52 und :94 (currentMeterMAhDrawnState_t plus amperage)
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CVirtualState {
    mah_drawn: i32,
    mah_drawn_f: f32,
    amperage: i32,
}
const _: () = assert!(core::mem::size_of::<CVirtualState>() == 12);
const _: () = assert!(core::mem::offset_of!(CVirtualState, mah_drawn) == 0);
const _: () = assert!(core::mem::offset_of!(CVirtualState, mah_drawn_f) == 4);
const _: () = assert!(core::mem::offset_of!(CVirtualState, amperage) == 8);

fn battery_config(ibat_lpf_period: u8) -> BatteryConfig {
    BatteryConfig {
        vbatnotpresentcellvoltage: 330,
        lvcPercentage: 100,
        voltageMeterSource: 1,
        currentMeterSource: 1,
        useVBatAlerts: 1,
        useConsumptionAlerts: 0,
        vbathysteresis: 1,
        vbatDisplayLpfPeriod: 30,
        ibatLpfPeriod: ibat_lpf_period,
        vbatDurationForWarning: 0,
        vbatDurationForCritical: 0,
        vbatSagLpfPeriod: 2,
        isBatteryContinueEnabled: 0,
    }
}

/// Setzt currentSensorVirtualConfig (PG 257): scale i16 @0, offset u16 @2.
fn set_virtual_config(fc: &Fc, cfg: &CurrentSensorVirtualConfig) {
    let mut bytes = [0u8; 4];
    bytes[0..2].copy_from_slice(&cfg.scale.to_le_bytes());
    bytes[2..4].copy_from_slice(&cfg.offset.to_le_bytes());
    assert!(fc.set_pg(257, &bytes), "PG 257 fehlt im Orakel");
}

/// Rechnet den C-Filterweg nach: pt1FilterGain(GET_BATTERY_LPF_FREQUENCY(p),
/// HZ_TO_INTERVAL(50)) und pt1FilterApply, in f32 mit der Reihenfolge aus filter.c.
struct HandFilter {
    state: f32,
    k: f32,
}

impl HandFilter {
    fn new(period: u8) -> Self {
        let f_cut = 1.0f32 / (period as f32 / 10.0f32); // GET_BATTERY_LPF_FREQUENCY
        let d_t = 1.0f32 / 50.0f32; // HZ_TO_INTERVAL(50)
        let omega = 2.0f32 * core::f32::consts::PI * f_cut * d_t; // pt1FilterGain
        let k = omega / (omega + 1.0f32);
        Self { state: 0.0, k }
    }

    fn apply(&mut self, input: f32) -> f32 {
        self.state = self.state + self.k * (input - self.state); // pt1FilterApply
        self.state
    }
}

/// currentMeterADCToCentiamps von Hand; liefert (Millivolt, Centiampere).
fn hand_centiamp(raw: u16, scale: i16, offset: i16, vref_mv: u16) -> (i32, i32) {
    let millivolts = (u32::from(raw) * u32::from(vref_mv) / 4096) as i32;
    let centi = if scale != 0 {
        (millivolts * 10000 / i32::from(scale) + i32::from(offset)) / 10
    } else {
        0
    };
    (millivolts, centi)
}

/// Feste ADC-Beispiele von Hand, mit der Rechnung in Zwischenschritten.
#[test]
fn adc_examples_hand_computed() {
    let bat = battery_config(10);
    let mut sensor = CurrentSensor::new(&bat);
    let mut hand_filter = HandFilter::new(10);

    // (raw, scale, offset, vref, Millivolt, Centiampere)
    let examples = [
        (2048u16, 400i16, 0i16, 3300u16, 1650, 4125), // Beispiel aus der Aufgabe
        (0, 400, 0, 3300, 0, 0),
        (2048, 0, 0, 3300, 1650, 0), // Skala 0 -> 0
        (2048, 400, -500, 3300, 1650, 4075),
        (2048, -400, 0, 3300, 1650, -4125),
        (4095, 400, 0, 3300, 3299, 8247),
        (2048, 400, 0, 5000, 2500, 6250),
    ];
    for &(raw, scale, offset, vref, mv, centi) in &examples {
        let cfg = CurrentSensorADCConfig { scale, offset };
        // Rechnung von Hand, z. B. raw=2048, scale=400, vref=3300:
        // millivolts = 2048 * 3300 / 4096 = 6758400 / 4096 = 1650
        // centiAmps  = (1650 * 10000 / 400 + 0) / 10 = 41250 / 10 = 4125
        assert_eq!(
            hand_centiamp(raw, scale, offset, vref),
            (mv, centi),
            "Handrechnung raw={raw} scale={scale} offset={offset} vref={vref}"
        );
        let m = sensor.adc(raw, &cfg, vref, 0);
        assert_eq!(
            m.latest, centi,
            "latest raw={raw} scale={scale} offset={offset} vref={vref}"
        );
        // Gefilterter Strom: Filter rechnet mit dem Rohwert, die Umrechnung mit
        // dem nach u16 abgeschnittenen Filterergebnis.
        let filtered = hand_filter.apply(raw as f32) as u16;
        let (_, expected) = hand_centiamp(filtered, scale, offset, vref);
        assert_eq!(m.amperage, expected, "amperage raw={raw} scale={scale}");
        assert_eq!(m.mah, 0, "mah bei delta_us=0, raw={raw}");
    }

    // mAh von Hand: scale=500, offset=3000, raw=2048 -> 1650 mV -> 3600 (36 A).
    // Zuwachs = (3600 * 100000) as f32 / (100.0 * 1000.0 * 3600.0)
    //         = 360000000.0 / 360000000.0 = 1.0   (360000000 ist in f32 exakt)
    let cfg = CurrentSensorADCConfig {
        scale: 500,
        offset: 3000,
    };
    assert_eq!(hand_centiamp(2048, 500, 3000, 3300), (1650, 3600));
    let m = sensor.adc(2048, &cfg, 3300, 100_000);
    assert_eq!(m.latest, 3600);
    assert_eq!(m.mah, 1, "erster Zuwachs");
    let m = sensor.adc(2048, &cfg, 3300, 100_000);
    assert_eq!(m.mah, 2, "zweiter Zuwachs");
}

/// Virtueller Zähler: feste Beispiele von Hand, dann 10 Minuten gegen C.
#[test]
fn virtual_meter_matches_c_over_10_min() {
    let fc = Fc::new();
    // SAFETY: Signatur wie in current.c:186.
    let c_refresh =
        unsafe { fc.func::<extern "C" fn(i32, bool, bool, i32)>("currentMeterVirtualRefresh") };

    let bat = battery_config(10);
    let mut sensor = CurrentSensor::new(&bat);

    // Feste Beispiele von Hand mit scale=200, offset=50:
    // nicht scharf oder low_and_stop: nur der Offset (throttleOffset = 0)
    // throttle=500:  throttleFactor = 500 + 500*500/50 = 5500
    //                amperage = 50 + 5500 * 200 / 1000 = 50 + 1100 = 1150
    // throttle=1000: throttleFactor = 1000 + 1000*1000/50 = 21000
    //                amperage = 50 + 21000 * 200 / 1000 = 50 + 4200 = 4250
    // throttle=1:    throttleFactor = 1 + 1/50 = 1
    //                amperage = 50 + 1 * 200 / 1000 = 50 + 0 = 50
    let cfg = CurrentSensorVirtualConfig {
        scale: 200,
        offset: 50,
    };
    set_virtual_config(&fc, &cfg);
    let cases = [
        (false, false, 500, 50),
        (true, true, 500, 50),
        (true, false, 500, 1150),
        (true, false, 1000, 4250),
        (true, false, 1, 50),
        (true, false, 0, 50),
    ];
    for &(armed, low, throttle, expected) in &cases {
        let m = sensor.virtual_meter(&cfg, armed, low, throttle, 0);
        assert_eq!(
            m.latest, expected,
            "Handrechnung armed={armed} low={low} throttle={throttle}"
        );
        assert_eq!(m.amperage, expected);
        c_refresh(0, armed, low, throttle);
        let c = fc.read::<CVirtualState>("currentMeterVirtualState");
        assert_eq!(
            m.latest, c.amperage,
            "C armed={armed} low={low} throttle={throttle}"
        );
        assert_eq!(m.mah, c.mah_drawn, "C mah armed={armed}");
    }

    // mAh von Hand: offset=3600, nicht scharf -> 3600; delta_us=100000
    // Zuwachs = 360000000.0 / 360000000.0 = 1.0 pro Aufruf.
    let cfg = CurrentSensorVirtualConfig {
        scale: 0,
        offset: 3600,
    };
    set_virtual_config(&fc, &cfg);
    for expected_mah in [1, 2] {
        let m = sensor.virtual_meter(&cfg, false, false, 0, 100_000);
        assert_eq!(m.latest, 3600);
        assert_eq!(m.mah, expected_mah, "Handrechnung mah");
        c_refresh(100_000, false, false, 0);
        let c = fc.read::<CVirtualState>("currentMeterVirtualState");
        assert_eq!(m.latest, c.amperage);
        assert_eq!(m.mah, c.mah_drawn, "C mah");
    }

    // 10 Minuten in 100-Hz-Schritten (delta_us = 10_000), vier Konfigurationsphasen
    // zu je 150 s: normale Skala, Skala 0, negative Skala, große Werte.
    const DELTA_US: i32 = 10_000;
    const PHASE_STEPS: u32 = 15_000;
    let phases = [(200i16, 50u16), (0, 100), (-150, 0), (1000, 60_000)];
    let (mut armed_count, mut low_count, mut disarmed_count) = (0, 0, 0);
    for (phase, &(scale, offset)) in phases.iter().enumerate() {
        let cfg = CurrentSensorVirtualConfig { scale, offset };
        set_virtual_config(&fc, &cfg);
        for step in 0..PHASE_STEPS {
            let n = phase as u32 * PHASE_STEPS + step;
            // Dreieck 0..1000..0 über 20 s, alle 35 s 5 s nicht scharf,
            // jede 10 s 1 s low_and_stop.
            let triangle = n % 2000;
            let throttle = (if triangle <= 1000 {
                triangle
            } else {
                2000 - triangle
            }) as i32;
            let armed = n % 3500 < 3000;
            let low_and_stop = armed && n % 1000 < 100;
            if !armed {
                disarmed_count += 1;
            } else if low_and_stop {
                low_count += 1;
            } else {
                armed_count += 1;
            }

            let m = sensor.virtual_meter(&cfg, armed, low_and_stop, throttle, DELTA_US);
            c_refresh(DELTA_US, armed, low_and_stop, throttle);
            let c = fc.read::<CVirtualState>("currentMeterVirtualState");
            assert_eq!(m.latest, c.amperage, "latest Schritt {n}");
            assert_eq!(m.amperage, c.amperage, "amperage Schritt {n}");
            assert_eq!(m.mah, c.mah_drawn, "mah Schritt {n}");
        }
    }
    assert!(
        armed_count > 0 && low_count > 0 && disarmed_count > 0,
        "Zweige nicht alle erreicht: armed={armed_count} low={low_count} disarmed={disarmed_count}"
    );
    assert_eq!(
        armed_count + low_count + disarmed_count,
        4 * PHASE_STEPS,
        "Schrittzahl"
    );
}
