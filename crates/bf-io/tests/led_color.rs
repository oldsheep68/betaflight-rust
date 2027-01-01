// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die Farbumrechnung der LED-Kette mit dem C-Original: HSV nach RGB,
//! Videosenderfrequenz nach HSV und die Werte je LED auf der Leitung.
mod common;

use common::led::*;

use bf_io::led::color::{from_vtx_frequency, to_rgb, transmit};
use bf_io::led::{Hsv, MAX_LEDS};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

/// Sättigung und Helligkeit für den Vergleich: Schrittweite 5, dazu je 0, 1, 254, 255.
fn steps() -> Vec<u8> {
    let mut steps: Vec<u8> = (0..=255u8).step_by(5).collect();
    steps.extend([0, 1, 254, 255]);
    steps.sort_unstable();
    steps.dedup();
    steps
}

#[test]
fn to_rgb_matches_c() {
    let fc = Fc::full();
    // SAFETY: `rgbColor24bpp_t *hsvToRgb24(const hsvColor_t *)`
    let hsv_to_rgb =
        unsafe { fc.func::<extern "C" fn(*const Hsv) -> *const [u8; 3]>("hsvToRgb24") };
    let steps = steps();
    for h in 0..360u16 {
        for &s in &steps {
            for &v in &steps {
                let c = Hsv::new(h, s, v);
                // SAFETY: `hsvToRgb24` zeigt auf sein statisches Ergebnis, das jeder Aufruf neu schreibt.
                let expected = unsafe { *hsv_to_rgb(&c) };
                assert_eq!(to_rgb(c), expected, "h={h} s={s} v={v}");
            }
        }
    }
    // Farbtöne ab 360 kommen nicht vor; Schwarz statt des in C stehen bleibenden Werts. C-FIX(F-074)
    for (h, s, v) in [(360, 0, 255), (365, 100, 200), (u16::MAX, 0, 255)] {
        assert_eq!(to_rgb(Hsv::new(h, s, v)), [0, 0, 0], "h={h} s={s} v={v}");
    }
}

#[test]
fn from_vtx_frequency_matches_c() {
    let fc = Fc::full();
    // SAFETY: `static hsvColor_t getHsvFromVtxFrequency(uint16_t freq)`
    let get_hsv = unsafe { fc.func::<extern "C" fn(u16) -> Hsv>("getHsvFromVtxFrequency") };
    for freq in 0..=u16::MAX {
        assert_eq!(from_vtx_frequency(freq), get_hsv(freq), "freq={freq}");
    }
}

#[test]
fn transmit_matches_c() {
    let mut rng = Rng::new(1);
    let mut colored = 0;
    for chain in 0..200 {
        let (fc, _cfg) = boot_led(false, |_| {});
        fc.call("ws2811LedStripEnable");
        let strip = random_strip(&mut rng);
        let n = (rng.next_u32() % (MAX_LEDS as u32 + 1)) as usize;
        // Helligkeit 0 und 255 kommen je einmal sicher vor, sonst zufällige Werte bis 255.
        let brightness = match chain {
            0 => 0,
            1 => 255,
            _ => rng.next_u32() as u8,
        };
        fc.write("usedLedCount", n as u32);
        set_c_strip(&fc, &strip);
        // SAFETY: `bool ws2811UpdateStrip(uint8_t brightness)`
        let updated =
            unsafe { fc.func::<extern "C" fn(u8) -> bool>("ws2811UpdateStrip")(brightness) };
        assert!(updated, "Kette {chain}: ws2811UpdateStrip brach ab");
        // `fc.leds()` liefert 64 LED, die Kette hat 32; es zählen die ersten 32.
        let (leds, _) = fc.leds();
        for (i, &expected) in leds.iter().enumerate().take(MAX_LEDS) {
            if expected != [0, 0, 0] {
                colored += 1;
            }
            assert_eq!(
                transmit(&strip, n, brightness, i),
                expected,
                "Kette {chain}, LED {i}, used={n}, brightness={brightness}"
            );
        }
    }
    assert!(colored > 0, "der Vergleich prüfte nur Schwarz");
    // Ausserhalb der Kette liefert `transmit` Schwarz, ohne zu panicen.
    let strip = random_strip(&mut rng);
    for index in [MAX_LEDS, MAX_LEDS + 1, 64, 1000, usize::MAX] {
        assert_eq!(
            transmit(&strip, MAX_LEDS, 255, index),
            [0, 0, 0],
            "index={index}"
        );
    }
}
