// SPDX-License-Identifier: GPL-3.0-or-later
//! Motorausgabe des BETAFPVG473 ohne Messgerät prüfen: Der Chip liest die Pegel seiner eigenen Motorpins mit.
//!
//! TIM3 löst mit 8 MHz zwei Kanäle von DMA2 aus, die die Eingangsregister der Ports B und C mitschreiben, während
//! `motor_hw` wie in der Firmware sendet. Auswertung: `hil/motor_loopback.py`.
//!
//! **Nur ohne Akku und ohne Motoren:** Je Messung gehen für 50 ms die Werte 48 bis 51 an Motor 1 bis 4, danach 0.
//!
//! Befehle über USB: `1`, `3`, `6` DShot150, 300, 600; `a`, `b`, `c` dasselbe mit Telemetrie; der erste Befehl legt das
//! Protokoll fest. `M` misst, `P` zeigt Portregister, `N` startet neu, `R` startet den Bootloader.
#![no_std]
#![no_main]

#[path = "../src/board.rs"]
#[allow(dead_code)]
mod board;

use core::panic::PanicInfo;
use core::sync::atomic::{AtomicU16, Ordering};

use bf_config::boards::betafpvg473::BETAFPVG473;
use bf_config::gen_pg::MotorConfig;
use bf_config::pg::Config;
use bf_fw_stm32::motor_hw;
use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_g4::gpio::{input_register, Gpio, Mode};
use bf_hal_g4::mmio::{HwMmio, Mmio};
use bf_hal_g4::time::{init_time, on_systick, Stm32Clock};
use bf_hal_g4::usb::{self, UsbSerial};
use bf_hal_g4::{boot, clock, persistent};
use stm32_metapac as _;
use stm32_metapac::interrupt;

use crate::board::{ALLOWED_PINS, HSE_MHZ, LED, PRODUCT};

/// Abtastwerte je Messung: 250 µs bei 8 MHz. Mit Telemetrie wertet die Ausgabe vor dem Senden rund 50 µs lang Antworten
/// aus, das längste Paket (DShot150) dauert 107 µs.
const SAMPLES: usize = 2000;
/// 168 MHz / 21 = 8 MHz
const DIVIDER: u32 = 21;
const MOTORS: usize = 8;

static PORT_B: [AtomicU16; SAMPLES] = [const { AtomicU16::new(0) }; SAMPLES];
static PORT_C: [AtomicU16; SAMPLES] = [const { AtomicU16::new(0) }; SAMPLES];

// Adressen: stm32g474xx.h
const RCC_AHB1ENR: u32 = 0x4002_1048;
const RCC_APB1ENR1: u32 = 0x4002_1058;
const TIM3: u32 = 0x4000_0400;
const DMA2: u32 = 0x4002_0400;
const DMAMUX_CH8: u32 = 0x4002_0820;
const IDR_B: u32 = input_register(1);
const IDR_C: u32 = input_register(2);

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    motor_hw::disable();
    boot::reset_to_bootloader()
}

#[cortex_m_rt::exception]
unsafe fn HardFault(_frame: &cortex_m_rt::ExceptionFrame) -> ! {
    motor_hw::disable();
    boot::reset_to_bootloader()
}

#[cortex_m_rt::exception]
fn SysTick() {
    on_systick();
}

#[interrupt]
fn USB_LP() {
    usb::on_irq();
}
#[interrupt]
fn DMA1_CHANNEL1() {
    motor_hw::on_dma(1);
}
#[interrupt]
fn DMA1_CHANNEL2() {
    motor_hw::on_dma(2);
}
#[interrupt]
fn DMA1_CHANNEL3() {
    motor_hw::on_dma(3);
}
#[interrupt]
fn DMA1_CHANNEL4() {
    motor_hw::on_dma(4);
}

/// Beide Kanäle laden und den Takt starten.
fn start_sampling() {
    let m = HwMmio;
    m.modify(RCC_AHB1ENR, 0, 1 << 1 | 1 << 2);
    m.modify(RCC_APB1ENR1, 0, 1 << 1);
    m.write(TIM3, 0);
    m.write(DMA2 + 4, 0xFF);
    let buffers = [(&PORT_B, IDR_B, 61), (&PORT_C, IDR_C, 62)];
    for (n, (buffer, idr, request)) in (0u32..).zip(buffers) {
        let ccr = DMA2 + 8 + 0x14 * n;
        m.write(ccr, 0);
        m.write(DMAMUX_CH8 + 4 * n, request);
        m.write(ccr + 4, SAMPLES as u32);
        m.write(ccr + 8, idr);
        m.write(ccr + 12, core::ptr::from_ref(buffer).addr() as u32);
        // MINC, beide Seiten 16 Bit, höchster Vorrang, EN
        m.write(ccr, 1 << 7 | 1 << 8 | 1 << 10 | 3 << 12 | 1);
    }
    m.write(TIM3 + 0x28, 0);
    m.write(TIM3 + 0x2C, DIVIDER - 1);
    m.write(TIM3 + 0x34, 1);
    m.write(TIM3 + 0x38, 1);
    m.write(TIM3 + 0x0C, 0);
    m.write(TIM3 + 0x14, 1);
    m.write(TIM3 + 0x0C, 1 << 9 | 1 << 10);
    m.write(TIM3, 1);
}

/// `true`, wenn beide Kanäle fertig sind, ohne Übertragungsfehler.
fn finished() -> bool {
    HwMmio.read(DMA2) & 0x22 == 0x22
}

fn send(serial: &mut UsbSerial, mut data: &[u8]) {
    let start = Stm32Clock.millis();
    while !data.is_empty() && Stm32Clock.millis().wrapping_sub(start) < 500 {
        let n = serial.write(data);
        data = data.get(n..).unwrap_or(&[]);
    }
}

fn number(serial: &mut UsbSerial, mut value: u32) {
    let mut text = [b' '; 11];
    for digit in text.iter_mut().rev() {
        *digit = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    send(serial, &text);
}

/// Sendet jede Millisekunde einen Takt, 300 davon mit 0, 50 mit Werten, zuletzt wieder mit 0. Der 40. Takt mit Werten
/// wird mitgelesen. Ergebnis: Dauer der Aufnahme in Zyklen, 0 bei einem Fehler.
fn measure() -> u32 {
    let mut cycles = 0;
    let mut next = Stm32Clock.micros();
    for tick in 0..400u32 {
        while (Stm32Clock.micros().wrapping_sub(next) as i32) < 0 {}
        next = next.wrapping_add(1000);
        let mut values = [0.0; MOTORS];
        if (300..350).contains(&tick) {
            for (value, number) in values.iter_mut().zip([48.0, 49.0, 50.0, 51.0]) {
                *value = number;
            }
        }
        if tick == 340 {
            let start = Stm32Clock.cycles();
            start_sampling();
            let wait = Stm32Clock.micros();
            // Die Auswertung braucht drei Bitdauern Ruhe davor, 20 µs bei DShot150.
            while Stm32Clock.micros().wrapping_sub(wait) < 24 {}
            motor_hw::write(&values);
            while !finished() && Stm32Clock.micros().wrapping_sub(wait) < 900 {}
            if finished() {
                cycles = Stm32Clock.cycles().wrapping_sub(start);
            }
            HwMmio.write(TIM3, 0);
        } else {
            motor_hw::write(&values);
        }
    }
    cycles
}

#[cortex_m_rt::entry]
fn main() -> ! {
    persistent::init(&HwMmio);
    boot::check_bootloader_request();
    let clocks = clock::init(&HwMmio, HSE_MHZ, 0);
    init_time(clocks.sysclk_hz);
    let gpio = Gpio::new(HwMmio, ALLOWED_PINS);
    let _ = gpio.configure(LED, Mode::Output { high: false });
    let mut serial = usb::init(&gpio, clocks.usb_ok, PRODUCT);
    let mut ready = false;
    let mut next = Stm32Clock.micros();
    loop {
        // Dauernd Stopp senden wie die Firmware
        if ready && Stm32Clock.micros().wrapping_sub(next) as i32 >= 0 {
            next = Stm32Clock.micros().wrapping_add(1000);
            motor_hw::write(&[0.0; MOTORS]);
        }
        let Some(serial) = serial.as_mut() else {
            continue;
        };
        let Some(command) = serial.read() else {
            continue;
        };
        let (protocol, telemetry) = match command {
            b'1' => (5, 0),
            b'3' => (6, 0),
            b'6' => (7, 0),
            b'a' => (5, 1),
            b'b' => (6, 1),
            b'c' => (7, 1),
            b'M' => {
                let cycles = if ready { measure() } else { 0 };
                send(serial, b"W");
                number(serial, cycles);
                send(serial, b" ");
                for (b, c) in PORT_B.iter().zip(&PORT_C) {
                    let (b, c) = (b.load(Ordering::Relaxed), c.load(Ordering::Relaxed));
                    let bits = b & 3 | (b >> 6 & 1) << 2 | (c >> 13 & 1) << 3;
                    let digit = b"0123456789abcdef".get(usize::from(bits));
                    send(serial, &[digit.copied().unwrap_or(b'?')]);
                }
                send(serial, b"\r\n");
                next = Stm32Clock.micros();
                continue;
            }
            b'N' => boot::reset(),
            b'R' => boot::reset_to_bootloader(),
            _ => continue,
        };
        if !ready {
            let mut cfg = Config::with_board(&BETAFPVG473);
            let m = cfg.get_mut::<MotorConfig>();
            m.dev_motorProtocol = protocol;
            m.dev_useDshotTelemetry = telemetry;
            ready = motor_hw::init(&cfg, clocks.sysclk_hz, 4, motor_hw::busy(None, 0), 250);
            next = Stm32Clock.micros();
        }
        send(serial, if ready { b"OK\r\n" } else { b"NEIN\r\n" });
    }
}
