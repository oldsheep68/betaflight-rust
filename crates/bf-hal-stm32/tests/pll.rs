// SPDX-License-Identifier: GPL-3.0-or-later
//! Host-Test fuer die reine PLL-Rechnung (`pll_for`).
//!
//! C: `overclockLevels[]` und `SystemInitPLLParameters` in
//! `ref/betaflight/src/platform/STM32/startup/system_stm32f4xx.c`.

use bf_hal_stm32::clock::{pll_for, Pll};

/// Erwarteter Ausgang (MHz) je Stufe: 168, 192, 216, 240.
/// USB (PLL_Q) ist bei jeder Stufe 48 MHz.
fn expected_mhz(level: u32) -> u32 {
    match level {
        0 => 168,
        1 => 192,
        2 => 216,
        3 => 240,
        _ => 168,
    }
}

/// Quarzfrequenzen (MHz): 0 = HSI, 8, 16, 24, 25.
const HSE_MHZ: [u32; 5] = [0, 8, 16, 24, 25];

fn input_mhz(hse_mhz: u32, pll: &Pll) -> u32 {
    if hse_mhz == 0 {
        16 / pll.m as u32
    } else {
        hse_mhz / pll.m as u32
    }
}

#[test]
fn pll_input_is_1_or_2_mhz() {
    for hse in HSE_MHZ {
        for level in 0..=3 {
            let pll = pll_for(hse, level);
            let input = input_mhz(hse, &pll);
            assert!(
                (1..=2).contains(&input),
                "hse={hse} level={level}: PLL-Eingang {input} MHz ausserhalb 1..2"
            );
        }
    }
}

#[test]
fn pll_output_matches_level() {
    for hse in HSE_MHZ {
        for level in 0..=3 {
            let pll = pll_for(hse, level);
            let input = input_mhz(hse, &pll);
            let vco = input * pll.n as u32;
            let output = vco / pll.p as u32;
            assert_eq!(
                output,
                expected_mhz(level),
                "hse={hse} level={level}: Ausgang {output} MHz, erwartet {} MHz",
                expected_mhz(level)
            );
        }
    }
}

#[test]
fn pll_q_gives_usb_48_mhz() {
    for hse in HSE_MHZ {
        for level in 0..=3 {
            let pll = pll_for(hse, level);
            let input = input_mhz(hse, &pll);
            let vco = input * pll.n as u32;
            assert_eq!(
                vco / pll.q as u32,
                48,
                "hse={hse} level={level}: USB {}/{} = {} MHz, erwartet 48 MHz",
                vco,
                pll.q,
                vco / pll.q as u32
            );
        }
    }
}

#[test]
fn level_99_behaves_like_level_0() {
    for hse in HSE_MHZ {
        assert_eq!(pll_for(hse, 99), pll_for(hse, 0), "hse={hse}");
    }
}

#[test]
fn pll_m_matches_c_rule() {
    // C: `pll_m = 8` bei HSI; gerader Quarz: `hse_mhz / 2`;
    // ungerader Quarz: `hse_mhz`.
    assert_eq!(pll_for(0, 0).m, 8);
    assert_eq!(pll_for(8, 0).m, 4);
    assert_eq!(pll_for(16, 0).m, 8);
    assert_eq!(pll_for(24, 0).m, 12);
    assert_eq!(pll_for(25, 0).m, 25);
    assert_eq!(pll_for(25, 3).m, 25);
}

#[test]
fn pll_n_is_table_divided_by_input() {
    // Tabelle (1-MHz-Eingang): 336, 384, 432, 480.
    assert_eq!(pll_for(25, 0).n, 336);
    assert_eq!(pll_for(25, 1).n, 384);
    assert_eq!(pll_for(25, 2).n, 432);
    assert_eq!(pll_for(25, 3).n, 480);
    // 2-MHz-Eingang: halbiert.
    assert_eq!(pll_for(8, 0).n, 168);
    assert_eq!(pll_for(16, 1).n, 192);
    assert_eq!(pll_for(24, 2).n, 216);
    assert_eq!(pll_for(0, 3).n, 240);
}

#[test]
fn pll_p_and_q_match_table() {
    assert_eq!(
        pll_for(25, 0),
        Pll {
            m: 25,
            n: 336,
            p: 2,
            q: 7
        }
    );
    assert_eq!(
        pll_for(25, 1),
        Pll {
            m: 25,
            n: 384,
            p: 2,
            q: 8
        }
    );
    assert_eq!(
        pll_for(25, 2),
        Pll {
            m: 25,
            n: 432,
            p: 2,
            q: 9
        }
    );
    assert_eq!(
        pll_for(25, 3),
        Pll {
            m: 25,
            n: 480,
            p: 2,
            q: 10
        }
    );
}

#[test]
fn sysclk_for_time_base() {
    for hse in [0, 8, 16, 24, 25] {
        for (level, mhz) in [(0, 168), (1, 192), (2, 216), (3, 240), (99, 168)] {
            assert_eq!(pll_for(hse, level).sysclk_hz(hse), mhz * 1_000_000);
        }
    }
}

/// C: `OverclockRebootIfNecessary`; C-FIX(F-140): höchstens ein Neustart je Stufe
#[test]
fn clock_level_reboots_once() {
    use bf_hal_stm32::chip::{F405, F411};
    use bf_hal_stm32::clock::{needs_reboot, pll_for_chip};
    assert!(needs_reboot(&F411, 0, 1));
    assert!(!needs_reboot(&F411, 1, 1));
    assert!(needs_reboot(&F411, 1, 0));
    assert!(!needs_reboot(&F411, 0, 0));
    // Die Stufe 3 (240 MHz) kennt nur der F405.
    assert!(!needs_reboot(&F411, 0, 3));
    assert!(needs_reboot(&F405, 0, 3));
    assert_eq!(pll_for_chip(&F411, 8, 1).sysclk_hz(8), 108_000_000);
    assert_eq!(pll_for_chip(&F411, 25, 1).sysclk_hz(25), 108_000_000);
}
