// SPDX-License-Identifier: GPL-3.0-or-later
//! Bootloader-Sprung und Reset.
//!
//! C: `ref/betaflight/src/platform/STM32/system_stm32f4xx.c:35-77`,
//! `ref/betaflight/src/main/drivers/persistent.h` (Reset-Werte).

use crate::persistent::{self, Obj};
use cortex_m::interrupt;
use cortex_m::peripheral::SCB;

/// Wert von `RESET_BOOTLOADER_REQUEST_ROM`.
///
/// C: `#define RESET_BOOTLOADER_REQUEST_ROM 1` in
/// `ref/betaflight/src/main/drivers/persistent.h:36-42`.
const RESET_BOOTLOADER_REQUEST_ROM: u32 = 1;

/// Wert von `RESET_NONE`.
///
/// C: `#define RESET_NONE 0` in `ref/betaflight/src/main/drivers/persistent.h:36-42`.
const RESET_NONE: u32 = 0;

/// Adresse der Vektortabelle des ROM-Bootloaders.
///
/// C: `SYSTEM_MEMORY` mit `ORIGIN = 0x1FFF0000` im Linkerskript
/// `ref/betaflight/src/platform/STM32/link/stm32_flash_f405.ld:12-42`.
const BOOTLOADER_VECTOR_TABLE: *const u32 = 0x1FFF_0000 as *const u32;

/// Prüft, ob ein Bootloader-Sprung angefordert wurde.
///
/// C: `checkForBootLoaderRequest` (`ref/betaflight/src/platform/STM32/system_stm32f4xx.c:63-77`):
/// liest `PERSISTENT_OBJECT_RESET_REASON`; bei
/// `RESET_BOOTLOADER_REQUEST_ROM` wird der Merker auf `RESET_NONE`
/// gesetzt und in den ROM-Bootloader gesprungen. Die Vorgabe für
/// T-300 ersetzt den dortigen MSP- und Reset-Handler-Aufruf durch
/// `cortex_m::asm::bootload`, das Stackzeiger und Reset-Vektor aus
/// der ROM-Vektortabelle liest.
pub fn check_bootloader_request() {
    if persistent::read(Obj::ResetReason) != RESET_BOOTLOADER_REQUEST_ROM {
        return;
    }
    persistent::write(Obj::ResetReason, RESET_NONE);
    // In C laeuft diese Pruefung vor `SystemInit`, also mit VTOR = 0. Der
    // Bootloader benutzt Interrupts; `cortex-m-rt` hat VTOR schon auf die
    // Firmware gesetzt, deren Vektoren er sonst treffen koennte.
    // SAFETY: Danach laeuft nur noch der Bootloader.
    unsafe { (*SCB::PTR).vtor.write(0) };
    // SAFETY: `BOOTLOADER_VECTOR_TABLE` zeigt auf die ROM-Vektortabelle
    // des STM32F405 (`SYSTEM_MEMORY`, 0x1FFF0000); `bootload` liest
    // daraus Stackzeiger und Reset-Vektor und springt dorthin.
    unsafe { cortex_m::asm::bootload(BOOTLOADER_VECTOR_TABLE) }
}

/// Setzt den Prozessor zurück.
///
/// C: `systemReset` (`ref/betaflight/src/platform/STM32/system_stm32f4xx.c`):
/// `__disable_irq(); NVIC_SystemReset();`
pub fn reset() -> ! {
    interrupt::disable();
    SCB::sys_reset();
}

/// Setzt den Merker für den Bootloader-Sprung und setzt zurück.
///
/// C: `systemResetToBootloader` (`ref/betaflight/src/platform/STM32/system_stm32f4xx.c`):
/// schreibt `RESET_BOOTLOADER_REQUEST_ROM` nach
/// `PERSISTENT_OBJECT_RESET_REASON`, danach Interrupts deaktivieren
/// und zurücksetzen.
pub fn reset_to_bootloader() -> ! {
    persistent::write(Obj::ResetReason, RESET_BOOTLOADER_REQUEST_ROM);
    reset()
}
