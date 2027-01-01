// SPDX-License-Identifier: GPL-3.0-or-later
//! Serielle Schnittstellen aus der Konfiguration des JHEF405PRO.

use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::gen_pg::SerialPinConfig;
use bf_config::pg::Config;
use bf_fw_stm32::uart::{
    deviation_permille, port_list, test_byte, uart_wiring, Options, UartWiring, TEST_RUNS,
};
use bf_hal_stm32::gpio::{Gpio, Pin, Pull};

const fn p(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

static ALLOWED: &[Pin] = &[
    p(1, 6),
    p(0, 10),
    p(3, 5),
    p(3, 6),
    p(1, 10),
    p(1, 11),
    p(0, 0),
    p(0, 1),
    p(2, 6),
    p(2, 7),
    p(2, 13),
];

fn wiring(id: u8, change: impl Fn(&mut SerialPinConfig)) -> Option<UartWiring> {
    let mut cfg = Config::with_board(&JHEF405PRO);
    change(cfg.get_mut::<SerialPinConfig>());
    uart_wiring(&cfg, &Gpio::new(ALLOWED), id)
}

#[test]
fn board_wiring() {
    for (id, tx, rx) in [
        (1, p(1, 6), p(0, 10)),
        (2, p(3, 5), p(3, 6)),
        (3, p(1, 10), p(1, 11)),
        (4, p(0, 0), p(0, 1)),
        (6, p(2, 6), p(2, 7)),
    ] {
        let want = UartWiring {
            id,
            tx: Some(tx),
            rx: Some(rx),
            inverter: None,
        };
        assert_eq!(wiring(id, |_| {}), Some(want));
    }
    for id in [0, 5, 7, 255] {
        assert_eq!(wiring(id, |_| {}), None);
    }
}

#[test]
fn ports_for_the_app() {
    let cfg = Config::with_board(&JHEF405PRO);
    let (list, count) = port_list(&cfg, &Gpio::new(ALLOWED));
    assert_eq!(list[..count], [20, 51, 52, 53, 54, 56]);
}

#[test]
fn unusable_pins_drop_out_alone() {
    // PC13 als Inverter
    let w = wiring(1, |c| c.ioTagInverter[0] = 0x3D).unwrap();
    assert_eq!(w.inverter, Some(p(2, 13)));
    // PA9 kann USART1 TX, ist aber nicht freigegeben; PB10 ist frei, gehört aber zu USART3
    for tag in [0x19, 0x2A, 0] {
        let w = wiring(1, |c| c.ioTagTx[0] = tag).unwrap();
        assert_eq!((w.tx, w.rx), (None, Some(p(0, 10))));
        assert_eq!(
            wiring(1, |c| (c.ioTagTx[0], c.ioTagRx[0]) = (tag, tag)),
            None
        );
    }
    assert_eq!(wiring(1, |c| c.ioTagRx[0] = 0).unwrap().rx, None);
}

#[test]
fn directions_follow_the_pins() {
    let full = wiring(1, |_| {}).unwrap();
    let tx_only = UartWiring { rx: None, ..full };
    let rx_only = UartWiring { tx: None, ..full };
    let plain = Options::new(115_200);
    let mut wire = plain;
    wire.line.half_duplex = true;
    let dir = |o: Options, w| {
        let line = o.sanitized(w).line;
        (line.rx, line.tx)
    };
    assert_eq!(dir(plain, &full), (true, true));
    assert_eq!(dir(plain, &tx_only), (false, true));
    assert_eq!(dir(plain, &rx_only), (true, false));
    assert_eq!(dir(wire, &tx_only), (true, true));
    assert_eq!(dir(wire, &rx_only), (true, false));
    let mut off = plain;
    (off.line.rx, off.line.tx) = (false, false);
    assert_eq!(dir(off, &full), (false, false));
    assert!(wire.single_wire(&tx_only) && !wire.single_wire(&rx_only));
    assert!(!plain.single_wire(&full));
}

#[test]
fn pads() {
    let full = wiring(1, |_| {}).unwrap();
    let pad = |change: &dyn Fn(&mut Options)| {
        let mut o = Options::new(115_200);
        o.line.half_duplex = true;
        change(&mut o);
        let pad = o.pad(&full);
        assert!(!pad.input);
        (pad.open_drain, pad.pull)
    };
    assert_eq!(pad(&|_| {}), (true, Pull::Up));
    assert_eq!(pad(&|o| o.push_pull = true), (false, Pull::Up));
    assert_eq!(pad(&|o| o.inverted = true), (false, Pull::Down));
    assert_eq!(pad(&|o| o.no_pull = true), (true, Pull::None));
    assert_eq!(
        pad(&|o| (o.no_pull, o.inverted) = (true, true)),
        (false, Pull::None)
    );
    assert_eq!(
        pad(&|o| (o.no_pull, o.smart_audio) = (true, true)),
        (true, Pull::Down)
    );
    // Ohne Eindraht zählt das alles nicht
    let two_wires = |o: &mut Options| {
        (o.line.half_duplex, o.inverted, o.no_pull) = (false, true, true);
    };
    assert_eq!(pad(&two_wires), (false, Pull::Up));
}

#[test]
fn self_test_numbers() {
    let mut o = Options::new(100_000);
    assert_eq!(o.frame_bits(), 10);
    (o.line.even_parity, o.line.two_stop_bits) = (true, true);
    assert_eq!(o.frame_bits(), 12);
    // 511 Bytes zu 12 Bits bei 100 kBaud: 61320 us
    assert_eq!(deviation_permille(61_320, 511, 12, 100_000), 0);
    assert_eq!(deviation_permille(62_547, 511, 12, 100_000), 20);
    assert_eq!(deviation_permille(60_093, 511, 12, 100_000), 20);
    assert_eq!(deviation_permille(0, 511, 12, 100_000), 1000);
    assert_eq!(deviation_permille(u32::MAX, 511, 12, 100_000), 1000);
    assert_eq!(deviation_permille(5, 0, 12, 100_000), 1000);
    assert_eq!(deviation_permille(5, 1, 12, 0), 1000);
    for (run, (baud, bytes, sbus)) in TEST_RUNS.into_iter().enumerate() {
        let bits = if sbus { 12 } else { 10 };
        assert!(bytes as u32 * bits * 10 < baud, "unter 0,1 s");
        let data: Vec<u8> = (0..bytes).map(|i| test_byte(run, i)).collect();
        assert!(data.windows(2).all(|w| w[0] != w[1]));
        // Ein verschlucktes Byte fällt auf
        let shifted = data.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(shifted + 1 == bytes);
    }
}
