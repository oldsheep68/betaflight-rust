// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/system_at32f43x.c
//! Sprung in den ROM-Bootloader und Reset.
//!
//! Die Merker liegen in den persistenten Objekten; die Hardware-Funktionen
//! sind nur für den Chip übersetzt (`target_os = "none"`).

use crate::mmio::Mmio;
use crate::persistent::{self, Obj};

#[cfg(target_os = "none")]
use crate::mmio::HwMmio;

/// Wert von `RESET_BOOTLOADER_REQUEST_ROM`.
///
/// C: `#define RESET_BOOTLOADER_REQUEST_ROM 1` in `src/main/drivers/persistent.h:50`.
const RESET_BOOTLOADER_REQUEST_ROM: u32 = 1;

/// Wert von `RESET_NONE`.
///
/// C: `#define RESET_NONE 0` in `src/main/drivers/persistent.h:49`.
const RESET_NONE: u32 = 0;

/// Adresse der Vektortabelle des ROM-Bootloaders.
///
/// C: Vorgabe für T-300/T-660, wie `SYSTEM_MEMORY` (0x1FFF0000) beim STM32.
#[cfg(target_os = "none")]
const BOOTLOADER_VECTOR_TABLE: *const u32 = 0x1FFF_0000 as *const u32;

/// Nimmt eine Bootloader-Anfrage entgegen.
///
/// C: `checkForBootLoaderRequest` (`src/platform/AT32/system_at32f43x.c:125-139`):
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

/// Springt in den ROM-Bootloader, wenn ein Sprung verlangt wurde.
///
/// C: `checkForBootLoaderRequest` (`src/platform/AT32/system_at32f43x.c:125-139`).
/// Wie bei T-300 für den STM32 ersetzt `cortex_m::asm::bootload` den
/// dortigen MSP- und Reset-Handler-Aufruf; vorher wird `VTOR` auf 0
/// gestellt, weil der Bootloader Interrupts benutzt.
#[cfg(target_os = "none")]
pub fn check_bootloader_request() {
    if !take_bootloader_request(&HwMmio) {
        return;
    }
    // Vorgabe T-660: VTOR auf 0 vor dem Sprung. In C laeuft die Pruefung in
    // `systemInit` (`system_at32f43x.c:169`, Aufruf aus `main.c:79`); die
    // CMSIS-`SystemInit` hat VTOR dort schon auf FLASH_BASE gestellt
    // (`startup/system_at32f435_437.c:103`, VECT_TAB_OFFSET = 0), nicht auf 0.
    // `cortex-m-rt` hat VTOR ebenfalls auf die Firmware gesetzt.
    // SAFETY: Danach laeuft nur noch der Bootloader.
    unsafe { (*cortex_m::peripheral::SCB::PTR).vtor.write(0) };
    // SAFETY: `BOOTLOADER_VECTOR_TABLE` zeigt auf die ROM-Vektortabelle
    // des AT32F435; `bootload` liest daraus Stackzeiger und Reset-Vektor
    // und springt dorthin.
    unsafe { cortex_m::asm::bootload(BOOTLOADER_VECTOR_TABLE) }
}

/// Setzt den Prozessor zurück.
///
/// C: `systemReset` (`src/platform/AT32/system_at32f43x.c:98-102`):
/// `__disable_irq(); NVIC_SystemReset();`
#[cfg(target_os = "none")]
pub fn reset() -> ! {
    cortex_m::interrupt::disable();
    cortex_m::peripheral::SCB::sys_reset();
}

/// Setzt den Merker für den Bootloader-Sprung und setzt zurück.
///
/// C: `systemResetToBootloader` (`src/platform/AT32/system_at32f43x.c:104-116`):
/// schreibt `RESET_BOOTLOADER_REQUEST_ROM` nach
/// `PERSISTENT_OBJECT_RESET_REASON`, danach Interrupts deaktivieren
/// und zurücksetzen.
#[cfg(target_os = "none")]
pub fn reset_to_bootloader() -> ! {
    persistent::write(&HwMmio, Obj::ResetReason, RESET_BOOTLOADER_REQUEST_ROM);
    reset()
}
