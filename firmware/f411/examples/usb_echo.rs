// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/serial_usb_vcp.c
//! USB-Echo (T-420): jedes empfangene Byte wird unveraendert zurueck
//! geschickt. Start und Blink wie `main.rs`; die Hardware-Ausfuehrung
//! (T-455) ist hier nicht Teil.
#![no_std]
#![no_main]

#[path = "../src/board.rs"]
mod board;

use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_stm32::boot;
use bf_hal_stm32::chip::{device_id, CHIP};
use bf_hal_stm32::clock::{self, ClockSource};
use bf_hal_stm32::gpio::{Gpio, Mode};
use bf_hal_stm32::persistent;
use bf_hal_stm32::time::{init_time, Stm32Clock};
use bf_hal_stm32::usb;
use core::panic::PanicInfo;

use crate::board::{ALLOWED_PINS, HSE_MHZ, LED};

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
    let gpio = Gpio::new(ALLOWED_PINS);
    let _ = gpio.configure(LED, Mode::Output { high: false });
    let mut serial = usb::init(&gpio, clocks.sysclk_hz, "Betaflight (BLACKPILLF411)");
    loop {
        let on = match clocks.source {
            ClockSource::Hse => Stm32Clock.millis() % 1000 < 500,
            ClockSource::Hsi => Stm32Clock.millis() % 200 < 100,
        };
        let _ = gpio.write(LED, on);
        let Some(serial) = serial.as_mut() else {
            continue;
        };
        // Hoechstens 64 Bytes sammeln, dann alles zurueckschicken.
        // `write_all` wird bewusst nicht benutzt: es verwirft den Rest
        // nach 50 ms. Bei Verbindungabbruch wird der Rest verworfen.
        let mut buf = [0u8; 64];
        let mut count = 0;
        // Erst Platz pruefen, dann lesen: Ein gelesenes Byte ist sonst verloren.
        while count < buf.len() {
            let Some(byte) = serial.read() else {
                break;
            };
            buf[count] = byte;
            count += 1;
        }
        let mut sent = 0;
        while sent < count {
            if !serial.is_connected() {
                break;
            }
            // 0 heisst Puffer voll: weiter versuchen, der Interrupt leert ihn.
            sent += serial.write(&buf[sent..count]);
        }
    }
}
