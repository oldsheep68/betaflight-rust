// SPDX-License-Identifier: GPL-3.0-or-later
//! Diagnose des Starts am STM32G474: schreibt Marken und Registerwerte in den
//! Konfigurationsbereich (0x08004000, vorher sichern!) und springt dann in den
//! ROM-Bootloader. Auslesen mit `dfu_flash.py --read 0x08004000:0x200`.
//! Je Eintrag zwei Worte: Marke, Wert.
#![no_std]
#![no_main]

#[path = "../src/board.rs"]
mod board;

use bf_hal_api::clock::Clock;
use bf_hal_api::storage::Storage;
use bf_hal_g4::boot;
use bf_hal_g4::clock::{self, ClockSource};
use bf_hal_g4::flash::{ConfigFlash, HwFlashMemory};
use bf_hal_g4::gpio::Gpio;
use bf_hal_g4::mmio::{HwMmio, Mmio};
use bf_hal_g4::persistent;
use bf_hal_g4::regs::{
    CRS_CR, FLASH_ACR, FLASH_OPTR, RCC_CFGR, RCC_CR, RCC_CRRCR, RCC_CSR, RCC_PLLCFGR,
};
use bf_hal_g4::time::{init_time, on_systick, Stm32Clock};
use bf_hal_g4::usb;
use core::panic::PanicInfo;

use stm32_metapac as _;

use crate::board::{ALLOWED_PINS, HSE_MHZ, PRODUCT};

/// USB-Register: Zustand, Geräteadresse, D+-Pull-up.
const USB_ISTR: u32 = 0x4000_5C44;
const USB_DADDR: u32 = 0x4000_5C4C;
const USB_BCDR: u32 = 0x4000_5C58;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    boot::reset_to_bootloader()
}

#[cortex_m_rt::exception]
unsafe fn HardFault(_frame: &cortex_m_rt::ExceptionFrame) -> ! {
    boot::reset_to_bootloader()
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

struct Log {
    flash: ConfigFlash<HwMmio, Stm32Clock, HwFlashMemory>,
    offset: usize,
}

impl Log {
    fn put(&mut self, mark: u32, value: u32) {
        let _ = self.flash.write_word(self.offset, mark);
        let _ = self.flash.write_word(self.offset + 4, value);
        self.offset += 8;
    }

    fn reg(&mut self, mark: u32, addr: u32) {
        self.put(mark, HwMmio.read(addr));
    }
}

fn pause(ms: u32) {
    // Zykluszähler statt SysTick: läuft auch bei gesperrten Interrupts.
    for _ in 0..ms {
        let start = Stm32Clock.cycles();
        while Stm32Clock.cycles().wrapping_sub(start) < 1000 * Stm32Clock.cycles_per_us() {}
    }
}

#[cortex_m_rt::entry]
fn main() -> ! {
    let primask = u32::from(cortex_m::register::primask::read().is_active());
    let reset = HwMmio.read(RCC_CSR);
    persistent::init(&HwMmio);
    boot::check_bootloader_request();
    init_time(16_000_000);
    let mut log = Log {
        flash: ConfigFlash::new(HwMmio, Stm32Clock, HwFlashMemory),
        offset: 0,
    };
    let _ = log.flash.begin();
    log.put(0x01, primask);
    log.put(0x02, reset);
    log.reg(0x03, 0xE004_2000); // Chipkennung
    log.reg(0x04, FLASH_OPTR); // nur lesen
    log.put(0x05, HwMmio.read(0x1FFF_75E0) & 0xFFFF); // Flashgrösse in KiB

    let clocks = clock::init(&HwMmio, HSE_MHZ, 0);
    init_time(clocks.sysclk_hz);
    log.put(0x10, clocks.sysclk_hz);
    log.put(0x11, u32::from(clocks.source == ClockSource::Hse));
    log.put(0x12, u32::from(clocks.usb_ok));
    log.reg(0x13, RCC_CR);
    log.reg(0x14, RCC_CFGR);
    log.reg(0x15, RCC_PLLCFGR);
    log.reg(0x16, RCC_CRRCR);
    log.reg(0x17, FLASH_ACR);
    let before = Stm32Clock.millis();
    pause(100);
    log.put(0x18, Stm32Clock.millis().wrapping_sub(before));

    let gpio = Gpio::new(HwMmio, ALLOWED_PINS);
    let serial = usb::init(&gpio, clocks.usb_ok, PRODUCT);
    log.put(0x20, u32::from(serial.is_some()));
    pause(3000);
    log.reg(0x30, USB_ISTR);
    log.reg(0x31, USB_DADDR);
    log.reg(0x32, USB_BCDR);
    log.reg(0x33, CRS_CR);
    log.put(0xFF, Stm32Clock.millis());
    let _ = log.flash.finish();
    boot::reset_to_bootloader()
}
