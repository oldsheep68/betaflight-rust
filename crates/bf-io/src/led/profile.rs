// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/ledstrip.c
//! Ablauf der Schichten: [`StatusProfile`] ruft die zehn Schichten in der Reihenfolge
//! von `timId_e` auf, [`SimpleProfile`] rechnet die einfachen Betriebsarten RACE und
//! BEACON, in denen alle LED dieselbe Farbe haben.

use super::color::from_vtx_frequency;
use super::layout::Layout;
use super::motion::{Blink, Indicator, Larson, Rainbow, Ring};
use super::state::{Battery, Gps, Rssi, Vtx, Warning};
use super::{color as config_color, fixed, overlay, palette, Hsv, LedInput, Strip};
use crate::vtx::table::VtxTable;
use bf_config::gen_pg::VtxSettingsConfig;

/// C: `MAX_TIMER_DELAY` (src/main/io/ledstrip.c:91)
const MAX_TIMER_DELAY: i32 = 5 * 1000 * 1000;
/// C: `PROFILE_COLOR_UPDATE_INTERVAL_US` (src/main/io/ledstrip.c:107)
const PROFILE_COLOR_UPDATE_INTERVAL_US: f32 = 1e6;
/// C: `BEACON_FAILSAFE_PERIOD_MS` (src/main/io/ledstrip.c:111)
const BEACON_FAILSAFE_PERIOD_MS: u32 = 250;
/// C: `BEACON_FAILSAFE_ON_PERCENT` (src/main/io/ledstrip.c:112)
const BEACON_FAILSAFE_ON_PERCENT: u32 = 50;
/// C: `LED_PROFILE_RACE`, `LED_PROFILE_BEACON` (src/main/io/ledstrip.h:154-155)
const LED_PROFILE_RACE: u8 = 0;
const LED_PROFILE_BEACON: u8 = 1;
/// C: `COLOR_BLACK` (src/main/common/color.h:31)
const COLOR_BLACK: u8 = 0;

/// C: `timId_e` (src/main/io/ledstrip.c:1180-1193), in umgekehrter Reihenfolge der
/// Priorität: spätere Schichten überschreiben frühere.
mod tim {
    pub const RAINBOW: usize = 0;
    pub const BLINK: usize = 1;
    pub const LARSON: usize = 2;
    pub const RING: usize = 3;
    pub const INDICATOR: usize = 4;
    pub const VTX: usize = 5;
    pub const GPS: usize = 6;
    pub const BATTERY: usize = 7;
    pub const RSSI: usize = 8;
    pub const WARNING: usize = 9;
    pub const COUNT: usize = 10;
}

/// C: `ledProfileSequence_t` (src/main/io/ledstrip.c:221-225)
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// Nichts geändert, die alten Farben bleiben stehen. C: `LED_PROFILE_SLOW`
    Slow,
    /// Noch nicht fertig, gleich wieder aufrufen. C: `LED_PROFILE_FAST`
    Fast,
    /// Fertig, übertragen. C: `LED_PROFILE_ADVANCE`
    Advance,
}

/// C: `disabledTimerMask` aus `updateRequiredOverlay` (src/main/io/ledstrip.c:1238-1249).
/// Rainbow, Blink, Larson, Warning, Vtx und Indicator stellen ohne passende LED keinen
/// Zeitpunkt; gezeichnet werden trotzdem alle zehn Schichten, mit `update` aus.
fn disabled_timer_mask(layout: &Layout) -> u32 {
    let mut mask = 0u32;
    if !layout.uses(overlay::RAINBOW) {
        mask |= 1 << tim::RAINBOW;
    }
    if !layout.uses(overlay::BLINK) {
        mask |= 1 << tim::BLINK;
    }
    if !layout.uses(overlay::LARSON_SCANNER) {
        mask |= 1 << tim::LARSON;
    }
    if !layout.uses(overlay::WARNING) {
        mask |= 1 << tim::WARNING;
    }
    if !layout.uses(overlay::VTX) {
        mask |= 1 << tim::VTX;
    }
    if !layout.uses(overlay::INDICATOR) {
        mask |= 1 << tim::INDICATOR;
    }
    mask
}

/// Ablauf der Betriebsart STATUS. Hält die statischen Variablen von `applyStatusProfile`
/// und den Zustand der zehn Schichten; der Aufrufer besitzt ihn.
/// C: `timerVal`, `disabledTimerMask` (src/main/io/ledstrip.c:1196-1197), `timId`,
/// `timActive`, `fixedLayersApplied` (src/main/io/ledstrip.c:1253-1255)
pub struct StatusProfile {
    /// C: `timerVal[timTimerCount]` (src/main/io/ledstrip.c:1198)
    timer_val: [u32; tim::COUNT],
    /// C: `timId` (src/main/io/ledstrip.c:1253)
    tim_id: usize,
    /// C: `timActive` (src/main/io/ledstrip.c:1254)
    tim_active: u32,
    /// C: `fixedLayersApplied` (src/main/io/ledstrip.c:1255)
    fixed_layers_applied: bool,
    /// Die zehn Schichten in der Reihenfolge von `timId_e`. C: `layerTable` (src/main/io/ledstrip.c:1207-1224)
    rainbow: Rainbow,
    blink: Blink,
    larson: Larson,
    ring: Ring,
    indicator: Indicator,
    vtx: Vtx,
    gps: Gps,
    battery: Battery,
    rssi: Rssi,
    warning: Warning,
}

impl StatusProfile {
    /// Wie C beim Start: alle Zeitpunkte 0, noch keine Schicht aktiv; die Schichten
    /// beginnen mit ihren C-Anfangswerten (etwa Larson Richtung 1, Vtx Leistung 255).
    pub fn new() -> Self {
        Self {
            timer_val: [0; tim::COUNT],
            tim_id: 0,
            tim_active: 0,
            fixed_layers_applied: false,
            rainbow: Rainbow::default(),
            blink: Blink::default(),
            larson: Larson::default(),
            ring: Ring::default(),
            indicator: Indicator::default(),
            vtx: Vtx::default(),
            gps: Gps::default(),
            battery: Battery::default(),
            rssi: Rssi::default(),
            warning: Warning::default(),
        }
    }

    /// `expired`: Seit Beginn dieses Aufrufs sind mehr als 20 µs vergangen; wird nach
    /// jeder Schicht gefragt. C: `cmpTimeUs(micros(), startTime) > LED_TARGET_UPDATE_US`
    ///
    /// C: applyStatusProfile (src/main/io/ledstrip.c:1251)
    pub fn apply(
        &mut self,
        now_us: u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
        expired: &mut dyn FnMut() -> bool,
    ) -> Step {
        if self.tim_active == 0 {
            // Alle Zeitpunkte prüfen und die Bits der fälligen Schichten setzen.
            let disabled = disabled_timer_mask(layout);
            for (id, timer) in self.timer_val.iter_mut().enumerate() {
                if disabled & (1 << id) == 0 {
                    // C: cmpTimeUs(now, timerVal[timId]) als timeDelta_t, also i32.
                    let delta = now_us.wrapping_sub(*timer) as i32;
                    if delta > MAX_TIMER_DELAY {
                        // Höchstens 5 s Pause; danach startet das Intervall neu.
                        *timer = now_us;
                    }
                    if delta >= 0 {
                        self.tim_active |= 1 << id;
                    }
                }
            }
            if self.tim_active == 0 {
                return Step::Slow; // keine Änderung, alte Farben bleiben stehen
            }
        }

        if !self.fixed_layers_applied {
            fixed::apply(strip, layout, input);
            self.fixed_layers_applied = true;
        }

        while self.tim_id < tim::COUNT {
            let id = self.tim_id;
            let update = self.tim_active & (1 << id) != 0;
            self.apply_layer(id, update, strip, layout, input);
            if expired() {
                // Später wiederkommen und das schnell abschliessen; die Zeitpunkte
                // werden beim nächsten Aufruf nicht neu geprüft.
                self.tim_id += 1;
                return Step::Fast;
            }
            self.tim_id += 1;
        }

        // Zustand für den nächsten Durchgang zurücksetzen.
        self.tim_active = 0;
        self.fixed_layers_applied = false;
        self.tim_id = 0;
        Step::Advance
    }

    /// Ruft die Schicht `id` mit ihrem Zeitpunkt auf.
    /// C: `(*layerTable[timId])(updateNow, timer)` (src/main/io/ledstrip.c:1288-1289)
    fn apply_layer(
        &mut self,
        id: usize,
        update: bool,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        let Some(timer) = self.timer_val.get_mut(id) else {
            return; // ausserhalb der zehn Schichten, bei verstimmtem Zustand
        };
        match id {
            tim::RAINBOW => self.rainbow.apply(update, timer, strip, layout, input),
            tim::BLINK => self.blink.apply(update, timer, strip, layout, input),
            tim::LARSON => self.larson.apply(update, timer, strip, layout, input),
            tim::RING => self.ring.apply(update, timer, strip, layout, input),
            tim::INDICATOR => self.indicator.apply(update, timer, strip, layout, input),
            tim::VTX => self.vtx.apply(update, timer, strip, layout, input),
            tim::GPS => self.gps.apply(update, timer, strip, layout, input),
            tim::BATTERY => self.battery.apply(update, timer, strip, layout, input),
            tim::RSSI => self.rssi.apply(update, timer, strip, layout, input),
            tim::WARNING => self.warning.apply(update, timer, strip, layout, input),
            _ => {}
        }
    }
}

impl Default for StatusProfile {
    fn default() -> Self {
        Self::new()
    }
}

/// Eingaben der einfachen Betriebsarten: die globalen Abfragen, die C in
/// `applySimpleProfile` macht.
pub struct SimpleInput<'a> {
    /// C: Parameter `currentTimeUs` (src/main/io/ledstrip.c:1411)
    pub now_us: u32,
    /// C: `millis()` (src/main/io/ledstrip.c:1447, 1477)
    pub now_ms: u32,
    /// Videosender vorhanden: seine Tabelle. `None`: `vtxCommonDevice()` liefert NULL.
    pub table: Option<&'a VtxTable<'a>>,
    /// C: `vtxSettingsConfig()` (src/main/io/ledstrip.c:1428-1433)
    pub vtx: &'a VtxSettingsConfig,
    /// C: `IS_RC_MODE_ACTIVE(BOXBEEPERON)` (src/main/io/ledstrip.c:1440)
    pub beeper_switch: bool,
}

/// Zustand der einfachen Betriebsarten. C: die statischen Variablen von
/// `applySimpleProfile` (src/main/io/ledstrip.c:1413-1415)
pub struct SimpleProfile {
    /// C: `colorUpdateTimeUs` (src/main/io/ledstrip.c:1413)
    color_update_time_us: u32,
    /// C: `previousHsv` (src/main/io/ledstrip.c:1415)
    previous_hsv: Hsv,
}

impl SimpleProfile {
    /// Wie C beim Start: `colorUpdateTimeUs` 0, `previousHsv` schwarz.
    pub fn new() -> Self {
        Self {
            color_update_time_us: 0,
            previous_hsv: Hsv::default(),
        }
    }

    /// `Some`: alle LED bekommen diese Farbe (C ruft `setStripColor` und liefert
    /// `LED_PROFILE_ADVANCE`). `None`: nichts geändert (C: `LED_PROFILE_SLOW`).
    /// In der Betriebsart STATUS und bei unbekannten Nummern bleibt die Farbe schwarz.
    ///
    /// C: applySimpleProfile (src/main/io/ledstrip.c:1411)
    pub fn apply(&mut self, s: &SimpleInput, input: &LedInput) -> Option<Hsv> {
        // C: hsvColor_t currentHsv = hsv[COLOR_BLACK]; wird bei Bedarf ersetzt.
        let mut current_hsv = palette::BLACK;
        // C: const hsvColor_t beaconHsv = hsv[ledStripConfig()->ledstrip_beacon_color];
        let beacon_hsv = palette::get(input.strip.ledstrip_beacon_color);
        // C: const hsvColor_t visualBeeperHsv = hsv[...ledstrip_visual_beeper_color];
        let visual_beeper_hsv = palette::get(input.strip.ledstrip_visual_beeper_color);

        match input.strip.ledstrip_profile {
            LED_PROFILE_RACE => {
                let race_color = input.strip.ledstrip_race_color;
                if race_color == COLOR_BLACK {
                    if let Some(table) = s.table {
                        // C: vtxCommonDevice() ist vorhanden.
                        let (band, channel) = (s.vtx.band, s.vtx.channel);
                        let frequency = if band != 0 && channel != 0 {
                            table.frequency(band, channel)
                        } else {
                            // Frei konfigurierte Frequenz, wenn Band oder Kanal fehlt.
                            s.vtx.freq
                        };
                        current_hsv = from_vtx_frequency(frequency);
                    }
                } else {
                    // Nicht-schwarze Rennfarben sind anpassbar.
                    current_hsv = config_color(input.cfg, race_color);
                }

                if s.beeper_switch || input.data.failsafe_active != 0 {
                    // Muss nicht auf null konfiguriert sein können.
                    let flash_period = BEACON_FAILSAFE_PERIOD_MS;
                    let on_percent = BEACON_FAILSAFE_ON_PERCENT;
                    let on_period = flash_period * on_percent / 100;
                    if on_period > 0 && s.now_ms % flash_period < on_period {
                        current_hsv = visual_beeper_hsv;
                    }
                } else if input.strip.ledstrip_visual_beeper != 0 && input.beeper_on {
                    current_hsv = visual_beeper_hsv;
                }
            }
            LED_PROFILE_BEACON => {
                // Muss nicht auf null konfiguriert sein können.
                let flash_period = u32::from(input.strip.ledstrip_beacon_period_ms);
                let on_percent = u32::from(input.strip.ledstrip_beacon_percent);
                let on_period = flash_period * on_percent / 100;
                // C: (millis() % flashPeriod) < onPeriod. Bei flashPeriod 0 wäre das in
                // C eine Division durch null; hier gilt die Farbe als aus.
                let on = s
                    .now_ms
                    .checked_rem(flash_period)
                    .is_some_and(|rest| rest < on_period);
                if on {
                    current_hsv = beacon_hsv;
                }
            }
            _ => {}
        }

        let update = current_hsv.h != self.previous_hsv.h
            || current_hsv.s != self.previous_hsv.s
            || current_hsv.v != self.previous_hsv.v
            // oder das Update-Intervall ist erreicht
            || s.now_us.wrapping_sub(self.color_update_time_us) as i32 >= 0;
        if update {
            self.previous_hsv = current_hsv;
            // C-COMPAT: C rechnet `currentTimeUs + 1e6f` in float und weist das
            // gerundete Ergebnis einem uint32_t zu; ausserhalb des Bereichs ist das in
            // C undefiniert (dort wrappt gcc modulo 2^32, Rust sättigt).
            self.color_update_time_us = (s.now_us as f32 + PROFILE_COLOR_UPDATE_INTERVAL_US) as u32;
            Some(current_hsv)
        } else {
            None
        }
    }
}

impl Default for SimpleProfile {
    fn default() -> Self {
        Self::new()
    }
}
