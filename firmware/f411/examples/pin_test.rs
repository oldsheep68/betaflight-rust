// SPDX-License-Identifier: GPL-3.0-or-later
//! Verdrahtung am Messplatz prüfen: Jeder Pin gibt ein Rechteck mit eigener Frequenz aus. PA3 liest die Brücke zu PA2,
//! die LED (PC13) zeigt den Pegel von PA3. Über USB: `?` meldet die Brücke, `b` startet den ROM-Bootloader.
#![no_std]
#![no_main]

#[path = "../src/board.rs"]
mod board;

use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_stm32::boot;
use bf_hal_stm32::chip::{device_id, CHIP};
use bf_hal_stm32::clock;
use bf_hal_stm32::gpio::{Gpio, Mode, Pin};
use bf_hal_stm32::persistent;
use bf_hal_stm32::time::{init_time, Stm32Clock};
use bf_hal_stm32::usb;
use core::panic::PanicInfo;

use crate::board::{HSE_MHZ, LED};

const BRIDGE_HALF_US: u32 = 2000;
const BRIDGE_IN: Pin = Pin { port: 0, num: 3 };
/// Pin und halbe Periode in µs
const SIGNALS: [(Pin, u32); 5] = [
    (Pin { port: 0, num: 8 }, 500),
    (Pin { port: 0, num: 9 }, 250),
    (Pin { port: 0, num: 10 }, 125),
    (Pin { port: 1, num: 0 }, 1000),
    (Pin { port: 0, num: 2 }, BRIDGE_HALF_US),
];
static PINS: &[Pin] = &[
    SIGNALS[0].0,
    SIGNALS[1].0,
    SIGNALS[2].0,
    SIGNALS[3].0,
    SIGNALS[4].0,
    BRIDGE_IN,
    LED,
    Pin { port: 0, num: 11 },
    Pin { port: 0, num: 12 },
];

// Bindet die Interrupt-Vektortabelle des Chips ein.
use stm32_metapac as _;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    cortex_m::peripheral::SCB::sys_reset()
}

#[cortex_m_rt::exception]
fn SysTick() {
    bf_hal_stm32::time::on_systick();
}

use stm32_metapac::interrupt;

#[interrupt]
fn OTG_FS() {
    usb::on_irq();
}

#[cortex_m_rt::entry]
fn main() -> ! {
    persistent::init();
    boot::check_bootloader_request();
    if !CHIP.accepts(device_id()) {
        // Falscher Chip: nichts setzen, LED bleibt dunkel.
        loop {
            cortex_m::asm::wfi();
        }
    }
    let clocks = clock::init(HSE_MHZ, 0);
    init_time(clocks.sysclk_hz);
    let gpio = Gpio::new(PINS);
    for (pin, _) in SIGNALS {
        let _ = gpio.configure(pin, Mode::Output { high: false });
    }
    let _ = gpio.configure(LED, Mode::Output { high: true });
    let _ = gpio.configure(BRIDGE_IN, Mode::Input);
    let mut serial = usb::init(&gpio, clocks.sysclk_hz, "Betaflight Pintest");
    let (mut equal, mut different) = (0u32, 0u32);
    loop {
        let now = Stm32Clock.micros();
        for (pin, half_us) in SIGNALS {
            let _ = gpio.write(pin, now / half_us % 2 == 1);
        }
        cortex_m::asm::delay(100);
        let high = gpio.read(BRIDGE_IN) == Ok(true);
        if high == (now / BRIDGE_HALF_US % 2 == 1) {
            equal = equal.saturating_add(1);
        } else {
            different = different.saturating_add(1);
        }
        let _ = gpio.write(LED, high);
        let Some(serial) = serial.as_mut() else {
            continue;
        };
        match serial.read() {
            Some(b'?') => {
                let ok = equal > 1000 && different == 0;
                serial.write(if ok {
                    b"PA2-PA3: Bruecke\n"
                } else {
                    b"PA2-PA3: offen   \n"
                });
                (equal, different) = (0, 0);
            }
            Some(b'b') => boot::reset_to_bootloader(),
            _ => {}
        }
    }
}
