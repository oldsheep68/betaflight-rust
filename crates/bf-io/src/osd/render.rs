// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd_elements.c
//! Elemente ausgeben: baut die Liste der sichtbaren Elemente auf, zeichnet sie der
//! Reihe nach in einen Zwischenspeicher und gibt die Texte aus. Dazu kommen das
//! Blinken und die Alarme.
//!
//! Eine eigene Hintergrundebene gibt es hier nicht (`backgroundLayerSupported` ist
//! falsch); der Hintergrund eines Elements wird in zwei Schritten mitgezeichnet.
//! Wegpunkte, Karte, Staurohr, Laser und Seriell-Text entfallen; `CORE_TEMPERATURE`
//! und die Rundenzeiten stehen zusätzlich in der Liste, sie fehlen nur im
//! Vergleichsbau (`USE_ADC_INTERNAL` und `USE_GPS_LAP_TIMER` sind dort aus).

use super::format;
use super::warnings::{self, Warnings};
use super::{
    attitude::Attitude, item, labels, link::Link, navigation, overlay::Overlay, power::Power,
    severity, Element, Input, Screen,
};
use crate::data::{sensors, state_flag};

/// C: src/main/config/feature.h (`FEATURE_ESC_SENSOR`)
const FEATURE_ESC_SENSOR: u32 = 1 << 27;

/// C: src/main/io/gps.h:39 (`GPS_MIN_SAT_COUNT`)
const GPS_MIN_SAT_COUNT: u8 = 4;

/// C: src/main/sensors/battery.h:103 (`BATTERY_OK`)
const BATTERY_OK: u8 = 0;

/// C: src/main/osd/osd.h:363 (`ESC_TEMP_ALARM_OFF`)
const ESC_TEMP_ALARM_OFF: u8 = 0;

/// C: src/main/drivers/display.h:52 (`DISPLAYPORT_BLINK`)
const DISPLAYPORT_BLINK: u8 = 0x80;

/// C: src/main/osd/osd.h:67 (`OSD_PROFILE_BITS_POS`)
const OSD_PROFILE_BITS_POS: u16 = 11;
/// C: src/main/osd/osd.h:68 (`OSD_PROFILE_MASK`, `OSD_PROFILE_COUNT` ist 3)
const OSD_PROFILE_MASK: u16 = 0x7 << OSD_PROFILE_BITS_POS;
/// C: src/main/osd/osd.h:84 (`OSD_POSITION_BITS`)
const OSD_POSITION_BITS: u16 = 5;
/// C: src/main/osd/osd.h:85 (`OSD_POSITION_BIT_XHD`)
const OSD_POSITION_BIT_XHD: u16 = 10;
/// C: src/main/osd/osd.h:87 (`OSD_POSITION_XY_MASK`)
const OSD_POSITION_XY_MASK: u16 = (1 << OSD_POSITION_BITS) - 1;
/// C: src/main/osd/osd.h:88 (`OSD_TYPE_MASK`)
const OSD_TYPE_MASK: u16 = 0xC000;

/// C: src/main/osd/osd_elements.c:257 (`OSD_BLINK_FREQUENCY_HZ`)
const OSD_BLINK_FREQUENCY_HZ: u32 = 2;

/// Höchste Zahl aktiver Elemente. C: `activeOsdElementArray[OSD_ITEM_COUNT]`
/// (src/main/osd/osd_elements.c:253); die Liste läuft nie voll (höchstens 89
/// Einträge), ist sie es doch, verfällt der Rest.
const MAX_ACTIVE: usize = 100;

/// Reihenfolge, in der die Elemente gezeichnet werden. C:
/// src/main/osd/osd_elements.c:2116 (`osdElementDisplayOrder`) mit den Schaltern
/// des Vergleichsbaus; `CORE_TEMPERATURE` steht zusätzlich darin.
#[rustfmt::skip]
const DISPLAY_ORDER: &[u8] = &[
    item::MAIN_BATT_VOLTAGE, item::RSSI_VALUE, item::CROSSHAIRS, item::HORIZON_SIDEBARS,
    item::UP_DOWN_REFERENCE, item::ITEM_TIMER_1, item::ITEM_TIMER_2, item::REMAINING_TIME_ESTIMATE,
    item::FLYMODE, item::THROTTLE_POS, item::VTX_CHANNEL, item::CURRENT_DRAW, item::MAH_DRAWN,
    item::WATT_HOURS_DRAWN, item::CRAFT_NAME, item::CUSTOM_MSG0, item::CUSTOM_MSG1, item::CUSTOM_MSG2,
    item::CUSTOM_MSG3, item::ALTITUDE, item::ROLL_PIDS, item::PITCH_PIDS, item::YAW_PIDS,
    item::POWER, item::PIDRATE_PROFILE, item::WARNINGS, item::AVG_CELL_VOLTAGE, item::DEBUG,
    item::DEBUG2, item::PITCH_ANGLE, item::ROLL_ANGLE, item::MAIN_BATT_USAGE, item::DISARMED,
    item::NUMERICAL_HEADING, item::READY_MODE, item::POS_HOLD_READY, item::NUMERICAL_VARIO,
    item::COMPASS_BAR, item::ANTI_GRAVITY, item::LOG_STATUS, item::MOTOR_DIAG, item::FLIP_ARROW,
    item::PILOT_NAME, item::RTC_DATETIME, item::ADJUSTMENT_RANGE, item::CORE_TEMPERATURE,
    item::LINK_QUALITY, item::TX_UPLINK_POWER, item::RSSI_DBM_VALUE, item::RSNR_VALUE,
    item::STICK_OVERLAY_LEFT, item::STICK_OVERLAY_RIGHT, item::RATE_PROFILE_NAME,
    item::PID_PROFILE_NAME, item::BATTERY_PROFILE_NAME, item::PROFILE_NAME, item::RC_CHANNELS,
    item::CAMERA_FRAME, item::TOTAL_FLIGHTS, item::AUX_VALUE, item::SYS_GOGGLE_VOLTAGE,
    item::SYS_VTX_VOLTAGE, item::SYS_BITRATE, item::SYS_DELAY, item::SYS_DISTANCE, item::SYS_LQ,
    item::SYS_GOGGLE_DVR, item::SYS_VTX_DVR, item::SYS_WARNINGS, item::SYS_VTX_TEMP,
    item::SYS_FAN_SPEED,
];

/// C: OSD_X (src/main/osd/osd.h:91)
fn osd_x(pos: u16) -> u8 {
    ((pos & OSD_POSITION_XY_MASK)
        | ((pos & (1 << OSD_POSITION_BIT_XHD)) >> (OSD_POSITION_BIT_XHD - OSD_POSITION_BITS)))
        as u8
}

/// C: OSD_Y (src/main/osd/osd.h:92)
fn osd_y(pos: u16) -> u8 {
    ((pos >> OSD_POSITION_BITS) & OSD_POSITION_XY_MASK) as u8
}

/// C: OSD_TYPE (src/main/osd/osd.h:93)
fn osd_type(pos: u16) -> u8 {
    ((pos & OSD_TYPE_MASK) >> 14) as u8
}

/// Das Bit des gewählten OSD-Profils. C: `setOsdProfile` (src/main/osd/osd.c:304);
/// 0 wird wie dort zu Profil 1, über 3 hinaus schiebt das Bit aus der Maske.
fn profile_bit(osd_profile: u8) -> u16 {
    1u16.checked_shl(u32::from(osd_profile.saturating_sub(1)))
        .unwrap_or(0)
}

/// Hat das Element eine Funktion für den Vordergrund? C: `osdElementDrawFunction[item]`
/// (src/main/osd/osd_elements.c:2230); nur Hintergrund haben `CAMERA_FRAME`,
/// `HORIZON_SIDEBARS`, `CRAFT_NAME` und `PILOT_NAME`, ganz entfallen `LIDAR_DIST`
/// und `CUSTOM_SERIAL_TEXT`.
fn has_foreground(element: u8) -> bool {
    !matches!(
        element,
        item::CAMERA_FRAME
            | item::HORIZON_SIDEBARS
            | item::CRAFT_NAME
            | item::PILOT_NAME
            | item::LIDAR_DIST
            | item::CUSTOM_SERIAL_TEXT
    )
}

/// Hat das Element eine Funktion für den Hintergrund? C: `osdElementBackgroundFunction[item]`
/// (src/main/osd/osd_elements.c:2401)
fn has_background(element: u8) -> bool {
    matches!(
        element,
        item::CAMERA_FRAME
            | item::HORIZON_SIDEBARS
            | item::CRAFT_NAME
            | item::PILOT_NAME
            | item::STICK_OVERLAY_LEFT
            | item::STICK_OVERLAY_RIGHT
    )
}

/// C: IS_SYS_OSD_ELEMENT (src/main/osd/osd_elements.c:283)
fn is_sys(element: u8) -> bool {
    (item::SYS_GOGGLE_VOLTAGE..=item::SYS_FAN_SPEED).contains(&element)
}

/// Alles, was über ein Bild hinaus bestehen bleibt. C: die statischen Variablen
/// von `osd_elements.c` (`activeOsdElementArray`, `activeElementNumber`,
/// `backgroundRendered`, `activeElement`, `displayPending…`, `blinkBits`,
/// `blinkState`) und der Zustand der Zeichenfunktionen.
pub struct Renderer {
    /// C: `activeOsdElementArray`
    active: [u8; MAX_ACTIVE],
    /// C: `activeOsdElementCount`
    count: usize,
    /// C: `activeElementNumber`
    number: usize,
    /// C: `static bool backgroundRendered` in `osdDrawNextActiveElement`
    background_rendered: bool,
    /// C: `activeElement` mit `elementBuff`
    element: Element,
    /// C: `displayPendingForeground`
    pending_foreground: bool,
    /// C: `displayPendingBackground`
    pending_background: bool,
    /// C: `blinkBits`
    blink_bits: [u32; 3],
    /// C: `blinkState`
    blink_state: bool,
    /// Der sichtbare Pieper ist auszulösen. C: `osdSetVisualBeeperState(false)`
    beeper_shown: bool,
    /// Modellname, wie ihn C nach `osdElementWarnings` im Pilot-Konfigurationssatz
    /// stehen hat (`osd_craftname_msgs`); `None`: unverändert.
    craft_name: Option<[u8; 17]>,
    /// C: `batteryEfficiencyFilt` und `motor` in `renderOsdEscRpmOrFreq`
    power: Power,
    /// C: `static int x` in `osdElementArtificialHorizon`
    attitude: Attitude,
    /// C: statische Variablen der Hintergrundfunktionen und `osdElementRcChannels`
    overlay: Overlay,
    /// C: `static bool diversity` in `osdElementRssiDbm`
    link: Link,
    /// C: statische Variablen von `renderOsdWarning`
    warnings: Warnings,
}

impl Renderer {
    /// C: osdElementsInit (src/main/osd/osd_elements.c:2770)
    pub fn new(framerate_hz: u16) -> Self {
        Self {
            active: [0; MAX_ACTIVE],
            count: 0,
            number: 0,
            background_rendered: false,
            element: Element::new(0, 0, 0, 0),
            pending_foreground: false,
            pending_background: false,
            blink_bits: [0; 3],
            // C: `static bool blinkState = true`
            blink_state: true,
            beeper_shown: false,
            craft_name: None,
            power: Power::new(framerate_hz),
            attitude: Attitude::new(),
            overlay: Overlay::new(),
            link: Link::default(),
            warnings: Warnings::new(),
        }
    }

    /// C: osdAddActiveElement (src/main/osd/osd_elements.c:2412).
    /// Sichtbar ist ein Element, wenn in seiner Lage das Bit des gewählten
    /// OSD-Profils gesetzt ist. C: `osdElementVisible` (src/main/osd/osd.c:1699)
    fn add_active(&mut self, positions: &[u16; item::COUNT], profile: u16, element: u8) {
        let Some(&pos) = positions.get(usize::from(element)) else {
            return;
        };
        if ((pos & OSD_PROFILE_MASK) >> OSD_PROFILE_BITS_POS) & profile == 0 {
            return;
        }
        // Ist die Liste voll, verfällt der Rest.
        if self.count >= MAX_ACTIVE {
            return;
        }
        if let Some(slot) = self.active.get_mut(self.count) {
            *slot = element;
            self.count += 1;
        }
    }

    /// Liste der sichtbaren Elemente neu aufbauen. `positions` ist
    /// `OsdElementConfig::item_pos`. C: osdAddActiveElements
    /// (src/main/osd/osd_elements.c:2422)
    pub fn set_active(&mut self, positions: &[u16; item::COUNT], input: &Input) {
        self.count = 0;
        let profile = profile_bit(input.values.osd_profile);
        let d = input.data;

        if d.has(sensors::ACC) {
            self.add_active(positions, profile, item::ARTIFICIAL_HORIZON);
            self.add_active(positions, profile, item::G_FORCE);
            self.add_active(positions, profile, item::UP_DOWN_REFERENCE);
        }
        for &element in DISPLAY_ORDER {
            self.add_active(positions, profile, element);
        }
        if d.has(sensors::GPS) {
            for element in [
                item::GPS_SATS,
                item::GPS_SPEED,
                item::GPS_LAT,
                item::GPS_LON,
                item::HOME_DIST,
                item::HOME_DIR,
                item::FLIGHT_DIST,
                item::EFFICIENCY,
            ] {
                self.add_active(positions, profile, element);
            }
        }
        if d.feature(FEATURE_ESC_SENSOR) || input.values.dshot_enabled != 0 {
            for element in [item::ESC_TMP, item::ESC_RPM, item::ESC_RPM_FREQ] {
                self.add_active(positions, profile, element);
            }
        }
        if d.has(sensors::GPS) {
            // Die Rundenzeiten fehlt im Vergleichsbau (`USE_GPS_LAP_TIMER` ist aus).
            for element in [
                item::GPS_LAP_TIME_CURRENT,
                item::GPS_LAP_TIME_PREVIOUS,
                item::GPS_LAP_TIME_BEST3,
            ] {
                self.add_active(positions, profile, element);
            }
        }
        self.add_active(positions, profile, item::TOTAL_FLIGHTS);
    }

    /// Die sichtbaren Elemente in der Reihenfolge des Bildes.
    pub fn active(&self) -> &[u8] {
        self.active.get(..self.count).unwrap_or(&[])
    }

    /// Platz des nächsten Elements in [`Renderer::active`].
    ///
    /// C: src/main/osd/osd_elements.c:2578 (`osdGetActiveElement`)
    pub fn number(&self) -> usize {
        self.number
    }

    /// C: SET_BLINK und CLR_BLINK (src/main/osd/osd_elements.c:260)
    fn set_blink(&mut self, element: u8, on: bool) {
        let Some(word) = self.blink_bits.get_mut(usize::from(element) / 32) else {
            return;
        };
        let mask = 1u32 << (element % 32);
        if on {
            *word |= mask;
        } else {
            *word &= !mask;
        }
    }

    /// Das Blinken-Bit des Elements. C: IS_BLINK (src/main/osd/osd_elements.c:262)
    pub fn blinks(&self, element: u8) -> bool {
        self.blink_bits
            .get(usize::from(element) / 32)
            .is_some_and(|word| word >> (element % 32) & 1 != 0)
    }

    /// Schreibt die direkt gesetzten Zeichen sofort an den Bildschirm, wie
    /// `osdDisplayWriteChar` (src/main/osd/osd_elements.c:296): mit Stufe 0 und
    /// dem Blinkbit des Elements.
    fn write_cells(&self, screen: &mut dyn Screen, element: u8) {
        let attr = if self.blinks(element) {
            DISPLAYPORT_BLINK
        } else {
            severity::NORMAL
        };
        for cell in self.element.cells.iter().flatten() {
            // C: `displayWrite` lässt einen leeren Text weg
            if cell.c != 0 {
                screen.write(cell.x, cell.y, attr, &[cell.c]);
            }
        }
    }

    /// Übernimmt `e.blink` nach dem Zeichnen in die Blinken-Bits.
    fn apply_blink(&mut self, element: u8) {
        if let Some(on) = self.element.blink {
            self.set_blink(element, on);
        }
    }

    /// C: osdDrawSingleElement (src/main/osd/osd_elements.c:2489).
    /// `true`: Das Element ist fertig und das nächste kommt dran.
    fn draw_foreground(
        &mut self,
        screen: &mut dyn Screen,
        positions: &[u16; item::COUNT],
        element: u8,
        input: &Input,
    ) -> bool {
        // By default mark the element as rendered in case it's in the off blink state
        self.element.rendered = true;
        if !has_foreground(element) {
            // Element has no drawing function
            return true;
        }
        let Some(&pos) = positions.get(usize::from(element)) else {
            return true;
        };
        let (x, y) = (osd_x(pos), osd_y(pos));
        // `displayExtended` ist hier immer falsch.
        if !screen.device_blink() && self.blinks(element) && self.blink_state {
            return true;
        }
        self.element = Element::new(element, osd_type(pos), x, y);
        if is_sys(element) {
            // C: `displaySys`, die Systemangaben zeichnet das Gerät selbst
            screen.system(x, y, element - item::SYS_GOGGLE_VOLTAGE);
            return self.element.rendered;
        }
        self.attitude.draw(&mut self.element, input);
        self.power.draw(&mut self.element, input);
        navigation::draw(&mut self.element, input);
        self.overlay.draw(&mut self.element, input);
        labels::draw(&mut self.element, input);
        self.link.draw(&mut self.element, input);
        if element == item::WARNINGS {
            // C: osdElementWarnings (src/main/osd/osd_elements.c:2046)
            if self.warnings.draw(&mut self.element, input) {
                // C: osdSetVisualBeeperState(false) in renderOsdWarning
                self.beeper_shown = true;
            }
            // C: zweiter Teil von osdElementWarnings (`USE_CRAFTNAME_MSGS`): der
            // Text landet auch im Modellnamen des Pilot-Konfigurationssatzes.
            if let Some(name) = warnings::craft_name(&mut self.element, input, self.blink_state) {
                // C: `strncpy(pilotConfigMutable()->craftName, element->buff, MAX_NAME_LENGTH - 1)`
                let mut field = self.craft_name.unwrap_or(input.pilot.craftName);
                field[..15].copy_from_slice(&name);
                self.craft_name = Some(field);
            }
        }
        self.write_cells(screen, element);
        self.apply_blink(element);
        if self.element.draw {
            self.pending_foreground = true;
        }
        self.element.rendered
    }

    /// C: osdDrawSingleElementBackground (src/main/osd/osd_elements.c:2535)
    fn draw_background(
        &mut self,
        screen: &mut dyn Screen,
        positions: &[u16; item::COUNT],
        element: u8,
        input: &Input,
    ) -> bool {
        if !has_background(element) {
            // Element has no background drawing function
            return true;
        }
        let Some(&pos) = positions.get(usize::from(element)) else {
            return true;
        };
        let (x, y) = (osd_x(pos), osd_y(pos));
        self.element = Element::new(element, osd_type(pos), x, y);
        match element {
            item::CAMERA_FRAME
            | item::HORIZON_SIDEBARS
            | item::STICK_OVERLAY_LEFT
            | item::STICK_OVERLAY_RIGHT => self.overlay.background(&mut self.element, input),
            item::CRAFT_NAME => {
                // C liest `pilotConfig()->craftName`, den `osdElementWarnings`
                // mit `osd_craftname_msgs` überschrieben haben kann.
                if let Some(field) = self.craft_name {
                    let mut pilot = *input.pilot;
                    pilot.craftName = field;
                    let overridden = Input {
                        pilot: &pilot,
                        data: input.data,
                        cfg: input.cfg,
                        values: input.values,
                        lap: input.lap,
                        vtx: input.vtx,
                        pid: input.pid,
                    };
                    labels::background(&mut self.element, &overridden);
                } else {
                    labels::background(&mut self.element, input);
                }
            }
            item::PILOT_NAME => labels::background(&mut self.element, input),
            _ => {}
        }
        self.write_cells(screen, element);
        self.apply_blink(element);
        if self.element.draw {
            self.pending_background = true;
        }
        self.element.rendered
    }

    /// Zeichnet das nächste Element in den Zwischenspeicher. `false`: Das Bild
    /// ist fertig. C: osdDrawNextActiveElement (src/main/osd/osd_elements.c:2625)
    pub fn draw_next(
        &mut self,
        screen: &mut dyn Screen,
        positions: &[u16; item::COUNT],
        input: &Input,
    ) -> bool {
        if self.number >= self.count {
            self.number = 0;
            return false;
        }
        let Some(&element) = self.active.get(self.number) else {
            self.number = 0;
            return false;
        };
        // Wenn es keine eigene Hintergrundebene gibt, kommt der statische
        // Anteil des Elements zuerst dran.
        if has_background(element) && !self.background_rendered {
            self.background_rendered = self.draw_background(screen, positions, element, input);
            // After the background always come back to check for foreground
            return true;
        }
        // Only advance to the next element if rendering is complete
        if self.draw_foreground(screen, positions, element, input) {
            // Prepare to render the background of the next element
            self.background_rendered = false;
            self.number += 1;
            if self.number >= self.count {
                self.number = 0;
                return false;
            }
        }
        true
    }

    /// Ein Text wartet auf die Ausgabe. C: osdIsRenderPending
    /// (src/main/osd/osd_elements.c:2573)
    pub fn pending(&self) -> bool {
        self.pending_foreground || self.pending_background
    }

    /// Schreibt den wartenden Text an den Bildschirm, wie `osdDisplayWrite`
    /// (src/main/osd/osd_elements.c:287): mit der Stufe des Elements und dem
    /// Blinkbit; ein leerer Text entfällt.
    fn write_text(&mut self, screen: &mut dyn Screen) {
        let element = self.element.item;
        let blink = if self.blinks(element) {
            DISPLAYPORT_BLINK
        } else {
            0
        };
        let attr = self.element.attr | blink;
        let x = self.element.x.wrapping_add(self.element.dx);
        let y = self.element.y.wrapping_add(self.element.dy);
        if !self.element.text.is_empty() {
            screen.write(x, y, attr, self.element.text.as_bytes());
        }
        // C: `activeElement.buff[0] = '\0'`
        self.element.text.clear();
    }

    /// Gibt den Text aus. C: osdDisplayActiveElement
    /// (src/main/osd/osd_elements.c:2589)
    pub fn display(&mut self, screen: &mut dyn Screen) -> bool {
        if self.number >= self.count {
            return false;
        }
        // If there's a previously drawn background string to be displayed, do that
        if self.pending_background {
            self.write_text(screen);
            self.pending_background = false;
            return self.pending_foreground;
        }
        // If there's a previously drawn foreground string to be displayed, do that
        if self.pending_foreground {
            self.write_text(screen);
            self.pending_foreground = false;
        }
        false
    }

    /// C: osdSyncBlink (src/main/osd/osd_elements.c:2777)
    pub fn sync_blink(&mut self, now_us: u32) {
        let period = 1_000_000 / OSD_BLINK_FREQUENCY_HZ;
        self.blink_state = (now_us % period) < (period >> 1);
    }

    /// C: osdResetAlarms (src/main/osd/osd_elements.c:2784)
    pub fn reset_alarms(&mut self) {
        self.blink_bits = [0; 3];
    }

    /// C: osdUpdateAlarms (src/main/osd/osd_elements.c:2789)
    pub fn update_alarms(&mut self, input: &Input) {
        let d = input.data;
        let cfg = input.cfg;
        let v = input.values;

        // C weist einem int32_t den float von `osdGetMetersToSelectedUnit(...) / 100` zu
        let alt = (format::meters(input, d.altitude_cm) / 100.0) as i32;

        self.set_blink(item::RSSI_VALUE, input.rssi_percent() < cfg.rssi_alarm);
        self.set_blink(item::RSSI_DBM_VALUE, v.rssi_dbm < cfg.rssi_dbm_alarm);
        self.set_blink(
            item::LINK_QUALITY,
            v.link_quality_percent < cfg.link_quality_alarm,
        );

        let battery_ok = d.battery.state == BATTERY_OK;
        self.set_blink(item::MAIN_BATT_VOLTAGE, !battery_ok);
        self.set_blink(item::AVG_CELL_VOLTAGE, !battery_ok);

        self.set_blink(
            item::GPS_SATS,
            !d.state(state_flag::GPS_FIX)
                || d.gps.num_sat < GPS_MIN_SAT_COUNT
                || (d.gps.num_sat < v.min_sats && v.rescue_configured != 0),
        );

        for (i, timer) in cfg.timers.iter().enumerate() {
            let source = (timer & 0x0F) as u8; // C: OSD_TIMER_SRC(timer)
            let time = format::timer_value(input, source);
            // C-FIX(F-077): C rechnet `OSD_TIMER_ALARM(timer) * 60000000` in
            // 32 Bit, ab 72 Minuten läuft das Produkt über. Hier in 64 Bit.
            let alarm_time = u64::from((timer >> 8) & 0xFF) * 60_000_000;
            let alarm = alarm_time != 0 && u64::from(time) >= alarm_time;
            self.set_blink(item::ITEM_TIMER_1 + i as u8, alarm);
        }

        let capacity_alarm = input.capacity_alarm();
        let over_cap = capacity_alarm > 0 && d.battery.mah_drawn >= i32::from(capacity_alarm);
        self.set_blink(item::MAH_DRAWN, over_cap);
        self.set_blink(item::REMAINING_TIME_ESTIMATE, over_cap);
        self.set_blink(
            item::MAIN_BATT_USAGE,
            over_cap || (capacity_alarm == 0 && !battery_ok),
        );

        self.set_blink(item::ALTITUDE, alt >= i32::from(cfg.alt_alarm) && d.armed());

        let home_dist = d.has(sensors::GPS)
            && d.armed()
            && d.state(state_flag::GPS_FIX)
            && d.state(state_flag::GPS_FIX_HOME)
            && cfg.distance_alarm != 0
            && i32::from(d.gps.distance_to_home) >= i32::from(cfg.distance_alarm);
        self.set_blink(item::HOME_DIST, home_dist);

        // C: `blink` über die Regler; bei `FEATURE_ESC_SENSOR` genügt der
        // Sammelwert, sonst wird jeder Regler über DShot-Telemetrie geprüft.
        let mut blink = false;
        if d.feature(FEATURE_ESC_SENSOR) {
            blink = cfg.esc_temp_alarm != ESC_TEMP_ALARM_OFF
                && d.esc.combined.temperature >= cfg.esc_temp_alarm;
        } else if cfg.esc_temp_alarm != ESC_TEMP_ALARM_OFF {
            for k in 0..usize::from(d.motor_count) {
                let Some(dshot) = v.dshot.get(k) else {
                    break;
                };
                blink = dshot.has_temperature != 0 && dshot.temperature >= cfg.esc_temp_alarm;
                if blink {
                    break;
                }
            }
        }
        self.set_blink(item::ESC_TMP, blink);
    }

    /// `true` seit der letzten Abfrage: sichtbaren Pieper ausschalten
    pub fn take_beeper_shown(&mut self) -> bool {
        core::mem::take(&mut self.beeper_shown)
    }
}
