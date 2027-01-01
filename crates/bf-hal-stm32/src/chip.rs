// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/startup/system_stm32f4xx.c
//! Chip-Daten fuer STM32F405 und STM32F411.
//!
//! C: `overclockLevels[]` (`system_stm32f4xx.c:437-451`) und die
//! chipabhaengigen Teiler und Flash-Wartezyklen in `SetSysClock`
//! (`system_stm32f4xx.c:741-812`). Die Werte stehen als Daten hier,
//! damit beide Chips am PC pruefbar sind.

/// PLL-Faktoren fuer eine Stufe, fuer PLL-Eingang 1 MHz.
///
/// C: `pllConfig_t` / `overclockLevels[]` in
/// `ref/betaflight/src/platform/STM32/startup/system_stm32f4xx.c:427-451`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub n: u16,
    pub p: u8,
    pub q: u8,
}

/// Chip-Daten: Kennung, Stufen, Teiler, Flash-Wartezyklen, letzter Port.
///
/// C: `DBGMCU_IDCODE` (`SystemCoreClockUpdate` /
/// `system_stm32f4xx.c`), `overclockLevels[]` und die chipabhaengigen
/// Einstellungen in `SetSysClock`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chip {
    pub name: &'static str,
    /// `DBGMCU_IDCODE`, Bits 0 bis 11.
    pub dev_ids: &'static [u16],
    /// Index = Uebertaktungsstufe.
    pub levels: &'static [Level],
    pub ppre1_div: u8,
    pub ppre2_div: u8,
    pub flash_ws: u8,
    /// 0 = A.
    pub last_port: u8,
}

pub const F405_LEVELS: &[Level] = &[
    Level { n: 336, p: 2, q: 7 },
    Level { n: 384, p: 2, q: 8 },
    Level { n: 432, p: 2, q: 9 },
    Level {
        n: 480,
        p: 2,
        q: 10,
    },
];

pub const F411_LEVELS: &[Level] = &[
    Level { n: 384, p: 4, q: 8 },
    Level { n: 432, p: 4, q: 9 },
    Level {
        n: 480,
        p: 4,
        q: 10,
    },
];

pub const F405: Chip = Chip {
    name: "STM32F405",
    dev_ids: &[0x413, 0x411],
    levels: F405_LEVELS,
    ppre1_div: 4,
    ppre2_div: 2,
    flash_ws: 5,
    last_port: 5,
};

pub const F411: Chip = Chip {
    name: "STM32F411",
    dev_ids: &[0x431],
    levels: F411_LEVELS,
    ppre1_div: 2,
    ppre2_div: 1,
    // F-013: 2 Wartezyklen sind nur bis 90 MHz erlaubt; bei 96 MHz
    // werden 3 genommen, nicht die 2 aus `system_stm32f4xx.c:809`.
    flash_ws: 3,
    last_port: 4,
};

/// Der Chip des Builds: F411 mit Feature `stm32f411`, sonst F405
/// (auch am PC).
#[cfg(feature = "stm32f411")]
pub const CHIP: &Chip = &F411;
#[cfg(not(feature = "stm32f411"))]
pub const CHIP: &Chip = &F405;

impl Chip {
    /// Passt `dev_id` (`DBGMCU_IDCODE`, Bits 0 bis 11) zu diesem Chip?
    pub fn accepts(&self, dev_id: u16) -> bool {
        self.dev_ids.contains(&dev_id)
    }
}

/// Chip-Kennung aus `DBGMCU_IDCODE` (Bits 0 bis 11); am PC 0.
#[cfg(feature = "stm32f4")]
pub fn device_id() -> u16 {
    stm32_metapac::DBGMCU.idcode().read().dev_id()
}
#[cfg(not(feature = "stm32f4"))]
pub fn device_id() -> u16 {
    0
}
