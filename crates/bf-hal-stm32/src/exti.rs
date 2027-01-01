// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/exti.c
//! Externer Interrupt: Portzuordnung in `SYSCFG_EXTICR`, Flanken in
//! `EXTI_RTSR`/`EXTI_FTSR`, Freigabe in `EXTI_IMR`, Merker in `EXTI_PR`.
//!
//! Der Pin selbst wird vom Aufrufer mit `Gpio::configure(pin,
//! Mode::Input)` eingestellt; nach dem Reset ist kein Widerstand aktiv.
//! `configure` lässt die Leitung gesperrt, `enable`/`disable` schalten
//! sie danach.

use crate::chip::CHIP;
use crate::gpio::{pin_exists, Pin};

/// Registerzugriff auf die EXTI-/SYSCFG-Register der STM32F4.
///
/// C: `EXTI_TypeDef` (`IMR`, `RTSR`, `FTSR`, `PR`) und
/// `SYSCFG_TypeDef` (`EXTICR1..4`) in `stm32f4xx.h`; die
/// Makros `EXTI_REG_IMR`, `EXTI_REG_PR` und `EXTI_REG_PR_CLEAR`
/// in `src/platform/STM32/exti.c:121-140`.
pub trait ExtiRegs {
    /// C: `SYSCFG_EXTICR1..4` lesen (`index` 0..3).
    fn read_exticr(&self, index: usize) -> u32;
    /// C: `SYSCFG_EXTICR1..4` schreiben (`index` 0..3).
    fn write_exticr(&self, index: usize, v: u32);
    /// C: `EXTI_REG_IMR` lesen.
    fn read_imr(&self) -> u32;
    /// C: `EXTI_REG_IMR` schreiben.
    fn write_imr(&self, v: u32);
    /// C: `EXTI->RTSR` lesen.
    fn read_rtsr(&self) -> u32;
    /// C: `EXTI->RTSR` schreiben.
    fn write_rtsr(&self, v: u32);
    /// C: `EXTI->FTSR` lesen.
    fn read_ftsr(&self) -> u32;
    /// C: `EXTI->FTSR` schreiben.
    fn write_ftsr(&self, v: u32);
    /// C: `EXTI_REG_PR` lesen.
    fn read_pr(&self) -> u32;
    /// C: `EXTI_REG_PR_CLEAR` schreiben (eine 1 löscht das Bit).
    fn write_pr(&self, v: u32);
}

/// Flanke, auf die eine Leitung reagiert.
///
/// C: `triggerLookupTable` in `src/platform/STM32/exti.c:95-110`
/// (`EXTI_Trigger_Rising` / `EXTI_Trigger_Falling` /
/// `EXTI_Trigger_Rising_Falling`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Rising,
    Falling,
    Both,
}

/// Interrupt-Kanal einer Leitung (Gruppen wie `extiGroups`).
///
/// C: `extiGroupIRQn` in `src/platform/STM32/exti.c:74-92`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtiIrq {
    Exti0,
    Exti1,
    Exti2,
    Exti3,
    Exti4,
    Exti9_5,
    Exti15_10,
}

/// Interrupt-Kanal für eine Leitung 0..=15, sonst `None`.
///
/// C: `extiGroups` in `src/platform/STM32/exti.c:74-92`
/// (0..=4 eigene Kanäle, 5..=9 `EXTI9_5`, 10..=15 `EXTI15_10`).
pub fn irq_for_line(line: u8) -> Option<ExtiIrq> {
    match line {
        0 => Some(ExtiIrq::Exti0),
        1 => Some(ExtiIrq::Exti1),
        2 => Some(ExtiIrq::Exti2),
        3 => Some(ExtiIrq::Exti3),
        4 => Some(ExtiIrq::Exti4),
        5..=9 => Some(ExtiIrq::Exti9_5),
        10..=15 => Some(ExtiIrq::Exti15_10),
        _ => None,
    }
}

/// Externer Interrupt über das Register-Modell `R`.
///
/// C: `EXTIConfig`, `EXTIEnable`, `EXTIDisable` und `EXTI_IRQHandler`
/// in `src/platform/STM32/exti.c`.
pub struct Exti<R: ExtiRegs> {
    pub regs: R,
}

impl<R: ExtiRegs> Exti<R> {
    /// Konfiguriert Port und Flanke für `pin` und lässt die Leitung
    /// gesperrt. `false`: ungültiger Pin.
    ///
    /// C: `EXTIConfig` (`src/platform/STM32/exti.c:146-222`, STM32F4):
    /// zuerst `EXTIDisable`, dann `SYSCFG_EXTILineConfig` und die
    /// Flanke; die Freigabe (`EXTI_LineCmd = ENABLE`) ist hier
    /// getrennt in `enable`. Der Pin wird vom Aufrufer mit
    /// `Gpio::configure(pin, Mode::Input)` eingestellt.
    pub fn configure(&self, pin: Pin, edge: Edge) -> bool {
        if !pin_exists(CHIP, pin) {
            return false;
        }
        self.configure_line(pin, edge);
        true
    }

    /// Wie `configure`, ohne Prüfung gegen den Chip. `bf-hal-at32` hat mehr Ports und prüft selbst.
    /// Port und Nummer müssen unter 16 liegen.
    pub fn configure_line(&self, pin: Pin, edge: Edge) {
        let line = pin.num;
        // Erst sperren und Merker löschen (wie `EXTIDisable`).
        self.disable(line);
        // Port in 4 Bits von `EXTICR[line / 4]`, A = 0 ... F = 5.
        let index = (line / 4) as usize;
        let shift = u32::from(line % 4) * 4;
        let v = (self.regs.read_exticr(index) & !(0xF << shift)) | (u32::from(pin.port) << shift);
        self.regs.write_exticr(index, v);
        let bit = 1u32 << line;
        let rising = matches!(edge, Edge::Rising | Edge::Both);
        let falling = matches!(edge, Edge::Falling | Edge::Both);
        let rtsr = if rising {
            self.regs.read_rtsr() | bit
        } else {
            self.regs.read_rtsr() & !bit
        };
        self.regs.write_rtsr(rtsr);
        let ftsr = if falling {
            self.regs.read_ftsr() | bit
        } else {
            self.regs.read_ftsr() & !bit
        };
        self.regs.write_ftsr(ftsr);
    }

    /// Freigibt die Leitung `line` (über 15: nichts tun).
    ///
    /// C: `EXTIEnable` (`src/platform/STM32/exti.c:246-259`).
    pub fn enable(&self, line: u8) {
        if line > 15 {
            return;
        }
        self.regs.write_imr(self.regs.read_imr() | (1u32 << line));
    }

    /// Sperrt die Leitung `line` und löscht ihren Merker
    /// (über 15: nichts tun).
    ///
    /// C: `EXTIDisable` (`src/platform/STM32/exti.c:261-277`).
    pub fn disable(&self, line: u8) {
        if line > 15 {
            return;
        }
        self.regs.write_imr(self.regs.read_imr() & !(1u32 << line));
        // PR wird durch Schreiben einer 1 gelöscht: nur das eigene
        // Bit schreiben, kein Lesen-Ändern-Schreiben.
        self.regs.write_pr(1u32 << line);
    }

    /// Liest die anstehenden und freigegebenen Leitungen aus `mask`
    /// und quittiert genau diese.
    ///
    /// C: `EXTI_IRQHandler` (`src/platform/STM32/exti.c:279-289`):
    /// `EXTI_REG_IMR & EXTI_REG_PR & mask`, dann `EXTI_REG_PR_CLEAR`.
    pub fn take_pending(&self, mask: u32) -> u32 {
        let active = self.regs.read_imr() & self.regs.read_pr() & mask;
        self.regs.write_pr(active);
        active
    }
}

/// EXTI der STM32F4 über `stm32_metapac::EXTI` und `SYSCFG`.
///
/// C: `EXTI_TypeDef` und `SYSCFG_TypeDef` in `stm32f4xx.h`.
#[cfg(feature = "stm32f4")]
pub struct HwExti;

#[cfg(feature = "stm32f4")]
impl ExtiRegs for HwExti {
    fn read_exticr(&self, index: usize) -> u32 {
        if index >= 4 {
            return 0;
        }
        stm32_metapac::SYSCFG.exticr(index).read().0
    }

    fn write_exticr(&self, index: usize, v: u32) {
        if index < 4 {
            stm32_metapac::SYSCFG
                .exticr(index)
                .write_value(stm32_metapac::syscfg::regs::Exticr(v));
        }
    }

    fn read_imr(&self) -> u32 {
        stm32_metapac::EXTI.imr(0).read().0
    }

    fn write_imr(&self, v: u32) {
        stm32_metapac::EXTI
            .imr(0)
            .write_value(stm32_metapac::exti::regs::Lines(v));
    }

    fn read_rtsr(&self) -> u32 {
        stm32_metapac::EXTI.rtsr(0).read().0
    }

    fn write_rtsr(&self, v: u32) {
        stm32_metapac::EXTI
            .rtsr(0)
            .write_value(stm32_metapac::exti::regs::Lines(v));
    }

    fn read_ftsr(&self) -> u32 {
        stm32_metapac::EXTI.ftsr(0).read().0
    }

    fn write_ftsr(&self, v: u32) {
        stm32_metapac::EXTI
            .ftsr(0)
            .write_value(stm32_metapac::exti::regs::Lines(v));
    }

    fn read_pr(&self) -> u32 {
        stm32_metapac::EXTI.pr(0).read().0
    }

    fn write_pr(&self, v: u32) {
        stm32_metapac::EXTI
            .pr(0)
            .write_value(stm32_metapac::exti::regs::Lines(v));
    }
}

/// SYSCFG-Takt ein.
///
/// C: `RCC_APB2PeriphClockCmd(RCC_APB2Periph_SYSCFG, ENABLE)`
/// in `EXTIInit` (`src/platform/STM32/exti.c:131-140`).
#[cfg(feature = "stm32f4")]
pub fn enable_syscfg() {
    stm32_metapac::RCC
        .apb2enr()
        .modify(|r| r.set_syscfgen(true));
    // Zuruecklesen: Der Takt braucht zwei Zyklen, bevor SYSCFG annimmt.
    let _ = stm32_metapac::RCC.apb2enr().read();
}
