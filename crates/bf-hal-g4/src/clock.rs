// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/startup/system_stm32g4xx.c
//! Systemtakt 168 MHz aus Quarz oder HSI, USB-Takt 48 MHz aus HSI48.
//! Jedes Warten hat eine Grenze; bei Ausfall läuft der Chip mit HSI weiter.

use crate::mmio::Mmio;
use crate::regs::{
    CRS_CFGR, CRS_CR, CRS_CR_AUTOTRIMEN, CRS_CR_CEN, FLASH_ACR, PWR_CR3, PWR_CR3_UCPD_DBDIS,
    PWR_CR5, PWR_CR5_R1MODE, RCC_APB1ENR1, RCC_APB1RSTR1, RCC_APB1_CRS, RCC_APB1_PWR, RCC_CCIPR,
    RCC_CCIPR_CLK48SEL, RCC_CFGR, RCC_CR, RCC_CRRCR, RCC_CRRCR_HSI48ON, RCC_CRRCR_HSI48RDY,
    RCC_CR_HSEON, RCC_CR_HSERDY, RCC_CR_HSION, RCC_CR_HSIRDY, RCC_CR_PLLON, RCC_CR_PLLRDY,
    RCC_PLLCFGR,
};

pub use bf_hal_stm32::clock::ClockSource;

/// PLL-Faktoren für eine Stufe; der Teiler am Ausgang R ist immer 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pll {
    pub source: ClockSource,
    pub m: u32,
    pub n: u32,
    pub sysclk_hz: u32,
}

/// `usb_ok`: Der 48-MHz-Takt HSI48 läuft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clocks {
    pub sysclk_hz: u32,
    pub source: ClockSource,
    pub usb_ok: bool,
}

/// Maximale Lesversuche für jedes Warten.
pub const POLLS: u32 = 20_000;
/// Warteversuche für den Quarz.
pub const HSE_POLLS: u32 = 200_000;

/// `RCC_CFGR`-Felder: SW Bits 0–1, SWS Bits 2–3, HPRE Bits 4–7,
/// PPRE1 Bits 8–10, PPRE2 Bits 11–13.
const CFGR_SW: u32 = 0x3;
const CFGR_SWS: u32 = 0xC;
const CFGR_HPRE: u32 = 0xF0;
const CFGR_PPRE: u32 = 0x3F00;

/// PLL-Faktoren für Quarzfrequenz (MHz) und Stufe. `hse_mhz` 0 bedeutet
/// HSI (16 MHz).
///
/// C: Tabellen `sysclkSeries8/26/27`, `systemComputePLLParameters` und
/// `systemClock_PLLConfig` in
/// `ref/betaflight/src/platform/STM32/startup/system_stm32g4xx.c:226-309`.
///
/// C-FIX(F-025): C liest `sysclkSeries*[overclockLevel]` ohne Grenze und
/// bricht bei unbekanntem Quarz ab. Hier verhält sich eine Stufe über 3
/// wie Stufe 0 und ein unbekannter Quarz wie kein Quarz.
pub fn pll_for(hse_mhz: u32, level: u32) -> Pll {
    let (source, m, ns, mhz): (ClockSource, u32, [u32; 4], [u32; 4]) = match hse_mhz {
        8 | 16 | 24 => (
            ClockSource::Hse,
            hse_mhz / 8,
            [42, 48, 54, 60],
            [168, 192, 216, 240],
        ),
        26 => (ClockSource::Hse, 2, [26, 30, 34, 38], [169, 195, 221, 247]),
        27 => (ClockSource::Hse, 3, [38, 44, 50, 56], [171, 198, 225, 252]),
        // 0 (HSI) und unbekannter Quarz (C-FIX(F-025)).
        _ => (ClockSource::Hsi, 2, [42, 42, 42, 42], [168, 168, 168, 168]),
    };
    let i = level as usize;
    Pll {
        source,
        m,
        n: ns.get(i).copied().unwrap_or(ns[0]),
        sysclk_hz: mhz.get(i).copied().unwrap_or(mhz[0]) * 1_000_000,
    }
}

/// Systemtakt und USB-Takt konfigurieren.
///
/// C: `SystemClock_Config` und die CRS-Konfiguration in
/// `ref/betaflight/src/platform/STM32/startup/system_stm32g4xx.c:380-479`.
///
/// C-FIX(F-024): C bleibt bei ausbleibendem Bereit-Bit in `Error_Handler`
/// stehen. Hier endet jedes Warten nach `POLLS` (`HSE_POLLS` für den
/// Quarz) und der Chip läuft mit 16 MHz aus HSI weiter.
/// C-FIX(F-028): TRIM in `CRS_CR` bleibt auf dem Resetwert; C schreibt 32
/// in das 7 Bit breite Feld, dessen Mitte 64 ist.
pub fn init(m: &impl Mmio, hse_mhz: u32, level: u32) -> Clocks {
    let (sysclk_hz, source) = main_clock(m, hse_mhz, level);

    // Schritt 8: HSI48 für USB; `usb_ok` sagt, ob er läuft.
    m.modify(RCC_CRRCR, 0, RCC_CRRCR_HSI48ON);
    let usb_ok = m.wait(RCC_CRRCR, RCC_CRRCR_HSI48RDY, RCC_CRRCR_HSI48RDY, POLLS);
    m.modify(RCC_CCIPR, RCC_CCIPR_CLK48SEL, 0);

    // Schritt 9: CRS regelt HSI48 auf den USB-Rahmentakt nach.
    m.modify(RCC_APB1ENR1, 0, RCC_APB1_CRS);
    m.modify(RCC_APB1RSTR1, 0, RCC_APB1_CRS);
    m.modify(RCC_APB1RSTR1, RCC_APB1_CRS, 0);
    m.write(CRS_CFGR, 0x2022_BB7F);
    m.modify(CRS_CR, 0, CRS_CR_AUTOTRIMEN | CRS_CR_CEN);

    Clocks {
        sysclk_hz,
        source,
        usb_ok,
    }
}

/// Schritte 1–7: Spannungsregler, Oszillatoren, PLL, Flash und
/// Umschaltung auf die PLL. Liefert Takt und Quelle.
///
/// C: `SystemClock_Config` in
/// `ref/betaflight/src/platform/STM32/startup/system_stm32g4xx.c:380-435`.
/// C-FIX(F-024): Statt `Error_Handler` schaltet `hsi_fallback` auf HSI.
fn main_clock(m: &impl Mmio, hse_mhz: u32, level: u32) -> (u32, ClockSource) {
    let mut pll = pll_for(hse_mhz, level);

    // Schritt 1: Spannungsregler auf Boost, USB-C-Pull-down aus.
    m.modify(RCC_APB1ENR1, 0, RCC_APB1_PWR);
    m.modify(PWR_CR5, PWR_CR5_R1MODE, 0);
    m.modify(PWR_CR3, 0, PWR_CR3_UCPD_DBDIS);

    // Schritt 2: HSI einschalten und bereit warten.
    m.modify(RCC_CR, 0, RCC_CR_HSION);
    if !m.wait(RCC_CR, RCC_CR_HSIRDY, RCC_CR_HSIRDY, POLLS) {
        // Ohne HSIRDY entfallen die Schritte 3 bis 7.
        return hsi_fallback(m);
    }

    // Schritt 3: Quarz. Fehlt er, mit HSI weiterrechnen.
    if pll.source == ClockSource::Hse {
        m.modify(RCC_CR, 0, RCC_CR_HSEON);
        if !m.wait(RCC_CR, RCC_CR_HSERDY, RCC_CR_HSERDY, HSE_POLLS) {
            m.modify(RCC_CR, RCC_CR_HSEON, 0);
            pll = pll_for(0, 0);
        }
    }

    // Schritt 4: PLL, Teiler am Ausgang R ist 2 (PLLR = 0).
    let pllsrc = match pll.source {
        ClockSource::Hsi => 2,
        ClockSource::Hse => 3,
    };
    m.write(
        RCC_PLLCFGR,
        pllsrc | (pll.m - 1) << 4 | pll.n << 8 | 1 << 24,
    );
    m.modify(RCC_CR, 0, RCC_CR_PLLON);
    if !m.wait(RCC_CR, RCC_CR_PLLRDY, RCC_CR_PLLRDY, POLLS) {
        return hsi_fallback(m);
    }

    // Schritt 5: Acht Flash-Wartezyklen (LATENCY Bits 0–3 = 8).
    m.write(FLASH_ACR, 0x0004_0708);
    if !m.wait(FLASH_ACR, 0xF, 8, POLLS) {
        return hsi_fallback(m);
    }

    // Schritt 6: Auf die PLL umschalten (SW = 3), HCLK zunächst halbiert
    // (HPRE = 8).
    m.modify(RCC_CFGR, CFGR_SW | CFGR_HPRE, 0x83);
    if !m.wait(RCC_CFGR, CFGR_SWS, 0xC, POLLS) {
        return hsi_fallback(m);
    }
    // Mindestens 1 µs Pause, dann alle Teiler zurück auf 1.
    for _ in 0..100 {
        let _ = m.read(RCC_CFGR);
    }
    m.modify(RCC_CFGR, CFGR_HPRE | CFGR_PPRE, 0);

    // Schritt 7: Flash-Wartezyklen nach der Umschaltung (LATENCY = 4).
    m.write(FLASH_ACR, 0x0004_0704);

    (pll.sysclk_hz, pll.source)
}

/// Zeitgrenze in Schritt 2, 4, 5 oder 6: auf HSI zurückschalten (SW = 1,
/// Teiler = 1) und PLL sowie Quarz ausschalten. `FLASH_ACR` bleibt
/// unverändert. Liefert 16 MHz aus HSI.
///
/// C bleibt in `Error_Handler` stehen
/// (`ref/betaflight/src/platform/STM32/startup/system_stm32g4xx.c:201`):
/// C-FIX(F-024).
fn hsi_fallback(m: &impl Mmio) -> (u32, ClockSource) {
    m.modify(RCC_CFGR, CFGR_SW | CFGR_HPRE | CFGR_PPRE, 1);
    m.modify(RCC_CR, RCC_CR_PLLON | RCC_CR_HSEON, 0);
    (16_000_000, ClockSource::Hsi)
}
