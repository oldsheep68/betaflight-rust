// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/io_stm32.c
//! GPIO nur nach Whitelist für STM32G474.
//!
//! Die Whitelist wird vom Aufrufer gesetzt. Die SWD-Pins `PA13`/`PA14`
//! bleiben auch dann gesperrt, wenn sie in der Liste stehen.
//! Motorausgänge werden nicht angefasst und bleiben, wie sie nach dem
//! Reset sind.

use crate::mmio::Mmio;
use crate::regs::RCC_AHB2ENR;

pub use bf_hal_stm32::gpio::{Error, Mode, Pin, Pull, SerialPad, USB_PINS};

/// Letzter vorhandener Port: Port G.
///
/// C: die Porttabelle für STM32G4 in `src/platform/STM32/io_stm32.c:69-76`
/// nennt nur Ports A..F, weil das Ziel Port G nicht freigibt. Der Chip hat ihn.
pub const LAST_PORT: u8 = 6;

const GPIO_BASE: u32 = 0x4800_0000;
const PORT_STRIDE: u32 = 0x400;
const MODER_OFFSET: u32 = 0x00;
const OTYPER_OFFSET: u32 = 0x04;
const OSPEEDR_OFFSET: u32 = 0x08;
const PUPDR_OFFSET: u32 = 0x0C;
const IDR_OFFSET: u32 = 0x10;
const BSRR_OFFSET: u32 = 0x18;
const AFRL_OFFSET: u32 = 0x20;
const AFRH_OFFSET: u32 = 0x24;

/// Adresse des Eingangsregisters eines Ports (0 = A), für DMA, das Pegel mitliest.
pub const fn input_register(port: u8) -> u32 {
    GPIO_BASE + port as u32 * PORT_STRIDE + IDR_OFFSET
}

pub struct Gpio<M: Mmio> {
    m: M,
    allowed: &'static [Pin],
}

impl<M: Mmio> Gpio<M> {
    /// Erstellt eine Instanz mit dem Registerzugriff `m` und der Whitelist `allowed`.
    ///
    /// C: keine Entsprechung; die Whitelist ist die Vorgabe von T-320 (REQ-SAFE-001).
    pub const fn new(m: M, allowed: &'static [Pin]) -> Self {
        Self { m, allowed }
    }

    /// Prüft Pin und Whitelist, ohne Register zu lesen oder zu schreiben.
    ///
    /// C: die Porttabelle in `src/platform/STM32/io_stm32.c:69-76`;
    /// die Whitelist ist die Vorgabe von T-320.
    pub fn check(&self, pin: Pin) -> Result<(), Error> {
        if pin.port > LAST_PORT || pin.num > 15 {
            return Err(Error::Invalid);
        }
        // SWD-Pins PA13/PA14 nie zulassen, auch bei Eintrag in der Liste.
        if pin.port == 0 && (pin.num == 13 || pin.num == 14) {
            return Err(Error::NotAllowed);
        }
        if self.allowed.contains(&pin) {
            Ok(())
        } else {
            Err(Error::NotAllowed)
        }
    }

    /// Konfiguriert einen erlaubten Pin in der für das Gerät nötigen Reihenfolge.
    ///
    /// C: `IOConfigGPIOAF` für STM32G4 in `src/platform/STM32/io_stm32.c:251-270`.
    pub fn configure(&self, pin: Pin, mode: Mode) -> Result<(), Error> {
        self.check(pin)?;
        if let Mode::Alternate { af } | Mode::AlternateOpenDrain { af, .. } = mode {
            if af > 15 {
                return Err(Error::Invalid);
            }
        }

        self.m.modify(RCC_AHB2ENR, 0, 1_u32 << u32::from(pin.port));
        let shift = u32::from(pin.num);
        let pair_shift = shift * 2;
        let pair_mask = 0x3_u32 << pair_shift;

        let (open_drain, pull_up) = match mode {
            Mode::OpenDrain { .. } => (1, 0),
            Mode::AlternateOpenDrain { pull_up, .. } => (1, u32::from(pull_up)),
            _ => (0, 0),
        };

        match mode {
            Mode::Input | Mode::Analog => {
                let analog = if mode == Mode::Analog { pair_mask } else { 0 };
                self.m
                    .modify(register(pin.port, PUPDR_OFFSET), pair_mask, 0);
                self.m
                    .modify(register(pin.port, MODER_OFFSET), pair_mask, analog);
            }
            Mode::Output { high } | Mode::OpenDrain { high } => {
                // Pegel zuerst, dann Modus: so entsteht kein Störimpuls.
                // Nach dem Reset stehen die Pins auf Analog (MODER 3);
                // darum werden die alten Bits immer gelöscht.
                let level_bit = if high { pin.num } else { pin.num + 16 };
                self.m.write(
                    register(pin.port, BSRR_OFFSET),
                    1_u32 << u32::from(level_bit),
                );
                self.m.modify(
                    register(pin.port, OTYPER_OFFSET),
                    1_u32 << shift,
                    open_drain << shift,
                );
                self.m
                    .modify(register(pin.port, OSPEEDR_OFFSET), pair_mask, 0);
                self.m.modify(
                    register(pin.port, PUPDR_OFFSET),
                    pair_mask,
                    pull_up << pair_shift,
                );
                self.m
                    .modify(register(pin.port, MODER_OFFSET), pair_mask, 1 << pair_shift);
            }
            Mode::Alternate { af } | Mode::AlternateOpenDrain { af, .. } => {
                self.m.modify(
                    register(pin.port, OTYPER_OFFSET),
                    1_u32 << shift,
                    open_drain << shift,
                );
                self.m.modify(
                    register(pin.port, OSPEEDR_OFFSET),
                    pair_mask,
                    3 << pair_shift,
                );
                self.m.modify(
                    register(pin.port, PUPDR_OFFSET),
                    pair_mask,
                    pull_up << pair_shift,
                );
                let mux_shift = u32::from(pin.num % 8) * 4;
                let mux_offset = if pin.num < 8 {
                    AFRL_OFFSET
                } else {
                    AFRH_OFFSET
                };
                self.m.modify(
                    register(pin.port, mux_offset),
                    0xF_u32 << mux_shift,
                    u32::from(af) << mux_shift,
                );
                self.m
                    .modify(register(pin.port, MODER_OFFSET), pair_mask, 2 << pair_shift);
            }
        }
        Ok(())
    }

    /// Pin einer seriellen Schnittstelle, langsame Flanken; wie `Gpio::configure_serial` des F4.
    ///
    /// C: `IOCFG_AF_PP_UP` und die Eindraht-Einstellungen in `serialUART`
    /// (`src/platform/common/stm32/serial_uart_hw.c`)
    pub fn configure_serial(&self, pin: Pin, af: u8, pad: SerialPad) -> Result<(), Error> {
        self.check(pin)?;
        if af > 15 {
            return Err(Error::Invalid);
        }
        self.m.modify(RCC_AHB2ENR, 0, 1_u32 << u32::from(pin.port));
        let _ = self.m.read(RCC_AHB2ENR);
        let shift = u32::from(pin.num);
        let pair = 0x3_u32 << (2 * shift);
        let pull = match pad.pull {
            Pull::None => 0,
            Pull::Up => 1,
            Pull::Down => 2,
        };
        let set = |offset: u32, clear: u32, set: u32| {
            self.m.modify(register(pin.port, offset), clear, set);
        };
        set(PUPDR_OFFSET, pair, pull << (2 * shift));
        set(
            OTYPER_OFFSET,
            1 << shift,
            u32::from(pad.open_drain) << shift,
        );
        set(OSPEEDR_OFFSET, pair, 0);
        if pad.input {
            set(MODER_OFFSET, pair, 0);
        } else {
            let mux = u32::from(pin.num % 8) * 4;
            let offset = if pin.num < 8 {
                AFRL_OFFSET
            } else {
                AFRH_OFFSET
            };
            set(offset, 0xF << mux, u32::from(af) << mux);
            set(MODER_OFFSET, pair, 2 << (2 * shift));
        }
        Ok(())
    }

    /// Pegel am Pin. C: `IORead` in `src/platform/STM32/io_stm32.c`
    pub fn read(&self, pin: Pin) -> Result<bool, Error> {
        self.check(pin)?;
        let level = self.m.read(register(pin.port, IDR_OFFSET));
        Ok(level >> u32::from(pin.num) & 1 != 0)
    }

    /// Schreibt den Pegel über `BSRR` mit genau einem Schreibzugriff.
    ///
    /// C: `IOWrite` in `src/platform/STM32/io_stm32.c:161-179`.
    pub fn write(&self, pin: Pin, high: bool) -> Result<(), Error> {
        self.check(pin)?;
        let bit = if high { pin.num } else { pin.num + 16 };
        self.m
            .write(register(pin.port, BSRR_OFFSET), 1_u32 << u32::from(bit));
        Ok(())
    }
}

/// Adresse eines GPIO-Registers; Port A liegt bei `GPIO_BASE`.
///
/// C: Registerlayout `GPIO_TypeDef` in `stm32g474xx.h`.
fn register(port: u8, offset: u32) -> u32 {
    GPIO_BASE + u32::from(port) * PORT_STRIDE + offset
}
