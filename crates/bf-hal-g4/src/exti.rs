// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/exti.c
//! Externe Interrupts (EXTI) des STM32G474.
//!
//! Die benutzten Bits von `EXTICR`, `IMR`, `RTSR`, `FTSR` und `PR`
//! liegen an denselben Stellen wie beim STM32F4. Die Abläufe stehen
//! im STM32-Crate; nur die Registeranbindung ist hier.

use crate::gpio::{Pin, LAST_PORT};
use crate::mmio::Mmio;
use crate::regs::{
    EXTI_FTSR1, EXTI_IMR1, EXTI_PR1, EXTI_RTSR1, RCC_APB2ENR, RCC_APB2_SYSCFG, SYSCFG_EXTICR1,
};

pub use bf_hal_stm32::exti::{irq_for_line, Edge, Exti, ExtiIrq};

/// Registerzugriff auf die EXTI-/SYSCFG-Register des STM32G474.
///
/// C: `EXTI_TypeDef` (`IMR1`, `RTSR1`, `FTSR1`, `PR1`) und
/// `SYSCFG_TypeDef` (`EXTICR1..4`) in `stm32g474xx.h`.
pub struct G4Exti<M: Mmio>(pub M);

impl<M: Mmio> bf_hal_stm32::exti::ExtiRegs for G4Exti<M> {
    /// C: `SYSCFG_EXTICR1..4` lesen (`index` 0..3).
    fn read_exticr(&self, index: usize) -> u32 {
        if index >= 4 {
            return 0;
        }
        self.0.read(SYSCFG_EXTICR1 + 4 * index as u32)
    }

    /// C: `SYSCFG_EXTICR1..4` schreiben (`index` 0..3).
    fn write_exticr(&self, index: usize, v: u32) {
        if index < 4 {
            self.0.write(SYSCFG_EXTICR1 + 4 * index as u32, v);
        }
    }

    /// C: `EXTI_REG_IMR` lesen (hier `EXTI_IMR1`).
    fn read_imr(&self) -> u32 {
        self.0.read(EXTI_IMR1)
    }

    /// C: `EXTI_REG_IMR` schreiben.
    fn write_imr(&self, v: u32) {
        self.0.write(EXTI_IMR1, v);
    }

    /// C: `EXTI->RTSR` lesen (hier `EXTI_RTSR1`, steigende Flanke).
    fn read_rtsr(&self) -> u32 {
        self.0.read(EXTI_RTSR1)
    }

    /// C: `EXTI->RTSR` schreiben.
    fn write_rtsr(&self, v: u32) {
        self.0.write(EXTI_RTSR1, v);
    }

    /// C: `EXTI->FTSR` lesen (hier `EXTI_FTSR1`, fallende Flanke).
    fn read_ftsr(&self) -> u32 {
        self.0.read(EXTI_FTSR1)
    }

    /// C: `EXTI->FTSR` schreiben.
    fn write_ftsr(&self, v: u32) {
        self.0.write(EXTI_FTSR1, v);
    }

    /// C: `EXTI_REG_PR` lesen (hier `EXTI_PR1`).
    fn read_pr(&self) -> u32 {
        self.0.read(EXTI_PR1)
    }

    /// C: `EXTI_REG_PR_CLEAR` schreiben (eine 1 löscht das Bit).
    ///
    /// Direkt schreiben, nie lesen-ändern-schreiben, sonst gehen
    /// andere Merker verloren.
    fn write_pr(&self, v: u32) {
        self.0.write(EXTI_PR1, v);
    }
}

/// SYSCFG-Takt ein (Bit in `RCC_APB2ENR`).
///
/// C: `RCC_APB2PeriphClockCmd` für SYSCFG in `EXTIInit`
/// (`src/platform/STM32/exti.c`).
pub fn enable_syscfg(m: &impl Mmio) {
    m.modify(RCC_APB2ENR, 0, RCC_APB2_SYSCFG);
    // Zuruecklesen: Der Takt braucht zwei Zyklen, bevor SYSCFG annimmt.
    let _ = m.read(RCC_APB2ENR);
}

/// Konfiguriert eine EXTI-Leitung für `pin` und `edge`.
/// `false`: ungültiger Pin (Port über `LAST_PORT` oder Nummer über 15),
/// kein Registerzugriff.
///
/// C: `EXTIConfig` (`src/platform/STM32/exti.c`): prüft den Pin,
/// sperrt die Leitung, setzt Port und Flanke; die Freigabe ist
/// getrennt in `enable`. Der Pin wird vom Aufrufer mit
/// `Gpio::configure(pin, Mode::Input)` eingestellt.
pub fn configure<M: Mmio>(exti: &Exti<G4Exti<M>>, pin: Pin, edge: Edge) -> bool {
    if pin.port > LAST_PORT || pin.num > 15 {
        return false;
    }
    exti.configure_line(pin, edge);
    true
}
