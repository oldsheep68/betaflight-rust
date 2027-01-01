// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/ledstrip.c
//! Lage und Zählung der LED-Kette. C rechnet sie bei jeder Änderung der Einstellungen
//! mit `reevaluateLedConfig` neu aus; [`Layout::new`] tut dasselbe für eine Konfiguration.

use super::{function, overlay, Led};
use bf_config::gen_pg::LedStripStatusModeConfig;

/// C: `ROTATION_SEQUENCE_LED_COUNT` (src/main/io/ledstrip.c:282)
const ROTATION_SEQUENCE_LED_COUNT: u8 = 6;
/// C: `LED_XY_MASK` (src/main/io/ledstrip.h:76)
const LED_XY_MASK: i32 = 0x0F;

/// Himmelsrichtungen als Bits. C: quadrant_e
pub mod quadrant {
    pub const NORTH: u8 = 1;
    pub const SOUTH: u8 = 2;
    pub const EAST: u8 = 4;
    pub const WEST: u8 = 8;
}

/// C: ledCounts, ledBarStates, highestYValueForNorth …, disabledTimerMask
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// Zahl der LED bis zum ersten leeren Eintrag. C: `ledCounts.count` (src/main/io/ledstrip.c:238)
    pub count: usize,
    /// C: `ledCounts.ring` (src/main/io/ledstrip.c:238)
    pub ring: u8,
    /// C: `ledCounts.larson` (src/main/io/ledstrip.c:238)
    pub larson: u8,
    /// C: `ledCounts.ringSeqLen` (src/main/io/ledstrip.c:238)
    pub ring_seq_len: u8,
    /// C: `ledBarStates[LED_BAR_GPS]` (src/main/io/ledstrip.c:344)
    pub gps_bar: u8,
    /// C: `ledBarStates[LED_BAR_BATTERY]` (src/main/io/ledstrip.c:344)
    pub battery_bar: u8,
    /// C: `highestYValueForNorth` (src/main/io/ledstrip.c:233)
    pub highest_y_north: i8,
    /// C: `lowestYValueForSouth` (src/main/io/ledstrip.c:234)
    pub lowest_y_south: i8,
    /// C: `highestXValueForWest` (src/main/io/ledstrip.c:235)
    pub highest_x_west: i8,
    /// C: `lowestXValueForEast` (src/main/io/ledstrip.c:236)
    pub lowest_x_east: i8,
    /// Ein Bit je Zusatz aus `overlay`, den mindestens eine LED hat
    pub overlays: u8,
}

impl Layout {
    /// Wertet die Kette aus, wie C es bei jeder Einstellungsänderung tut.
    /// C: reevaluateLedConfig (src/main/io/ledstrip.c:392)
    pub fn new(cfg: &LedStripStatusModeConfig) -> Self {
        // C: updateLedCount (src/main/io/ledstrip.c:367); C schleift bis LED_STRIP_MAX_LENGTH,
        // das ist die Länge von `ledConfigs`.
        let mut count = 0usize;
        let mut ring = 0u8;
        let mut larson = 0u8;
        for &raw in cfg.ledConfigs.iter() {
            let led = Led(raw);
            if led.0 == 0 {
                break; // ein leerer Eintrag beendet die Kette
            }
            count += 1;
            if led.function() == function::THRUST_RING {
                ring += 1;
            }
            if led.has(overlay::LARSON_SCANNER) {
                larson += 1;
            }
        }

        // C: updateDimensions (src/main/io/ledstrip.c:302); `ledGridRows` entfällt.
        // Eine leere Kette lässt minX 15 und maxX 0 stehen, die Grenzen folgen derselben Rechnung.
        let (mut max_x, mut min_x, mut max_y, mut min_y) = (0, LED_XY_MASK, 0, LED_XY_MASK);
        for &raw in cfg.ledConfigs.iter().take(count) {
            let led = Led(raw);
            let x = i32::from(led.x());
            let y = i32::from(led.y());
            max_x = max_x.max(x);
            min_x = min_x.min(x);
            max_y = max_y.max(y);
            min_y = min_y.min(y);
        }
        let (lowest_x_east, highest_x_west) = if min_x < max_x {
            ((min_x + max_x) / 2 + 1, (min_x + max_x - 1) / 2)
        } else {
            (LED_XY_MASK / 2, LED_XY_MASK / 2 - 1)
        };
        let (lowest_y_south, highest_y_north) = if min_y < max_y {
            ((min_y + max_y) / 2 + 1, (min_y + max_y - 1) / 2)
        } else {
            (LED_XY_MASK / 2, LED_XY_MASK / 2 - 1)
        };

        // C: updateLedRingCounts (src/main/io/ledstrip.c:285); bei null Ringen bleibt es bei 6.
        let ring_seq_len = if ring.is_multiple_of(ROTATION_SEQUENCE_LED_COUNT) {
            ROTATION_SEQUENCE_LED_COUNT
        } else {
            // in gleich grosse Segmente von höchstens ROTATION_SEQUENCE_LED_COUNT LED teilen
            let mut seq_len = ring;
            while seq_len > ROTATION_SEQUENCE_LED_COUNT && seq_len.is_multiple_of(2) {
                seq_len /= 2;
            }
            seq_len
        };

        // C: updateLedBars (src/main/io/ledstrip.c:346). C zählt den GPS-Balken nur mit
        // USE_GPS; dieses Crate kennt keine Features und zählt ihn immer.
        let mut gps_bar = 0u8;
        let mut battery_bar = 0u8;
        for &raw in cfg.ledConfigs.iter().take(count) {
            match Led(raw).function() {
                function::GPS_BAR => gps_bar += 1,
                function::BATTERY_BAR => battery_bar += 1,
                _ => {}
            }
        }

        // C: updateRequiredOverlay mit isOverlayTypeUsed (src/main/io/ledstrip.c:1238, 1227)
        let mut overlays = 0u8;
        for &raw in cfg.ledConfigs.iter().take(count) {
            let led = Led(raw);
            for id in 0..8 {
                if led.has(id) {
                    overlays |= 1 << id;
                }
            }
        }

        Self {
            count,
            ring,
            larson,
            ring_seq_len,
            gps_bar,
            battery_bar,
            highest_y_north: highest_y_north as i8,
            lowest_y_south: lowest_y_south as i8,
            highest_x_west: highest_x_west as i8,
            lowest_x_east: lowest_x_east as i8,
            overlays,
        }
    }

    /// Himmelsrichtungen, in denen die LED liegt. C: getLedQuadrant (src/main/io/ledstrip.c:562)
    pub fn quadrant(&self, led: Led) -> u8 {
        let x = i32::from(led.x());
        let y = i32::from(led.y());
        let mut quad = 0u8;
        if y <= i32::from(self.highest_y_north) {
            quad |= quadrant::NORTH;
        } else if y >= i32::from(self.lowest_y_south) {
            quad |= quadrant::SOUTH;
        }
        if x >= i32::from(self.lowest_x_east) {
            quad |= quadrant::EAST;
        } else if x <= i32::from(self.highest_x_west) {
            quad |= quadrant::WEST;
        }
        quad
    }

    /// Trägt mindestens eine LED den Zusatz `overlay`? C: isOverlayTypeUsed (src/main/io/ledstrip.c:1227)
    pub fn uses(&self, overlay: u8) -> bool {
        let bit = 1u8.checked_shl(u32::from(overlay)).unwrap_or(0);
        self.overlays & bit != 0
    }
}
