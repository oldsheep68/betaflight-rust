// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/serial_usb_vcp.c
//! USB-Echo (T-694): jedes empfangene Byte wird unveraendert zurueck
//! geschickt. Ein einzelnes `R` mit Ruhe davor und danach setzt in
//! den ROM-Bootloader zurueck.
//! Start und Blinken wie `main.rs`.
#![no_std]
#![no_main]

#[path = "../src/board.rs"]
mod board;

use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_g4::boot;
use bf_hal_g4::clock::{self, ClockSource};
use bf_hal_g4::gpio::{Gpio, Mode};
use bf_hal_g4::mmio::HwMmio;
use bf_hal_g4::persistent;
use bf_hal_g4::time::{init_time, on_systick, Stm32Clock};
use bf_hal_g4::usb;
use core::panic::PanicInfo;

use crate::board::{ALLOWED_PINS, HSE_MHZ, LED, PRODUCT};

// Bindet die Interrupt-Vektortabelle des Chips ein.
use stm32_metapac as _;

/// Ruhe vor und nach einem einzelnen `R`, damit es als Befehl gilt.
const QUIET_BEFORE_MS: u32 = 100;
const QUIET_AFTER_MS: u32 = 50;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    cortex_m::peripheral::SCB::sys_reset()
}

#[cortex_m_rt::exception]
fn SysTick() {
    on_systick();
}

use stm32_metapac::interrupt;

#[interrupt]
fn USB_LP() {
    usb::on_irq();
}

/// Taktquelle, die zum Board passt: BETAFPVG473 rechnet mit HSI,
/// BETAFPVG473_V3 mit Quarz.
#[cfg(not(feature = "v3"))]
const EXPECTED_SOURCE: ClockSource = ClockSource::Hsi;
#[cfg(feature = "v3")]
const EXPECTED_SOURCE: ClockSource = ClockSource::Hse;

#[cortex_m_rt::entry]
fn main() -> ! {
    // Die Chipkennung wird noch nicht geprüft, weil ihr Wert im
    // Original nicht steht (Q-04).
    persistent::init(&HwMmio);
    // Der Bootloader-Wunsch muss vor dem Takt geprüft werden, wie in C.
    boot::check_bootloader_request();
    let clocks = clock::init(&HwMmio, HSE_MHZ, 0);
    init_time(clocks.sysclk_hz);
    let gpio = Gpio::new(HwMmio, ALLOWED_PINS);
    let _ = gpio.configure(LED, Mode::Output { high: false });
    let mut serial = usb::init(&gpio, clocks.usb_ok, PRODUCT);
    let mut last_rx = Stm32Clock.millis();
    loop {
        // 500/500 ms nur bei 168 MHz und passender Taktquelle, sonst
        // 100/100 ms (zum Beispiel nach dem HSI-Fallback auf 16 MHz).
        let on = if clocks.sysclk_hz == 168_000_000 && clocks.source == EXPECTED_SOURCE {
            Stm32Clock.millis() % 1000 < 500
        } else {
            Stm32Clock.millis() % 200 < 100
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
        // Ein einzelnes `R` mit Ruhe davor und danach setzt in den
        // ROM-Bootloader zurueck; in laufenden Daten ist es ein normales Byte.
        if count > 0 {
            let now = Stm32Clock.millis();
            let quiet = now.wrapping_sub(last_rx) >= QUIET_BEFORE_MS;
            if quiet && count == 1 && buf[0] == b'R' {
                let mut next = None;
                while next.is_none() && Stm32Clock.millis().wrapping_sub(now) < QUIET_AFTER_MS {
                    next = serial.read();
                }
                match next {
                    None => boot::reset_to_bootloader(),
                    Some(byte) => {
                        buf[1] = byte;
                        count = 2;
                    }
                }
            }
            last_rx = Stm32Clock.millis();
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
