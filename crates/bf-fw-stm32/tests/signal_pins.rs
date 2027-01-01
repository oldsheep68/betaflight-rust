// SPDX-License-Identifier: GPL-3.0-or-later
//! Pegel von Summer und Schaltausgängen mit den Vorgaben echter Boards und mit allen Einstellungen.

use bf_config::board::BoardDefaults;
use bf_config::boards::betafpvf405::BETAFPVF405;
use bf_config::boards::jhef405pro::JHEF405PRO;
use bf_config::boards::jhef411::JHEF411;
use bf_config::gen_pg::{BeeperConfig, BeeperDevConfig, PinioConfig};
use bf_config::pg::Config;
use bf_fw_stm32::signal_pins::{boot_beep, SignalPins};
use bf_hal_stm32::gpio::{Gpio, Pin};

static PINS: &[Pin] = &[
    Pin { port: 2, num: 13 },
    Pin { port: 1, num: 4 },
    Pin { port: 2, num: 14 },
    Pin { port: 1, num: 5 },
];

fn config(board: &'static BoardDefaults) -> Config {
    Config::with_board(board)
}

/// Auf allen drei Boards ist der Summer umgekehrt beschaltet: aus = low.
#[test]
fn beeper_of_the_boards() {
    let gpio = Gpio::new(PINS);
    for (board, pin) in [
        (&JHEF405PRO, PINS[0]),
        (&BETAFPVF405, PINS[1]),
        (&JHEF411, PINS[2]),
    ] {
        let pins = SignalPins::from_config(&config(board), &gpio);
        assert_eq!(pins.beeper_level(true), Some((pin, true)));
        assert_eq!(pins.beeper_level(false), Some((pin, false)));
        assert!(!pins.open_drain);
    }
}

#[test]
fn beeper_settings() {
    let gpio = Gpio::new(PINS);
    let mut cfg = config(&JHEF405PRO);
    let dev = cfg.get_mut::<BeeperDevConfig>();
    (dev.isInverted, dev.isOpenDrain) = (0, 1);
    let pins = SignalPins::from_config(&cfg, &gpio);
    assert!(pins.open_drain);
    assert_eq!(pins.beeper_level(true), Some((PINS[0], false)));
    assert_eq!(pins.beeper_level(false), Some((PINS[0], true)));
    // Tonfrequenz braucht einen Timer, fremde Pins bleiben unberührt.
    cfg.get_mut::<BeeperDevConfig>().frequency = 4000;
    assert_eq!(SignalPins::from_config(&cfg, &gpio).beeper, None);
    let dev = cfg.get_mut::<BeeperDevConfig>();
    (dev.frequency, dev.ioTag) = (0, 0x1B);
    assert_eq!(SignalPins::from_config(&cfg, &gpio).beeper, None);
}

#[test]
fn switch_outputs() {
    let gpio = Gpio::new(PINS);
    let mut cfg = config(&JHEF411);
    let pins = SignalPins::from_config(&cfg, &gpio);
    assert_eq!(pins.pinio_level(0, true), Some((PINS[3], true)));
    assert_eq!(pins.pinio_level(0, false), Some((PINS[3], false)));
    assert_eq!((1..6).find_map(|i| pins.pinio_level(i, true)), None);
    cfg.get_mut::<PinioConfig>().config[0] = 0x81;
    let pins = SignalPins::from_config(&cfg, &gpio);
    assert_eq!(pins.pinio_level(0, true), Some((PINS[3], false)));
    assert_eq!(pins.pinio_level(0, false), Some((PINS[3], true)));
    cfg.get_mut::<PinioConfig>().config[0] = 0;
    assert_eq!(SignalPins::from_config(&cfg, &gpio).pinio, [None; 4]);
}

#[test]
fn boot_beep_can_be_switched_off() {
    let mut cfg = config(&JHEF405PRO);
    assert!(boot_beep(&cfg));
    for (flags, on) in [(1 << 16, false), (1 << 17, false), (1 << 15, true)] {
        cfg.get_mut::<BeeperConfig>().beeper_off_flags = flags;
        assert_eq!(boot_beep(&cfg), on);
    }
}
