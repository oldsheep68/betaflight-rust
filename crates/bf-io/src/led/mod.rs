// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/ledstrip.c, ledstrip.h
//! LED-Kette: gemeinsame Typen und der Zugriff auf die Einstellungen.
//!
//! Eine LED ist in der Konfiguration ein `u32`: Lage, Grundfunktion, Zusätze (`overlay`), Farbe, Richtungen.

pub mod color;
pub mod fixed;
pub mod layout;
pub mod motion;
pub mod profile;
pub mod state;

use crate::data::FlightData;
use bf_config::gen_pg::{LedStripConfig, LedStripStatusModeConfig};

/// C: `LED_STRIP_MAX_LENGTH`
pub const MAX_LEDS: usize = 32;
/// C: `LED_CONFIGURABLE_COLOR_COUNT`
pub const COLOR_COUNT: usize = 16;

/// Farbe. `h` 0..359, `s` 0 = kräftig bis 255 = weiss, `v` Helligkeit. C: `hsvColor_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hsv {
    pub h: u16,
    pub s: u8,
    pub v: u8,
}

impl Hsv {
    pub const fn new(h: u16, s: u8, v: u8) -> Self {
        Self { h, s, v }
    }
}

/// Farben aller LED, bevor Helligkeit und Reihenfolge der Bytes dazukommen. C: `ledColorBuffer`
pub type Strip = [Hsv; MAX_LEDS];

/// Feste Farben, vom Benutzer nicht änderbar. C: `hsv[]`, `HSV(…)`
pub mod palette {
    use super::Hsv;
    pub const BLACK: Hsv = Hsv::new(0, 0, 0);
    pub const WHITE: Hsv = Hsv::new(0, 255, 255);
    pub const RED: Hsv = Hsv::new(0, 0, 255);
    pub const ORANGE: Hsv = Hsv::new(15, 0, 255);
    pub const YELLOW: Hsv = Hsv::new(50, 0, 255);
    pub const LIME_GREEN: Hsv = Hsv::new(100, 0, 255);
    pub const GREEN: Hsv = Hsv::new(115, 0, 255);
    pub const MINT_GREEN: Hsv = Hsv::new(125, 0, 255);
    pub const CYAN: Hsv = Hsv::new(180, 0, 255);
    pub const LIGHT_BLUE: Hsv = Hsv::new(210, 0, 255);
    pub const BLUE: Hsv = Hsv::new(240, 0, 255);
    pub const DARK_VIOLET: Hsv = Hsv::new(270, 0, 255);
    pub const MAGENTA: Hsv = Hsv::new(300, 0, 255);
    pub const DEEP_PINK: Hsv = Hsv::new(330, 0, 255);

    const ALL: [Hsv; 14] = [
        BLACK,
        WHITE,
        RED,
        ORANGE,
        YELLOW,
        LIME_GREEN,
        GREEN,
        MINT_GREEN,
        CYAN,
        LIGHT_BLUE,
        BLUE,
        DARK_VIOLET,
        MAGENTA,
        DEEP_PINK,
    ];

    /// Farbe Nummer `index` (`colorId_e`); schwarz, wenn es sie nicht gibt.
    pub fn get(index: u8) -> Hsv {
        ALL.get(usize::from(index)).copied().unwrap_or(BLACK)
    }
}

/// Grundfunktion einer LED. C: `ledBaseFunctionId_e`
pub mod function {
    pub const COLOR: u8 = 0;
    pub const FLIGHT_MODE: u8 = 1;
    pub const ARM_STATE: u8 = 2;
    pub const BATTERY: u8 = 3;
    pub const RSSI: u8 = 4;
    pub const GPS: u8 = 5;
    pub const THRUST_RING: u8 = 6;
    pub const GPS_BAR: u8 = 7;
    pub const BATTERY_BAR: u8 = 8;
    pub const ALTITUDE: u8 = 9;
}

/// Zusätze, Bitnummer. C: `ledOverlayId_e`
pub mod overlay {
    pub const THROTTLE: u8 = 0;
    pub const RAINBOW: u8 = 1;
    pub const LARSON_SCANNER: u8 = 2;
    pub const BLINK: u8 = 3;
    pub const VTX: u8 = 4;
    pub const INDICATOR: u8 = 5;
    pub const WARNING: u8 = 6;
}

/// Farben für Zustände. C: `ledSpecialColorIds_e`
pub mod special {
    pub const DISARMED: usize = 0;
    pub const ARMED: usize = 1;
    pub const ANIMATION: usize = 2;
    pub const BACKGROUND: usize = 3;
    pub const BLINK_BACKGROUND: usize = 4;
    pub const GPS_NO_SATS: usize = 5;
    pub const GPS_NO_LOCK: usize = 6;
    pub const GPS_LOCKED: usize = 7;
}

/// Eine LED der Konfiguration
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Led(pub u32);

impl Led {
    pub fn x(self) -> u8 {
        (self.0 >> 4 & 15) as u8
    }
    pub fn y(self) -> u8 {
        (self.0 & 15) as u8
    }
    /// [`function`]
    pub fn function(self) -> u8 {
        (self.0 >> 8 & 15) as u8
    }
    /// Zusatz `id` aus [`overlay`] ist gesetzt.
    pub fn has(self, id: u8) -> bool {
        self.0 >> 12 >> (id & 7) & 1 != 0
    }
    /// Nummer der Farbe, 0..15
    pub fn color(self) -> u8 {
        (self.0 >> 22 & 15) as u8
    }
    /// Bit 0 Nord, Ost, Süd, West, oben, 5 unten
    pub fn directions(self) -> u8 {
        (self.0 >> 26 & 63) as u8
    }
}

/// Einstellbare Farbe `index`; ab 16 beginnt es von vorn. C: `ledStripStatusModeConfig()->colors[index]`
pub fn color(cfg: &LedStripStatusModeConfig, index: u8) -> Hsv {
    let (h, s, v) = match index & 15 {
        0 => (cfg.colors_0_h, cfg.colors_0_s, cfg.colors_0_v),
        1 => (cfg.colors_1_h, cfg.colors_1_s, cfg.colors_1_v),
        2 => (cfg.colors_2_h, cfg.colors_2_s, cfg.colors_2_v),
        3 => (cfg.colors_3_h, cfg.colors_3_s, cfg.colors_3_v),
        4 => (cfg.colors_4_h, cfg.colors_4_s, cfg.colors_4_v),
        5 => (cfg.colors_5_h, cfg.colors_5_s, cfg.colors_5_v),
        6 => (cfg.colors_6_h, cfg.colors_6_s, cfg.colors_6_v),
        7 => (cfg.colors_7_h, cfg.colors_7_s, cfg.colors_7_v),
        8 => (cfg.colors_8_h, cfg.colors_8_s, cfg.colors_8_v),
        9 => (cfg.colors_9_h, cfg.colors_9_s, cfg.colors_9_v),
        10 => (cfg.colors_10_h, cfg.colors_10_s, cfg.colors_10_v),
        11 => (cfg.colors_11_h, cfg.colors_11_s, cfg.colors_11_v),
        12 => (cfg.colors_12_h, cfg.colors_12_s, cfg.colors_12_v),
        13 => (cfg.colors_13_h, cfg.colors_13_s, cfg.colors_13_v),
        14 => (cfg.colors_14_h, cfg.colors_14_s, cfg.colors_14_v),
        _ => (cfg.colors_15_h, cfg.colors_15_s, cfg.colors_15_v),
    };
    Hsv { h, s, v }
}

/// Farbe für den Zustand `id` aus [`special`]. C: `getSC`
pub fn special_color(cfg: &LedStripStatusModeConfig, id: usize) -> Hsv {
    color(cfg, cfg.specialColors_color.get(id).copied().unwrap_or(0))
}

/// Farbe der Betriebsart `mode` (0 Ausrichtung, 1 HEADFREE, 2 HORIZON, 3 ANGLE, 4 MAG) in Richtung 0..5.
/// C: `ledStripStatusModeConfig()->modeColors[mode].color[direction]`
pub fn mode_color(cfg: &LedStripStatusModeConfig, mode: usize, direction: usize) -> Hsv {
    let row = match mode {
        0 => &cfg.modeColors_0_color,
        1 => &cfg.modeColors_1_color,
        2 => &cfg.modeColors_2_color,
        3 => &cfg.modeColors_3_color,
        4 => &cfg.modeColors_4_color,
        _ => &cfg.modeColors_5_color,
    };
    color(cfg, row.get(direction).copied().unwrap_or(0))
}

/// Was der Videosender meldet; `None`, wo er noch nichts weiss. C: `vtxCommonGet…`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VtxState {
    /// Band und Kanal ab 1
    pub band_and_channel: Option<(u8, u8)>,
    pub power_index: Option<u8>,
    /// Bit 0: Pit-Modus
    pub status: Option<u32>,
    /// MHz zu Band und Kanal nach der Videosendertabelle, sonst 0. C: `vtxCommonLookupFrequency`
    pub frequency: u16,
}

/// Eingaben aller Schichten
pub struct LedInput<'a> {
    pub data: &'a FlightData,
    pub cfg: &'a LedStripStatusModeConfig,
    pub strip: &'a LedStripConfig,
    /// C: `gnssGetMinSats()`
    pub min_sats: u8,
    /// C: `isCrashFlipModeActive()`
    pub crash_flip: bool,
    /// C: `isRxReceivingSignal()`
    pub receiving: bool,
    /// C: `isBeeperOn()`
    pub beeper_on: bool,
    /// `None`: kein Videosender eingerichtet
    pub vtx: Option<VtxState>,
}

impl LedInput<'_> {
    /// C: `ledStripStatusModeConfig()->ledConfigs[index]`
    pub fn led(&self, index: usize) -> Led {
        Led(self.cfg.ledConfigs.get(index).copied().unwrap_or(0))
    }

    /// C: `rcGetChannel(channel)`, -1..1
    pub fn channel(&self, channel: u8) -> f32 {
        self.data
            .rc_data
            .get(usize::from(channel))
            .copied()
            .unwrap_or(0.0)
    }

    /// 0..100. C: `getRssiPercent()`
    pub fn rssi_percent(&self) -> u8 {
        (f32::from(self.data.rssi) * (100.0 / 1023.0)) as u8
    }
}

/// Alle LED, deren Eintrag sämtliche Bits von `mask` enthält, bekommen `color`. C: `applyLedHsv`
pub fn apply_mask(strip: &mut Strip, input: &LedInput, count: usize, mask: u32, color: Hsv) {
    for (i, led) in strip.iter_mut().enumerate().take(count) {
        if input.led(i).0 & mask == mask {
            *led = color;
        }
    }
}
