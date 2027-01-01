// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/io_stm32.c

use bf_hal_stm32::gpio::{Error, Gpio, Mode, Pin, LED_PINS, USB_PINS};

fn pin(port: u8, num: u8) -> Pin {
    Pin { port, num }
}

const SWD_TEST_PINS: &[Pin] = &[
    Pin { port: 0, num: 13 },
    Pin { port: 0, num: 14 },
    Pin { port: 0, num: 11 },
];

fn gpio() -> Gpio {
    Gpio::new(USB_PINS)
}

#[test]
fn pa11_und_pa12_werden_angenommen() {
    let g = gpio();
    for p in [pin(0, 11), pin(0, 12)] {
        assert_eq!(g.check(p), Ok(()));
        assert_eq!(g.configure(p, Mode::Input), Ok(()));
        assert_eq!(g.configure(p, Mode::Output { high: true }), Ok(()));
        assert_eq!(g.configure(p, Mode::Output { high: false }), Ok(()));
        assert_eq!(g.configure(p, Mode::Alternate { af: 10 }), Ok(()));
        assert_eq!(g.write(p, true), Ok(()));
        assert_eq!(g.write(p, false), Ok(()));
    }
}

#[test]
fn led_pins_sind_vorerst_leer() {
    // Nach T-005 kommen die LED-Pins aus `LED0_PIN` der `config.h`.
    assert!(LED_PINS.is_empty());
    for p in LED_PINS {
        assert_eq!(gpio().check(*p), Ok(()));
    }
}

#[test]
fn pa0_bis_pi11_nur_whitelist_wird_angenommen() {
    // Der STM32F405 hat die Ports A..F; Ports G..I sind
    // strukturell ungültig. Über alle Port-/Pin-Kombinationen
    // muss die Annahme exakt die Whitelist plus die LED-Pins sein.
    let g = gpio();
    let mut accepted: Vec<Pin> = Vec::new();
    for port in 0..=8 {
        for num in 0..=15 {
            let p = pin(port, num);
            if g.check(p).is_ok() {
                accepted.push(p);
            }
        }
    }
    let mut expected: Vec<Pin> = USB_PINS.to_vec();
    expected.extend(LED_PINS.iter().copied());
    assert_eq!(accepted, expected);
    // SWD-Pins explizit:
    assert_eq!(g.check(pin(0, 13)), Err(Error::NotAllowed));
    assert_eq!(g.check(pin(0, 14)), Err(Error::NotAllowed));
}

#[test]
fn ungültige_pins_sind_invalid() {
    let g = gpio();
    for p in [pin(6, 0), pin(8, 11), pin(0, 16), pin(255, 255)] {
        assert_eq!(g.check(p), Err(Error::Invalid));
        assert_eq!(g.configure(p, Mode::Input), Err(Error::Invalid));
        assert_eq!(g.write(p, true), Err(Error::Invalid));
    }
}

#[test]
fn nicht_whitelistete_pins_sind_not_allowed() {
    let g = gpio();
    for p in [pin(0, 0), pin(1, 0), pin(2, 0), pin(5, 15)] {
        assert_eq!(g.check(p), Err(Error::NotAllowed));
        assert_eq!(
            g.configure(p, Mode::Output { high: true }),
            Err(Error::NotAllowed)
        );
        assert_eq!(g.write(p, false), Err(Error::NotAllowed));
    }
}

#[test]
fn swd_pins_werden_nie_angenommen() {
    // Selbst wenn PA13/PA14 in der Liste stehen, bleiben sie verboten.
    let g = Gpio::new(SWD_TEST_PINS);
    assert_eq!(g.check(pin(0, 13)), Err(Error::NotAllowed));
    assert_eq!(g.check(pin(0, 14)), Err(Error::NotAllowed));
    assert_eq!(g.configure(pin(0, 13), Mode::Input), Err(Error::NotAllowed));
    assert_eq!(g.write(pin(0, 14), true), Err(Error::NotAllowed));
    assert_eq!(g.check(pin(0, 11)), Ok(()));
}

#[test]
fn alternate_af_ausserhalb_0_bis_15_ist_invalid() {
    let g = gpio();
    assert_eq!(g.configure(pin(0, 11), Mode::Alternate { af: 0 }), Ok(()));
    assert_eq!(g.configure(pin(0, 11), Mode::Alternate { af: 15 }), Ok(()));
    assert_eq!(
        g.configure(pin(0, 11), Mode::Alternate { af: 16 }),
        Err(Error::Invalid)
    );
    assert_eq!(
        g.configure(pin(0, 11), Mode::Alternate { af: 255 }),
        Err(Error::Invalid)
    );
}
