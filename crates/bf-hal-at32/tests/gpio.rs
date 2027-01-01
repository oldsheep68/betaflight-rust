// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/io_at32.c
mod common;

use bf_hal_at32::gpio::{Error, Gpio, Mode, Pin, LAST_PORT, USB_PINS};
use bf_hal_at32::regs::CRM_AHBEN1;
use common::{Model, Op};

const GPIO_BASE: u32 = 0x4002_0000;
const PORT_STRIDE: u32 = 0x400;
const CFGR: u32 = 0x00;
const OMODE: u32 = 0x04;
const ODRVR: u32 = 0x08;
const PULL: u32 = 0x0C;
const SCR: u32 = 0x18;
const MUXL: u32 = 0x20;
const MUXH: u32 = 0x24;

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
    pin(7, 0),
    pin(7, 7),
    pin(7, 8),
    pin(7, 13),
    pin(7, 15),
];

fn reg(port: u8, offset: u32) -> u32 {
    GPIO_BASE + u32::from(port) * PORT_STRIDE + offset
}

fn modified(value: u32, clear: u32, set: u32) -> u32 {
    (value & !clear) | set
}

fn setup(port: u8, initial: u32) -> Model {
    let m = Model::new();
    m.set(CRM_AHBEN1, initial);
    for offset in [CFGR, OMODE, ODRVR, PULL, SCR, MUXL, MUXH] {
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
    assert_eq!(LAST_PORT, 7);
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
        pin(8, 0),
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
    let (cfgr, omode, odrvr, pull, scr, muxl, muxh) = match mode {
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
                modified(initial, pair_mask, 2 << pair_shift),
                modified(initial, pair_mask, pull_up << pair_shift),
                1_u32 << u32::from(level_bit),
                initial,
                initial,
            )
        }
        Mode::Alternate { af } | Mode::AlternateOpenDrain { af, .. } => {
            let mux_shift = u32::from(num % 8) * 4;
            let (muxl, muxh) = if num < 8 {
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
                modified(initial, pair_mask, 1 << pair_shift),
                modified(initial, pair_mask, pull_up << pair_shift),
                initial,
                muxl,
                muxh,
            )
        }
    };

    assert_eq!(
        m.get(CRM_AHBEN1),
        modified(initial, 0, 1_u32 << u32::from(port))
    );
    assert_eq!(m.get(reg(port, CFGR)), cfgr);
    assert_eq!(m.get(reg(port, OMODE)), omode);
    assert_eq!(m.get(reg(port, ODRVR)), odrvr);
    assert_eq!(m.get(reg(port, PULL)), pull);
    assert_eq!(m.get(reg(port, SCR)), scr);
    assert_eq!(m.get(reg(port, MUXL)), muxl);
    assert_eq!(m.get(reg(port, MUXH)), muxh);
}

#[test]
fn registerwerte_und_nachbarpins_bleiben_korrekt() {
    for initial in [0, u32::MAX] {
        for port in [0, 7] {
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
            (CRM_AHBEN1, 1),
            (reg(0, SCR), 1 << 24),
            (reg(0, OMODE), 0),
            (reg(0, ODRVR), 2 << 16),
            (reg(0, PULL), 0),
            (reg(0, CFGR), 1 << 16),
        ]
    );
    assert!(!m.log().contains(&Op::Read(reg(0, SCR))));
}

#[test]
fn alternate_schreibt_mux_vor_cfgr() {
    let m = setup(7, 0);
    let g = Gpio::new(&m, ALLOWED);
    assert_eq!(g.configure(pin(7, 8), Mode::Alternate { af: 10 }), Ok(()));
    assert_eq!(
        m.writes(),
        vec![
            (CRM_AHBEN1, 1 << 7),
            (reg(7, OMODE), 0),
            (reg(7, ODRVR), 1 << 16),
            (reg(7, PULL), 0),
            (reg(7, MUXH), 10),
            (reg(7, CFGR), 2 << 16),
        ]
    );
}

#[test]
fn taktbit_wird_wie_in_c_zurueckgelesen() {
    // C `RCC_ClockCmd` (rcc_at32.c:35-40) macht `SET_BIT` gefolgt von `READ_BIT`
    // auf `ahben1`, also lesen, schreiben, lesen. Das Rücklesen wartet den Takt ab,
    // bevor die GPIO-Register beschrieben werden.
    let m = setup(0, 0);
    let g = Gpio::new(&m, ALLOWED);
    assert_eq!(g.configure(pin(0, 0), Mode::Input), Ok(()));
    let clock: Vec<Op> = m
        .log()
        .into_iter()
        .filter(|op| match *op {
            Op::Read(a) | Op::Write(a, _) => a == CRM_AHBEN1,
            _ => false,
        })
        .collect();
    assert_eq!(
        clock,
        vec![
            Op::Read(CRM_AHBEN1),
            Op::Write(CRM_AHBEN1, 1),
            Op::Read(CRM_AHBEN1),
        ]
    );
}

#[test]
fn write_ist_genau_ein_scr_schreibzugriff() {
    let m = Model::new();
    let g = Gpio::new(&m, ALLOWED);
    for port in [0, 7] {
        for num in [0, 7, 8, 15] {
            for high in [true, false] {
                m.clear_log();
                assert_eq!(g.write(pin(port, num), high), Ok(()));
                let bit = if high { num } else { num + 16 };
                let value = 1_u32 << u32::from(bit);
                assert_eq!(m.writes(), vec![(reg(port, SCR), value)]);
                assert_eq!(m.log(), vec![Op::Write(reg(port, SCR), value)]);
            }
        }
    }
}

#[test]
fn read_and_pull() {
    const IDT: u32 = 0x10;
    let m = setup(7, 0xFFFF_FFFF);
    m.set(reg(7, IDT), 1 << 8);
    let g = Gpio::new(&m, ALLOWED);
    assert_eq!(g.read(pin(7, 8)), Ok(true));
    assert_eq!(g.read(pin(7, 7)), Ok(false));
    for (high, bits) in [(true, 1_u32), (false, 2)] {
        assert_eq!(g.pull(pin(7, 13), high), Ok(()));
        let want = modified(0xFFFF_FFFF, 3 << 26, bits << 26);
        assert_eq!(m.get(reg(7, PULL)), want);
    }
    assert_eq!(m.get(reg(7, CFGR)), 0xFFFF_FFFF);
    for denied in [pin(0, 1), pin(0, 13), pin(8, 0)] {
        assert!(g.read(denied).is_err());
        assert!(g.pull(denied, true).is_err());
    }
}
