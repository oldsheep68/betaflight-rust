// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/io_stm32.c
//! GPIO nur nach Whitelist.
//!
//! Die Whitelist wird vom Aufrufer gesetzt. `PA11`/`PA12` (USB) und
//! die LED-Pins des Boards sind die einzigen zulässigen Pins; die
//! SWD-Pins `PA13`/`PA14` werden nie zugelassen, auch wenn sie in der
//! Liste stehen. Motor- und Sensorpins gehören nicht zum Pilotumfang.
//!
//! C: `src/platform/STM32/io_stm32.c` (`IOConfigGPIOAF` für STM32F4,
//! `IOWrite` für STM32F4).

/// Pin: `port` 0 = A, `num` 0..=15.
///
/// C: `IO_t` / `IO_GPIOPortIdx` / `IO_GPIOPinIdx` in
/// `src/platform/STM32/io_stm32.c`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pin {
    pub port: u8,
    pub num: u8,
}

/// Modus eines Pins.
///
/// C: `ioConfig_t` in `src/platform/STM32/io_stm32.c` (`IOConfigGPIOAF`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Input,
    Output {
        high: bool,
    },
    Alternate {
        af: u8,
    },
    /// C: `IOCFG_OUT_OD`
    OpenDrain {
        high: bool,
    },
    /// C: `IOCFG_I2C`, mit `pull_up` `IOCFG_I2C_PU`
    AlternateOpenDrain {
        af: u8,
        pull_up: bool,
    },
    /// C: `GPIO_Mode_AN` ohne Widerstand
    Analog,
}

/// Widerstand im Chip. C: `serialPullMode_t`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pull {
    None,
    Up,
    Down,
}

/// Elektrische Seite eines Pins für [`Gpio::configure_serial`]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SerialPad {
    pub open_drain: bool,
    pub pull: Pull,
    /// Nur beobachten: Eingang statt Schnittstelle. C: `IOCFG_IPU`
    pub input: bool,
}

/// Pin existiert auf dem Chip: Port nicht ueber `last_port`, Nummer <= 15.
///
/// C: die Porttabellen in `src/platform/STM32/io_stm32.c` (F405: Ports
/// A..F, F411: Ports A..E).
pub fn pin_exists(chip: &crate::chip::Chip, pin: Pin) -> bool {
    pin.port <= chip.last_port && pin.num <= 15
}

/// Fehler bei einer GPIO-Operation.
///
/// `Invalid`: strukturell ungültiger Pin (Port oder Nummer ausserhalb
/// des Chips, `pin_exists`) oder ungültige Alternate-Function-Nummer.
/// `NotAllowed`: gültiger Pin, der nicht auf der Whitelist steht,
/// oder ein SWD-Pin (`PA13`/`PA14`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    NotAllowed,
    Invalid,
}

/// USB-Pins `PA11`/`PA12` (OTG_FS, AF10).
///
/// C: `src/platform/STM32/vcpf4/usb_bsp.c:76`.
pub const USB_PINS: &[Pin] = &[Pin { port: 0, num: 11 }, Pin { port: 0, num: 12 }];

/// LED-Pins des Boards.
///
/// Vorerst leer; nach T-005 aus `LED0_PIN` der `config.h` des Boards
/// übernehmen. Die Pins werden zusätzlich zur Aufruferliste zugelassen.
pub const LED_PINS: &[Pin] = &[];

pub struct Gpio {
    allowed: &'static [Pin],
}

impl Gpio {
    /// Erstellt eine Instanz mit der Whitelist `allowed`.
    ///
    /// C: keine Entsprechung; die Whitelist ist die Vorgabe von
    /// T-320 (REQ-SAFE-001).
    pub const fn new(allowed: &'static [Pin]) -> Self {
        Self { allowed }
    }

    /// Reine Prüfung, ohne Registerzugriff.
    ///
    /// C: die `if (!io)`-Prüfung und die Porttabellen in
    /// `src/platform/STM32/io_stm32.c`; die Whitelist ist die
    /// Vorgabe von T-320.
    pub fn check(&self, pin: Pin) -> Result<(), Error> {
        // Chipabhaengig: F405 Ports A..F, F411 Ports A..E, je 16 Pins.
        if !pin_exists(crate::chip::CHIP, pin) {
            return Err(Error::Invalid);
        }
        // SWD-Pins PA13/PA14 nie zulassen, auch bei Eintrag in der Liste.
        if pin.port == 0 && (pin.num == 13 || pin.num == 14) {
            return Err(Error::NotAllowed);
        }
        if self.allowed.contains(&pin) || LED_PINS.contains(&pin) {
            Ok(())
        } else {
            Err(Error::NotAllowed)
        }
    }

    /// Konfiguriert einen Pin.
    ///
    /// Der Pegel wird zuerst über `BSRR` gesetzt, dann der Modus über
    /// `MODER`, damit kein Störimpuls entsteht.
    ///
    /// C: `IOConfigGPIOAF` (`src/platform/STM32/io_stm32.c:361`) für
    /// STM32F4; `GPIO_PinAFConfig` wird durch den `AFR`-Schritt
    /// ersetzt. `enableGPIOPowerUsageAndNoiseReductions` wird
    /// bewusst nicht portiert, weil es alle Pins verändert.
    pub fn configure(&self, pin: Pin, mode: Mode) -> Result<(), Error> {
        self.check(pin)?;
        if let Mode::Alternate { af } | Mode::AlternateOpenDrain { af, .. } = mode {
            if af > 15 {
                return Err(Error::Invalid);
            }
        }
        #[cfg(feature = "stm32f4")]
        {
            enable_clock(pin.port);
            match mode {
                Mode::Input => set_mode(pin, stm32_metapac::gpio::vals::Moder::INPUT),
                Mode::Analog => {
                    port_block(pin.port).pupdr().modify(|r| {
                        r.set_pupdr(pin.num.into(), stm32_metapac::gpio::vals::Pupdr::FLOATING)
                    });
                    set_mode(pin, stm32_metapac::gpio::vals::Moder::ANALOG)
                }
                Mode::Output { high } => {
                    // Pegel zuerst, dann Modus.
                    set_level(pin, high);
                    set_mode(pin, stm32_metapac::gpio::vals::Moder::OUTPUT);
                }
                Mode::Alternate { af } => {
                    // AF zuerst, dann Modus (wie `GPIO_PinAFConfig`
                    // vor `GPIO_Init` im C-Original).
                    set_af(pin, af);
                    set_high_speed(pin);
                    set_mode(pin, stm32_metapac::gpio::vals::Moder::ALTERNATE);
                }
                Mode::OpenDrain { high } => {
                    set_level(pin, high);
                    set_open_drain(pin, false);
                    set_mode(pin, stm32_metapac::gpio::vals::Moder::OUTPUT);
                }
                Mode::AlternateOpenDrain { af, pull_up } => {
                    set_af(pin, af);
                    set_open_drain(pin, pull_up);
                    set_mode(pin, stm32_metapac::gpio::vals::Moder::ALTERNATE);
                }
            }
        }
        Ok(())
    }

    /// Pin einer seriellen Schnittstelle, langsame Flanken.
    ///
    /// C: `IOCFG_AF_PP_UP` und die Eindraht-Einstellungen in `serialUART`
    /// (`src/platform/common/stm32/serial_uart_hw.c`)
    pub fn configure_serial(&self, pin: Pin, af: u8, pad: SerialPad) -> Result<(), Error> {
        self.check(pin)?;
        if af > 15 {
            return Err(Error::Invalid);
        }
        #[cfg(not(feature = "stm32f4"))]
        let _ = pad;
        #[cfg(feature = "stm32f4")]
        {
            use stm32_metapac::gpio::vals::{Moder, Ospeedr, Ot, Pupdr};
            enable_clock(pin.port);
            let (port, n) = (port_block(pin.port), usize::from(pin.num));
            let kind = if pad.open_drain {
                Ot::OPEN_DRAIN
            } else {
                Ot::PUSH_PULL
            };
            let pull = match pad.pull {
                Pull::None => Pupdr::FLOATING,
                Pull::Up => Pupdr::PULL_UP,
                Pull::Down => Pupdr::PULL_DOWN,
            };
            port.pupdr().modify(|r| r.set_pupdr(n, pull));
            port.otyper().modify(|r| r.set_ot(n, kind));
            port.ospeedr()
                .modify(|r| r.set_ospeedr(n, Ospeedr::LOW_SPEED));
            if pad.input {
                set_mode(pin, Moder::INPUT);
            } else {
                set_af(pin, af);
                set_mode(pin, Moder::ALTERNATE);
            }
        }
        Ok(())
    }

    /// Schreibt den Pegel eines Pins über `BSRR`.
    ///
    /// C: `IOWrite` (`src/platform/STM32/io_stm32.c:161`) für
    /// STM32F4: `BSRRL` für high, `BSRRH` für low.
    pub fn write(&self, pin: Pin, high: bool) -> Result<(), Error> {
        self.check(pin)?;
        #[cfg(not(feature = "stm32f4"))]
        let _ = high;
        #[cfg(feature = "stm32f4")]
        {
            enable_clock(pin.port);
            set_level(pin, high);
        }
        Ok(())
    }

    /// Liest den Pegel am Pin, am PC immer `false`.
    ///
    /// C: `IORead`
    pub fn read(&self, pin: Pin) -> Result<bool, Error> {
        self.check(pin)?;
        #[cfg(feature = "stm32f4")]
        {
            let level = port_block(pin.port).idr().read().idr(usize::from(pin.num));
            Ok(level == stm32_metapac::gpio::vals::Idr::HIGH)
        }
        #[cfg(not(feature = "stm32f4"))]
        Ok(false)
    }
}

#[cfg(feature = "stm32f4")]
fn set_open_drain(pin: Pin, pull_up: bool) {
    use stm32_metapac::gpio::vals::{Ot, Pupdr};
    let (port, n) = (port_block(pin.port), usize::from(pin.num));
    let pull = if pull_up {
        Pupdr::PULL_UP
    } else {
        Pupdr::FLOATING
    };
    port.otyper().modify(|r| r.set_ot(n, Ot::OPEN_DRAIN));
    port.pupdr().modify(|r| r.set_pupdr(n, pull));
}

#[cfg(feature = "stm32f4")]
fn port_block(port: u8) -> stm32_metapac::gpio::Gpio {
    match port {
        0 => stm32_metapac::GPIOA,
        1 => stm32_metapac::GPIOB,
        2 => stm32_metapac::GPIOC,
        3 => stm32_metapac::GPIOD,
        4 => stm32_metapac::GPIOE,
        #[cfg(feature = "stm32f405")]
        5 => stm32_metapac::GPIOF,
        _ => stm32_metapac::GPIOE,
    }
}

#[cfg(feature = "stm32f4")]
fn enable_clock(port: u8) {
    stm32_metapac::RCC.ahb1enr().modify(|r| match port {
        0 => r.set_gpioaen(true),
        1 => r.set_gpioben(true),
        2 => r.set_gpiocen(true),
        3 => r.set_gpioden(true),
        4 => r.set_gpioeen(true),
        #[cfg(feature = "stm32f405")]
        5 => r.set_gpiofen(true),
        _ => r.set_gpioeen(true),
    });
    // Zuruecklesen: Der Takt braucht zwei Zyklen, bevor der Port annimmt.
    let _ = stm32_metapac::RCC.ahb1enr().read();
}

#[cfg(feature = "stm32f4")]
fn set_level(pin: Pin, high: bool) {
    port_block(pin.port).bsrr().write(|r| {
        if high {
            r.set_bs(pin.num as usize, true);
        } else {
            r.set_br(pin.num as usize, true);
        }
    });
}

#[cfg(feature = "stm32f4")]
fn set_mode(pin: Pin, mode: stm32_metapac::gpio::vals::Moder) {
    port_block(pin.port)
        .moder()
        .modify(|r| r.set_moder(pin.num as usize, mode));
}

/// C: `GPIO_Speed_100MHz` fuer die USB-Pins
/// (src/platform/STM32/vcpf4/usb_bsp.c:78).
#[cfg(feature = "stm32f4")]
fn set_high_speed(pin: Pin) {
    port_block(pin.port).ospeedr().modify(|r| {
        r.set_ospeedr(
            pin.num as usize,
            stm32_metapac::gpio::vals::Ospeedr::VERY_HIGH_SPEED,
        )
    });
}

#[cfg(feature = "stm32f4")]
fn set_af(pin: Pin, af: u8) {
    port_block(pin.port)
        .afr((pin.num / 8) as usize)
        .modify(|r| r.set_afr((pin.num % 8) as usize, af));
}
