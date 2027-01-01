// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/bus_i2c_stm32f4xx.c

//! I2C1 als [`DeviceBus`]: Pins, Interrupts und Zeitgrenzen um [`bf_hal_stm32::i2c`].

use core::cell::UnsafeCell;

use bf_hal_api::clock::Clock;
use bf_hal_api::device::{BusKind, DeviceBus};
use bf_hal_stm32::chip::CHIP;
use bf_hal_stm32::gpio::{Gpio, Mode};
use bf_hal_stm32::i2c::{
    enable_i2c1, timing, unstick, I2c, Job, Lines, Start, Timing, I2C1_BASE, TIMEOUT_US,
};
use bf_hal_stm32::mmio::HwMmio;
use bf_hal_stm32::time::Stm32Clock;
use cortex_m::peripheral::NVIC;
use stm32_metapac::Interrupt;

use crate::baro::BaroWiring;

/// C: `GPIO_AF_I2C1`
const AF_I2C1: u8 = 4;

struct Shared(UnsafeCell<I2c<HwMmio>>);

// SAFETY: Die Hauptschleife greift nur in `with_i2c` zu, also bei gesperrten I2C1-Interrupts; sonst benutzen nur
// diese beiden Interrupts den Wert. Beide haben Priorität 0 und unterbrechen sich nicht.
unsafe impl Sync for Shared {}

static I2C1: Shared = Shared(UnsafeCell::new(I2c::new(HwMmio, I2C1_BASE)));

/// Zugriff aus der Hauptschleife. Der Gyro-Interrupt läuft dabei weiter.
fn with_i2c<R>(f: impl FnOnce(&mut I2c<HwMmio>) -> R) -> R {
    NVIC::mask(Interrupt::I2C1_EV);
    NVIC::mask(Interrupt::I2C1_ER);
    cortex_m::asm::dsb();
    cortex_m::asm::isb();
    // SAFETY: siehe `Shared`; `f` ist kurz und ruft `with_i2c` nicht erneut auf.
    let result = f(unsafe { &mut *I2C1.0.get() });
    // SAFETY: Handler und Zustand sind fertig; vor `init` löst die Einheit keine Interrupts aus.
    unsafe {
        NVIC::unmask(Interrupt::I2C1_EV);
        NVIC::unmask(Interrupt::I2C1_ER);
    }
    result
}

/// Interrupt `I2C1_EV`
pub fn on_event_irq() {
    // SAFETY: siehe `Shared`
    unsafe { &mut *I2C1.0.get() }.on_event();
}

/// Interrupt `I2C1_ER`
pub fn on_error_irq() {
    // SAFETY: siehe `Shared`
    unsafe { &mut *I2C1.0.get() }.on_error();
}

struct PinLines<'a> {
    gpio: &'a Gpio,
    wiring: &'a BaroWiring,
}

impl Lines for PinLines<'_> {
    fn scl(&mut self, high: bool) {
        let _ = self.gpio.write(self.wiring.scl, high);
    }
    fn sda(&mut self, high: bool) {
        let _ = self.gpio.write(self.wiring.sda, high);
    }
    fn scl_is_high(&mut self) -> bool {
        self.gpio.read(self.wiring.scl) == Ok(true)
    }
    fn sda_is_high(&mut self) -> bool {
        self.gpio.read(self.wiring.sda) == Ok(true)
    }
    fn delay_us(&mut self, us: u32) {
        delay_us(us);
    }
}

fn delay_us(us: u32) {
    let start = Stm32Clock.micros();
    while Stm32Clock.micros().wrapping_sub(start) <= us {
        core::hint::spin_loop();
    }
}

/// Ein Baustein an I2C1.
pub struct I2cDevice<'a> {
    gpio: &'a Gpio,
    wiring: BaroWiring,
    timing: Timing,
    address: u8,
    started_us: u32,
    /// Zeitüberschreitungen und Busfehler
    pub errors: u32,
}

impl<'a> I2cDevice<'a> {
    /// C: `i2cInit`
    pub fn new(gpio: &'a Gpio, wiring: BaroWiring, sysclk_hz: u32) -> Self {
        let pclk1 = sysclk_hz / u32::from(CHIP.ppre1_div);
        let mut device = Self {
            gpio,
            wiring,
            timing: timing(pclk1, wiring.clock_khz),
            address: wiring.address,
            started_us: 0,
            errors: 0,
        };
        device.setup();
        device
    }

    fn setup(&mut self) {
        let pins = [self.wiring.scl, self.wiring.sda];
        for pin in pins {
            let _ = self.gpio.configure(pin, Mode::OpenDrain { high: true });
        }
        unstick(&mut PinLines {
            gpio: self.gpio,
            wiring: &self.wiring,
        });
        for pin in pins {
            let _ = self.gpio.configure(
                pin,
                Mode::AlternateOpenDrain {
                    af: AF_I2C1,
                    pull_up: self.wiring.pull_up,
                },
            );
        }
        with_i2c(|i2c| {
            enable_i2c1();
            i2c.init(self.timing);
        });
    }

    fn start(&mut self, reg: u8, job: Job) -> bool {
        if with_i2c(|i2c| i2c.needs_init()) {
            self.setup();
        }
        self.started_us = Stm32Clock.micros();
        loop {
            match with_i2c(|i2c| i2c.start(self.address, reg, job)) {
                Start::Started => return true,
                Start::Refused => return false,
                Start::StopPending if self.timed_out() => {
                    self.give_up();
                    return false;
                }
                Start::StopPending => {}
            }
        }
    }

    fn timed_out(&self) -> bool {
        Stm32Clock.micros().wrapping_sub(self.started_us) >= TIMEOUT_US
    }

    /// C-FIX(F-050): Danach richtet der nächste Auftrag den Bus neu ein.
    fn give_up(&mut self) {
        with_i2c(|i2c| i2c.abort());
        self.errors = self.errors.wrapping_add(1);
    }

    /// C: `i2cWait`
    fn wait(&mut self) -> bool {
        let mut error = false;
        while self.busy(&mut error) {
            core::hint::spin_loop();
        }
        !error
    }
}

impl DeviceBus for I2cDevice<'_> {
    fn kind(&self) -> BusKind {
        BusKind::I2c
    }
    fn address(&self) -> u8 {
        self.address
    }
    fn set_address(&mut self, address: u8) {
        self.address = address;
    }
    fn set_max_clock(&mut self, _hz: u32) {}
    fn release_cs(&mut self) {}

    fn raw_write_reg(&mut self, reg: u8, value: u8) -> bool {
        self.start(reg, Job::Write(value)) && self.wait()
    }

    fn raw_read_regs(&mut self, reg: u8, buf: &mut [u8]) -> bool {
        let Ok(len) = u8::try_from(buf.len()) else {
            return false;
        };
        self.start(reg, Job::Read(len)) && self.wait() && self.finish_read(buf)
    }

    fn raw_start_write(&mut self, reg: u8, value: u8) -> bool {
        self.start(reg, Job::Write(value))
    }

    fn raw_start_read(&mut self, reg: u8, len: u8) -> bool {
        self.start(reg, Job::Read(len))
    }

    fn busy(&mut self, error: &mut bool) -> bool {
        let (busy, failed) = with_i2c(|i2c| (i2c.busy(), i2c.error()));
        if busy && self.timed_out() {
            self.give_up();
            *error = true;
            return false;
        }
        if !busy {
            *error = failed;
        }
        busy
    }

    fn finish_read(&mut self, buf: &mut [u8]) -> bool {
        with_i2c(|i2c| i2c.take(buf))
    }

    fn delay_us(&mut self, us: u32) {
        delay_us(us);
    }

    fn now_ms(&mut self) -> u32 {
        Stm32Clock.millis()
    }
}
