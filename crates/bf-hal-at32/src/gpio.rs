// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/io_at32.c
//! GPIO nur nach Whitelist für AT32F435/F437.
//!
//! Die Whitelist wird vom Aufrufer gesetzt. Die SWD-Pins `PA13`/`PA14`
//! bleiben auch dann gesperrt, wenn sie in der Liste stehen.

use crate::mmio::Mmio;
use crate::regs::CRM_AHBEN1;

pub use bf_hal_stm32::gpio::{Error, Mode, Pin, USB_PINS};

/// Letzter vorhandener Port: Port H.
pub const LAST_PORT: u8 = 7;

const GPIO_BASE: u32 = 0x4002_0000;
const PORT_STRIDE: u32 = 0x400;
const CFGR_OFFSET: u32 = 0x00;
const OMODE_OFFSET: u32 = 0x04;
const ODRVR_OFFSET: u32 = 0x08;
const PULL_OFFSET: u32 = 0x0C;
const IDT_OFFSET: u32 = 0x10;
const SCR_OFFSET: u32 = 0x18;
const MUXL_OFFSET: u32 = 0x20;
const MUXH_OFFSET: u32 = 0x24;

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
    /// C: die Pin-Prüfung und `IOWrite` in `src/platform/AT32/io_at32.c:63-69`;
    /// die Whitelist ist die Vorgabe von T-320.
    pub fn check(&self, pin: Pin) -> Result<(), Error> {
        if pin.port > LAST_PORT || pin.num > 15 {
            return Err(Error::Invalid);
        }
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
    /// C: `gpio_init` in `lib/main/AT32F43x/drivers/src/at32f435_437_gpio.c:101-126`
    /// und `gpio_pin_mux_config` in derselben Datei, Zeilen 489-507.
    pub fn configure(&self, pin: Pin, mode: Mode) -> Result<(), Error> {
        self.check(pin)?;
        if let Mode::Alternate { af } | Mode::AlternateOpenDrain { af, .. } = mode {
            if af > 15 {
                return Err(Error::Invalid);
            }
        }

        self.m.modify(CRM_AHBEN1, 0, 1_u32 << u32::from(pin.port));
        // Wie C `RCC_ClockCmd` (rcc_at32.c:35-40) mit `READ_BIT`: nach dem Setzen
        // zurücklesen, der Takt braucht zwei Zyklen, bevor der Port annimmt.
        let _ = self.m.read(CRM_AHBEN1);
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
                self.m.modify(register(pin.port, PULL_OFFSET), pair_mask, 0);
                self.m
                    .modify(register(pin.port, CFGR_OFFSET), pair_mask, analog);
            }
            Mode::Output { high } | Mode::OpenDrain { high } => {
                // Pegel zuerst, dann Modus: so entsteht kein Störimpuls.
                let level_bit = if high { pin.num } else { pin.num + 16 };
                self.m.write(
                    register(pin.port, SCR_OFFSET),
                    1_u32 << u32::from(level_bit),
                );
                self.m.modify(
                    register(pin.port, OMODE_OFFSET),
                    1_u32 << shift,
                    open_drain << shift,
                );
                self.m
                    .modify(register(pin.port, ODRVR_OFFSET), pair_mask, 2 << pair_shift);
                self.m.modify(
                    register(pin.port, PULL_OFFSET),
                    pair_mask,
                    pull_up << pair_shift,
                );
                self.m
                    .modify(register(pin.port, CFGR_OFFSET), pair_mask, 1 << pair_shift);
            }
            Mode::Alternate { af } | Mode::AlternateOpenDrain { af, .. } => {
                self.m.modify(
                    register(pin.port, OMODE_OFFSET),
                    1_u32 << shift,
                    open_drain << shift,
                );
                self.m
                    .modify(register(pin.port, ODRVR_OFFSET), pair_mask, 1 << pair_shift);
                self.m.modify(
                    register(pin.port, PULL_OFFSET),
                    pair_mask,
                    pull_up << pair_shift,
                );
                let mux_shift = u32::from(pin.num % 8) * 4;
                let mux_offset = if pin.num < 8 {
                    MUXL_OFFSET
                } else {
                    MUXH_OFFSET
                };
                self.m.modify(
                    register(pin.port, mux_offset),
                    0xF_u32 << mux_shift,
                    u32::from(af) << mux_shift,
                );
                self.m
                    .modify(register(pin.port, CFGR_OFFSET), pair_mask, 2 << pair_shift);
            }
        }
        Ok(())
    }

    /// Schreibt den Pegel über `SCR` mit genau einem Schreibzugriff.
    ///
    /// C: `IOWrite` in `src/platform/AT32/io_at32.c:63-69`.
    pub fn write(&self, pin: Pin, high: bool) -> Result<(), Error> {
        self.check(pin)?;
        let bit = if high { pin.num } else { pin.num + 16 };
        self.m
            .write(register(pin.port, SCR_OFFSET), 1_u32 << u32::from(bit));
        Ok(())
    }

    /// Liest den Pegel am Pin.
    ///
    /// C: `IORead` in `src/platform/AT32/io_at32.c`.
    pub fn read(&self, pin: Pin) -> Result<bool, Error> {
        self.check(pin)?;
        Ok(self.m.read(register(pin.port, IDT_OFFSET)) & 1 << pin.num != 0)
    }

    /// Zieht den Pin mit dem internen Widerstand hoch oder tief, ohne die Betriebsart zu ändern.
    ///
    /// C: keine Entsprechung; Signalquelle für das Messprogramm `io_test`.
    pub fn pull(&self, pin: Pin, high: bool) -> Result<(), Error> {
        self.check(pin)?;
        let shift = 2 * u32::from(pin.num);
        let value = if high { 1_u32 } else { 2 };
        self.m
            .modify(register(pin.port, PULL_OFFSET), 3 << shift, value << shift);
        Ok(())
    }
}

/// Adresse eines GPIO-Registers; Port A liegt bei `GPIO_BASE`.
///
/// C: Registerlayout in `lib/main/AT32F43x/drivers/src/at32f435_437_gpio.c`.
fn register(port: u8, offset: u32) -> u32 {
    GPIO_BASE + u32::from(port) * PORT_STRIDE + offset
}
