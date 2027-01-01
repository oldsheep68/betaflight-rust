// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht Lage und Zählung der LED-Kette mit dem C-Original: Zahl der LED, Ringe und
//! Larson-Scanner, Grenzen der Himmelsrichtungen, Balken und benutzte Zusätze.
mod common;

use common::led::*;

use bf_config::gen_pg::LedStripStatusModeConfig;
use bf_config::pg::Config;
use bf_io::led::layout::Layout;
use bf_io::led::{function, overlay, Led, MAX_LEDS};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

/// Alle Grundfunktionen. C: `ledBaseFunctionId_e`
const FUNCTIONS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
/// Alle Zusätze. C: `LED_OVERLAY_COUNT` ist 7
const OVERLAYS: u32 = 0x7F;

/// Was C aus den benutzten Zusätzen in `disabledTimerMask` setzt.
/// C: updateRequiredOverlay (src/main/io/ledstrip.c:1238); die Bitpositionen stehen in
/// `timId_e` (src/main/io/ledstrip.c:1179), der Vergleichsbau hat USE_VTX_COMMON und USE_GPS an.
fn disabled_timer_mask(layout: &Layout) -> u16 {
    let mut mask = 0u16;
    if !layout.uses(overlay::RAINBOW) {
        mask |= 1; // timRainbow
    }
    if !layout.uses(overlay::BLINK) {
        mask |= 1 << 1; // timBlink
    }
    if !layout.uses(overlay::LARSON_SCANNER) {
        mask |= 1 << 2; // timLarson
    }
    if !layout.uses(overlay::INDICATOR) {
        mask |= 1 << 4; // timIndicator
    }
    if !layout.uses(overlay::VTX) {
        mask |= 1 << 5; // timVtx
    }
    if !layout.uses(overlay::WARNING) {
        mask |= 1 << 9; // timWarning
    }
    mask
}

/// Setzt die Kette in beiden Seiten und vergleicht alles, was `reevaluateLedConfig` ausrechnet.
/// `c_quadrant` und `c_used` sind `getLedQuadrant` und `isOverlayTypeUsed` aus C.
fn check_chain(
    fc: &Fc,
    cfg: &mut Config,
    leds: &[u32; MAX_LEDS],
    c_quadrant: extern "C" fn(i32) -> i32,
    c_used: extern "C" fn(i32) -> bool,
    what: &str,
) {
    set_leds(fc, cfg, |c| c.ledConfigs = *leds);
    let layout = Layout::new(cfg.get::<LedStripStatusModeConfig>());

    let counts: [u8; 4] = fc.read("ledCounts");
    assert_eq!(
        counts,
        [
            layout.count as u8,
            layout.ring,
            layout.larson,
            layout.ring_seq_len
        ],
        "{what}: ledCounts"
    );
    let bars: [u8; 2] = fc.read("ledstrip.c:ledBarStates");
    assert_eq!(
        bars,
        [layout.gps_bar, layout.battery_bar],
        "{what}: ledBarStates"
    );
    assert_eq!(
        fc.read::<i8>("highestYValueForNorth"),
        layout.highest_y_north,
        "{what}: highestYValueForNorth"
    );
    assert_eq!(
        fc.read::<i8>("lowestYValueForSouth"),
        layout.lowest_y_south,
        "{what}: lowestYValueForSouth"
    );
    assert_eq!(
        fc.read::<i8>("highestXValueForWest"),
        layout.highest_x_west,
        "{what}: highestXValueForWest"
    );
    assert_eq!(
        fc.read::<i8>("lowestXValueForEast"),
        layout.lowest_x_east,
        "{what}: lowestXValueForEast"
    );
    let mask: u16 = fc.read("ledstrip.c:disabledTimerMask");
    assert_eq!(
        mask,
        disabled_timer_mask(&layout),
        "{what}: disabledTimerMask"
    );

    for (index, &raw) in leds.iter().enumerate().take(layout.count) {
        let c = c_quadrant(index as i32);
        assert_eq!(
            i32::from(layout.quadrant(Led(raw))),
            c,
            "{what}: Quadrant der LED {index}"
        );
    }
    for id in 0..7u8 {
        let c = c_used(i32::from(id));
        assert_eq!(layout.uses(id), c, "{what}: Zusatz {id}");
    }
}

/// `count` LED mit zufälligem Inhalt an fester Lage; `pos` gibt (x, y) je LED.
/// Ein Eintrag, der durch die Lage leer würde, bekommt die Grundfunktion 1, damit die
/// Kette nicht früher endet und die Lage (0, 0) erhalten bleibt.
fn placed_leds(
    rng: &mut Rng,
    count: usize,
    pos: impl Fn(usize, u32) -> (u32, u32),
) -> [u32; MAX_LEDS] {
    let mut leds = [0; MAX_LEDS];
    for (index, l) in leds.iter_mut().enumerate().take(count) {
        let r = rng.next_u32();
        let (x, y) = pos(index, r);
        let function = FUNCTIONS[(rng.next_u32() as usize) % FUNCTIONS.len()];
        let overlays = if r >> 16 & 1 != 0 {
            rng.next_u32() & OVERLAYS
        } else {
            0
        };
        *l = led(x, y, r >> 8 & 15, r >> 20 & 63, function, overlays);
        if *l == 0 {
            *l = 1 << 8; // ein leerer Eintrag beendet die Kette
        }
    }
    leds
}

#[test]
fn layout_matches_c() {
    let mut rng = Rng::new(1);
    let (fc, mut cfg) = boot_led(true, |_| {});
    // SAFETY: `static quadrant_e getLedQuadrant(const int ledIndex)` in io/ledstrip.c.
    let c_quadrant = unsafe { fc.func::<extern "C" fn(i32) -> i32>("ledstrip.c:getLedQuadrant") };
    // SAFETY: `static bool isOverlayTypeUsed(ledOverlayId_e overlayType)` in io/ledstrip.c.
    let c_used = unsafe { fc.func::<extern "C" fn(i32) -> bool>("ledstrip.c:isOverlayTypeUsed") };

    // 2000 zufällige Ketten mit 0 bis 32 LED, alle Grundfunktionen und Zusätze
    for chain in 0..2000 {
        let count = (rng.next_u32() % (MAX_LEDS as u32 + 1)) as usize;
        let leds = random_leds(&mut rng, count, FUNCTIONS, OVERLAYS);
        let (d, extra) = random_inputs(&mut rng);
        apply_led(&fc, &d, &extra);
        check_chain(
            &fc,
            &mut cfg,
            &leds,
            c_quadrant,
            c_used,
            &format!("Kette {chain}"),
        );
    }

    // Ketten mit genau 1 bis 32 Ring-LED; die Grundfunktion macht jeden Eintrag ungleich null
    for rings in 1..=MAX_LEDS {
        let leds = random_leds(
            &mut rng,
            rings,
            &[u32::from(function::THRUST_RING)],
            OVERLAYS,
        );
        let (d, extra) = random_inputs(&mut rng);
        apply_led(&fc, &d, &extra);
        check_chain(
            &fc,
            &mut cfg,
            &leds,
            c_quadrant,
            c_used,
            &format!("{rings} Ring-LED"),
        );
    }

    // Alle LED auf einem Punkt, in einer Zeile, in einer Spalte
    for shape in 0..3 {
        for count in 1..=MAX_LEDS {
            let (px, py) = (rng.next_u32() & 15, rng.next_u32() & 15);
            let leds = placed_leds(&mut rng, count, |_, r| match shape {
                0 => (px, py),     // ein Punkt
                1 => (r & 15, py), // eine Zeile
                _ => (px, r & 15), // eine Spalte
            });
            let (d, extra) = random_inputs(&mut rng);
            apply_led(&fc, &d, &extra);
            check_chain(
                &fc,
                &mut cfg,
                &leds,
                c_quadrant,
                c_used,
                &format!("Form {shape} mit {count} LED"),
            );
        }
    }
}
