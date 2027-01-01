// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/init.c
//! Firmware für STM32G473/G474 (BETAFPVG473 und BETAFPVG473_V3).
#![no_std]
#![no_main]

mod board;
mod board_def;

use bf_fw_stm32::run;
use core::panic::PanicInfo;

// Bindet die Interrupt-Vektortabelle des Chips ein.
use stm32_metapac as _;
use stm32_metapac::interrupt;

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
    bf_hal_g4::time::on_systick()
}

bf_fw_stm32::stm32g4_interrupts!();

#[cortex_m_rt::entry]
fn main() -> ! {
    run::run(&board_def::BOARD)
}
