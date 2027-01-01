// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/system_stm32g4xx.c
//! Sprung in den ROM-Bootloader und Reset.
//!
//! Die Merker liegen in den persistenten Objekten; die Hardware-Funktionen
//! sind nur für den Chip übersetzt (`target_os = "none"`).

use crate::mmio::Mmio;
use crate::persistent::{self, Obj};
use crate::regs::{RCC_APB2ENR, RCC_APB2_SYSCFG, SYSCFG_MEMRMP};

#[cfg(target_os = "none")]
use crate::mmio::HwMmio;

/// Wert von `RESET_BOOTLOADER_REQUEST_ROM`.
///
/// C: `#define RESET_BOOTLOADER_REQUEST_ROM 1` in `src/main/drivers/persistent.h`.
const RESET_BOOTLOADER_REQUEST_ROM: u32 = 1;

/// Wert von `RESET_NONE`.
///
/// C: `#define RESET_NONE 0` in `src/main/drivers/persistent.h`.
const RESET_NONE: u32 = 0;

/// `SYSCFG_MEMRMP.MEM_MODE`-Maske (Bits 0–2).
const MEMRMP_MEM_MODE: u32 = 0b111;

/// `MEM_MODE = 1`: ROM-Bootloader an Adresse 0.
const MEMRMP_SYSTEM_MEMORY: u32 = 0b001;

/// Adresse der Vektortabelle des ROM-Bootloaders.
///
/// C: `SYSMEMBOOT_VECTOR_TABLE` (`0x1fff0000`) in
/// `src/platform/STM32/system_stm32g4xx.c:101`.
#[cfg(target_os = "none")]
const BOOTLOADER_VECTOR_TABLE: *const u32 = 0x1FFF_0000 as *const u32;

/// Nimmt eine Bootloader-Anfrage entgegen.
///
/// C: `systemProcessResetReason` (`src/platform/STM32/system_stm32g4xx.c:141-158`):
/// liest `PERSISTENT_OBJECT_RESET_REASON`; nur bei
/// `RESET_BOOTLOADER_REQUEST_ROM` wird der Merker auf `RESET_NONE` gesetzt.
///
/// Rückgabe: `true`: Es wurde ein Sprung verlangt. Der Merker ist danach
/// gelöscht. Jeder andere Wert lässt den Merker unverändert.
pub fn take_bootloader_request(m: &impl Mmio) -> bool {
    if persistent::read(m, Obj::ResetReason) != RESET_BOOTLOADER_REQUEST_ROM {
        return false;
    }
    persistent::write(m, Obj::ResetReason, RESET_NONE);
    true
}

/// Blendet den ROM-Bootloader an Adresse 0 ein.
///
/// C: `__HAL_SYSCFG_REMAPMEMORY_SYSTEMFLASH()` in
/// `systemJumpToBootloader` (`src/platform/STM32/system_stm32g4xx.c:127`).
/// C-Funde: C schaltet den SYSCFG-Takt nicht ein; ohne ihn wirkt das
/// Umschalten nicht. Hier wird `RCC_APB2_SYSCFG` vorher gesetzt und das
/// Register einmal zurückgelesen.
pub fn map_system_memory(m: &impl Mmio) {
    m.modify(RCC_APB2ENR, 0, RCC_APB2_SYSCFG);
    let _ = m.read(RCC_APB2ENR);
    m.modify(SYSCFG_MEMRMP, MEMRMP_MEM_MODE, MEMRMP_SYSTEM_MEMORY);
}

/// Springt in den ROM-Bootloader, wenn ein Sprung verlangt wurde.
///
/// C: `systemProcessResetReason` und `systemJumpToBootloader`
/// (`src/platform/STM32/system_stm32g4xx.c:113-158`).
/// Wie bei T-300 für den STM32 ersetzt `cortex_m::asm::bootload` den
/// dortigen MSP- und Reset-Handler-Aufruf.
#[cfg(target_os = "none")]
pub fn check_bootloader_request() {
    if !take_bootloader_request(&HwMmio) {
        return;
    }
    map_system_memory(&HwMmio);
    // In C laeuft diese Pruefung vor `SystemInit`, also mit VTOR = 0. Der
    // Bootloader benutzt Interrupts; `cortex-m-rt` hat VTOR schon auf die
    // Firmware gesetzt, deren Vektoren er sonst treffen koennte.
    // SAFETY: Danach laeuft nur noch der Bootloader.
    unsafe { (*cortex_m::peripheral::SCB::PTR).vtor.write(0) };
    // SAFETY: `BOOTLOADER_VECTOR_TABLE` zeigt auf die ROM-Vektortabelle
    // des STM32G474; `bootload` liest daraus Stackzeiger und Reset-Vektor
    // und springt dorthin.
    unsafe { cortex_m::asm::bootload(BOOTLOADER_VECTOR_TABLE) }
}

/// Setzt den Prozessor zurück.
///
/// C: `systemReset` (`src/platform/STM32/system_stm32g4xx.c:78-83`):
/// `__disable_irq(); NVIC_SystemReset();`
#[cfg(target_os = "none")]
pub fn reset() -> ! {
    cortex_m::interrupt::disable();
    cortex_m::peripheral::SCB::sys_reset();
}

/// Setzt den Merker für den Bootloader-Sprung und setzt zurück.
///
/// C: `systemResetToBootloader` (`src/platform/STM32/system_stm32g4xx.c:87-99`):
/// schreibt `RESET_BOOTLOADER_REQUEST_ROM` nach
/// `PERSISTENT_OBJECT_RESET_REASON`, danach Interrupts deaktivieren
/// und zurücksetzen.
#[cfg(target_os = "none")]
pub fn reset_to_bootloader() -> ! {
    persistent::write(&HwMmio, Obj::ResetReason, RESET_BOOTLOADER_REQUEST_ROM);
    reset()
}
