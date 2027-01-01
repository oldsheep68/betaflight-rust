// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/startup/at32f435_437_clock.c
//! Pilotfirmware für AT32F435 (JHEF435, T-678).
#![no_std]
#![no_main]

mod board;

use bf_hal_api::clock::Clock;
use bf_hal_at32::boot;
use bf_hal_at32::clock::{self, ClockSource};
use bf_hal_at32::gpio::{Gpio, Mode};
use bf_hal_at32::mmio::HwMmio;
use bf_hal_at32::persistent;
use bf_hal_at32::time::{init_time, on_systick, Stm32Clock};
use core::panic::PanicInfo;

use crate::board::{ALLOWED_PINS, LED};

// Bindet die Interrupt-Vektortabelle des Chips ein.
use at32f4xx_pac as _;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    cortex_m::peripheral::SCB::sys_reset()
}

#[cortex_m_rt::exception]
fn SysTick() {
    on_systick();
}

use at32f4xx_pac::at32f435::interrupt;

#[interrupt]
fn OTGFS1() {
    bf_hal_at32::usb::on_irq();
}

#[cortex_m_rt::entry]
fn main() -> ! {
    // Die Chipkennung wird noch nicht geprüft, weil ihr Wert im
    // Original nicht steht (Q-03).
    persistent::init(&HwMmio);
    // Der Bootloader-Wunsch muss vor dem Takt geprüft werden, wie in C.
    boot::check_bootloader_request();
    let clocks = clock::init(&HwMmio);
    init_time(clocks.sysclk_hz);
    let gpio = Gpio::new(HwMmio, ALLOWED_PINS);
    let _ = gpio.configure(LED, Mode::Output { high: false });
    loop {
        let on = match clocks.source {
            ClockSource::Hext => Stm32Clock.millis() % 1000 < 500,
            ClockSource::Hick => Stm32Clock.millis() % 200 < 100,
        };
        let _ = gpio.write(LED, !on); // leuchtet bei low
    }
}
