// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/exti_at32.c
//! Externe Interrupts (EXINT) des AT32F435/F437.
//!
//! Die Register sind den STM32F4-Registern gleich: `EXTICR` ist
//! `SCFG_EXINTC1..4`, `IMR` ist `INTEN`, `RTSR`/`FTSR` sind
//! `POLCFG1`/`POLCFG2`, `PR` ist `INTSTS` (1 schreiben löscht).

use crate::gpio::{Pin, LAST_PORT};
use crate::mmio::Mmio;
use crate::regs::{
    CRM_APB2EN, CRM_APB2EN_SCFG, EXINT_INTEN, EXINT_INTSTS, EXINT_POLCFG1, EXINT_POLCFG2,
    SCFG_EXINTC1,
};

pub use bf_hal_stm32::exti::{irq_for_line, Edge, Exti, ExtiIrq};

/// Registerzugriff auf die EXINT-Register des AT32F435.
///
/// C: `EXTI_TypeDef` und `SCFG_TypeDef` in `at32f435_437.h`.
pub struct AtExint<M: Mmio>(pub M);

impl<M: Mmio> bf_hal_stm32::exti::ExtiRegs for AtExint<M> {
    /// C: `SCFG_EXINTC1..4` lesen (`index` 0..3).
    fn read_exticr(&self, index: usize) -> u32 {
        if index >= 4 {
            return 0;
        }
        self.0.read(SCFG_EXINTC1 + 4 * index as u32)
    }

    /// C: `SCFG_EXINTC1..4` schreiben (`index` 0..3).
    fn write_exticr(&self, index: usize, v: u32) {
        if index < 4 {
            self.0.write(SCFG_EXINTC1 + 4 * index as u32, v);
        }
    }

    /// C: `EXTI_REG_IMR` lesen (hier `INTEN`).
    fn read_imr(&self) -> u32 {
        self.0.read(EXINT_INTEN)
    }

    /// C: `EXTI_REG_IMR` schreiben.
    fn write_imr(&self, v: u32) {
        self.0.write(EXINT_INTEN, v);
    }

    /// C: `EXTI->RTSR` lesen (hier `POLCFG1`, steigende Flanke).
    fn read_rtsr(&self) -> u32 {
        self.0.read(EXINT_POLCFG1)
    }

    /// C: `EXTI->RTSR` schreiben.
    fn write_rtsr(&self, v: u32) {
        self.0.write(EXINT_POLCFG1, v);
    }

    /// C: `EXTI->FTSR` lesen (hier `POLCFG2`, fallende Flanke).
    fn read_ftsr(&self) -> u32 {
        self.0.read(EXINT_POLCFG2)
    }

    /// C: `EXTI->FTSR` schreiben.
    fn write_ftsr(&self, v: u32) {
        self.0.write(EXINT_POLCFG2, v);
    }

    /// C: `EXTI_REG_PR` lesen (hier `INTSTS`).
    fn read_pr(&self) -> u32 {
        self.0.read(EXINT_INTSTS)
    }

    /// C: `EXTI_REG_PR_CLEAR` schreiben (eine 1 löscht das Bit).
    ///
    /// Direkt schreiben, nie lesen-ändern-schreiben, sonst gehen
    /// andere Merker verloren.
    fn write_pr(&self, v: u32) {
        self.0.write(EXINT_INTSTS, v);
    }
}

/// SCFG-Takt ein (Bit in `CRM_APB2EN`).
///
/// C: `RCC_APB2PeriphClockCmd` für SCFG in `EXTIConfig`
/// (`src/platform/AT32/exti_at32.c`).
pub fn enable_scfg(m: &impl Mmio) {
    m.modify(CRM_APB2EN, 0, CRM_APB2EN_SCFG);
    // Zuruecklesen: Der Takt braucht zwei Zyklen, bevor SCFG annimmt.
    let _ = m.read(CRM_APB2EN);
}

/// Konfiguriert eine EXINT-Leitung für `pin` und `edge`.
/// `false`: ungültiger Pin (Port über `LAST_PORT` oder Nummer über 15),
/// kein Registerzugriff.
///
/// C: `EXTIConfig` (`src/platform/AT32/exti_at32.c:77-170`):
/// prüft den Pin, sperrt die Leitung, setzt Port und Flanke;
/// die Freigabe ist getrennt in `enable`.
pub fn configure<M: Mmio>(exti: &Exti<AtExint<M>>, pin: Pin, edge: Edge) -> bool {
    if pin.port > LAST_PORT || pin.num > 15 {
        return false;
    }
    exti.configure_line(pin, edge);
    true
}
