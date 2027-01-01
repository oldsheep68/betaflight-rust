// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/adc_at32f43x.c
//! Analogwandler gegen das Registermodell aus `tests/common/mod.rs`.

mod common;

use bf_hal_at32::adc::{channel, factory_calibration, Adc, Calibration, INPUTS};
use bf_hal_at32::gpio::Pin;
use bf_hal_at32::regs::{
    ADC1_BASE, ADC1_CTRL1, ADC1_CTRL2, ADC1_ODT, ADC1_OSQ1, ADC1_OSQ2, ADC1_OSQ3, ADC1_OVSP,
    ADC1_SPT1, ADC1_SPT2, ADC1_STS, ADCCOM_BASE, ADCCOM_CCTRL, ADCCOM_CCTRL_ADCDIV,
    ADCCOM_CCTRL_ADCDIV4, ADCCOM_CCTRL_ITSRVEN, ADC_CTRL1_CRSEL, ADC_CTRL1_SQEN, ADC_CTRL2_ADCAL,
    ADC_CTRL2_ADCALINIT, ADC_CTRL2_ADCEN, ADC_CTRL2_DTALIGN, ADC_CTRL2_OCDMAEN, ADC_CTRL2_OCDRCEN,
    ADC_CTRL2_OCSWTRG, ADC_CTRL2_RPEN, ADC_STS_OCCO, ADC_STS_RDY, CRM_AHBEN1, CRM_AHBEN1_DMA1,
    CRM_APB2EN, CRM_APB2EN_ADC1, CRM_APB2RST, CRM_APB2RST_ADC, DMA1_CH1_CTRL, DMA1_CLR,
    DMA1_MUXC1CTRL, DMA1_MUXSEL, DMAMUX_ADC1,
};
use common::{Model, Op, TestClock};

const BUFFER: u32 = 0x2000_0100;
/// `CTRL` des DMA-Kanals ohne CHEN: Kreisbetrieb, Speicher zählt, Wort zu Wort.
const DMA_CTRL_WERT: u32 = 1 << 5 | 1 << 7 | 2 << 8 | 2 << 10;
const DMA_CHEN: u32 = 1;

/// Registermodell, das die Bereit-Bits wie der Chip setzt: Mit ADCEN wird RDY
/// gesetzt, ADCALINIT und ADCAL löschen sich nach dem Schreiben von selbst.
/// `fehlt` lässt eines der drei Bits aus.
fn chip(fehlt: Option<u32>) -> Model {
    Model::with_hook(move |regs, op| {
        let Op::Write(ADC1_CTRL2, v) = op else {
            return;
        };
        let mut sts = regs.get(&ADC1_STS).copied().unwrap_or(0);
        if v & ADC_CTRL2_ADCEN != 0 && fehlt != Some(ADC_STS_RDY) {
            sts |= ADC_STS_RDY;
        }
        regs.insert(ADC1_STS, sts);
        let mut ctrl2 = v;
        if v & ADC_CTRL2_ADCALINIT != 0 && fehlt != Some(ADC_CTRL2_ADCALINIT) {
            ctrl2 &= !ADC_CTRL2_ADCALINIT;
        }
        if v & ADC_CTRL2_ADCAL != 0 && fehlt != Some(ADC_CTRL2_ADCAL) {
            ctrl2 &= !ADC_CTRL2_ADCAL;
        }
        regs.insert(ADC1_CTRL2, ctrl2);
    })
}

fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

#[test]
fn pin_zuordnung_aus_der_c_tabelle() {
    // Von Hand abgeschrieben aus `adcTagMap` in
    // src/platform/AT32/adc_at32f43x.c:103-117: (Port, Pin, Kanal, auch ADC3).
    let tabelle: &[(u8, u8, u8, bool)] = &[
        (0, 0, 0, true),
        (0, 1, 1, true),
        (0, 2, 2, true),
        (0, 3, 3, true),
        (0, 4, 4, false),
        (0, 5, 5, false),
        (0, 6, 6, false),
        (0, 7, 7, false),
        (1, 0, 8, false),
        (1, 1, 9, false),
        (2, 0, 10, true),
        (2, 1, 11, true),
        (2, 2, 12, true),
        (2, 3, 13, true),
        (2, 4, 14, false),
        (2, 5, 15, false),
    ];
    for &(port, num, kanal, adc3) in tabelle {
        let p = pin(port, num);
        assert_eq!(channel(p, 1), Some(kanal), "P{port}{num} an ADC1");
        assert_eq!(channel(p, 2), Some(kanal), "P{port}{num} an ADC2");
        assert_eq!(channel(p, 3), adc3.then_some(kanal), "P{port}{num} an ADC3");
        assert_eq!((channel(p, 0), channel(p, 4)), (None, None));
    }
    // Alle übrigen Pins des Chips haben keinen Eingang.
    for port in 0..=7 {
        for num in 0..16 {
            if !tabelle.iter().any(|&(p, n, _, _)| p == port && n == num) {
                assert_eq!(channel(pin(port, num), 1), None, "P{port}{num}");
            }
        }
    }
}

#[test]
fn new_prueft_argumente_ohne_register() {
    let m = Model::new();
    assert!(Adc::new(&m, 1, &[0, 1, 2, 3], BUFFER).is_some());
    assert!(Adc::new(&m, 1, &[], BUFFER).is_some());
    assert!(
        Adc::new(&m, 0, &[0], BUFFER).is_none(),
        "Kanal 0 gibt es nicht"
    );
    assert!(Adc::new(&m, 8, &[0], BUFFER).is_none(), "DMA1 hat 7 Kanäle");
    assert!(
        Adc::new(&m, 1, &[0; INPUTS + 1], BUFFER).is_none(),
        "zu viele Eingänge"
    );
    assert!(
        Adc::new(&m, 1, &[16], BUFFER).is_none(),
        "16 und 17 legt der Treiber selbst an"
    );
    assert!(m.log().is_empty(), "new beschreiben keine Register");
}

#[test]
fn register_mit_vier_eingaengen() {
    let m = chip(None);
    let clock = TestClock::default();
    // PA0, PA5, PC0, PC5: je einer aus jeder Gruppe der C-Tabelle.
    let mut adc = Adc::new(&m, 3, &[0, 5, 10, 15], BUFFER).unwrap();
    assert!(adc.start(&clock));

    // Takt und Reset.
    assert_eq!(m.get(CRM_APB2RST) & CRM_APB2RST_ADC, 0, "Reset gelöst");
    assert_eq!(m.get(CRM_APB2EN) & CRM_APB2EN_ADC1, CRM_APB2EN_ADC1);
    assert_eq!(m.get(CRM_AHBEN1) & CRM_AHBEN1_DMA1, CRM_AHBEN1_DMA1);

    // Gemeinsame Konfiguration: HCLK/4, Temperatursensor und Referenz ein.
    assert_eq!(m.get(ADCCOM_CCTRL), 2 << 16 | 1 << 23);

    // ADC1: Folge und Kreisbetrieb, 12 Bit (CRSEL = 0), sechs Plätze.
    assert_eq!(m.get(ADC1_CTRL1), ADC_CTRL1_SQEN);
    assert_eq!(m.get(ADC1_OSQ1), 5 << 20, "Länge 6 minus 1");
    // Folge: 0, 5, 10, 15, dann Temperatur 16 und Referenz 17.
    assert_eq!(
        m.get(ADC1_OSQ3),
        5 << 5 | 10 << 10 | 15 << 15 | 16 << 20 | 17 << 25
    );
    // Abtastzeit 640,5 Takte (7) je Kanal: 0 und 5 in SPT2,Rest in SPT1.
    assert_eq!(m.get(ADC1_SPT2), 7 | 7 << 15);
    assert_eq!(m.get(ADC1_SPT1), 7 | 7 << 15 | 7 << 18 | 7 << 21);
    // Übersampling: ein, Faktor 4, Schiebe 2.
    assert_eq!(m.get(ADC1_OVSP), 1 | 1 << 2 | 2 << 5);
    // Läuft: ADCEN, DMA-Anforderung und Wiederholung, Software-Trigger.
    assert_eq!(
        m.get(ADC1_CTRL2),
        ADC_CTRL2_RPEN
            | ADC_CTRL2_ADCEN
            | ADC_CTRL2_OCDMAEN
            | ADC_CTRL2_OCDRCEN
            | ADC_CTRL2_OCSWTRG
    );

    // DMA1-Kanal 3: `CTRL = DMA1_CH1_CTRL + 0x14 * (3 - 1)`.
    let ctrl = DMA1_CH1_CTRL + 0x14 * 2;
    assert_eq!(m.get(ctrl), DMA_CTRL_WERT | DMA_CHEN);
    assert_eq!(m.get(ctrl + 4), 6, "sechs Werte im Kreis");
    assert_eq!(m.get(ctrl + 8), ADC1_ODT);
    assert_eq!(m.get(ctrl + 12), BUFFER);
    assert_eq!(m.get(DMA1_MUXSEL), 1, "DMAMUX ein");
    assert_eq!(
        m.get(DMA1_MUXC1CTRL + 4 * 2),
        DMAMUX_ADC1,
        "Anforderung von ADC1"
    );
    assert_eq!(m.get(DMA1_CLR), 0xF << 8, "Merker von Kanal 3 gelöscht");

    // Lesen der Eingänge und der internen Kanäle aus dem Puffer.
    for (i, wert) in [11u32, 22, 33, 44, 55, 66].iter().enumerate() {
        m.set(BUFFER + 4 * i as u32, *wert);
    }
    assert_eq!(adc.value(0), Some(11));
    assert_eq!(adc.value(3), Some(44));
    assert_eq!(adc.value(4), None, "nur vier Eingänge");
    assert_eq!(adc.internal(), (66, 55), "Referenz, Temperatur");
}

#[test]
fn reihenfolge_beim_einschalten_und_abgleich() {
    let m = chip(None);
    let clock = TestClock::default();
    let mut adc = Adc::new(&m, 1, &[7], BUFFER).unwrap();
    assert!(adc.start(&clock));

    // Schreibzugriffe in der Reihenfolge von `adcInit`
    // (src/platform/AT32/adc_at32f43x.c:320-424).
    let ctrl = DMA1_CH1_CTRL;
    assert_eq!(
        m.writes(),
        vec![
            (CRM_APB2RST, CRM_APB2RST_ADC),
            (CRM_APB2RST, 0),
            (CRM_APB2EN, CRM_APB2EN_ADC1),
            (ADCCOM_CCTRL, 2 << 16 | 1 << 23),
            (ADC1_CTRL1, ADC_CTRL1_SQEN),
            (ADC1_CTRL2, ADC_CTRL2_RPEN),
            (ADC1_OSQ1, 2 << 20),
            (ADC1_CTRL1, ADC_CTRL1_SQEN),
            (ADC1_OVSP, 1),
            (ADC1_OVSP, 1 | 1 << 2 | 2 << 5),
            (CRM_AHBEN1, CRM_AHBEN1_DMA1),
            (DMA1_MUXSEL, 1),
            (ctrl, 0),
            (ctrl + 4, 0),
            (ctrl + 8, 0),
            (ctrl + 12, 0),
            (DMA1_CLR, 0xF),
            (ctrl, DMA_CTRL_WERT),
            (ctrl + 4, 3),
            (ctrl + 8, ADC1_ODT),
            (ctrl + 12, BUFFER),
            (DMA1_MUXC1CTRL, DMAMUX_ADC1),
            (ctrl, DMA_CTRL_WERT | DMA_CHEN),
            (ADC1_CTRL2, ADC_CTRL2_RPEN | ADC_CTRL2_OCDMAEN),
            (
                ADC1_CTRL2,
                ADC_CTRL2_RPEN | ADC_CTRL2_OCDMAEN | ADC_CTRL2_OCDRCEN
            ),
            (ADC1_SPT2, 7 << 21),
            (ADC1_OSQ3, 7),
            (ADC1_SPT1, 7 << 18),
            (ADC1_OSQ3, 7 | 16 << 5),
            (ADC1_SPT1, 7 << 18 | 7 << 21),
            (ADC1_OSQ3, 7 | 16 << 5 | 17 << 10),
            (
                ADC1_CTRL2,
                ADC_CTRL2_RPEN | ADC_CTRL2_OCDMAEN | ADC_CTRL2_OCDRCEN | ADC_CTRL2_ADCEN
            ),
            (
                ADC1_CTRL2,
                ADC_CTRL2_RPEN
                    | ADC_CTRL2_OCDMAEN
                    | ADC_CTRL2_OCDRCEN
                    | ADC_CTRL2_ADCEN
                    | ADC_CTRL2_ADCALINIT
            ),
            (
                ADC1_CTRL2,
                ADC_CTRL2_RPEN
                    | ADC_CTRL2_OCDMAEN
                    | ADC_CTRL2_OCDRCEN
                    | ADC_CTRL2_ADCEN
                    | ADC_CTRL2_ADCAL
            ),
            (
                ADC1_CTRL2,
                ADC_CTRL2_RPEN
                    | ADC_CTRL2_OCDMAEN
                    | ADC_CTRL2_OCDRCEN
                    | ADC_CTRL2_ADCEN
                    | ADC_CTRL2_OCSWTRG
            ),
        ]
    );

    // Die Wartezeiten lesen zwischen den Schreibzugriffen: RDY nach ADCEN,
    // ADCALINIT und ADCAL je nach ihrem Setzen.
    let log = m.log();
    let nach = |addr: u32, wert: u32, ab: usize| {
        log.iter()
            .enumerate()
            .skip(ab)
            .find(|(_, op)| **op == Op::Write(addr, wert))
            .map(|(i, _)| i)
            .unwrap_or_else(|| panic!("Schreibzugriff {addr:x} {wert:x} fehlt"))
    };
    let lese = |addr: u32, ab: usize, bis: usize| log[ab..bis].contains(&Op::Read(addr));
    let adcen = nach(
        ADC1_CTRL2,
        ADC_CTRL2_RPEN | ADC_CTRL2_OCDMAEN | ADC_CTRL2_OCDRCEN | ADC_CTRL2_ADCEN,
        0,
    );
    let calinit = nach(
        ADC1_CTRL2,
        ADC_CTRL2_RPEN
            | ADC_CTRL2_OCDMAEN
            | ADC_CTRL2_OCDRCEN
            | ADC_CTRL2_ADCEN
            | ADC_CTRL2_ADCALINIT,
        0,
    );
    let calstart = nach(
        ADC1_CTRL2,
        ADC_CTRL2_RPEN | ADC_CTRL2_OCDMAEN | ADC_CTRL2_OCDRCEN | ADC_CTRL2_ADCEN | ADC_CTRL2_ADCAL,
        0,
    );
    let trigger = nach(
        ADC1_CTRL2,
        ADC_CTRL2_RPEN
            | ADC_CTRL2_OCDMAEN
            | ADC_CTRL2_OCDRCEN
            | ADC_CTRL2_ADCEN
            | ADC_CTRL2_OCSWTRG,
        0,
    );
    assert!(lese(ADC1_STS, adcen, calinit), "Warten auf RDY");
    assert!(lese(ADC1_CTRL2, calinit, calstart), "Warten auf ADCALINIT");
    assert!(lese(ADC1_CTRL2, calstart, trigger), "Warten auf ADCAL");
}

#[test]
fn zeitgrenze_bei_jedem_fehlenden_bereit_bit() {
    for fehlt in [ADC_STS_RDY, ADC_CTRL2_ADCALINIT, ADC_CTRL2_ADCAL] {
        let m = chip(Some(fehlt));
        let clock = TestClock::default();
        let mut adc = Adc::new(&m, 1, &[0], BUFFER).unwrap();
        let vorher = clock.0.get();
        assert!(!adc.start(&clock), "Bit {fehlt:#x} bleibt aus");
        // TestClock: 288 Zyklen je Mikrosekunde.
        let mikrosekunden = (clock.0.get() - vorher) / 288;
        assert!(
            mikrosekunden <= 5000,
            "Bit {fehlt:#x}: {mikrosekunden} µs statt höchstens 5 ms"
        );
        assert_eq!(
            m.get(ADC1_CTRL2) & ADC_CTRL2_ADCEN,
            0,
            "Bit {fehlt:#x}: Wandler aus"
        );
        assert_eq!(
            m.get(DMA1_CH1_CTRL) & DMA_CHEN,
            0,
            "Bit {fehlt:#x}: DMA-Kanal aus"
        );
    }
}

#[test]
fn verpasster_wert_startet_neu() {
    let m = chip(None);
    let clock = TestClock::default();
    let mut adc = Adc::new(&m, 2, &[3, 4], BUFFER).unwrap();
    assert!(adc.start(&clock));

    // Ohne Merker liest `supervise` nur den Status, schreibt nichts.
    m.clear_log();
    adc.supervise();
    assert_eq!(m.log(), vec![Op::Read(ADC1_STS)]);
    assert_eq!(adc.overruns, 0);

    // OCCO gesetzt: ein Wert wurde verpasst.
    m.set(ADC1_STS, ADC_STS_OCCO);
    m.clear_log();
    adc.supervise();
    assert_eq!(adc.overruns, 1);

    // Reihenfolge wie auf dem F405: Anforderung aus, Kanal neu laden,
    // Merker löschen, Anforderung an, neu triggern.
    let ctrl = DMA1_CH1_CTRL + 0x14;
    let laeuft = ADC_CTRL2_RPEN
        | ADC_CTRL2_ADCEN
        | ADC_CTRL2_OCDMAEN
        | ADC_CTRL2_OCDRCEN
        | ADC_CTRL2_OCSWTRG;
    assert_eq!(
        m.writes(),
        vec![
            (ADC1_CTRL2, laeuft & !ADC_CTRL2_OCDMAEN),
            (ctrl, 0),
            (ctrl + 4, 0),
            (ctrl + 8, 0),
            (ctrl + 12, 0),
            (DMA1_CLR, 0xF << 4),
            (ctrl, DMA_CTRL_WERT),
            (ctrl + 4, 4),
            (ctrl + 8, ADC1_ODT),
            (ctrl + 12, BUFFER),
            (ctrl, DMA_CTRL_WERT | DMA_CHEN),
            (ADC1_STS, !ADC_STS_OCCO),
            (ADC1_CTRL2, laeuft),
            (ADC1_CTRL2, laeuft),
        ]
    );

    // Danach wieder richtige Werte aus dem Puffer.
    for (i, wert) in [100u32, 200, 300, 400].iter().enumerate() {
        m.set(BUFFER + 4 * i as u32, *wert);
    }
    assert_eq!(adc.value(0), Some(100));
    assert_eq!(adc.value(1), Some(200));
    assert_eq!(adc.value(2), None);
    assert_eq!(adc.internal(), (400, 300), "Referenz, Temperatur");
}

#[test]
fn interne_kanaele_und_kalibrierung() {
    // Ohne Eingänge laufen nur Temperatur und Referenz.
    let m = chip(None);
    let clock = TestClock::default();
    let mut adc = Adc::new(&m, 1, &[], BUFFER).unwrap();
    assert!(adc.start(&clock));
    assert_eq!(m.get(ADC1_OSQ1), 1 << 20, "zwei Plätze");
    assert_eq!(m.get(ADC1_OSQ3), 16 | 17 << 5);
    assert_eq!(m.get(ADC1_SPT1), 7 << 18 | 7 << 21);
    assert_eq!(m.get(DMA1_CH1_CTRL + 4), 2);

    // Wie im C-Original: nie bezig, Start ohne Wirkung.
    assert!(!adc.internal_busy());
    adc.start_internal();
    assert!(!adc.internal_busy());

    m.set(BUFFER, 900);
    m.set(BUFFER + 4, 1500);
    assert_eq!(adc.internal(), (1500, 900), "Referenz, Temperatur");
    assert_eq!(adc.value(0), None, "keine Eingänge");

    // Feste Werte aus C, der Chip hat keinen Systemspeicher dafür.
    assert_eq!(
        factory_calibration(),
        Calibration {
            vrefint: 1489,
            temperature_25: 1575,
            slope_mk: 195
        }
    );
}

#[test]
fn register_konstanten_wie_im_c_header() {
    // Literalwerte aus den C-Headern. Die übrigen Tests benutzen dieselben
    // Konstanten wie der Treiber, darum wandert eine Änderung in `regs.rs`
    // dort still in die Erwartungswerte mit; hier bleibt sie sichtbar.
    // Fundstellen: Basisadressen in `at32f435_437.h` (cmsis/cm4/device_support,
    // PERIPH_BASE = 0x4000_0000, APB2PERIPH_BASE = +0x1_0000, AHBPERIPH1_BASE =
    // +0x2_0000), Register und Bits in `at32f435_437_adc.h`, `at32f435_437_crm.h`
    // und `at32f435_437_dma.h`.
    let faelle: &[(&str, u32, u32)] = &[
        ("ADC1_BASE", ADC1_BASE, 0x4001_2000),
        ("ADC1_STS", ADC1_STS, 0x4001_2000),
        ("ADC1_CTRL1", ADC1_CTRL1, 0x4001_2004),
        ("ADC1_CTRL2", ADC1_CTRL2, 0x4001_2008),
        ("ADC1_SPT1", ADC1_SPT1, 0x4001_200C),
        ("ADC1_SPT2", ADC1_SPT2, 0x4001_2010),
        ("ADC1_OSQ1", ADC1_OSQ1, 0x4001_202C),
        ("ADC1_OSQ2", ADC1_OSQ2, 0x4001_2030),
        ("ADC1_OSQ3", ADC1_OSQ3, 0x4001_2034),
        ("ADC1_ODT", ADC1_ODT, 0x4001_204C),
        ("ADC1_OVSP", ADC1_OVSP, 0x4001_2080),
        ("ADCCOM_BASE", ADCCOM_BASE, 0x4001_2300),
        ("ADCCOM_CCTRL", ADCCOM_CCTRL, 0x4001_2304),
        ("ADCCOM_CCTRL_ADCDIV", ADCCOM_CCTRL_ADCDIV, 0xF << 16),
        ("ADCCOM_CCTRL_ADCDIV4", ADCCOM_CCTRL_ADCDIV4, 2 << 16),
        ("ADCCOM_CCTRL_ITSRVEN", ADCCOM_CCTRL_ITSRVEN, 1 << 23),
        ("ADC_STS_OCCO", ADC_STS_OCCO, 1 << 5),
        ("ADC_STS_RDY", ADC_STS_RDY, 1 << 6),
        ("ADC_CTRL1_SQEN", ADC_CTRL1_SQEN, 1 << 8),
        ("ADC_CTRL1_CRSEL", ADC_CTRL1_CRSEL, 3 << 24),
        ("ADC_CTRL2_ADCEN", ADC_CTRL2_ADCEN, 1),
        ("ADC_CTRL2_RPEN", ADC_CTRL2_RPEN, 1 << 1),
        ("ADC_CTRL2_ADCAL", ADC_CTRL2_ADCAL, 1 << 2),
        ("ADC_CTRL2_ADCALINIT", ADC_CTRL2_ADCALINIT, 1 << 3),
        ("ADC_CTRL2_OCDMAEN", ADC_CTRL2_OCDMAEN, 1 << 8),
        ("ADC_CTRL2_OCDRCEN", ADC_CTRL2_OCDRCEN, 1 << 9),
        ("ADC_CTRL2_DTALIGN", ADC_CTRL2_DTALIGN, 1 << 11),
        ("ADC_CTRL2_OCSWTRG", ADC_CTRL2_OCSWTRG, 1 << 30),
        ("CRM_APB2RST", CRM_APB2RST, 0x4002_3824),
        ("CRM_APB2RST_ADC", CRM_APB2RST_ADC, 1 << 8),
        ("CRM_APB2EN", CRM_APB2EN, 0x4002_3844),
        ("CRM_APB2EN_ADC1", CRM_APB2EN_ADC1, 1 << 8),
        ("CRM_AHBEN1", CRM_AHBEN1, 0x4002_3830),
        ("CRM_AHBEN1_DMA1", CRM_AHBEN1_DMA1, 1 << 22),
        ("DMA1_CLR", DMA1_CLR, 0x4002_6404),
        ("DMA1_CH1_CTRL", DMA1_CH1_CTRL, 0x4002_6408),
        ("DMA1_MUXSEL", DMA1_MUXSEL, 0x4002_6500),
        ("DMA1_MUXC1CTRL", DMA1_MUXC1CTRL, 0x4002_6504),
        ("DMAMUX_ADC1", DMAMUX_ADC1, 0x05),
    ];
    for &(name, ist, soll) in faelle {
        assert_eq!(ist, soll, "{name} weicht vom C-Header ab");
    }
}

#[test]
fn vorbelegte_register_werden_exakt_ueberschrieben() {
    // `Mmio::modify` schreibt `(alt & !maske) | wert`, der Wert wird nicht
    // maskiert. Steht ein Register auf 0, fällt eine falsche Maske nicht auf.
    // Darum sind die Register, die der Treiber nur teilweise überschreibt,
    // hier vorbelegt (auf 1, ein falsches Bit oder eine falsche Abtastzeit),
    // und der Endwert wird exakt gegen die Literale aus dem C-Header geprüft.
    let m = chip(None);
    let clock = TestClock::default();
    m.set(CRM_APB2RST, u32::MAX);
    m.set(ADCCOM_CCTRL, u32::MAX);
    m.set(ADC1_CTRL1, 3 << 24); // CRSEL = 3: der Treiber muss 12 Bit (0) einstellen
    m.set(ADC1_CTRL2, 1 << 11); // DTALIGN = 1: der Treiber muss Rechtsausrichtung herstellen
    m.set(ADC1_OSQ1, u32::MAX);
    m.set(ADC1_OSQ3, u32::MAX);
    m.set(ADC1_SPT1, 0xAAAA_AAAA); // in jedem Kanalfeld eine falsche Abtastzeit
    m.set(ADC1_SPT2, 0xAAAA_AAAA);
    m.set(ADC1_OVSP, u32::MAX);
    m.set(DMA1_MUXC1CTRL + 4 * 2, u32::MAX); // DMAMUX des Kanals 3
    let mut adc = Adc::new(&m, 3, &[0, 5, 10, 15], BUFFER).unwrap();
    assert!(adc.start(&clock));

    // Reset gesetzt und wieder gelöst, der Rest des Registers unangetastet.
    // C: adcrst, Bit 8 in `CRM_APB2RST` (at32f435_437_crm.h, apb2rst_bit).
    assert_eq!(m.get(CRM_APB2RST), !(1 << 8));
    // Gemeinsame Konfiguration: Maske und Wert wie im Treiber, Felder in
    // `cctrl_bit` (at32f435_437_adc.h:827-843); vbaten (Bit 22) muss aus sein.
    let maske: u32 = 0x1F | 0xF << 8 | 1 << 13 | 3 << 14 | 0xF << 16 | 1 << 22 | 1 << 23 | 1 << 28;
    assert_eq!(m.get(ADCCOM_CCTRL), !maske | (2 << 16 | 1 << 23));
    // Folge ein (sqen, Bit 8), Auflösung 12 Bit (crsel, Bits 25:24 = 0).
    assert_eq!(m.get(ADC1_CTRL1), 1 << 8);
    // Rechtsausrichtung (dtalign, Bit 11 = 0), läuft mit ADCEN, RPEN, OCDMAEN,
    // OCDRCEN und OCSWTRG (ctrl2_bit, at32f435_437_adc.h:467-484).
    assert_eq!(m.get(ADC1_CTRL2), 1 | 1 << 1 | 1 << 8 | 1 << 9 | 1 << 30);
    // Folgenlänge 6 minus 1 an oclen, Bits 23:20 (osq1_bit).
    assert_eq!(m.get(ADC1_OSQ1), !(0xF << 20) | (5 << 20));
    // Folge 0, 5, 10, 15, 16, 17 auf den Plätzen 1 bis 6, je 5 Bit ab Bit 0
    // (osq3_bit); Bits 31:30 bleiben unangetastet.
    assert_eq!(
        m.get(ADC1_OSQ3),
        !0x3FFF_FFFF | (5 << 5 | 10 << 10 | 15 << 15 | 16 << 20 | 17 << 25)
    );
    // Abtastzeit 640,5 Takte (7) je Kanal: 0 und 5 in SPT2, 10, 15, 16 und 17
    // in SPT1 (spt1_bit/spt2_bit, je 3 Bit je Kanal); die übrigen Kanalfelder
    // behalten die vorbelegte falsche Abtastzeit.
    assert_eq!(
        m.get(ADC1_SPT2),
        (0xAAAA_AAAA & !(7 | 7 << 15)) | (7 | 7 << 15)
    );
    assert_eq!(
        m.get(ADC1_SPT1),
        (0xAAAA_AAAA & !(7 | 7 << 15 | 7 << 18 | 7 << 21)) | (7 | 7 << 15 | 7 << 18 | 7 << 21)
    );
    // Übersampling: oosen = 1, osrsel = 1 (Faktor 4), osssel = 2 (Schiebe 2),
    // ovsp_bit in at32f435_437_adc.h:748-760.
    assert_eq!(m.get(ADC1_OVSP), !(7 << 2 | 0xF << 5) | (1 << 2 | 2 << 5));
    // DMAMUX: reqsel (Bits 6:0) auf ADC1 (5), Rest unangetastet.
    // C: DMAMUX_DMAREQ_ID_ADC1 in at32f435_437_dma.h:195.
    assert_eq!(m.get(DMA1_MUXC1CTRL + 4 * 2), !0x7F | 0x05);
}
