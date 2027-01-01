// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/startup/at32f435_437_clock.c
mod common;

use bf_hal_at32::clock::{init, ClockSource, Clocks, POLLS};
use bf_hal_at32::mmio::Mmio;
use bf_hal_at32::regs::{
    CRM_APB1EN, CRM_APB1EN_PWC, CRM_CFG, CRM_CLKINT, CRM_CTRL, CRM_CTRL_HEXTEN, CRM_CTRL_HEXTSTBL,
    CRM_CTRL_HICKEN, CRM_CTRL_HICKSTBL, CRM_CTRL_PLLEN, CRM_CTRL_PLLSTBL, CRM_MISC1, CRM_MISC2,
    CRM_PLLCFG, FLASH_DIVR, PWC_LDOOV,
};
use common::{Model, Op};

const HICK_CLOCKS: Clocks = Clocks {
    sysclk_hz: 8_000_000,
    pclk1_hz: 8_000_000,
    pclk2_hz: 8_000_000,
    source: ClockSource::Hick,
};

#[derive(Clone, Copy)]
struct Hardware {
    hick_ready: bool,
    hick_status: bool,
    hext_ready: bool,
    pll_ready: bool,
    pll_status: bool,
}

const ALL_READY: Hardware = Hardware {
    hick_ready: true,
    hick_status: true,
    hext_ready: true,
    pll_ready: true,
    pll_status: true,
};

/// C: src/platform/AT32/startup/at32f435_437_clock.c:49-117
fn model(hardware: Hardware) -> Model {
    let m = Model::with_hook(move |r, op| match op {
        Op::Write(CRM_CTRL, value) => {
            let mut next = value;
            if hardware.hick_ready && value & CRM_CTRL_HICKEN != 0 {
                next |= CRM_CTRL_HICKSTBL;
            }
            if hardware.hext_ready && value & CRM_CTRL_HEXTEN != 0 && value & CRM_CTRL_PLLEN == 0 {
                next |= CRM_CTRL_HEXTSTBL;
            }
            if hardware.pll_ready && value & CRM_CTRL_PLLEN != 0 {
                next |= CRM_CTRL_PLLSTBL;
            }
            r.insert(CRM_CTRL, next);
        }
        Op::Write(CRM_CFG, value) => {
            let status = if value & 0x3 == 0 {
                if hardware.hick_status {
                    0
                } else {
                    1 << 2
                }
            } else if value & 0x3 == 2 {
                if hardware.pll_status {
                    2 << 2
                } else {
                    0
                }
            } else {
                value & 0xC
            };
            r.insert(CRM_CFG, (value & !0xC) | status);
        }
        _ => {}
    });

    // Jeder benutzte Registerstart ist ungleich null. Status- und Enable-Bits
    // bleiben zunächst gelöscht, damit der Hook jedes Warten steuert.
    m.set(CRM_APB1EN, 0x0000_0001);
    m.set(PWC_LDOOV, 0xFFFF_FFFF);
    m.set(FLASH_DIVR, 0xFFFF_FFFF);
    m.set(CRM_CTRL, 0x8014_0004);
    m.set(CRM_CFG, 0xFFFF_FFFC);
    m.set(CRM_PLLCFG, 0xFFFF_FFFF);
    m.set(CRM_MISC1, 0xFFFF_FFFF);
    m.set(CRM_CLKINT, 0xFFFF_FFFF);
    m.set(CRM_MISC2, 0xFFFF_FFCF);
    m
}

#[test]
fn alle_bereit_288_mhz() {
    let m = model(ALL_READY);
    assert_eq!(
        init(&m),
        Clocks {
            sysclk_hz: 288_000_000,
            pclk1_hz: 144_000_000,
            pclk2_hz: 144_000_000,
            source: ClockSource::Hext,
        }
    );
    assert_eq!(
        m.writes(),
        vec![
            (CRM_APB1EN, 0x1000_0001),
            (PWC_LDOOV, 0xFFFF_FFF9),
            (FLASH_DIVR, 0xFFFF_FFFD),
            (CRM_CTRL, 0x8014_0005),
            (CRM_CFG, 0xFFFF_FFFC),
            (CRM_CTRL, 0x8010_0007),
            (CRM_CFG, 0),
            (CRM_PLLCFG, 0x0003_3002),
            (CRM_MISC1, 0),
            (CRM_CLKINT, 0x009F_0000),
            (CRM_CTRL, 0x8011_0007),
            (CRM_PLLCFG, 0x0041_1201),
            (CRM_CTRL, 0x8113_0007),
            (CRM_CFG, 0x0000_9000),
            (CRM_MISC2, 0xFFFF_FFFF),
            (CRM_CFG, 0x0000_9002),
            (CRM_MISC2, 0xFFFF_FFCF),
            (CRM_MISC2, 0xFFFF_BFCF),
        ]
    );
    assert_eq!(m.get(CRM_CFG), 0x0000_900A);
    assert_eq!(m.get(CRM_MISC1), 0);
    assert_eq!(m.get(CRM_MISC2), 0xFFFF_BFCF);
}

#[test]
fn hick_bereit_zeitlimit() {
    let m = model(Hardware {
        hick_ready: false,
        ..ALL_READY
    });
    assert_eq!(init(&m), HICK_CLOCKS);
    assert_eq!(m.writes().len(), 4);
    assert_eq!(m.get(CRM_CFG), 0xFFFF_FFFC);
    assert_eq!(
        m.log()
            .iter()
            .filter(|op| **op == Op::Read(CRM_CTRL))
            .count(),
        POLLS as usize + 1
    );
}

#[test]
fn hick_umschaltung_zeitlimit() {
    let m = model(Hardware {
        hick_status: false,
        ..ALL_READY
    });
    assert_eq!(init(&m), HICK_CLOCKS);
    assert_eq!(m.writes().len(), 5);
    assert_eq!(m.get(CRM_CFG) & 0xC, 1 << 2);
    assert_eq!(
        m.log()
            .iter()
            .filter(|op| **op == Op::Read(CRM_CFG))
            .count(),
        POLLS as usize + 1
    );
}

#[test]
fn hext_zeitlimit_faellt_auf_hick_zurueck() {
    let m = model(Hardware {
        hext_ready: false,
        ..ALL_READY
    });
    assert_eq!(init(&m), HICK_CLOCKS);
    assert_eq!(m.writes().len(), 14);
    assert_eq!(m.get(CRM_CFG), 0);
    assert_eq!(m.get(CRM_MISC2) & 0x30, 0);
    assert_eq!(m.get(CRM_CTRL) & (CRM_CTRL_PLLEN | CRM_CTRL_HEXTEN), 0);
    assert_eq!(m.get(PWC_LDOOV), 0xFFFF_FFF9);
    assert_eq!(m.get(FLASH_DIVR), 0xFFFF_FFFD);
    assert_eq!(
        m.log()
            .iter()
            .filter(|op| **op == Op::Read(CRM_CTRL))
            .count(),
        POLLS as usize + 5
    );
}

#[test]
fn pll_zeitlimit_faellt_auf_hick_zurueck() {
    let m = model(Hardware {
        pll_ready: false,
        ..ALL_READY
    });
    assert_eq!(init(&m), HICK_CLOCKS);
    assert_eq!(m.writes().len(), 16);
    assert_eq!(m.get(CRM_CFG), 0);
    assert_eq!(m.get(CRM_MISC2) & 0x30, 0);
    assert_eq!(m.get(CRM_CTRL) & (CRM_CTRL_PLLEN | CRM_CTRL_HEXTEN), 0);
    assert_eq!(m.get(PWC_LDOOV), 0xFFFF_FFF9);
    assert_eq!(m.get(FLASH_DIVR), 0xFFFF_FFFD);
    assert_eq!(
        m.log()
            .iter()
            .filter(|op| **op == Op::Read(CRM_CTRL))
            .count(),
        POLLS as usize + 7
    );
}

#[test]
fn pll_umschaltung_bleibt_aus_und_faellt_auf_hick_zurueck() {
    let m = model(Hardware {
        pll_status: false,
        ..ALL_READY
    });
    assert_eq!(init(&m), HICK_CLOCKS);
    assert_eq!(m.writes().len(), 19);
    assert_eq!(m.get(CRM_CFG), 0);
    assert_eq!(m.get(CRM_MISC2) & 0x30, 0);
    assert_eq!(m.get(CRM_CTRL) & (CRM_CTRL_PLLEN | CRM_CTRL_HEXTEN), 0);
    assert_eq!(m.get(PWC_LDOOV), 0xFFFF_FFF9);
    assert_eq!(m.get(FLASH_DIVR), 0xFFFF_FFFD);
    assert_eq!(
        m.log()
            .iter()
            .filter(|op| **op == Op::Read(CRM_CFG))
            .count(),
        POLLS as usize + 4
    );
}

/// Wartet wie die Endlosschleifen in C, mit Grenze, damit ein Fehler nicht hängt.
/// C: src/platform/AT32/startup/at32f435_437_clock.c:65,73,84,104
fn wartet_wie_c(m: &Model, addr: u32, mask: u32, value: u32) {
    let ok = (0..100).any(|_| m.read(addr) & mask == value);
    assert!(ok, "C-Referenz wartet vergeblich auf {addr:#010x}");
}

/// Bildet die C-Sequenz aus `system_clock_config` mit der ursprünglichen
/// Schreibgranularität nach, inklusive der Schritte, die T-655 zusammengezogen
/// oder weggelassen hat. Referenz für den Register-Endzustand von `init`.
/// C: src/platform/AT32/startup/at32f435_437_clock.c:47-117,
/// lib/main/AT32F43x/drivers/src/at32f435_437_crm.c:47-76,122-136,141-161,213-226,
/// 313-330,464-515,522-527,552-560,595-607,646-660,671-690
fn c_reihenfolge(m: &Model) {
    m.modify(CRM_APB1EN, 0, CRM_APB1EN_PWC); // crm_periph_clock_enable, crm.c:213
    m.modify(PWC_LDOOV, 0x7, 1); // pwc_ldo_output_voltage_set, pwc.h:75
    m.modify(FLASH_DIVR, 0x3, 1); // flash_clock_divider_set, flash.h:159
                                  // crm_reset, crm.c:47-76
    m.modify(CRM_CTRL, 0, CRM_CTRL_HICKEN);
    wartet_wie_c(m, CRM_CTRL, CRM_CTRL_HICKSTBL, CRM_CTRL_HICKSTBL);
    m.modify(CRM_CFG, 0x3, 0);
    wartet_wie_c(m, CRM_CFG, 0xC, 0);
    m.modify(CRM_CTRL, 0x010D_0000, 0);
    m.write(CRM_CFG, 0);
    m.write(CRM_PLLCFG, 0x0003_3002);
    m.write(CRM_MISC1, 0);
    m.write(CRM_CLKINT, 0x009F_0000);
    // HEXT an und warten, clock.c:62-67
    m.modify(CRM_CTRL, 0, CRM_CTRL_HEXTEN);
    wartet_wie_c(m, CRM_CTRL, CRM_CTRL_HEXTSTBL, CRM_CTRL_HEXTSTBL);
    // HICK erneut an und warten, clock.c:70-75; in Rust entfallen
    m.modify(CRM_CTRL, 0, CRM_CTRL_HICKEN);
    wartet_wie_c(m, CRM_CTRL, CRM_CTRL_HICKSTBL, CRM_CTRL_HICKSTBL);
    // crm_pll_config als vier einzelne Bitfeld-Zugriffe in C-Reihenfolge, crm.c:656-660
    m.modify(CRM_PLLCFG, 1 << 22, 1 << 22);
    m.modify(CRM_PLLCFG, 0x1FF << 6, 72 << 6);
    m.modify(CRM_PLLCFG, 0xF, 1);
    m.modify(CRM_PLLCFG, 0x7 << 16, 1 << 16);
    // PLL an und warten, clock.c:80-86
    m.modify(CRM_CTRL, 0, CRM_CTRL_PLLEN);
    wartet_wie_c(m, CRM_CTRL, CRM_CTRL_PLLSTBL, CRM_CTRL_PLLSTBL);
    // Drei einzelne Teiler-Zugriffe in C-Reihenfolge ahb, apb2, apb1, crm.c:464-515
    m.modify(CRM_CFG, 0xF << 4, 0);
    m.modify(CRM_CFG, 0x7 << 13, 4 << 13);
    m.modify(CRM_CFG, 0x7 << 10, 4 << 10);
    // Auto-Step an, umschalten, warten, aus, clock.c:98-110
    m.modify(CRM_MISC2, 0x30, 3 << 4);
    m.modify(CRM_CFG, 0x3, 2);
    wartet_wie_c(m, CRM_CFG, 0xC, 2 << 2);
    m.modify(CRM_MISC2, 0x30, 0);
    // USB-Teiler und -Quelle, clock.c:112-113, crm.c:522-527,595-607
    m.modify(CRM_MISC2, 0xF000, 0xB << 12);
    m.modify(CRM_MISC1, 1 << 13, 0);
    // system_core_clock_update (clock.c:116) schreibt keine Register.
}

/// Vergleicht den Register-Endzustand von `init` mit der C-Sequenz bei
/// zufälligen Startwerten ungleich 0. Deckt die in T-655 zusammengefassten
/// und weggelassenen Zugriffe ab; die Schreibfolgen selbst dürfen abweichen.
#[test]
fn endwerte_wie_c_bei_beliebigen_startwerten() {
    const REGISTER: [u32; 9] = [
        CRM_APB1EN, PWC_LDOOV, FLASH_DIVR, CRM_CTRL, CRM_CFG, CRM_PLLCFG, CRM_MISC1, CRM_CLKINT,
        CRM_MISC2,
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u32
    };
    for _ in 0..100 {
        let m_rust = model(ALL_READY);
        let m_c = model(ALL_READY);
        for addr in REGISTER {
            let start = next();
            m_rust.set(addr, start);
            m_c.set(addr, start);
        }
        assert_eq!(
            init(&m_rust),
            Clocks {
                sysclk_hz: 288_000_000,
                pclk1_hz: 144_000_000,
                pclk2_hz: 144_000_000,
                source: ClockSource::Hext,
            }
        );
        c_reihenfolge(&m_c);
        for addr in REGISTER {
            assert_eq!(
                m_rust.get(addr),
                m_c.get(addr),
                "Register {addr:#010x} weicht von C ab"
            );
        }
    }
}
