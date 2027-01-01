// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/init.c
//! Pilotfirmware für STM32F405 (JHEF405PRO).
#![no_std]
#![no_main]

mod board;

use bf_fw_stm32::run;
use core::panic::PanicInfo;

// Bindet die Interrupt-Vektortabelle des Chips ein.
use stm32_metapac as _;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    run::on_crash()
}

#[cortex_m_rt::exception]
unsafe fn HardFault(_frame: &cortex_m_rt::ExceptionFrame) -> ! {
    run::on_crash()
}

#[cortex_m_rt::exception]
unsafe fn DefaultHandler(_irqn: i16) {
    run::on_crash()
}

#[cortex_m_rt::exception]
fn SysTick() {
    bf_hal_stm32::time::on_systick()
}

use stm32_metapac::interrupt;

bf_fw_stm32::stm32f4_interrupts!(f405);

#[cortex_m_rt::entry]
fn main() -> ! {
    run::run(&board::BOARD)
}
