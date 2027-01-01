// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/ledstrip.c
//! Schichten, die einen Zustand melden: Warnungen, Videosender, GPS, Akku und Empfang.
//! Jede Schicht hält die statischen Variablen ihrer C-Funktion als Felder; weitergezählt
//! wird nur bei `update`, gezeichnet bei jedem Aufruf.

use super::color::from_vtx_frequency;
use super::layout::Layout;
use super::{apply_mask, function, overlay, palette, special, special_color, Hsv, LedInput, Strip};
use crate::data::{sensors, state_flag};

/// C: `HZ_TO_US(hz)` (src/main/io/ledstrip.c:89). Alle Aufrufer hier übergeben ganze Hz;
/// bei `hz` 0 wäre die Division in C undefiniert, hier entfällt der Schritt.
fn hz_to_us(hz: i32) -> i32 {
    1_000_000i32.checked_div(hz).unwrap_or(0)
}

/// C: `LED_MOV_FUNCTION(func)` (src/main/io/ledstrip.h:58)
fn function_mask(func: u8) -> u32 {
    u32::from(func) << 8
}

/// C: `LED_MOV_OVERLAY(LED_FLAG_OVERLAY(id))` (src/main/io/ledstrip.h:59,71)
fn overlay_mask(id: u8) -> u32 {
    (1u32 << id) << 12
}

/// C: `LED_OVERLAY_WARNING_RATE_HZ` (src/main/io/ledstrip.c:101)
const LED_OVERLAY_WARNING_RATE_HZ: i32 = 10;
/// C: `LED_OVERLAY_VTX_RATE_HZ` (src/main/io/ledstrip.c:99)
const LED_OVERLAY_VTX_RATE_HZ: i32 = 5;
/// C: `HZ_TO_US(2.5f)` in `applyLedGpsLayer` (src/main/io/ledstrip.c:969): mit der Kommazahl
/// dividiert C in Gleitkomma, das Ergebnis ist genau 400000.
const GPS_TIMER_DELAY_US: i32 = (1_000_000.0f32 / 2.5f32) as i32;
/// C: `VTX_STATUS_PIT_MODE` (src/main/drivers/vtx_common.h:89)
const VTX_STATUS_PIT_MODE: u32 = 1 << 0;
/// C: `batteryState_e` (src/main/sensors/battery.h:103-104)
const BATTERY_OK: u8 = 0;
const BATTERY_WARNING: u8 = 1;
/// C: `warningFlags_e` (src/main/io/ledstrip.c:741-746)
const WARNING_ARMING_DISABLED: u8 = 0;
const WARNING_LOW_BATTERY: u8 = 1;
const WARNING_FAILSAFE: u8 = 2;
const WARNING_CRASHFLIP_ACTIVE: u8 = 3;

/// Warnungen: Schärfen gesperrt, Akku, Failsafe und Crashflip der Reihe nach blinkend;
/// leuchtet keine Warnung, gilt der Pieper. C: `applyLedWarningLayer` (src/main/io/ledstrip.c:748)
#[derive(Default)]
pub struct Warning {
    /// C: `warningFlashCounter` (src/main/io/ledstrip.c:750)
    warning_flash_counter: u8,
    /// C: `warningFlags`, non-zero during blinks (src/main/io/ledstrip.c:751)
    warning_flags: u8,
}

impl Warning {
    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    /// C: applyLedWarningLayer (src/main/io/ledstrip.c:748)
    pub fn apply(
        &mut self,
        update: bool,
        timer: &mut u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        if update {
            // keep counter running, so it stays in sync with blink
            self.warning_flash_counter = self.warning_flash_counter.wrapping_add(1) & 0xF;
            if self.warning_flash_counter == 0 {
                // update when old flags was processed
                self.warning_flags = 0;
                if input.data.battery.voltage_configured != 0
                    && input.data.battery.state != BATTERY_OK
                {
                    self.warning_flags |= 1 << WARNING_LOW_BATTERY;
                }
                if input.data.failsafe_active != 0 {
                    self.warning_flags |= 1 << WARNING_FAILSAFE;
                }
                if !input.data.armed() && input.data.arming_disable_flags != 0 {
                    self.warning_flags |= 1 << WARNING_ARMING_DISABLED;
                }
                if input.crash_flip {
                    self.warning_flags |= 1 << WARNING_CRASHFLIP_ACTIVE;
                }
            }
            *timer = timer.wrapping_add(hz_to_us(LED_OVERLAY_WARNING_RATE_HZ) as u32);
        }

        let mut warning_color = None;
        if self.warning_flags != 0 {
            let color_on = self.warning_flash_counter.is_multiple_of(2); // w_w_
            let warning_id = self.warning_flash_counter / 4;
            if self.warning_flags & (1u8 << warning_id) != 0 {
                warning_color = match warning_id {
                    WARNING_ARMING_DISABLED => Some(if color_on {
                        palette::GREEN
                    } else {
                        palette::BLACK
                    }),
                    WARNING_CRASHFLIP_ACTIVE => Some(if color_on {
                        palette::MAGENTA
                    } else {
                        palette::BLACK
                    }),
                    WARNING_LOW_BATTERY => Some(if color_on {
                        palette::RED
                    } else {
                        palette::BLACK
                    }),
                    WARNING_FAILSAFE => Some(if color_on {
                        palette::YELLOW
                    } else {
                        palette::BLUE
                    }),
                    _ => None,
                };
            }
        } else if input.beeper_on {
            warning_color = Some(palette::get(input.strip.ledstrip_visual_beeper_color));
        }
        if let Some(color) = warning_color {
            apply_mask(
                strip,
                input,
                layout.count,
                overlay_mask(overlay::WARNING),
                color,
            );
        }
    }
}

/// Videosender: bei geänderten Einstellungen kurz die Leistung blinkend, sonst die Farbe
/// der Frequenz. C: `applyLedVtxLayer` (src/main/io/ledstrip.c:812)
pub struct Vtx {
    /// C: `frequency` (src/main/io/ledstrip.c:814)
    frequency: u16,
    /// C: `power` (src/main/io/ledstrip.c:815)
    power: u8,
    /// C: `vtxStatus` (src/main/io/ledstrip.c:816)
    status: u32,
    /// C: `showSettings` (src/main/io/ledstrip.c:817)
    show_settings: u8,
    /// C: `lastCheck` (src/main/io/ledstrip.c:818)
    last_check: u16,
    /// C: `blink` (src/main/io/ledstrip.c:819)
    blink: bool,
}

impl Vtx {
    /// C startet mit `power` 255 und `vtxStatus` UINT32_MAX (src/main/io/ledstrip.c:815-816),
    /// nicht bei lauter Null.
    pub fn new() -> Self {
        Self {
            frequency: 0,
            power: 255,
            status: u32::MAX,
            show_settings: 0,
            last_check: 0,
            blink: false,
        }
    }

    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    /// Ohne Videosender (`input.vtx` ist `None`) geschieht nichts, auch `timer` bleibt stehen.
    /// C: applyLedVtxLayer (src/main/io/ledstrip.c:812)
    pub fn apply(
        &mut self,
        update: bool,
        timer: &mut u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        let Some(vtx) = input.vtx else {
            return; // C: vtxCommonDevice() liefert NULL
        };
        if update {
            // keep counter running, so it stays in sync with vtx
            // Wo der Sender nichts meldet, bleiben `power` und `status` stehen,
            // Band und Kanal gelten als 255.
            let (band, channel) = vtx.band_and_channel.unwrap_or((255, 255));
            if let Some(power) = vtx.power_index {
                self.power = power;
            }
            if let Some(status) = vtx.status {
                self.status = status;
            }
            self.frequency = vtx.frequency;

            // check if last vtx values have changed.
            let pit = u32::from(self.status & VTX_STATUS_PIT_MODE != 0);
            let check = (pit
                + (u32::from(self.power) << 1)
                + (u32::from(band) << 4)
                + (u32::from(channel) << 8)) as u16;
            if self.show_settings == 0 && check != self.last_check {
                // display settings for 3 seconds.
                self.show_settings = 15;
            }
            self.last_check = check; // quick way to check if any settings changed.
            if self.show_settings != 0 {
                self.show_settings -= 1;
            }
            self.blink = !self.blink;
            *timer = timer.wrapping_add(hz_to_us(LED_OVERLAY_VTX_RATE_HZ) as u32);
        }

        if self.show_settings != 0 {
            // show settings
            let mut vtx_led_count = 0u8;
            for (i, slot) in strip.iter_mut().enumerate().take(layout.count) {
                if vtx_led_count >= 6 {
                    break;
                }
                if input.led(i).has(overlay::VTX) {
                    let color = if vtx_led_count == 0 {
                        // blink received settings
                        Hsv::new(
                            palette::GREEN.h,
                            palette::GREEN.s,
                            if self.blink { 15 } else { 0 },
                        )
                    } else if vtx_led_count > 0
                        && self.power >= vtx_led_count
                        && (self.status & VTX_STATUS_PIT_MODE) == 0
                    {
                        // show power, blink received settings
                        Hsv::new(
                            palette::ORANGE.h,
                            palette::ORANGE.s,
                            if self.blink { 15 } else { 0 },
                        )
                    } else {
                        // turn rest off
                        palette::BLACK
                    };
                    *slot = color;
                    vtx_led_count += 1;
                }
            }
        } else {
            // calculate the VTX color based on frequency
            let mut color = from_vtx_frequency(self.frequency);
            if self.status & VTX_STATUS_PIT_MODE != 0 {
                color.v = if self.blink { color.v } else { 15 };
                // if getHsvFromVtxFrequency returns a color, blink down to a pale color when in pit mode, but
                // if black is returned,  blink up from off (0,0,0) to pale red (0,0,15)
            }
            apply_mask(
                strip,
                input,
                layout.count,
                overlay_mask(overlay::VTX),
                color,
            );
        }
    }
}

impl Default for Vtx {
    fn default() -> Self {
        Self::new()
    }
}

/// Akku: bei Warnung und jedem anderen Zustand als OK blinkend, sonst dauerhaft an.
/// C: `applyLedBatteryLayer` (src/main/io/ledstrip.c:888)
#[derive(Default)]
pub struct Battery {
    /// C: `flash` (src/main/io/ledstrip.c:890)
    flash: bool,
}

impl Battery {
    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    /// C: applyLedBatteryLayer (src/main/io/ledstrip.c:888)
    pub fn apply(
        &mut self,
        update: bool,
        timer: &mut u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        if update {
            let delay = match input.data.battery.state {
                BATTERY_OK => {
                    self.flash = true;
                    hz_to_us(1)
                }
                BATTERY_WARNING => {
                    self.flash = !self.flash;
                    hz_to_us(2)
                }
                _ => {
                    self.flash = !self.flash;
                    hz_to_us(8)
                }
            };
            *timer = timer.wrapping_add(delay as u32);
        }
        if !self.flash {
            let background = special_color(input.cfg, special::BACKGROUND);
            // C-COMPAT: die Maske `3 << 8` trifft auch LED mit der Funktion 7,
            // weil C jede LED prüft, deren Eintrag sämtliche Maskenbits enthält.
            apply_mask(
                strip,
                input,
                layout.count,
                function_mask(function::BATTERY),
                background,
            );
        }
    }
}

/// Empfang: bei gutem Signal dauerhaft an, sonst blinkend.
/// C: `applyLedRssiLayer` (src/main/io/ledstrip.c:922)
#[derive(Default)]
pub struct Rssi {
    /// C: `flash` (src/main/io/ledstrip.c:924)
    flash: bool,
}

impl Rssi {
    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    /// C: applyLedRssiLayer (src/main/io/ledstrip.c:922)
    pub fn apply(
        &mut self,
        update: bool,
        timer: &mut u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        if update {
            let state = i32::from(input.rssi_percent());
            let delay = if state > 50 {
                self.flash = true;
                hz_to_us(1)
            } else if state > 20 {
                self.flash = !self.flash;
                hz_to_us(2)
            } else {
                self.flash = !self.flash;
                hz_to_us(8)
            };
            *timer = timer.wrapping_add(delay as u32);
        }
        if !self.flash {
            let background = special_color(input.cfg, special::BACKGROUND);
            // C-COMPAT: die Maske `4 << 8` trifft auch LED mit den Funktionen 5, 6 und 7,
            // weil C jede LED prüft, deren Eintrag sämtliche Maskenbits enthält.
            apply_mask(
                strip,
                input,
                layout.count,
                function_mask(function::RSSI),
                background,
            );
        }
    }
}

/// GPS: blinkt die Zahl der Satelliten auf, die Farbe zeigt Fix und Sensor.
/// C: `applyLedGpsLayer` (src/main/io/ledstrip.c:952)
#[derive(Default)]
pub struct Gps {
    /// C: `gpsPauseCounter` (src/main/io/ledstrip.c:955)
    gps_pause_counter: u8,
    /// C: `gpsFlashCounter` (src/main/io/ledstrip.c:960)
    gps_flash_counter: u8,
}

impl Gps {
    /// `update`: Der Zeitpunkt `timer` (µs) ist erreicht; die Schicht stellt ihn weiter.
    /// C: applyLedGpsLayer (src/main/io/ledstrip.c:952)
    pub fn apply(
        &mut self,
        update: bool,
        timer: &mut u32,
        strip: &mut Strip,
        layout: &Layout,
        input: &LedInput,
    ) {
        // C: const uint8_t blinkPauseLength = 4;
        const BLINK_PAUSE_LENGTH: u8 = 4;
        if update {
            if self.gps_pause_counter > 0 {
                self.gps_pause_counter -= 1;
            } else if self.gps_flash_counter >= input.data.gps.num_sat {
                self.gps_flash_counter = 0;
                self.gps_pause_counter = BLINK_PAUSE_LENGTH;
            } else {
                self.gps_flash_counter += 1;
                self.gps_pause_counter = 1;
            }
            *timer = timer.wrapping_add(GPS_TIMER_DELAY_US as u32);
        }

        let gps_color = if input.data.gps.num_sat == 0 || !input.data.has(sensors::GPS) {
            special_color(input.cfg, special::GPS_NO_SATS)
        } else {
            // each interval starts with pause
            let color_on = self.gps_pause_counter == 0;
            if input.data.state(state_flag::GPS_FIX) {
                if color_on {
                    special_color(input.cfg, special::GPS_LOCKED)
                } else {
                    special_color(input.cfg, special::BACKGROUND)
                }
            } else if color_on {
                special_color(input.cfg, special::GPS_NO_LOCK)
            } else {
                special_color(input.cfg, special::GPS_NO_SATS)
            }
        };
        apply_mask(
            strip,
            input,
            layout.count,
            function_mask(function::GPS),
            gps_color,
        );
    }
}
