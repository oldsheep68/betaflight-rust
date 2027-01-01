// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/system_stm32f4xx.c

#[cfg(feature = "hw")]
use core::cell::UnsafeCell;
#[cfg(feature = "hw")]
use core::mem::MaybeUninit;

/// Kennung des Speicherbereichs fuer den Absturzzahler.
///
/// C: `src/platform/STM32/system_stm32f4xx.c` (`checkForBootLoaderRequest`).
pub const MAGIC: u32 = 0x4246_4352;

/// Gelöschter Zahler: Kennung vorhanden, Zähler 0.
///
/// C: `src/platform/STM32/system_stm32f4xx.c` (`checkForBootLoaderRequest`).
pub const CLEARED: [u32; 2] = [MAGIC, 0];

/// Speicherbereich des Absturzzahlers, uninitialisiert.
///
/// C: `src/platform/STM32/system_stm32f4xx.c` (`checkForBootLoaderRequest`).
#[cfg(feature = "hw")]
struct Cell(UnsafeCell<MaybeUninit<[u32; 2]>>);

// SAFETY: Zugriff nur beim Start und nach einem Absturz, nie gleichzeitig.
#[cfg(feature = "hw")]
unsafe impl Sync for Cell {}

#[cfg(feature = "hw")]
#[link_section = ".uninit.CRASH"]
static CRASH: Cell = Cell(UnsafeCell::new(MaybeUninit::uninit()));

/// Zähler aus dem Speicherpaar lesen. Ohne Kennung ist der Zähler 0.
///
/// C: `src/platform/STM32/system_stm32f4xx.c` (`checkForBootLoaderRequest`).
pub fn count(mem: [u32; 2]) -> u32 {
    if mem.first() == Some(&MAGIC) {
        mem.get(1).copied().unwrap_or(0)
    } else {
        0
    }
}

/// Nach einem Absturz den Zähler um 1 erhöhen (sättigend). Ohne
/// Kennung beginnt der Zähler bei 1.
///
/// C: `src/platform/STM32/system_stm32f4xx.c` (`checkForBootLoaderRequest`).
pub fn after_crash(mem: [u32; 2]) -> [u32; 2] {
    let next = if mem.first() == Some(&MAGIC) {
        mem.get(1).copied().unwrap_or(0).saturating_add(1)
    } else {
        1
    };
    [MAGIC, next]
}

/// Ob der Zähler den Bootloader-Schwellenwert erreicht hat.
///
/// C: `src/platform/STM32/system_stm32f4xx.c` (`checkForBootLoaderRequest`).
pub fn needs_bootloader(mem: [u32; 2]) -> bool {
    count(mem) >= 3
}

/// Speicherpaar aus dem uninitialisierten Bereich lesen.
///
/// C: `src/platform/STM32/system_stm32f4xx.c` (`checkForBootLoaderRequest`).
#[cfg(feature = "hw")]
pub fn load() -> [u32; 2] {
    // SAFETY: Zugriff nur beim Start und nach einem Absturz, nie gleichzeitig.
    unsafe { CRASH.0.get().cast::<[u32; 2]>().read_volatile() }
}

/// Speicherpaar in den uninitialisierten Bereich schreiben.
///
/// C: `src/platform/STM32/system_stm32f4xx.c` (`checkForBootLoaderRequest`).
#[cfg(feature = "hw")]
pub fn store(mem: [u32; 2]) {
    // SAFETY: Zugriff nur beim Start und nach einem Absturz, nie gleichzeitig.
    unsafe { CRASH.0.get().cast::<[u32; 2]>().write_volatile(mem) }
}
