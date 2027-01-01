// SPDX-License-Identifier: GPL-3.0-or-later
//! Zuordnung der Analogeingänge und Motoren am STM32G473. Erwartete Werte von Hand aus den `config.h` der beiden
//! Boards, `adc_stm32g4xx.c`, `dma_reqmap_mcu.c` und `dshot_bitbang.c`.

#[path = "../../bf-hal-g4/tests/common/mod.rs"]
mod common;

use bf_config::boards::{betafpvg473::BETAFPVG473, betafpvg473_v3::BETAFPVG473_V3};
use bf_config::gen_pg::{AdcConfig, MotorConfig};
use bf_config::pg::Config;
use bf_drivers::dshot::packet;
use bf_fw_stm32::adc_g4::{adc_wiring, AdcWiring};
use bf_fw_stm32::motor_out::MotorOut;
use bf_fw_stm32::motor_setup_g4::{dma_index, dshot};
use bf_hal_g4::dshot_port::{Buffers, DmaChannel, Protocol, Setup, MAX_MOTORS};
use bf_hal_stm32::gpio::{Gpio, Pin};
use common::Model;

const CLK: u32 = 168_000_000;

const fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

fn adc(change: impl Fn(&mut AdcConfig), allowed: &'static [Pin]) -> Option<AdcWiring> {
    let mut cfg = Config::with_board(&BETAFPVG473);
    change(cfg.get_mut::<AdcConfig>());
    let gpio = Gpio::new(allowed);
    adc_wiring(&cfg, |p| gpio.check(p))
}

const A1: &[Pin] = &[pin(0, 1)];
const A0_A1: &[Pin] = &[pin(0, 0), pin(0, 1), pin(0, 4)];

#[test]
fn analogeingaenge_der_boards() {
    let w = adc(|_| {}, A0_A1).unwrap();
    let first = w.devices[0].unwrap();
    // dmaopt 6 ist Kanal 7 von DMA1; PA0 und PA1 sind Kanal 1 und 2
    assert_eq!(first.dma_channel, 7);
    assert_eq!(
        first.inputs,
        [Some((pin(0, 0), 1)), Some((pin(0, 1), 2)), None, None]
    );
    assert_eq!(w.devices[1], None);
    assert_eq!(w.slots, [Some((0, 0)), Some((0, 1)), None, None]);

    // V3: Akku an PA4, das nur Wandler 2 messen kann (Kanal 17), Strom an PA0
    let cfg = Config::with_board(&BETAFPVG473_V3);
    let w = adc_wiring(&cfg, |_| Ok(())).unwrap();
    let [Some(first), Some(second)] = w.devices else {
        panic!("beide Wandler")
    };
    assert_eq!((first.dma_channel, second.dma_channel), (7, 8));
    assert_eq!(first.inputs[0], Some((pin(0, 0), 1)));
    assert_eq!(second.inputs[0], Some((pin(0, 4), 17)));
    assert_eq!(w.slots, [Some((1, 0)), Some((0, 0)), None, None]);
}

#[test]
fn analogeingaenge_fallen_einzeln_weg() {
    assert_eq!(
        adc(|c| c.vbat_enabled = 0, A0_A1).unwrap().slots,
        [None, Some((0, 0)), None, None]
    );
    // nicht freigegeben
    assert_eq!(
        adc(|_| {}, A1).unwrap().slots,
        [None, Some((0, 0)), None, None]
    );
    // PA4 braucht Wandler 2, der hier keinen DMA-Kanal hat
    let w = adc(|c| c.vbat_ioTag = 0x14, A0_A1).unwrap();
    assert_eq!(w.slots, [None, Some((0, 0)), None, None]);
    // gleicher Kanal für beide Wandler: der zweite bleibt ohne
    let w = adc(|c| c.dmaopt = [6, 6, -1], A0_A1).unwrap();
    assert_eq!(w.devices[1], None);
    // ohne Kanal für Wandler 1 gibt es nichts; 8 wäre DMA2
    for opt in [-1, 8, 127] {
        assert!(adc(|c| c.dmaopt[0] = opt, A0_A1).is_none(), "{opt}");
    }
    assert_eq!(
        adc(|c| c.dmaopt[0] = 7, A0_A1).unwrap().devices[0]
            .unwrap()
            .dma_channel,
        8
    );
    let w = adc(
        |c| {
            c.vrefIntCalibration = 1;
            c.tempSensorCalibration1 = 2;
            c.tempSensorCalibration2 = 3;
        },
        A0_A1,
    );
    let c = w.unwrap().calibration;
    assert_eq!((c.vrefint, c.temperature_30, c.temperature_110), (1, 2, 3));
}

fn motors(change: impl Fn(&mut MotorConfig), busy: u16) -> Option<Setup> {
    let mut cfg = Config::with_board(&BETAFPVG473);
    change(cfg.get_mut::<MotorConfig>());
    dshot(&cfg, CLK, 4, busy)
}

/// (Port, Timer, Kanal ab 0, DMA-Kanal) je belegtem Taktgeber
fn pacers(s: &Setup) -> Vec<(u8, u8, u8, u8)> {
    s.pacers
        .iter()
        .flatten()
        .map(|p| {
            assert_eq!((p.clock_hz, p.dma.controller), (CLK, 1));
            (p.port, p.tim, p.channel, p.dma.channel)
        })
        .collect()
}

#[test]
fn motoren_des_boards() {
    let s = motors(|_| {}, 0).unwrap();
    let want = [pin(1, 0), pin(1, 1), pin(1, 6), pin(2, 13)].map(Some);
    assert_eq!(s.pins[..4], want);
    assert!(s.pins[4..].iter().all(Option::is_none));
    assert_eq!((s.protocol, s.bidirectional), (Protocol::Dshot600, false));
    // ein Taktgeber je Port: zuerst Port B, dann Port C
    assert_eq!(pacers(&s), [(1, 8, 0, 1), (2, 8, 1, 2)]);

    let s = motors(
        |m| {
            m.dev_motorOutputReordering = [3, 0, 1, 2, 4, 5, 6, 7];
            m.dev_useDshotTelemetry = 1;
            m.dev_motorProtocol = 5;
        },
        0,
    )
    .unwrap();
    let want = [pin(2, 13), pin(1, 0), pin(1, 1), pin(1, 6)].map(Some);
    assert_eq!(s.pins[..4], want);
    assert_eq!((s.protocol, s.bidirectional), (Protocol::Dshot150, true));
    assert_eq!(pacers(&s), [(2, 8, 0, 1), (1, 8, 1, 2)]);
}

#[test]
fn taktgeber_weichen_belegten_kanaelen_aus() {
    let channel = |controller, channel| {
        1 << dma_index(DmaChannel {
            controller,
            channel,
        })
    };
    let s = motors(|_| {}, channel(1, 1) | channel(1, 3)).unwrap();
    assert_eq!(pacers(&s), [(1, 8, 1, 2), (2, 8, 3, 4)]);
    // dieselben Kanalnummern von DMA2 stören nicht
    let s = motors(|_| {}, channel(2, 1) | channel(2, 2) | channel(1, 7)).unwrap();
    assert_eq!(pacers(&s), [(1, 8, 0, 1), (2, 8, 1, 2)]);
    for (setting, tim) in [(0, 8), (1, 1), (2, 8)] {
        let s = motors(|m| m.dev_useDshotBitbangedTimer = setting, 0).unwrap();
        assert_eq!(pacers(&s), [(1, tim, 0, 1), (2, tim, 1, 2)]);
    }
    assert!(motors(|_| {}, 0b0111).is_none());
    assert!(motors(|_| {}, 0b0011).is_some());
}

#[test]
fn abgelehnte_motoren() {
    // analoge Protokolle, Proshot, ausgeschaltet
    for protocol in [0, 1, 2, 3, 4, 8, 9] {
        assert!(
            motors(|m| m.dev_motorProtocol = protocol, 0).is_none(),
            "{protocol}"
        );
    }
    // ohne Pin, USB und Debug-Anschluss
    for tag in [0, 0x1B, 0x1C, 0x1D, 0x1E] {
        assert!(motors(|m| m.dev_ioTags[2] = tag, 0).is_none(), "{tag:#x}");
    }
    assert!(motors(|m| m.dev_ioTags[2] = 0x1A, 0).is_some());
    assert!(motors(|m| m.dev_motorOutputReordering[1] = 200, 0).is_none());
}

/// Paket eines Motors aus den Wörtern für BSRR: Im mittleren Drittel eines Bits wird der Pin bei einer 0 gelöscht.
fn decode(words: &[u32], num: u8) -> u16 {
    (0..16).fold(0, |v, bit| {
        let clear = words[bit * 3 + 1] >> (num + 16) & 1;
        v << 1 | (1 - clear as u16)
    })
}

#[test]
fn werte_kommen_als_pakete_auf_die_ports() {
    let cfg = Config::with_board(&BETAFPVG473);
    let setup = dshot(&cfg, CLK, 4, 0).unwrap();
    let model = Model::new();
    let buffers: &'static mut Buffers = Box::leak(Box::default());
    let ptr: *const Buffers = buffers;
    let mut out = MotorOut::with_port(&model, &setup, 4, &cfg, 1000, buffers).unwrap();
    // SAFETY: Der Kasten lebt bis zum Ende; gelesen wird nur zwischen zwei Aufrufen des Treibers.
    let sent = || {
        let b = unsafe { &*ptr };
        [
            decode(&b.output[0], 0),
            decode(&b.output[0], 1),
            decode(&b.output[0], 6),
            decode(&b.output[1], 13),
        ]
    };
    let mut values = [0.0; MAX_MOTORS];
    values[..4].copy_from_slice(&[100.0, 500.0, 1000.0, 2047.0]);

    // ausgeschaltet wird kein Register angefasst
    model.clear_log();
    out.write(&values, 0);
    assert_eq!(model.log(), []);

    // Der Takt des vorigen Pakets ist durch: Kanäle abgeschaltet, Merker gemeldet
    let finish = |out: &mut MotorOut<_>| {
        for channel in [1u8, 2] {
            let n = u32::from(channel) - 1;
            model.set(0x4002_0008 + 0x14 * n, 0);
            model.set(0x4002_000C + 0x14 * n, 0);
            model.set(0x4002_0000, 0b0010 << (4 * n));
            let dma = DmaChannel {
                controller: 1,
                channel,
            };
            out.on_interrupt(dma, 0);
        }
    };
    finish(&mut out);
    out.enable(1);
    assert!(out.ready(0));
    out.write(&values, 1000);
    assert_eq!(
        sent(),
        [100, 500, 1000, 2047].map(|v| packet(v, false, false))
    );

    finish(&mut out);
    // ein unmöglicher Wert stoppt alle Motoren. C-FIX(F-123)
    values[2] = f32::NAN;
    out.write(&values, 2000);
    assert_eq!(sent(), [packet(0, false, false); 4]);

    finish(&mut out);
    out.disable();
    model.clear_log();
    out.write(&values, 3000);
    assert_eq!(model.log(), []);
}
