// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/sound_beeper.c, pinio.c und pin_pull_up_down.c

//! Pins von Summer und Schaltausgängen sowie feste Ruhepegel.
//!
//! Summer mit eigener Tonfrequenz (`beeper_frequency` über 0) brauchen einen Timer und bleiben vorerst stumm.

use bf_config::gen_pg::{
    BeeperConfig, BeeperDevConfig, PinPulldownConfig, PinPullupConfig, PinioConfig,
};
use bf_config::pg::Config;
use bf_core::signals::{BEEPER_SYSTEM_INIT, BEEPER_USB, PINIO_COUNT};
use bf_hal_stm32::gpio::{Mode, Pin, Pull, SerialPad};

use crate::gyro_wiring::tag_to_pin;
use crate::hal::Gpio;

/// C: `PINIO_CONFIG_OUT_INVERTED`, `PINIO_CONFIG_MODE_MASK`, `PINIO_CONFIG_MODE_OUT_PP` (pinio.h:29)
const PINIO_INVERTED: u8 = 0x80;
const PINIO_MODE_MASK: u8 = 0x7F;
const PINIO_OUT_PP: u8 = 0x01;

/// Ein Ausgang; `inverted` heisst beim Schaltausgang „aus = high".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    pub pin: Pin,
    pub inverted: bool,
}

/// Ausgänge eines Boards, schon auf freigegebene Pins geprüft.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignalPins {
    pub beeper: Option<Output>,
    pub open_drain: bool,
    pub pinio: [Option<Output>; PINIO_COUNT],
}

fn usable(gpio: &Gpio, tag: u8) -> Option<Pin> {
    tag_to_pin(tag).filter(|pin| gpio.check(*pin).is_ok())
}

impl SignalPins {
    /// C: `beeperInit` (sound_beeper.c:69) und `pinioInit` (pinio.c:41)
    pub fn from_config(cfg: &Config, gpio: &Gpio) -> Self {
        let dev = cfg.get::<BeeperDevConfig>();
        let io = cfg.get::<PinioConfig>();
        let mut pinio = [None; PINIO_COUNT];
        for ((slot, &tag), &config) in pinio.iter_mut().zip(&io.ioTag).zip(&io.config) {
            if config & PINIO_MODE_MASK == PINIO_OUT_PP {
                *slot = usable(gpio, tag).map(|pin| Output {
                    pin,
                    inverted: config & PINIO_INVERTED != 0,
                });
            }
        }
        Self {
            beeper: (dev.frequency == 0)
                .then(|| usable(gpio, dev.ioTag))
                .flatten()
                .map(|pin| Output {
                    pin,
                    inverted: dev.isInverted != 0,
                }),
            open_drain: dev.isOpenDrain != 0,
            pinio,
        }
    }

    /// Pegel am Summer. C: `systemBeep` (sound_beeper.c:38): ohne Umkehrung ist der Ton bei low an.
    pub fn beeper_level(&self, on: bool) -> Option<(Pin, bool)> {
        self.beeper.map(|out| (out.pin, on == out.inverted))
    }

    /// Pegel eines Schaltausgangs. C: `pinioSet` (pinio.c:81)
    pub fn pinio_level(&self, index: usize, on: bool) -> Option<(Pin, bool)> {
        let out = (*self.pinio.get(index)?)?;
        Some((out.pin, on != out.inverted))
    }

    /// Alle Ausgänge im Ruhezustand einrichten; der Pegel steht, bevor der Pin zum Ausgang wird.
    pub fn init(&self, gpio: &Gpio) {
        for index in 0..PINIO_COUNT {
            if let Some((pin, high)) = self.pinio_level(index, false) {
                let _ = gpio.configure(pin, Mode::Output { high });
            }
        }
        if let Some((pin, high)) = self.beeper_level(false) {
            let mode = if self.open_drain {
                Mode::OpenDrain { high }
            } else {
                Mode::Output { high }
            };
            let _ = gpio.configure(pin, mode);
        }
    }

    pub fn beep(&self, gpio: &Gpio, on: bool) {
        if let Some((pin, high)) = self.beeper_level(on) {
            let _ = gpio.write(pin, high);
        }
    }

    /// Der Pin hat den gewollten Pegel; ohne Summer `true`.
    pub fn beeper_settled(&self, gpio: &Gpio, on: bool) -> bool {
        self.beeper_level(on)
            .is_none_or(|(pin, high)| gpio.read(pin) == Ok(high))
    }

    pub fn set_pinio(&self, gpio: &Gpio, index: usize, on: bool) {
        if let Some((pin, high)) = self.pinio_level(index, on) {
            let _ = gpio.write(pin, high);
        }
    }
}

/// Startton erlaubt?
///
/// C: src/main/fc/init.c:785. Mit `beeper -ON_USB` fragt C zusätzlich, ob USB steckt; hier steht die Verbindung zu
/// diesem Zeitpunkt noch nicht, darum bleibt der Startton dann auch am Akku aus.
pub fn boot_beep(cfg: &Config) -> bool {
    let off = cfg.get::<BeeperConfig>().beeper_off_flags;
    let flag = |mode: u8| off & (1 << (mode - 1)) != 0;
    !flag(BEEPER_SYSTEM_INIT) && !flag(BEEPER_USB)
}

/// Feste Ruhepegel. C: `pinPullupPulldownInit` (pin_pull_up_down.c:48)
pub fn init_pulls(cfg: &Config, gpio: &Gpio) {
    let set = |tag: u8, pull: Pull| {
        if let Some(pin) = usable(gpio, tag) {
            let pad = SerialPad {
                open_drain: false,
                pull,
                input: true,
            };
            let _ = gpio.configure_serial(pin, 0, pad);
        }
    };
    for index in 0..cfg.count::<PinPullupConfig>() {
        set(cfg.get_at::<PinPullupConfig>(index).ioTag, Pull::Up);
        set(cfg.get_at::<PinPulldownConfig>(index).ioTag, Pull::Down);
    }
}
