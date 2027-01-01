// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/io_stm32.c
mod common;

use bf_hal_g4::gpio::{Error, Gpio, Mode, Pin, Pull, SerialPad, LAST_PORT, USB_PINS};
use bf_hal_g4::regs::RCC_AHB2ENR;
use common::{Model, Op};

const GPIO_BASE: u32 = 0x4800_0000;
const PORT_STRIDE: u32 = 0x400;
const MODER: u32 = 0x00;
const OTYPER: u32 = 0x04;
const OSPEEDR: u32 = 0x08;
const PUPDR: u32 = 0x0C;
const BSRR: u32 = 0x18;
const AFRL: u32 = 0x20;
const AFRH: u32 = 0x24;

const fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

const ALLOWED: &[Pin] = &[
    pin(0, 0),
    pin(0, 7),
    pin(0, 8),
    pin(0, 11),
    pin(0, 12),
    pin(0, 13),
    pin(0, 14),
    pin(0, 15),
    pin(1, 0),
    pin(6, 0),
    pin(6, 7),
    pin(6, 8),
    pin(6, 13),
    pin(6, 15),
];

fn reg(port: u8, offset: u32) -> u32 {
    GPIO_BASE + u32::from(port) * PORT_STRIDE + offset
}

fn modified(value: u32, clear: u32, set: u32) -> u32 {
    (value & !clear) | set
}

fn setup(port: u8, initial: u32) -> Model {
    let m = Model::new();
    m.set(RCC_AHB2ENR, initial);
    for offset in [MODER, OTYPER, OSPEEDR, PUPDR, BSRR, AFRL, AFRH] {
        m.set(reg(port, offset), initial);
    }
    m
}

#[test]
fn whitelist_gilt_fuer_alle_acht_bit_werte() {
    let m = Model::new();
    let g = Gpio::new(&m, ALLOWED);
    for port in 0..=u8::MAX {
        for num in 0..=u8::MAX {
            let p = pin(port, num);
            let expected = if port > LAST_PORT || num > 15 {
                Err(Error::Invalid)
            } else if port == 0 && (num == 13 || num == 14) {
                Err(Error::NotAllowed)
            } else if ALLOWED.contains(&p) {
                Ok(())
            } else {
                Err(Error::NotAllowed)
            };
            assert_eq!(g.check(p), expected);
        }
    }
    assert!(m.log().is_empty());
    assert_eq!(LAST_PORT, 6);
    assert_eq!(USB_PINS, &[pin(0, 11), pin(0, 12)]);
}

#[test]
fn abgelehnte_pins_hinterlassen_leeres_protokoll() {
    let m = Model::new();
    let g = Gpio::new(&m, ALLOWED);
    for p in [
        pin(0, 1),
        pin(0, 13),
        pin(0, 14),
        pin(7, 0),
        pin(0, 16),
        pin(255, 255),
    ] {
        let expected = g.check(p);
        assert!(expected.is_err());
        assert_eq!(g.configure(p, Mode::Input), expected);
        assert!(m.log().is_empty());
        assert_eq!(g.configure(p, Mode::Output { high: true }), expected);
        assert!(m.log().is_empty());
        assert_eq!(g.configure(p, Mode::Alternate { af: 1 }), expected);
        assert!(m.log().is_empty());
        assert_eq!(g.write(p, true), expected);
        assert!(m.log().is_empty());
    }

    for af in [16, 255] {
        assert_eq!(
            g.configure(pin(0, 0), Mode::Alternate { af }),
            Err(Error::Invalid)
        );
        assert!(m.log().is_empty());
    }
}

fn check_mode(port: u8, num: u8, initial: u32, mode: Mode) {
    let m = setup(port, initial);
    let g = Gpio::new(&m, ALLOWED);
    assert_eq!(g.configure(pin(port, num), mode), Ok(()));

    let shift = u32::from(num);
    let pair_shift = shift * 2;
    let pair_mask = 0x3_u32 << pair_shift;
    let (open_drain, pull_up) = match mode {
        Mode::OpenDrain { .. } => (1, 0),
        Mode::AlternateOpenDrain { pull_up, .. } => (1, u32::from(pull_up)),
        _ => (0, 0),
    };
    let (moder, otyper, ospeedr, pupdr, bsrr, afrl, afrh) = match mode {
        Mode::Input | Mode::Analog => (
            if mode == Mode::Analog {
                initial | pair_mask
            } else {
                modified(initial, pair_mask, 0)
            },
            initial,
            initial,
            modified(initial, pair_mask, 0),
            initial,
            initial,
            initial,
        ),
        Mode::Output { high } | Mode::OpenDrain { high } => {
            let level_bit = if high { num } else { num + 16 };
            (
                modified(initial, pair_mask, 1 << pair_shift),
                modified(initial, 1_u32 << shift, open_drain << shift),
                modified(initial, pair_mask, 0),
                modified(initial, pair_mask, pull_up << pair_shift),
                1_u32 << u32::from(level_bit),
                initial,
                initial,
            )
        }
        Mode::Alternate { af } | Mode::AlternateOpenDrain { af, .. } => {
            let mux_shift = u32::from(num % 8) * 4;
            let (afrl, afrh) = if num < 8 {
                (
                    modified(initial, 0xF_u32 << mux_shift, u32::from(af) << mux_shift),
                    initial,
                )
            } else {
                (
                    initial,
                    modified(initial, 0xF_u32 << mux_shift, u32::from(af) << mux_shift),
                )
            };
            (
                modified(initial, pair_mask, 2 << pair_shift),
                modified(initial, 1_u32 << shift, open_drain << shift),
                modified(initial, pair_mask, 3 << pair_shift),
                modified(initial, pair_mask, pull_up << pair_shift),
                initial,
                afrl,
                afrh,
            )
        }
    };

    assert_eq!(
        m.get(RCC_AHB2ENR),
        modified(initial, 0, 1_u32 << u32::from(port))
    );
    assert_eq!(m.get(reg(port, MODER)), moder);
    assert_eq!(m.get(reg(port, OTYPER)), otyper);
    assert_eq!(m.get(reg(port, OSPEEDR)), ospeedr);
    assert_eq!(m.get(reg(port, PUPDR)), pupdr);
    assert_eq!(m.get(reg(port, BSRR)), bsrr);
    assert_eq!(m.get(reg(port, AFRL)), afrl);
    assert_eq!(m.get(reg(port, AFRH)), afrh);
}

#[test]
fn registerwerte_und_nachbarpins_bleiben_korrekt() {
    for initial in [0, u32::MAX] {
        for port in [0, 6] {
            for num in [0, 7, 8, 15] {
                for mode in [
                    Mode::Input,
                    Mode::Analog,
                    Mode::Output { high: true },
                    Mode::Output { high: false },
                    Mode::Alternate { af: 10 },
                    Mode::Alternate { af: 15 },
                    Mode::OpenDrain { high: true },
                    Mode::OpenDrain { high: false },
                    Mode::AlternateOpenDrain {
                        af: 4,
                        pull_up: false,
                    },
                    Mode::AlternateOpenDrain {
                        af: 9,
                        pull_up: true,
                    },
                ] {
                    check_mode(port, num, initial, mode);
                }
            }
        }
    }
}

#[test]
fn output_schreibt_pegel_vor_den_modusregistern() {
    let m = setup(0, 0);
    let g = Gpio::new(&m, ALLOWED);
    assert_eq!(g.configure(pin(0, 8), Mode::Output { high: false }), Ok(()));
    assert_eq!(
        m.writes(),
        vec![
            (RCC_AHB2ENR, 1),
            (reg(0, BSRR), 1 << 24),
            (reg(0, OTYPER), 0),
            (reg(0, OSPEEDR), 0),
            (reg(0, PUPDR), 0),
            (reg(0, MODER), 1 << 16),
        ]
    );
    assert!(!m.log().contains(&Op::Read(reg(0, BSRR))));
}

#[test]
fn alternate_schreibt_mux_vor_moder() {
    let m = setup(6, 0);
    let g = Gpio::new(&m, ALLOWED);
    assert_eq!(g.configure(pin(6, 8), Mode::Alternate { af: 10 }), Ok(()));
    assert_eq!(
        m.writes(),
        vec![
            (RCC_AHB2ENR, 1 << 6),
            (reg(6, OTYPER), 0),
            (reg(6, OSPEEDR), 3 << 16),
            (reg(6, PUPDR), 0),
            (reg(6, AFRH), 10),
            (reg(6, MODER), 2 << 16),
        ]
    );
}

#[test]
fn write_ist_genau_ein_bsrr_schreibzugriff() {
    let m = Model::new();
    let g = Gpio::new(&m, ALLOWED);
    for port in [0, 6] {
        for num in [0, 7, 8, 15] {
            for high in [true, false] {
                m.clear_log();
                assert_eq!(g.write(pin(port, num), high), Ok(()));
                let bit = if high { num } else { num + 16 };
                let value = 1_u32 << u32::from(bit);
                assert_eq!(m.writes(), vec![(reg(port, BSRR), value)]);
                assert_eq!(m.log(), vec![Op::Write(reg(port, BSRR), value)]);
            }
        }
    }
}

/// Pins der seriellen Schnittstellen: nur das eigene Feld ändert sich. C: `serialUART` (serial_uart_hw.c)
#[test]
fn serielle_pins() {
    const IDR: u32 = 0x10;
    for (p, pair, af_reg, af_shift) in [(pin(0, 7), 14, AFRL, 28), (pin(0, 8), 16, AFRH, 0)] {
        for initial in [0, u32::MAX] {
            for (pull, bits) in [(Pull::None, 0), (Pull::Up, 1), (Pull::Down, 2)] {
                for open_drain in [false, true] {
                    for input in [false, true] {
                        let m = setup(0, initial);
                        let pad = SerialPad {
                            open_drain,
                            pull,
                            input,
                        };
                        let g = Gpio::new(&m, ALLOWED);
                        assert_eq!(g.configure_serial(p, 7, pad), Ok(()));
                        let want = |clear, set| modified(initial, clear, set);
                        assert_eq!(m.get(RCC_AHB2ENR), want(0, 1));
                        assert_eq!(m.get(reg(0, PUPDR)), want(3 << pair, bits << pair));
                        let od = u32::from(open_drain) << p.num;
                        assert_eq!(m.get(reg(0, OTYPER)), want(1 << p.num, od));
                        assert_eq!(m.get(reg(0, OSPEEDR)), want(3 << pair, 0));
                        let mode = if input { 0 } else { 2 << pair };
                        assert_eq!(m.get(reg(0, MODER)), want(3 << pair, mode));
                        let af = if input {
                            initial
                        } else {
                            want(0xF << af_shift, 7 << af_shift)
                        };
                        assert_eq!(m.get(reg(0, af_reg)), af);
                    }
                }
            }
        }
        let m = Model::new();
        let g = Gpio::new(&m, ALLOWED);
        m.set(reg(0, IDR), 1 << p.num);
        assert_eq!(g.read(p), Ok(true));
        m.set(reg(0, IDR), !(1 << p.num));
        assert_eq!(g.read(p), Ok(false));
    }
    let m = Model::new();
    let g = Gpio::new(&m, ALLOWED);
    let pad = SerialPad {
        open_drain: false,
        pull: Pull::Up,
        input: false,
    };
    assert_eq!(
        g.configure_serial(pin(0, 14), 7, pad),
        Err(Error::NotAllowed)
    );
    assert_eq!(
        g.configure_serial(pin(1, 1), 7, pad),
        Err(Error::NotAllowed)
    );
    assert_eq!(g.configure_serial(pin(0, 7), 16, pad), Err(Error::Invalid));
    assert_eq!(g.read(pin(1, 1)), Err(Error::NotAllowed));
    assert!(m.log().is_empty());
}
