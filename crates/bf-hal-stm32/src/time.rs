// SPDX-License-Identifier: GPL-3.0-or-later
//! Zeitbasis: SysTick (1 kHz) und DWT-Zykluszaehler.
//!
//! C: `ref/betaflight/src/platform/common/stm32/system.c`
//! (`cycleCounterInit`, `SysTick_Handler`, `micros`, `microsISR`,
//! `millis`, `getCycleCounter`).

use core::sync::atomic::{AtomicU32, Ordering};

/// Zugriff auf SysTick und Interruptzustand; am PC durch ein Modell ersetzt.
pub trait TickRegs {
    /// C: `SysTick->VAL` (zaehlt abwaerts).
    fn val(&self) -> u32;
    /// C: `SysTick->CTRL & COUNTFLAG`; Lesen loescht das Bit.
    fn take_countflag(&self) -> bool;
    /// C: `(SCB->ICSR & VECTACTIVE) || __get_BASEPRI()`.
    fn in_interrupt(&self) -> bool;
    /// C: `ATOMIC_BLOCK(NVIC_PRIO_MAX)`.
    fn critical<T>(&self, f: impl FnOnce() -> T) -> T;
}

/// Zustand der Zeitbasis, C: `usTicks`, `sysTickUptime`, `sysTickValStamp`
/// und `sysTickPending` in `src/platform/common/stm32/system.c`.
pub struct TimeBase {
    us_ticks: AtomicU32,
    uptime: AtomicU32,
    val_stamp: AtomicU32,
    pending: AtomicU32,
}

impl TimeBase {
    pub const fn new() -> Self {
        Self {
            us_ticks: AtomicU32::new(1),
            uptime: AtomicU32::new(0),
            val_stamp: AtomicU32::new(0),
            pending: AtomicU32::new(0),
        }
    }

    pub fn set_us_ticks(&self, us_ticks: u32) {
        self.us_ticks.store(us_ticks, Ordering::Relaxed);
    }

    /// C: src/platform/common/stm32/system.c:112 (`SysTick_Handler`).
    /// Gesperrt, weil der USB-Interrupt Vorrang vor SysTick hat und
    /// dazwischen `micros` aufrufen kann.
    pub fn on_systick(&self, regs: &impl TickRegs) {
        regs.critical(|| {
            let uptime = self.uptime.load(Ordering::Relaxed);
            self.uptime.store(uptime.wrapping_add(1), Ordering::Relaxed);
            self.val_stamp.store(regs.val(), Ordering::Relaxed);
            self.pending.store(0, Ordering::Relaxed);
            let _ = regs.take_countflag();
        });
    }

    /// C: src/platform/common/stm32/system.c:128 (`microsISR`): SysTick kann
    /// ausstehen; ein Umlauf seit dem letzten Handler wird mitgezaehlt.
    fn micros_isr(&self, regs: &impl TickRegs) -> u32 {
        let (ms, val) = regs.critical(|| {
            let mut val = regs.val();
            if regs.take_countflag() {
                self.pending.store(1, Ordering::Relaxed);
                // Nochmals lesen, damit der Wert nach dem Umlauf gilt.
                val = regs.val();
            }
            let pending = self.pending.load(Ordering::Relaxed);
            (self.millis().wrapping_add(pending), val)
        });
        self.to_micros(ms, val)
    }

    /// C: src/platform/common/stm32/system.c:162 (`micros`), Umlauf nach
    /// rund 71 Minuten.
    pub fn micros(&self, regs: &impl TickRegs) -> u32 {
        if regs.in_interrupt() {
            return self.micros_isr(regs);
        }
        loop {
            let ms = self.millis();
            let val = regs.val();
            if ms == self.millis() && val <= self.val_stamp.load(Ordering::Relaxed) {
                return self.to_micros(ms, val);
            }
        }
    }

    fn to_micros(&self, ms: u32, val: u32) -> u32 {
        let us_ticks = self.us_ticks.load(Ordering::Relaxed);
        ms.wrapping_mul(1000)
            .wrapping_add((us_ticks * 1000).wrapping_sub(val) / us_ticks)
    }

    pub fn millis(&self) -> u32 {
        self.uptime.load(Ordering::Relaxed)
    }
}

impl Default for TimeBase {
    fn default() -> Self {
        Self::new()
    }
}

// Nur Cortex-M, kein STM32-Register: auch `bf-hal-at32` benutzt dieses Modul.
#[cfg(target_os = "none")]
mod hw {
    use super::{TickRegs, TimeBase};
    use bf_hal_api::clock::Clock;
    use core::sync::atomic::Ordering;
    use cortex_m::peripheral::scb::{SystemHandler, VectActive};
    use cortex_m::peripheral::syst::SystClkSource;
    use cortex_m::peripheral::{Peripherals, DWT, SCB, SYST};

    static TIME: TimeBase = TimeBase::new();

    struct Regs;

    impl TickRegs for Regs {
        fn val(&self) -> u32 {
            SYST::get_current()
        }

        fn take_countflag(&self) -> bool {
            // SAFETY: Lesen von `SYST_CSR` loescht nur COUNTFLAG.
            unsafe { (*SYST::PTR).csr.read() & (1 << 16) != 0 }
        }

        fn in_interrupt(&self) -> bool {
            SCB::vect_active() != VectActive::ThreadMode || cortex_m::register::basepri::read() != 0
        }

        fn critical<T>(&self, f: impl FnOnce() -> T) -> T {
            cortex_m::interrupt::free(|_| f())
        }
    }

    /// Startet SysTick mit 1 kHz und den Zykluszaehler.
    ///
    /// C: `cycleCounterInit` (src/platform/common/stm32/system.c:60) und
    /// `SysTick_Config` (src/platform/STM32/system_stm32f4xx.c:177), das
    /// SysTick die niedrigste Prioritaet gibt.
    pub fn init_time(sysclk_hz: u32) {
        TIME.set_us_ticks(sysclk_hz / 1_000_000);
        // SAFETY: einmalig beim Start, bevor SysTick laeuft.
        let mut p = unsafe { Peripherals::steal() };
        p.DCB.enable_trace();
        DWT::unlock();
        p.DWT.set_cycle_count(0);
        p.DWT.enable_cycle_counter();
        // SAFETY: SysTick ist noch aus, kein kritischer Abschnitt betroffen.
        unsafe { p.SCB.set_priority(SystemHandler::SysTick, 0xF0) };
        p.SYST.set_reload(sysclk_hz / 1000 - 1);
        p.SYST.clear_current();
        p.SYST.set_clock_source(SystClkSource::Core);
        p.SYST.enable_interrupt();
        p.SYST.enable_counter();
    }

    /// Ruft der Exception-Handler in `fw-f405` auf.
    pub fn on_systick() {
        TIME.on_systick(&Regs);
    }

    /// STM32-Zeitbasis mit SysTick und DWT.
    pub struct Stm32Clock;

    impl Clock for Stm32Clock {
        fn micros(&self) -> u32 {
            TIME.micros(&Regs)
        }

        fn millis(&self) -> u32 {
            TIME.millis()
        }

        fn cycles(&self) -> u32 {
            DWT::cycle_count()
        }

        fn cycles_per_us(&self) -> u32 {
            TIME.us_ticks.load(Ordering::Relaxed)
        }
    }
}

#[cfg(target_os = "none")]
pub use hw::{init_time, on_systick, Stm32Clock};
