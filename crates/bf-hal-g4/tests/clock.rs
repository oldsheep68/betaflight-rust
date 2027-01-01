// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/startup/system_stm32g4xx.c
mod common;

use bf_hal_g4::clock::{init, pll_for, ClockSource, Clocks, Pll, HSE_POLLS, POLLS};
use bf_hal_g4::regs::{
    CRS_CFGR, CRS_CR, FLASH_ACR, PWR_CR3, PWR_CR5, RCC_APB1ENR1, RCC_APB1RSTR1, RCC_APB1_CRS,
    RCC_APB1_PWR, RCC_CCIPR, RCC_CCIPR_CLK48SEL, RCC_CFGR, RCC_CR, RCC_CRRCR, RCC_CRRCR_HSI48ON,
    RCC_CRRCR_HSI48RDY, RCC_CR_HSEON, RCC_CR_HSERDY, RCC_CR_HSION, RCC_CR_HSIRDY, RCC_CR_PLLON,
    RCC_CR_PLLRDY, RCC_PLLCFGR,
};
use common::{Model, Op};

#[derive(Clone, Copy)]
struct Hardware {
    hsi_ready: bool,
    hse_ready: bool,
    pll_ready: bool,
    pll_status: bool,
    hsi48_ready: bool,
    flash_latency: bool,
}

const ALL_READY: Hardware = Hardware {
    hsi_ready: true,
    hse_ready: true,
    pll_ready: true,
    pll_status: true,
    hsi48_ready: true,
    flash_latency: true,
};

/// C: src/platform/STM32/startup/system_stm32g4xx.c:380-479
fn model(hardware: Hardware) -> Model {
    let m = Model::with_hook(move |r, op| match op {
        Op::Write(RCC_CR, value) => {
            let mut next = value;
            if hardware.hsi_ready && value & RCC_CR_HSION != 0 {
                next |= RCC_CR_HSIRDY;
            }
            if hardware.hse_ready && value & RCC_CR_HSEON != 0 {
                next |= RCC_CR_HSERDY;
            }
            if hardware.pll_ready && value & RCC_CR_PLLON != 0 {
                next |= RCC_CR_PLLRDY;
            }
            if value & RCC_CR_HSEON == 0 {
                next &= !RCC_CR_HSERDY;
            }
            if value & RCC_CR_PLLON == 0 {
                next &= !RCC_CR_PLLRDY;
            }
            r.insert(RCC_CR, next);
        }
        Op::Write(RCC_CFGR, value) => {
            let mut next = value;
            if (value & 0x3) == 3 {
                // SWS folgt der PLL, wenn sie einsperrt.
                next = if hardware.pll_status {
                    next | 0xC
                } else {
                    next & !0xC
                };
            }
            r.insert(RCC_CFGR, next);
        }
        Op::Write(RCC_CRRCR, value) => {
            let mut next = value;
            if hardware.hsi48_ready && value & RCC_CRRCR_HSI48ON != 0 {
                next |= RCC_CRRCR_HSI48RDY;
            }
            r.insert(RCC_CRRCR, next);
        }
        Op::Write(FLASH_ACR, value) => {
            if hardware.flash_latency {
                r.insert(FLASH_ACR, value);
            } else {
                r.insert(FLASH_ACR, value & !0xF);
            }
        }
        _ => {}
    });

    // Startwerte ungleich 0 in allen mit `modify` geänderten Registern,
    // damit falsche Masken auffallen. Ready-Bits bleiben gelöscht, damit
    // der Hook jedes Warten steuert.
    m.set(RCC_APB1ENR1, 0x0000_0001);
    m.set(PWR_CR5, 0xFFFF_FFFF);
    m.set(PWR_CR3, 0x0000_0001);
    m.set(RCC_CR, 0x0000_00A5);
    m.set(RCC_CFGR, 0xFFFF_FFFC);
    m.set(RCC_CRRCR, 0xFFFF_FFFC);
    m.set(RCC_CCIPR, 0xFFFF_FFFF);
    m.set(RCC_APB1RSTR1, 0x0000_0001);
    m.set(CRS_CR, 0x0000_4000); // TRIM = 64 (Mitte, Resetwert)
    m
}

fn reads(m: &Model, addr: u32) -> usize {
    m.log().iter().filter(|op| **op == Op::Read(addr)).count()
}

/// Die Schreibfolge der Schritte 8 und 9, die immer laufen.
fn tail_writes() -> Vec<(u32, u32)> {
    vec![
        (RCC_CRRCR, 0xFFFF_FFFD),
        (RCC_CCIPR, 0xF3FF_FFFF),
        (RCC_APB1ENR1, 0x1000_0101),
        (RCC_APB1RSTR1, 0x0000_0101),
        (RCC_APB1RSTR1, 0x0000_0001),
        (CRS_CFGR, 0x2022_BB7F),
        (CRS_CR, 0x0000_4060),
    ]
}

/// Schritte 1 und 2, die immer laufen.
fn head_writes() -> Vec<(u32, u32)> {
    vec![
        (RCC_APB1ENR1, 0x1000_0001),
        (PWR_CR5, 0xFFFF_FEFF),
        (PWR_CR3, 0x0000_4001),
        (RCC_CR, 0x0000_01A5),
    ]
}

#[test]
fn pll_tabelle() {
    // (Quarz MHz, m, n je Stufe 0–3, MHz je Stufe 0–3)
    let cases: &[(u32, u32, [u32; 4], [u32; 4])] = &[
        (0, 2, [42, 42, 42, 42], [168, 168, 168, 168]),
        (8, 1, [42, 48, 54, 60], [168, 192, 216, 240]),
        (16, 2, [42, 48, 54, 60], [168, 192, 216, 240]),
        (24, 3, [42, 48, 54, 60], [168, 192, 216, 240]),
        (26, 2, [26, 30, 34, 38], [169, 195, 221, 247]),
        (27, 3, [38, 44, 50, 56], [171, 198, 225, 252]),
    ];
    for &(hse, m, ns, mhz) in cases {
        let source = if hse == 0 {
            ClockSource::Hsi
        } else {
            ClockSource::Hse
        };
        for level in 0..4 {
            assert_eq!(
                pll_for(hse, level),
                Pll {
                    source,
                    m,
                    n: ns[level as usize],
                    sysclk_hz: mhz[level as usize] * 1_000_000,
                },
                "hse={hse} level={level}"
            );
        }
    }
}

#[test]
fn pll_stufe_ueber_3_wie_stufe_0() {
    for hse in [0, 8, 16, 24, 26, 27, 12] {
        assert_eq!(pll_for(hse, 4), pll_for(hse, 0), "hse={hse}");
        assert_eq!(pll_for(hse, 99), pll_for(hse, 0), "hse={hse}");
    }
}

#[test]
fn pll_unbekannter_quarz_wie_hsi() {
    for level in 0..4 {
        assert_eq!(pll_for(12, level), pll_for(0, level), "level={level}");
        assert_eq!(pll_for(25, level), pll_for(0, level), "level={level}");
    }
    assert_eq!(pll_for(12, 0).source, ClockSource::Hsi);
}

#[test]
fn v3_mit_quarz_168_mhz() {
    let m = model(ALL_READY);
    assert_eq!(
        init(&m, 8, 0),
        Clocks {
            sysclk_hz: 168_000_000,
            source: ClockSource::Hse,
            usb_ok: true,
        }
    );
    let mut expected = head_writes();
    expected.extend([
        (RCC_CR, 0x0001_05A5),
        (RCC_PLLCFGR, 0x0100_2A03),
        (RCC_CR, 0x0103_05A5),
        (FLASH_ACR, 0x0004_0708),
        (RCC_CFGR, 0xFFFF_FF8F),
        (RCC_CFGR, 0xFFFF_C00F),
        (FLASH_ACR, 0x0004_0704),
    ]);
    expected.extend(tail_writes());
    assert_eq!(m.writes(), expected);
    assert_eq!(m.get(RCC_PLLCFGR), 0x0100_2A03);
    assert_eq!(m.get(RCC_CFGR), 0xFFFF_C00F);
    assert_eq!(m.get(FLASH_ACR), 0x0004_0704);
    assert_eq!(m.get(RCC_CCIPR) & RCC_CCIPR_CLK48SEL, 0);
    // C-FIX(F-028): TRIM bleibt auf 64.
    assert_eq!(m.get(CRS_CR), 0x0000_4060);
    assert_eq!(m.get(CRS_CR) & 0x7F00, 0x4000);
}

#[test]
fn v1_ohne_quarz_168_mhz_aus_hsi() {
    let m = model(ALL_READY);
    assert_eq!(
        init(&m, 0, 0),
        Clocks {
            sysclk_hz: 168_000_000,
            source: ClockSource::Hsi,
            usb_ok: true,
        }
    );
    let mut expected = head_writes();
    expected.extend([
        (RCC_PLLCFGR, 0x0100_2A12),
        (RCC_CR, 0x0100_05A5),
        (FLASH_ACR, 0x0004_0708),
        (RCC_CFGR, 0xFFFF_FF8F),
        (RCC_CFGR, 0xFFFF_C00F),
        (FLASH_ACR, 0x0004_0704),
    ]);
    expected.extend(tail_writes());
    assert_eq!(m.writes(), expected);
    assert_eq!(m.get(RCC_PLLCFGR), 0x0100_2A12);
}

#[test]
fn quarz_fehlt_laeuft_mit_hsi_weiter() {
    let m = model(Hardware {
        hse_ready: false,
        ..ALL_READY
    });
    assert_eq!(
        init(&m, 8, 0),
        Clocks {
            sysclk_hz: 168_000_000,
            source: ClockSource::Hsi,
            usb_ok: true,
        }
    );
    let mut expected = head_writes();
    expected.extend([
        (RCC_CR, 0x0001_05A5),
        (RCC_CR, 0x0000_05A5),
        (RCC_PLLCFGR, 0x0100_2A12),
        (RCC_CR, 0x0100_05A5),
        (FLASH_ACR, 0x0004_0708),
        (RCC_CFGR, 0xFFFF_FF8F),
        (RCC_CFGR, 0xFFFF_C00F),
        (FLASH_ACR, 0x0004_0704),
    ]);
    expected.extend(tail_writes());
    assert_eq!(m.writes(), expected);
    assert_eq!(reads(&m, RCC_CR), HSE_POLLS as usize + 6);
    assert_eq!(m.get(RCC_CR) & RCC_CR_HSEON, 0);
}

#[test]
fn pll_fehlt_faellt_auf_16_mhz_hsi_zurueck() {
    let m = model(Hardware {
        pll_ready: false,
        ..ALL_READY
    });
    assert_eq!(
        init(&m, 8, 0),
        Clocks {
            sysclk_hz: 16_000_000,
            source: ClockSource::Hsi,
            usb_ok: true,
        }
    );
    let mut expected = head_writes();
    expected.extend([
        (RCC_CR, 0x0001_05A5),
        (RCC_PLLCFGR, 0x0100_2A03),
        (RCC_CR, 0x0103_05A5),
        (RCC_CFGR, 0xFFFF_C00D),
        (RCC_CR, 0x0002_05A5),
    ]);
    expected.extend(tail_writes());
    assert_eq!(m.writes(), expected);
    assert_eq!(reads(&m, RCC_CR), POLLS as usize + 6);
    // FLASH_ACR bleibt unverändert (nie geschrieben).
    assert_eq!(m.get(FLASH_ACR), 0);
    assert_eq!(m.get(RCC_CFGR) & 0x3FF3, 1);
    assert_eq!(m.get(RCC_CR) & (RCC_CR_PLLON | RCC_CR_HSEON), 0);
}

#[test]
fn umschalten_bleibt_aus_faellt_auf_hsi_zurueck() {
    let m = model(Hardware {
        pll_status: false,
        ..ALL_READY
    });
    assert_eq!(
        init(&m, 8, 0),
        Clocks {
            sysclk_hz: 16_000_000,
            source: ClockSource::Hsi,
            usb_ok: true,
        }
    );
    let mut expected = head_writes();
    expected.extend([
        (RCC_CR, 0x0001_05A5),
        (RCC_PLLCFGR, 0x0100_2A03),
        (RCC_CR, 0x0103_05A5),
        (FLASH_ACR, 0x0004_0708),
        (RCC_CFGR, 0xFFFF_FF8F),
        (RCC_CFGR, 0xFFFF_C001),
        (RCC_CR, 0x0202_05A5),
    ]);
    expected.extend(tail_writes());
    assert_eq!(m.writes(), expected);
    assert_eq!(reads(&m, RCC_CFGR), POLLS as usize + 2);
    // FLASH_ACR bleibt auf 8 Wartezyklen.
    assert_eq!(m.get(FLASH_ACR), 0x0004_0708);
}

#[test]
fn flash_latenz_bleibt_aus_faellt_auf_hsi_zurueck() {
    let m = model(Hardware {
        flash_latency: false,
        ..ALL_READY
    });
    assert_eq!(
        init(&m, 8, 0),
        Clocks {
            sysclk_hz: 16_000_000,
            source: ClockSource::Hsi,
            usb_ok: true,
        }
    );
    let mut expected = head_writes();
    expected.extend([
        (RCC_CR, 0x0001_05A5),
        (RCC_PLLCFGR, 0x0100_2A03),
        (RCC_CR, 0x0103_05A5),
        (FLASH_ACR, 0x0004_0708),
        (RCC_CFGR, 0xFFFF_C00D),
        (RCC_CR, 0x0202_05A5),
    ]);
    expected.extend(tail_writes());
    assert_eq!(m.writes(), expected);
    assert_eq!(reads(&m, FLASH_ACR), POLLS as usize);
    assert_eq!(m.get(FLASH_ACR) & 0xF, 0);
}

#[test]
fn hsirdy_fehlt_ueberspringt_schritte_3_bis_7() {
    let m = model(Hardware {
        hsi_ready: false,
        ..ALL_READY
    });
    assert_eq!(
        init(&m, 8, 0),
        Clocks {
            sysclk_hz: 16_000_000,
            source: ClockSource::Hsi,
            usb_ok: true,
        }
    );
    let mut expected = head_writes();
    expected.extend([(RCC_CFGR, 0xFFFF_C00D), (RCC_CR, 0x0000_01A5)]);
    expected.extend(tail_writes());
    assert_eq!(m.writes(), expected);
    assert_eq!(reads(&m, RCC_CR), POLLS as usize + 2);
    // PLL wurde nie konfiguriert.
    assert_eq!(m.get(RCC_PLLCFGR), 0);
}

#[test]
fn kein_hsi48_usb_nicht_ok() {
    let m = model(Hardware {
        hsi48_ready: false,
        ..ALL_READY
    });
    assert_eq!(
        init(&m, 8, 0),
        Clocks {
            sysclk_hz: 168_000_000,
            source: ClockSource::Hse,
            usb_ok: false,
        }
    );
    // Die Schreibfolge ist wie bei v3_mit_quarz_168_mhz.
    let mut expected = head_writes();
    expected.extend([
        (RCC_CR, 0x0001_05A5),
        (RCC_PLLCFGR, 0x0100_2A03),
        (RCC_CR, 0x0103_05A5),
        (FLASH_ACR, 0x0004_0708),
        (RCC_CFGR, 0xFFFF_FF8F),
        (RCC_CFGR, 0xFFFF_C00F),
        (FLASH_ACR, 0x0004_0704),
    ]);
    expected.extend(tail_writes());
    assert_eq!(m.writes(), expected);
    assert_eq!(reads(&m, RCC_CRRCR), POLLS as usize + 1);
}

#[test]
fn pwr_und_crs_freigaben_sitzen() {
    let m = model(ALL_READY);
    init(&m, 8, 0);
    assert_eq!(m.get(RCC_APB1ENR1) & RCC_APB1_PWR, RCC_APB1_PWR);
    assert_eq!(m.get(RCC_APB1ENR1) & RCC_APB1_CRS, RCC_APB1_CRS);
    assert_eq!(m.get(RCC_APB1RSTR1) & RCC_APB1_CRS, 0);
    assert_eq!(m.get(PWR_CR5) & (1 << 8), 0);
    assert_eq!(m.get(PWR_CR3) & (1 << 14), 1 << 14);
    assert_eq!(m.get(CRS_CFGR), 0x2022_BB7F);
    assert_eq!(m.get(CRS_CR) & ((1 << 6) | (1 << 5)), (1 << 6) | (1 << 5));
}
