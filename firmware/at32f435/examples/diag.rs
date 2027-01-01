// SPDX-License-Identifier: GPL-3.0-or-later
//! Diagnose des Starts: schreibt Marken und Registerwerte in den
//! Konfigurationsbereich (0x08004000, vorher sichern!) und springt dann in den
//! ROM-Bootloader. Auslesen mit `dfu_flash.py --read 0x08004000:0x200`.
//! Je Eintrag zwei Worte: Marke, Wert. Der letzte Eintrag zeigt, wie weit
//! der Start kam.
#![no_std]
#![no_main]

#[path = "../src/board.rs"]
mod board;

use bf_hal_api::clock::Clock;
use bf_hal_api::storage::Storage;
use bf_hal_at32::boot;
use bf_hal_at32::clock::{self, ClockSource};
use bf_hal_at32::flash::{ConfigFlash, HwFlashMemory};
use bf_hal_at32::gpio::Gpio;
use bf_hal_at32::mmio::{HwMmio, Mmio};
use bf_hal_at32::persistent;
use bf_hal_at32::regs::{CRM_CFG, CRM_CTRL, CRM_CTRLSTS, CRM_MISC2, CRM_PLLCFG};
use bf_hal_at32::time::{init_time, on_systick, Stm32Clock};
use bf_hal_at32::usb;
use core::panic::PanicInfo;

use at32f4xx_pac as _;

use crate::board::{ALLOWED_PINS, PRODUCT};

const USB: u32 = 0x5000_0000;
const GINTSTS: u32 = USB + 0x14;
const GCCFG: u32 = USB + 0x38;
const GUID: u32 = USB + 0x3C;
const DCTL: u32 = USB + 0x804;
const DSTS: u32 = USB + 0x808;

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

use at32f4xx_pac::at32f435::interrupt;

#[interrupt]
fn OTGFS1() {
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
    let reset = HwMmio.read(CRM_CTRLSTS);
    persistent::init(&HwMmio);
    boot::check_bootloader_request();
    init_time(8_000_000);
    let mut log = Log {
        flash: ConfigFlash::new(HwMmio, Stm32Clock, HwFlashMemory),
        offset: 0,
    };
    let _ = log.flash.begin();
    log.put(0x01, primask);
    log.put(0x02, reset);
    log.reg(0x03, 0xE004_2000); // Chipkennung
    log.reg(0x04, 0x1FFF_C010); // EOPB0, nur lesen
    log.reg(0x05, 0x1FFF_F7E0); // Flashgrösse in KiB

    let clocks = clock::init(&HwMmio);
    init_time(clocks.sysclk_hz);
    log.put(0x10, clocks.sysclk_hz);
    log.put(0x11, u32::from(clocks.source == ClockSource::Hext));
    log.reg(0x12, CRM_CTRL);
    log.reg(0x13, CRM_CFG);
    log.reg(0x14, CRM_PLLCFG);
    log.reg(0x15, CRM_MISC2);
    let before = Stm32Clock.millis();
    pause(100);
    log.put(0x16, Stm32Clock.millis().wrapping_sub(before));

    let gpio = Gpio::new(HwMmio, ALLOWED_PINS);
    log.put(0x20, 0);
    let serial = usb::init(&gpio, clocks.sysclk_hz, PRODUCT);
    log.put(0x21, u32::from(serial.is_some()));
    for (step, vbus_ignored) in [(0x30, false), (0x40, true)] {
        if vbus_ignored {
            HwMmio.modify(GCCFG, 0, 1 << 21);
        }
        pause(3000);
        log.reg(step, GUID);
        log.reg(step + 1, GCCFG);
        log.reg(step + 2, DCTL);
        log.reg(step + 3, DSTS);
        log.reg(step + 4, GINTSTS);
        log.reg(step + 5, USB + 0x800); // DCFG, Bits 4-10 Adresse
    }
    log.put(0xFF, Stm32Clock.millis());
    let _ = log.flash.finish();
    boot::reset_to_bootloader()
}
