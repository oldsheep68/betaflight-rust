// SPDX-License-Identifier: GPL-3.0-or-later
//! Taktkonfiguration fuer STM32F405 und STM32F411.
//!
//! C: `ref/betaflight/src/platform/STM32/startup/system_stm32f4xx.c`
//! (`SetSysClock`, `SystemInitPLLParameters`, `systemClockSetHSEValue`).
//! Die reine PLL-Rechnung steht ausserhalb des Chip-Features, damit der
//! PC-Test sie erreichen kann.

/// PLL-Faktoren fuer eine Stufe.
///
/// C: `pll_m`, `pll_n`, `pll_p`, `pll_q` in
/// `ref/betaflight/src/platform/STM32/startup/system_stm32f4xx.c`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pll {
    pub m: u8,
    pub n: u16,
    pub p: u8,
    pub q: u8,
}

/// Reine PLL-Rechnung fuer einen Chip, Quarzfrequenz (MHz) und Stufe.
/// `hse_mhz == 0` bedeutet HSI (16 MHz).
///
/// Die Stufen stehen in `chip::Chip::levels` (C: `overclockLevels[]` in
/// `ref/betaflight/src/platform/STM32/startup/system_stm32f4xx.c:437-451`),
/// Ziel SYSCLK, PLL_N, PLL_P, PLL_Q fuer PLL-Eingang 1 MHz. Fuer
/// PLL-Eingang 2 MHz wird `n` halbiert (`SystemInitPLLParameters`).
/// Eine Stufe ausserhalb der Tabelle hat das Verhalten von Stufe 0:
/// C: `SystemInitPLLParameters` gibt bei `currentOverclockLevel >=
/// ARRAYLEN(overclockLevels)` zurueck; die Vorgabe F-003 verlangt
/// fuer Stufe 99 das Verhalten von Stufe 0.
///
/// C: `SetSysClock` (`ref/betaflight/src/platform/STM32/startup/
/// system_stm32f4xx.c:674-860`): bei `hse_value == 0` wird PLL mit HSI
/// betrieben (`pll_m = 8`, `pll_input = 2`); bei gerader Quarzfrequenz
/// ist `pll_m = hse_mhz / 2` und `pll_input = 2`, bei ungerader
/// `pll_m = hse_mhz` und `pll_input = 1`; danach
/// `pll_n = table_n / pll_input` (`SystemInitPLLParameters`).
pub fn pll_for_chip(chip: &crate::chip::Chip, hse_mhz: u32, level: u32) -> Pll {
    let table = chip
        .levels
        .get(level as usize)
        .copied()
        .unwrap_or(chip.levels[0]);
    let (m, input) = if hse_mhz == 0 {
        (8u32, 2u32)
    } else {
        let mut m = hse_mhz / 2;
        if m * 2 != hse_mhz {
            m = hse_mhz;
        }
        (m, hse_mhz / m)
    };
    Pll {
        m: m as u8,
        n: table.n / input as u16,
        p: table.p,
        q: table.q,
    }
}

/// Reine PLL-Rechnung fuer den Chip des Builds (`chip::CHIP`).
pub fn pll_for(hse_mhz: u32, level: u32) -> Pll {
    pll_for_chip(crate::chip::CHIP, hse_mhz, level)
}

/// Quelle der Systemuhr nach der Konfiguration.
///
/// C: `SystemSYSCLKSource` / `SystemPLLSource` in
/// `ref/betaflight/src/platform/STM32/startup/system_stm32f4xx.c`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockSource {
    Hse,
    Hsi,
}

/// Ergebnis von `init`. `sysclk_hz` geht an `time::init_time`: 16 MHz, wenn
/// Quarz oder PLL nicht anlaufen (C: `SystemCoreClockUpdate`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clocks {
    pub source: ClockSource,
    pub sysclk_hz: u32,
}

/// Unveraenderter Takt nach dem Reset.
pub const HSI_ONLY: Clocks = Clocks {
    source: ClockSource::Hsi,
    sysclk_hz: 16_000_000,
};

impl Pll {
    /// Takt am Ausgang P; `hse_mhz` 0 bedeutet HSI mit 16 MHz.
    pub fn sysclk_hz(&self, hse_mhz: u32) -> u32 {
        let input = if hse_mhz == 0 { 16 } else { hse_mhz };
        input * 1_000_000 / u32::from(self.m) * u32::from(self.n) / u32::from(self.p)
    }
}

/// Verlangt die eingestellte Stufe einen Neustart mit anderem Takt? `stored` ist die Stufe, mit der dieser Start
/// gerechnet hat. Unbekannte Stufen aendern nichts.
///
/// C: `OverclockRebootIfNecessary` (`ref/betaflight/src/platform/STM32/startup/system_stm32f4xx.c:480`).
/// C-FIX(F-140): verglichen wird die Stufe, nicht der erreichte Takt; sonst startet das Board ohne Ende neu,
/// wenn Quarz oder PLL nicht anlaufen.
pub fn needs_reboot(chip: &crate::chip::Chip, stored: u32, wanted: u8) -> bool {
    usize::from(wanted) < chip.levels.len() && stored != u32::from(wanted)
}

/// Startet neu, wenn die Einstellung `cpu_overclock` einen anderen Takt verlangt.
pub fn reboot_for_level(wanted: u8) {
    use crate::persistent::{read, Obj};
    if needs_reboot(crate::chip::CHIP, read(Obj::OverclockLevel), wanted) {
        #[cfg(feature = "stm32f4")]
        {
            crate::persistent::write(Obj::OverclockLevel, u32::from(wanted));
            crate::boot::reset();
        }
    }
}

/// Maximale Warteversuche fuer alle Warte-Schleifen.
///
/// C: `StartHSx(..., 5000)` in
/// `ref/betaflight/src/platform/STM32/startup/system_stm32f4xx.c`.
#[cfg(feature = "stm32f4")]
const WAIT_LIMIT: u32 = 5000;

/// Warteversuche fuer den Quarz, bei 16 MHz rund 100 ms. F-014: Die 5000
/// aus C reichen nur rund 2,5 ms; ein Quarz braucht typisch schon 2 ms.
#[cfg(feature = "stm32f4")]
const HSE_WAIT_LIMIT: u32 = 200_000;

/// Warte, bis ein `RCC->CR`-Flag gesetzt ist (begrenzt).
///
/// C: `StartHSx` (`ref/betaflight/src/platform/STM32/startup/
/// system_stm32f4xx.c:666-674`).
#[cfg(feature = "stm32f4")]
fn wait_cr_flag(flag: fn(&stm32_metapac::rcc::regs::Cr) -> bool, limit: u32) -> bool {
    let mut attempts = 0;
    while attempts < limit {
        if flag(&stm32_metapac::RCC.cr().read()) {
            return true;
        }
        attempts += 1;
    }
    false
}

/// Schalte einen Oszillator ein und warte begrenzt auf das Ready-Flag.
///
/// C: `StartHSx` (`ref/betaflight/src/platform/STM32/startup/
/// system_stm32f4xx.c:666-674`).
#[cfg(feature = "stm32f4")]
fn start_hsx(
    enable: fn(&mut stm32_metapac::rcc::regs::Cr, bool),
    ready: fn(&stm32_metapac::rcc::regs::Cr) -> bool,
    limit: u32,
) -> bool {
    stm32_metapac::RCC.cr().modify(|r| enable(r, true));
    wait_cr_flag(ready, limit)
}

/// Warte, bis `RCC->CFGR.SWS` den uebergebenen Wert hat (begrenzt).
///
/// C: die `while ((RCC->CFGR & RCC_CFGR_SWS) != ...)`-Schleifen in
/// `SetSysClock` (`ref/betaflight/src/platform/STM32/startup/
/// system_stm32f4xx.c:674-860`).
#[cfg(feature = "stm32f4")]
fn wait_sw_status(expected: stm32_metapac::rcc::vals::Sw) -> bool {
    let mut attempts = 0;
    while attempts < WAIT_LIMIT {
        if stm32_metapac::RCC.cfgr().read().sws() == expected {
            return true;
        }
        attempts += 1;
    }
    false
}

/// Konfiguriert PLL, Prescaler und Flash und schaltet auf die PLL.
///
/// C: `SetSysClock` (`ref/betaflight/src/platform/STM32/startup/
/// system_stm32f4xx.c:674-860`). Gibt `ClockSource::Hsi` zurueck,
/// wenn der Quarz nicht anlaeuft oder die PLL nicht einsperrt.
///
/// Erster Start: Wenn das Backup-Register `HSE_VALUE` noch 0 ist,
/// wird der Board-Quarzwert eingetragen und neu gestartet.
///
/// C: `systemClockSetHSEValue` (`ref/betaflight/src/platform/STM32/
/// startup/system_stm32f4xx.c:311-320`), aufgerufen in
/// `ref/betaflight/src/main/fc/init.c:512`.
pub fn init(hse_mhz: u32, level: u32) -> Clocks {
    #[cfg(feature = "stm32f4")]
    {
        // Erster Start: Backup-Register HSE_VALUE ist 0.
        if hse_mhz != 0 && crate::persistent::read(crate::persistent::Obj::HseValue) == 0 {
            crate::persistent::write(crate::persistent::Obj::HseValue, hse_mhz * 1_000_000);
            crate::boot::reset();
        }

        // Auf HSI schalten waehrend der Taktmanipulation.
        stm32_metapac::RCC
            .cfgr()
            .modify(|r| r.set_sw(stm32_metapac::rcc::vals::Sw::HSI));
        if !wait_sw_status(stm32_metapac::rcc::vals::Sw::HSI) {
            return HSI_ONLY;
        }

        let pll = pll_for_chip(crate::chip::CHIP, hse_mhz, level);
        let use_hse = hse_mhz != 0;

        if use_hse {
            if !start_hsx(|r, on| r.set_hseon(on), |r| r.hserdy(), HSE_WAIT_LIMIT) {
                return HSI_ONLY;
            }
        } else if !start_hsx(|r, on| r.set_hsion(on), |r| r.hsirdy(), WAIT_LIMIT) {
            return HSI_ONLY;
        }

        // Regulator-Spannung Scale 1.
        stm32_metapac::RCC.apb1enr().modify(|r| r.set_pwren(true));
        stm32_metapac::PWR
            .cr1()
            .modify(|r| r.set_vos(stm32_metapac::pwr::vals::Vos::SCALE1));

        // HCLK = SYSCLK / 1; PCLK2 und PCLK1 aus `CHIP` (C:
        // `system_stm32f4xx.c:741-770`: F405 PPRE2 / 2, PPRE1 / 4;
        // F411 PPRE2 / 1, PPRE1 / 2).
        stm32_metapac::RCC
            .cfgr()
            .modify(|r| r.set_hpre(stm32_metapac::rcc::vals::Hpre::DIV1));
        stm32_metapac::RCC.cfgr().modify(|r| {
            r.set_ppre2(match crate::chip::CHIP.ppre2_div {
                1 => stm32_metapac::rcc::vals::Ppre::DIV1,
                2 => stm32_metapac::rcc::vals::Ppre::DIV2,
                _ => stm32_metapac::rcc::vals::Ppre::DIV4,
            })
        });
        stm32_metapac::RCC.cfgr().modify(|r| {
            r.set_ppre1(match crate::chip::CHIP.ppre1_div {
                1 => stm32_metapac::rcc::vals::Ppre::DIV1,
                2 => stm32_metapac::rcc::vals::Ppre::DIV2,
                _ => stm32_metapac::rcc::vals::Ppre::DIV4,
            })
        });

        // Haupt-PLL konfigurieren.
        stm32_metapac::RCC.pllcfgr().modify(|r| {
            r.set_pllm(stm32_metapac::rcc::vals::Pllm::from_bits(pll.m));
            r.set_plln(stm32_metapac::rcc::vals::Plln::from_bits(pll.n));
            r.set_pllp(stm32_metapac::rcc::vals::Pllp::from_bits((pll.p >> 1) - 1));
            r.set_pllsrc(if use_hse {
                stm32_metapac::rcc::vals::Pllsrc::HSE
            } else {
                stm32_metapac::rcc::vals::Pllsrc::HSI
            });
            r.set_pllq(stm32_metapac::rcc::vals::Pllq::from_bits(pll.q));
        });

        // Haupt-PLL einschalten und auf Ready warten.
        stm32_metapac::RCC.cr().modify(|r| r.set_pllon(true));
        if !wait_cr_flag(|r| r.pllrdy(), WAIT_LIMIT) {
            return HSI_ONLY;
        }

        // Flash: Prefetch, I- und D-Cache an, Wartezyklen aus `CHIP`,
        // vor der Umschaltung auf die PLL. // F-013: F411 braucht 3,
        // nicht die 2 aus `system_stm32f4xx.c:809`.
        stm32_metapac::FLASH.acr().modify(|r| {
            r.set_latency(match crate::chip::CHIP.flash_ws {
                3 => stm32_metapac::flash::vals::Latency::WS3,
                _ => stm32_metapac::flash::vals::Latency::WS5,
            });
            r.set_prften(true);
            r.set_icen(true);
            r.set_dcen(true);
        });

        // Haupt-PLL als Systemuhr waehlen.
        stm32_metapac::RCC
            .cfgr()
            .modify(|r| r.set_sw(stm32_metapac::rcc::vals::Sw::PLL1_P));
        if !wait_sw_status(stm32_metapac::rcc::vals::Sw::PLL1_P) {
            return HSI_ONLY;
        }

        Clocks {
            source: if use_hse {
                ClockSource::Hse
            } else {
                ClockSource::Hsi
            },
            sysclk_hz: pll.sysclk_hz(hse_mhz),
        }
    }
    #[cfg(not(feature = "stm32f4"))]
    {
        let _ = (hse_mhz, level);
        HSI_ONLY
    }
}
