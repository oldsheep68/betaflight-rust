// SPDX-License-Identifier: GPL-3.0-or-later
//! Host-Test fuer die Chip-Daten (`chip.rs`) und die chipabhaengige
//! PLL-Rechnung (`pll_for_chip`).
//!
//! C: `overclockLevels[]` (`system_stm32f4xx.c:437-451`) und die
//! chipabhaengigen Teiler und Flash-Wartezyklen (`system_stm32f4xx.c:741-812`).

use bf_hal_stm32::chip::{CHIP, F405, F411};
use bf_hal_stm32::clock::{pll_for, pll_for_chip, Pll};
use bf_hal_stm32::gpio::{pin_exists, Pin};

fn input_mhz(hse_mhz: u32, pll: &Pll) -> u32 {
    if hse_mhz == 0 {
        16 / pll.m as u32
    } else {
        hse_mhz / pll.m as u32
    }
}

#[test]
fn f411_25mhz_stufe0() {
    let pll = pll_for_chip(&F411, 25, 0);
    assert_eq!(
        pll,
        Pll {
            m: 25,
            n: 384,
            p: 4,
            q: 8
        }
    );
    assert_eq!(pll.sysclk_hz(25), 96_000_000);
}

#[test]
fn f411_8mhz_stufe0() {
    let pll = pll_for_chip(&F411, 8, 0);
    assert_eq!(
        pll,
        Pll {
            m: 4,
            n: 192,
            p: 4,
            q: 8
        }
    );
    assert_eq!(pll.sysclk_hz(8), 96_000_000);
}

#[test]
fn f411_hsi_stufe0() {
    let pll = pll_for_chip(&F411, 0, 0);
    assert_eq!(pll.m, 8);
    assert_eq!(pll.n, 192);
    assert_eq!(pll.sysclk_hz(0), 96_000_000);
}

#[test]
fn f411_stufen_1_2_3_99() {
    for (level, mhz) in [(1, 108), (2, 120), (3, 96), (99, 96)] {
        assert_eq!(
            pll_for_chip(&F411, 25, level).sysclk_hz(25),
            mhz * 1_000_000,
            "Stufe {level}"
        );
    }
}

#[test]
fn f411_usb_48_mhz_bei_alle_stufen() {
    for hse in [0, 8, 16, 24, 25] {
        for level in [0, 1, 2, 3, 99] {
            let pll = pll_for_chip(&F411, hse, level);
            let vco = input_mhz(hse, &pll) * pll.n as u32;
            assert_eq!(
                vco / pll.q as u32,
                48,
                "hse={hse} Stufe {level}: {vco}/{q} != 48",
                q = pll.q
            );
        }
    }
}

#[test]
fn f405_stufen_0_bis_3() {
    for hse in [0, 8, 16, 24, 25] {
        for (level, mhz) in [(0, 168), (1, 192), (2, 216), (3, 240)] {
            assert_eq!(
                pll_for_chip(&F405, hse, level).sysclk_hz(hse),
                mhz * 1_000_000,
                "hse={hse} Stufe {level}"
            );
        }
    }
}

#[test]
fn pll_for_ist_f405_am_pc() {
    // Ohne Feature ist CHIP der F405; `pll_for` muss `pll_for_chip`
    // mit F405 ergeben.
    assert_eq!(CHIP.name, "STM32F405");
    for hse in [0, 8, 16, 24, 25] {
        for level in [0, 1, 2, 3, 99] {
            assert_eq!(pll_for(hse, level), pll_for_chip(&F405, hse, level));
        }
    }
}

#[test]
fn f411_accepts() {
    assert!(F411.accepts(0x431));
    assert!(!F411.accepts(0x433)); // F401
    assert!(!F411.accepts(0x413));
    assert!(!F411.accepts(0));
}

#[test]
fn f405_accepts() {
    assert!(F405.accepts(0x413));
    assert!(F405.accepts(0x411));
    assert!(!F405.accepts(0x431));
}

#[test]
fn pin_exists_pro_chip() {
    let pin = |port: u8, num: u8| Pin { port, num };
    assert!(pin_exists(&F411, pin(4, 0)));
    assert!(!pin_exists(&F411, pin(5, 0)));
    assert!(pin_exists(&F405, pin(5, 0)));
    assert!(!pin_exists(&F405, pin(6, 0)));
    assert!(pin_exists(&F405, pin(0, 15)));
    assert!(!pin_exists(&F405, pin(0, 16)));
    assert!(pin_exists(&F411, pin(0, 15)));
    assert!(!pin_exists(&F411, pin(0, 16)));
}

#[test]
fn teiler_wartezyklen_und_namen() {
    assert_eq!(F405.name, "STM32F405");
    assert_eq!(F405.dev_ids, &[0x413, 0x411]);
    assert_eq!(F405.ppre1_div, 4);
    assert_eq!(F405.ppre2_div, 2);
    assert_eq!(F405.flash_ws, 5);
    assert_eq!(F405.last_port, 5);

    assert_eq!(F411.name, "STM32F411");
    assert_eq!(F411.dev_ids, &[0x431]);
    assert_eq!(F411.ppre1_div, 2);
    assert_eq!(F411.ppre2_div, 1);
    assert_eq!(F411.flash_ws, 3); // F-013
    assert_eq!(F411.last_port, 4);

    // Stufen-Tabellen.
    assert_eq!(F405.levels.len(), 4);
    assert_eq!(F411.levels.len(), 3);
    assert_eq!(
        F405.levels[0],
        bf_hal_stm32::chip::Level { n: 336, p: 2, q: 7 }
    );
    assert_eq!(
        F411.levels[0],
        bf_hal_stm32::chip::Level { n: 384, p: 4, q: 8 }
    );
}

#[test]
fn device_id_am_pc_ist_0() {
    assert_eq!(bf_hal_stm32::chip::device_id(), 0);
}
