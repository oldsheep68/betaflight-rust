// SPDX-License-Identifier: GPL-3.0-or-later
//! Versorgungsspannung und Chiptemperatur. Der C-Teil fehlt im Vergleichsbau; hier steht seine Rechnung.

use bf_sensors::adc_internal::{AdcInternal, Factory, Scale};

const FACTORY: Factory = Factory {
    vrefint: 1500,
    low: 930,
    high: 1200,
    cal_mv: 3300,
};

/// drivers/adc.c:52 und :64, in `i64` ohne Überlauf nachgerechnet
fn c(f: Factory, vrefint: u16, raw: u16) -> (u16, i16) {
    let cal = i64::from(f.cal_mv);
    let vref = if vrefint == 0 {
        f.cal_mv
    } else {
        (i64::from(f.vrefint) * cal / i64::from(vrefint)) as u16
    };
    let slope = 80_000 / (i64::from(f.high) - i64::from(f.low));
    let mv = i64::from(raw) * i64::from(vref) / cal;
    (
        vref,
        (((mv - i64::from(f.low)) * slope + 500) / 1000 + 30) as i16,
    )
}

#[test]
fn matches_formula() {
    for vrefint in (1300..1700).step_by(7) {
        for raw in (700..1400).step_by(3) {
            let mut a = AdcInternal::new(FACTORY);
            (0..8).for_each(|_| a.update(vrefint, raw));
            assert_eq!((a.vref_mv, a.core_c), c(FACTORY, vrefint, raw));
        }
    }
    // Von Hand: 1500 ergibt 3300 mV; 930 sind 30 °C; 1200 sind 109,92 °C, abgeschnitten nach +0,5
    let mut a = AdcInternal::new(FACTORY);
    (0..8).for_each(|_| a.update(1500, 930));
    assert_eq!((a.vref_mv, a.core_c), (3300, 30));
    (0..8).for_each(|_| a.update(1500, 1200));
    assert_eq!((a.vref_mv, a.core_c), (3300, 110));
}

/// Der G4 wird bei 3,0 V kalibriert (stm32g4xx_ll_adc.h:342)
#[test]
fn calibrated_at_3000_mv() {
    let f = Factory {
        vrefint: 1650,
        cal_mv: 3000,
        ..FACTORY
    };
    let mut a = AdcInternal::new(f);
    // 1650 bei 3,0 V, jetzt 1500: 3,3 V. Der Sensor zeigt bei 30 °C 930 * 3000 / 3300.
    (0..8).for_each(|_| a.update(1500, 846));
    assert_eq!((a.vref_mv, a.core_c), (3300, 30));
    assert_eq!((a.vref_mv, a.core_c), c(f, 1500, 846));
}

#[test]
fn averages_eight() {
    let mut a = AdcInternal::new(FACTORY);
    (0..8).for_each(|_| a.update(1500, 930));
    a.update(1580, 930);
    assert_eq!(a.vref_mv, (1500 * 3300 / 1510) as u16);
    (0..7).for_each(|_| a.update(1500, 930));
    assert_eq!(a.vref_mv, (1500 * 3300 / 1510) as u16, "noch im Mittel");
    a.update(1500, 930);
    assert_eq!(a.vref_mv, 3300);
}

#[test]
fn broken_values_do_not_panic() {
    for f in [
        Factory::default(),
        FACTORY,
        Factory {
            vrefint: 0xFFFF,
            low: 0xFFFF,
            high: 0,
            cal_mv: 0xFFFF,
        },
        Factory {
            cal_mv: 0,
            ..FACTORY
        },
    ] {
        let mut a = AdcInternal::new(f);
        for (v, t) in [(0, 0), (1, 0xFFFF), (0xFFFF, 0xFFFF), (0xFFFF, 0)] {
            (0..9).for_each(|_| a.update(v, t));
        }
    }
    let mut a = AdcInternal::new(Factory::default());
    (0..8).for_each(|_| a.update(0, 930));
    assert_eq!((a.vref_mv, a.core_c), (3300, 30));
}

/// AT32F435: ein fester Punkt bei 25 °C und eine Steigung. C: `setScalingFactors`
/// (src/platform/AT32/adc_at32f43x.c:178-194), Rechnung src/main/drivers/adc.c:52-71
#[test]
fn at32_mit_festem_punkt() {
    let scale = Scale {
        vrefint: 1489,
        base: 1575,
        base_c: 25,
        slope_mk: 195,
        cal_mv: 3300,
    };
    for vrefint in [1300u16, 1489, 1500, 1700] {
        for raw in (1000u16..2200).step_by(7) {
            let mut a = AdcInternal::new(scale);
            for _ in 0..8 {
                a.update(vrefint, raw);
            }
            let vref = 1489 * 3300 / i32::from(vrefint);
            let celsius = ((i32::from(raw) * vref / 3300 - 1575) * 195 + 500) / 1000 + 25;
            assert_eq!((i32::from(a.vref_mv), i32::from(a.core_c)), (vref, celsius));
        }
    }
}
