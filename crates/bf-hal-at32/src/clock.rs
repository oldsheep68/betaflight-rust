// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/startup/at32f435_437_clock.c
//! Systemtakt 288 MHz mit begrenzten Wartezeiten und HICK-Fallback.

use crate::mmio::Mmio;
use crate::regs::{
    CRM_APB1EN, CRM_APB1EN_PWC, CRM_CFG, CRM_CLKINT, CRM_CTRL, CRM_CTRL_HEXTEN, CRM_CTRL_HEXTSTBL,
    CRM_CTRL_HICKEN, CRM_CTRL_HICKSTBL, CRM_CTRL_PLLEN, CRM_CTRL_PLLSTBL, CRM_MISC1, CRM_MISC2,
    CRM_PLLCFG, FLASH_DIVR, PWC_LDOOV,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockSource {
    Hext,
    Hick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clocks {
    pub sysclk_hz: u32,
    pub pclk1_hz: u32,
    pub pclk2_hz: u32,
    pub source: ClockSource,
}

pub const POLLS: u32 = 0x3000; // C: HEXT_STARTUP_TIMEOUT, hier für jedes Warten

const HICK_CLOCKS: Clocks = Clocks {
    sysclk_hz: 8_000_000,
    pclk1_hz: 8_000_000,
    pclk2_hz: 8_000_000,
    source: ClockSource::Hick,
};

const SCLK_SEL_MASK: u32 = 0x3;
const SCLK_STS_MASK: u32 = 0xC;
const AUTO_STEP_MASK: u32 = 0x30;
const USB_DIV_MASK: u32 = 0xF000;

/// C: src/platform/AT32/startup/at32f435_437_clock.c:49-117
///
/// C-FIX(F-023): C wartet bei jedem Bereitschafts- und Umschalt-Flag endlos.
/// Hier endet jedes Warten nach `POLLS` Versuchen mit dem HICK-Fallback.
pub fn init(m: &impl Mmio) -> Clocks {
    // Spannung und Flash-Teiler bleiben auch im Fallback gültig.
    m.modify(CRM_APB1EN, 0, CRM_APB1EN_PWC);
    m.modify(PWC_LDOOV, 0x7, 1);
    m.modify(FLASH_DIVR, 0x3, 1);

    // crm_reset: HICK als Systemtaktquelle und alle CRM-Konfiguration zurücksetzen.
    m.modify(CRM_CTRL, 0, CRM_CTRL_HICKEN);
    if !m.wait(CRM_CTRL, CRM_CTRL_HICKSTBL, CRM_CTRL_HICKSTBL, POLLS) {
        return HICK_CLOCKS;
    }
    m.modify(CRM_CFG, SCLK_SEL_MASK, 0);
    if !m.wait(CRM_CFG, SCLK_STS_MASK, 0, POLLS) {
        return HICK_CLOCKS;
    }
    m.modify(CRM_CTRL, 0x010D_0000, 0);
    m.write(CRM_CFG, 0);
    m.write(CRM_PLLCFG, 0x0003_3002);
    m.write(CRM_MISC1, 0);
    m.write(CRM_CLKINT, 0x009F_0000);

    m.modify(CRM_CTRL, 0, CRM_CTRL_HEXTEN);
    if !m.wait(CRM_CTRL, CRM_CTRL_HEXTSTBL, CRM_CTRL_HEXTSTBL, POLLS) {
        return hick_fallback(m);
    }

    // ms = 1, ns = 72, fr = 1 (Teiler 2), PLL-Quelle HEXT.
    m.modify(
        CRM_PLLCFG,
        0xF | (0x1FF << 6) | (0x7 << 16) | (1 << 22),
        1 | (72 << 6) | (1 << 16) | (1 << 22),
    );
    m.modify(CRM_CTRL, 0, CRM_CTRL_PLLEN);
    if !m.wait(CRM_CTRL, CRM_CTRL_PLLSTBL, CRM_CTRL_PLLSTBL, POLLS) {
        return hick_fallback(m);
    }

    // AHB ohne Teiler, APB1 und APB2 jeweils durch 2.
    m.modify(
        CRM_CFG,
        (0xF << 4) | (0x7 << 10) | (0x7 << 13),
        (4 << 13) | (4 << 10),
    );

    m.modify(CRM_MISC2, AUTO_STEP_MASK, 3 << 4);
    m.modify(CRM_CFG, SCLK_SEL_MASK, 2);
    if !m.wait(CRM_CFG, SCLK_STS_MASK, 2 << 2, POLLS) {
        return hick_fallback(m);
    }
    m.modify(CRM_MISC2, AUTO_STEP_MASK, 0);

    // USB-Takt 48 MHz aus der PLL; hick_to_usb bleibt durch crm_reset auf 0.
    m.modify(CRM_MISC2, USB_DIV_MASK, 0xB << 12);

    Clocks {
        sysclk_hz: 288_000_000,
        pclk1_hz: 144_000_000,
        pclk2_hz: 144_000_000,
        source: ClockSource::Hext,
    }
}

/// C: src/platform/AT32/startup/at32f435_437_clock.c:49-117
///
/// C-FIX(F-023): Nach einem Timeout wird nicht weiter auf die ausgefallene
/// Taktquelle gewartet. Spannung und Flash-Teiler werden bewusst nicht geändert.
fn hick_fallback(m: &impl Mmio) -> Clocks {
    m.write(CRM_CFG, 0);
    m.modify(CRM_MISC2, AUTO_STEP_MASK, 0);
    m.modify(CRM_CTRL, CRM_CTRL_PLLEN | CRM_CTRL_HEXTEN, 0);
    HICK_CLOCKS
}
