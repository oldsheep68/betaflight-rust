// SPDX-License-Identifier: GPL-3.0-or-later
//! Analogeingänge aus der Konfiguration des JHEF405PRO.

use bf_config::boards::betafpvf405::BETAFPVF405;
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::AdcConfig;
use bf_config::pg::Config;
use bf_fw_stm32::adc::{adc_wiring, gyro_tx_stream, source, AdcWiring, Input};
use bf_hal_stm32::gpio::{Gpio, Pin};

const PC0: Pin = Pin { port: 2, num: 0 };
const PC1: Pin = Pin { port: 2, num: 1 };
const PC2: Pin = Pin { port: 2, num: 2 };
const PC3: Pin = Pin { port: 2, num: 3 };
const PA4: Pin = Pin { port: 0, num: 4 };

fn wiring(change: impl Fn(&mut AdcConfig)) -> Option<AdcWiring> {
    let mut cfg = Config::with_board(&JHEF405PRO);
    change(cfg.get_mut::<AdcConfig>());
    adc_wiring(&cfg, &Gpio::new(&[PC0, PC2, PC3, PA4]))
}

#[test]
fn board_wiring() {
    let w = wiring(|_| {}).unwrap();
    assert_eq!((w.device, w.dma), (1, (0, 0)));
    let input = |pin, channel| Some(Input { pin, channel });
    assert_eq!(
        w.inputs,
        [input(PC3, 13), input(PC2, 12), None, input(PC0, 10)]
    );
    let slots: Vec<_> = (0..5).map(|s| w.slot(s)).collect();
    assert_eq!(slots, [Some(0), Some(1), None, Some(2), None]);
    assert_eq!(w.slot(source::RSSI), Some(2));
}

#[test]
fn unusable_inputs_drop_out_alone() {
    let w = wiring(|c| c.vbat_enabled = 0).unwrap();
    assert_eq!((w.slot(0), w.slot(1), w.slot(3)), (None, Some(0), Some(1)));
    // PB0 trägt einen Motor und ist nicht freigegeben; PC6 hat keinen Kanal
    for tag in [0x20, 0x36, 0] {
        assert_eq!(wiring(|c| c.current_ioTag = tag).unwrap().slot(1), None);
    }
    // PA4 gibt es an ADC3 nicht
    let w = wiring(|c| {
        (c.device, c.dmaopt) = (3, [0; 3]);
        c.current_ioTag = 0x14;
    })
    .unwrap();
    assert_eq!((w.device, w.dma), (3, (0, 2)));
    assert_eq!((w.slot(0), w.slot(1)), (Some(0), None));
}

#[test]
fn refuses_device_or_stream() {
    for device in [-1, 0, 4] {
        assert!(wiring(|c| c.device = device).is_none());
    }
    // ADC2 mit Option 0 liegt auf dem Empfangsstrom des Gyros
    let adc2 = |opt| {
        wiring(|c| {
            c.device = 2;
            c.dmaopt = [opt; 3];
        })
    };
    assert!(adc2(0).is_none());
    assert_eq!(adc2(1).unwrap().dma, (3, 1));
    assert!(wiring(|c| c.dmaopt = [-1; 3]).is_none());
    assert_eq!(wiring(|c| c.dmaopt = [1; 3]).unwrap().dma, (4, 0));
}

#[test]
fn gyro_makes_way_for_the_adc() {
    assert_eq!(gyro_tx_stream(None), 3);
    assert_eq!(gyro_tx_stream(wiring(|_| {}).as_ref()), 3);
    // BETAFPVF405: ADC2 auf Strom 3
    let cfg = Config::with_board(&BETAFPVF405);
    let w = adc_wiring(&cfg, &Gpio::new(&[PC0, PC1, PC2])).unwrap();
    assert_eq!((w.device, w.dma), (2, (3, 1)));
    assert_eq!(
        [w.slot(0), w.slot(1), w.slot(3)],
        [Some(0), Some(1), Some(2)]
    );
    assert_eq!(gyro_tx_stream(Some(&w)), 5);
}
