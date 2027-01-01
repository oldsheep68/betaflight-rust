// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/osd/osd.c
//! Alles, was das OSD ausser den Elementen zeigt: Startbild mit Logo, `ARMED`
//! beim Scharfschalten und die Statistik nach dem Flug, dazu die Zeiten, die
//! einige Elemente anzeigen (`osdFlyTime`, `osdLaunchTime`, `osdGForce`,
//! `osdAuxValue`).
//!
//! Wie in C gehört der Zustand dem Aufrufer ([`Session`]); die statischen
//! Variablen von `osd.c` sind ihre Felder. Eine eigene Hintergrundebene gibt es
//! nicht (`backgroundLayerSupported` ist falsch), das Laden der Elemente und das
//! Zurücksetzen der Alarme macht der Aufrufer.

use super::labels;
use super::stats::{self, Stats};
use super::{item, severity, stat, symbol, Display, Input, Text, Totals, Values};
use crate::data::{arming_flag, sensors};
use bf_common::maths::scale_rangef;

/// C: src/main/osd/osd.c:153 (`REFRESH_1S`)
const REFRESH_1S: u32 = 1_000_000;

/// C: src/main/osd/osd.c:122 (`OSD_LOGO_ROWS`)
const OSD_LOGO_ROWS: u8 = 4;
/// C: src/main/osd/osd.c:123 (`OSD_LOGO_COLS`)
const OSD_LOGO_COLS: u8 = 24;

/// C: src/main/osd/osd.c:137 (`OSD_STICK_DEFLECTION`)
const STICK_DEFLECTION: f32 = 0.5;

/// C: src/main/fc/rc_modes.h (`boxId_e`): `BOXOSD`
const BOX_OSD: u8 = 18;
/// C: src/main/fc/rc_modes.h (`boxId_e`): `BOXCRASHFLIP`
const BOX_CRASHFLIP: u8 = 31;

/// C: src/main/fc/runtime_config.h:48 (`ARMING_DISABLED_RUNAWAY_TAKEOFF`)
const ARMING_DISABLED_RUNAWAY_TAKEOFF: u32 = 1 << 5;
/// C: src/main/fc/runtime_config.h:49 (`ARMING_DISABLED_CRASH_DETECTED`)
const ARMING_DISABLED_CRASH_DETECTED: u32 = 1 << 6;

/// C: src/main/rx/rx.h:83 (`NON_AUX_CHANNEL_COUNT`)
const NON_AUX_CHANNEL_COUNT: u8 = 4;
/// C: src/main/rx/rx.h:38 (`NORMALISED_RANGE_MIN`)
const NORMALISED_RANGE_MIN: f32 = -1.0;
/// C: src/main/rx/rx.h:39 (`NORMALISED_RANGE_MAX`)
const NORMALISED_RANGE_MAX: f32 = 1.0;

/// C: src/main/osd/osd.h:67 (`OSD_PROFILE_BITS_POS`)
const OSD_PROFILE_BITS_POS: u16 = 11;
/// C: src/main/osd/osd.h:68 (`OSD_PROFILE_MASK`, `OSD_PROFILE_COUNT` ist 3)
const OSD_PROFILE_MASK: u16 = 0x7 << OSD_PROFILE_BITS_POS;

/// C: src/main/osd/osd_warnings.c:73 (`CRASHFLIP_WARNING`)
const CRASHFLIP_WARNING: &[u8] = b">CRASH FLIP<";
/// C: src/main/cms/cms.h:59 (`CMS_STARTUP_HELP_TEXT1`)
const CMS_STARTUP_HELP_TEXT1: &[u8] = b"MENU:THR MID";
/// C: src/main/cms/cms.h:60 (`CMS_STARTUP_HELP_TEXT2`)
const CMS_STARTUP_HELP_TEXT2: &[u8] = b"+ YAW LEFT";
/// C: src/main/cms/cms.h:61 (`CMS_STARTUP_HELP_TEXT3`)
const CMS_STARTUP_HELP_TEXT3: &[u8] = b"+ PITCH UP";

/// Phase von `osdRefreshStats`. C: `osdRefreshStatsPhase_e` (src/main/osd/osd.c:1186)
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// C: `INITIAL_CLEAR_SCREEN`
    InitialClear,
    /// C: `COUNT_STATS`
    Count,
    /// C: `CLEAR_SCREEN`
    Clear,
    /// C: `RENDER_STATS`
    Render,
}

/// Das Bit des gewählten OSD-Profils. C: `setOsdProfile` (src/main/osd/osd.c:304);
/// 0 wird wie dort zu Profil 1, über 3 hinaus schiebt das Bit aus der Maske.
fn profile_bit(osd_profile: u8) -> u16 {
    1u16.checked_shl(u32::from(osd_profile.saturating_sub(1)))
        .unwrap_or(0)
}

/// Ist das Element in der gewählten Profil-Ebene sichtbar? C: `VISIBLE` mit
/// `osdElementVisible` (src/main/osd/osd.c:1698), wie in `render`.
fn visible(positions: &[u16; item::COUNT], element: u8, input: &Input) -> bool {
    let Some(&pos) = positions.get(usize::from(element)) else {
        return false;
    };
    ((pos & OSD_PROFILE_MASK) >> OSD_PROFILE_BITS_POS) & profile_bit(input.values.osd_profile) != 0
}

/// Ist die Statistik-Zeile eingeschaltet? C: `osdStatGetState` (src/main/osd/osd.c:284)
fn stat_enabled(input: &Input, s: u8) -> bool {
    input.cfg.enabled_stats & (1u32 << s) != 0
}

/// C: `constrainf` (src/main/common/maths.h:185). Steht bisher nicht in
/// `bf_common::maths`, darum hier nachgebildet.
fn constrain_f(amt: f32, low: f32, high: f32) -> f32 {
    if amt < low {
        low
    } else if amt > high {
        high
    } else {
        amt
    }
}

/// Schreibt einen Text, wie `displayWrite` (src/main/drivers/display.c:95): ein
/// leerer Text entfällt, ohne den Bildschirm zu berühren.
fn write_text(screen: &mut dyn Display, x: u8, y: u8, text: &[u8]) {
    if !text.is_empty() {
        screen.write(x, y, severity::NORMAL, text);
    }
}

/// Alles, was über ein Bild hinaus bestehen bleibt. C: die statischen Variablen
/// von `osd.c` (`armState`, `osdFlyTime`, `osdLaunchTime`, `osdGForce`,
/// `osdAuxValue`, `stats`, `resumeRefreshAt`, `suppressStatsDisplay`,
/// `osdStatsEnabled`, `osdStatsVisible`, `osdStatsRenderingState`, die Phase von
/// `osdRefreshStats` und die statischen Variablen in `osdProcessStats1`).
pub struct Session {
    /// C: `armState`
    arm_state: bool,
    /// C: `osdFlyTime`
    fly_time_us: u32,
    /// C: `osdLaunchTime`
    launch_time_us: u32,
    /// C: `osdGForce`
    g_force: f32,
    /// C: `osdAuxValue`
    aux_value: u16,
    /// C: `stats`
    stats: Stats,
    /// C: `resumeRefreshAt`; `None` entspricht 0 (keine Pause)
    resume_refresh_at: Option<u32>,
    /// C: `suppressStatsDisplay`
    suppress_stats_display: bool,
    /// C: `osdStatsEnabled`
    stats_enabled: bool,
    /// C: `osdStatsVisible`
    stats_visible: bool,
    /// C: `static timeUs_t lastTimeUs` in `osdProcessStats1`
    last_time_us: u32,
    /// C: `static timeUs_t osdStatsRefreshTimeUs` in `osdProcessStats1`;
    /// `None` entspricht 0, ein erster Aufruf ist immer fällig (C-FIX(F-082))
    stats_refresh_time_us: Option<u32>,
    /// C: `static timeUs_t osdAuxRefreshTimeUs` in `osdProcessStats1`;
    /// `None` entspricht 0, ein erster Aufruf ist immer fällig (C-FIX(F-082))
    aux_refresh_time_us: Option<u32>,
    /// C: `osdStatsRenderingState.row`
    stats_row: u8,
    /// C: `osdStatsRenderingState.index`
    stats_index: u8,
    /// C: `osdStatsRenderingState.rowCount`
    stats_row_count: u8,
    /// C: `static osdRefreshStatsPhase_e phase` in `osdRefreshStats`
    phase: Phase,
}

impl Session {
    /// Neuer Ablauf; `armed` ist der Zustand beim Start. C: die Initialisierung
    /// der statischen Variablen und `armState = ARMING_FLAG(ARMED)` in
    /// `osdCompleteInitialization` (src/main/osd/osd.c:524)
    pub fn new(armed: bool) -> Self {
        Self {
            arm_state: armed,
            fly_time_us: 0,
            launch_time_us: 0,
            g_force: 0.0,
            aux_value: 0,
            stats: Stats::default(),
            resume_refresh_at: None,
            suppress_stats_display: false,
            stats_enabled: false,
            stats_visible: false,
            last_time_us: 0,
            stats_refresh_time_us: None,
            aux_refresh_time_us: None,
            stats_row: 0,
            stats_index: 0,
            stats_row_count: 0,
            phase: Phase::InitialClear,
        }
    }

    /// Logo, Version, Hilfe zum Menü, Datum; danach 4 s Pause. Das Laden der
    /// Elemente und das Zurücksetzen der Alarme macht der Aufrufer.
    /// C: src/main/osd/osd.c:519 (`osdCompleteInitialization`)
    pub fn start_screen(
        &mut self,
        screen: &mut dyn Display,
        input: &Input,
        version: &str,
        now_us: u32,
    ) {
        let (cols, rows) = screen.size();
        let mid_row = rows / 2;
        let mid_col = cols / 2;

        // C: displayBeginTransaction, displayClearScreen(DISPLAY_CLEAR_WAIT);
        // die Hintergrundebene gibt es hier nicht.
        screen.begin();
        screen.clear(true);

        // Display betaflight logo
        self.draw_logo(
            screen,
            i32::from(mid_col) - i32::from(OSD_LOGO_COLS) / 2,
            i32::from(mid_row) - 5,
            severity::NORMAL,
        );

        // C: tfp_sprintf("V%s", FC_VERSION_STRING), danach Grossbuchstaben;
        // die Länge zählt das abschliessende NUL mit.
        let mut text = Text::new();
        text.push(b'V');
        text.push_upper(version.as_bytes());
        let version_str_len = text.len() + 1;
        let x = (i32::from(mid_col) + 12 - version_str_len as i32) as u8;
        write_text(screen, x, mid_row, text.as_bytes());

        // C: USE_CMS ist im Vergleichsbau eingeschaltet
        write_text(
            screen,
            mid_col.wrapping_sub(8),
            mid_row.wrapping_add(2),
            CMS_STARTUP_HELP_TEXT1,
        );
        write_text(
            screen,
            mid_col.wrapping_sub(4),
            mid_row.wrapping_add(3),
            CMS_STARTUP_HELP_TEXT2,
        );
        write_text(
            screen,
            mid_col.wrapping_sub(4),
            mid_row.wrapping_add(4),
            CMS_STARTUP_HELP_TEXT3,
        );

        // C-FIX(F-080): das Datum hängt in C von der Darstellung des zuletzt
        // gezeichneten Elements ab; hier ist es immer die Darstellung 0.
        let mut date = Text::new();
        if labels::clock(&mut date, &input.values.clock, 0) {
            write_text(
                screen,
                mid_col.wrapping_sub(10),
                mid_row.wrapping_add(6),
                date.as_bytes(),
            );
        }

        self.resume_refresh_at = Some(now_us.wrapping_add(4 * REFRESH_1S));
    }

    /// Logo aus der Schrift zeichnen. C: src/main/osd/osd.c:502 (`osdDrawLogo`)
    fn draw_logo(&self, screen: &mut dyn Display, x: i32, y: i32, attr: u8) {
        // C: displayWriteLogo; kann das Gerät das Logo selbst, ist hier Schluss.
        if screen.logo() {
            return;
        }
        let x0 = x as u8;
        let y0 = y as u8;
        let mut font: u16 = u16::from(symbol::LOGO_START);
        for row in 0..OSD_LOGO_ROWS {
            for column in 0..OSD_LOGO_COLS {
                if font <= u16::from(symbol::END_OF_FONT) {
                    // C: displayWriteChar, jedes Zeichen ein eigener Aufruf
                    screen.write(
                        x0.wrapping_add(column),
                        y0.wrapping_add(row),
                        attr,
                        &[font as u8],
                    );
                    font += 1;
                }
            }
        }
    }

    /// `ARMED` beim Scharfschalten, mit Logo je nach Einstellung; zurück kommt
    /// die Dauer der Pause. C: src/main/osd/osd.c:1233 (`osdShowArmed`)
    fn show_armed(&mut self, screen: &mut dyn Display, input: &Input) -> i32 {
        let (cols, rows) = screen.size();
        let mid_row = rows / 2;
        let mid_col = cols / 2;

        screen.clear(true); // C: DISPLAY_CLEAR_WAIT

        let ret = if input.cfg.logo_on_arming == 1 // C: OSD_LOGO_ARMING_ON
            || (input.cfg.logo_on_arming == 2 // C: OSD_LOGO_ARMING_FIRST
                && input.data.arming_flags & arming_flag::WAS_EVER_ARMED == 0)
        {
            self.draw_logo(
                screen,
                i32::from(mid_col) - i32::from(OSD_LOGO_COLS) / 2,
                i32::from(mid_row) - 5,
                input.cfg.arming_logo,
            );
            // C: Umrechnung in Mikrosekunden
            i32::from(input.cfg.logo_on_arming_duration) * 100 * 1000
        } else {
            (REFRESH_1S / 2) as i32
        };
        // C: strlen("ARMED") / 2 = 2
        write_text(screen, mid_col.wrapping_sub(2), mid_row, b"ARMED");

        if input.values.crash_flip != 0 {
            // C: strlen(CRASHFLIP_WARNING) / 2 = 6
            write_text(
                screen,
                mid_col.wrapping_sub((CRASHFLIP_WARNING.len() / 2) as u8),
                mid_row.wrapping_add(1),
                CRASHFLIP_WARNING,
            );
        }
        ret
    }

    /// Ein Schritt des Ablaufs; `true`: Die Statistik muss neu gezeichnet werden.
    /// C: src/main/osd/osd.c:1261 (`osdProcessStats1`)
    pub fn step1(
        &mut self,
        screen: &mut dyn Display,
        positions: &[u16; item::COUNT],
        input: &Input,
        totals: &Totals,
        now_us: u32,
    ) -> bool {
        let mut refresh_stats_required = false;
        let armed = input.data.armed();

        // Scharf/entschärft Wechsel erkennen
        if self.arm_state != armed {
            if armed {
                self.stats_enabled = false;
                self.stats_visible = false;
                // C: osdResetStats
                self.stats.reset(input.values.link_source);
                let show = self.show_armed(screen, input);
                self.resume_refresh_at = Some((show as u32).wrapping_add(now_us));
            } else if input.cfg.enabled_stats != 0 // C: isSomeStatEnabled
                && !self.suppress_stats_display
                && input.data.failsafe_active == 0
                && (input.data.arming_disable_flags
                    & (ARMING_DISABLED_RUNAWAY_TAKEOFF | ARMING_DISABLED_CRASH_DETECTED)
                    == 0
                    || !visible(positions, item::WARNINGS, input))
            {
                // Statistik unterdrücken, wenn Runaway Takeoff das Entschärfen
                // ausgelöst hat und das WARNINGS-Element sichtbar ist
                self.stats_enabled = true;
                self.resume_refresh_at = Some(now_us.wrapping_add(60 * REFRESH_1S));
                // C: stats.end_voltage = getStatsVoltage()
                self.stats.end_voltage = stats::voltage(input);
                // C: osdRenderStatsReset
                self.render_stats_reset();
            }
            self.arm_state = armed;
        }

        if armed {
            // C: osdUpdateStats; osdGForce ist der zuletzt in step3 berechnete Wert
            self.stats.update(input, totals, self.g_force);
            // C: cmpTimeUs(currentTimeUs, lastTimeUs)
            let delta_t = now_us.wrapping_sub(self.last_time_us) as i32;
            self.fly_time_us = self.fly_time_us.wrapping_add(delta_t as u32);
            self.stats.armed_time_us = self.stats.armed_time_us.wrapping_add(delta_t as u32);
            // C: USE_LAUNCH_CONTROL ist im Vergleichsbau eingeschaltet
            if input.values.launch_control == 0 {
                self.launch_time_us = self.launch_time_us.wrapping_add(delta_t as u32);
            } else {
                self.launch_time_us = 0;
            }
        } else if self.stats_enabled {
            // Statistik je nach Stellung des OSD-Schalters zeigen oder verbergen
            if screen.grabbed() {
                self.stats_enabled = false;
                self.resume_refresh_at = None;
                self.stats.armed_time_us = 0;
            } else if input.data.active(BOX_OSD) && self.stats_visible {
                self.stats_visible = false;
                screen.clear(false); // C: DISPLAY_CLEAR_NONE
            } else if !input.data.active(BOX_OSD) {
                if !self.stats_visible {
                    self.stats_visible = true;
                    // C: osdStatsRefreshTimeUs = 0
                    self.stats_refresh_time_us = None;
                }
                // C-FIX(F-082): Vergleich über die Differenz mit Vorzeichen
                let due = match self.stats_refresh_time_us {
                    None => true,
                    Some(t) => now_us.wrapping_sub(t) as i32 >= 0,
                };
                if due {
                    self.stats_refresh_time_us = Some(now_us.wrapping_add(REFRESH_1S));
                    refresh_stats_required = true;
                }
            }
        }

        if visible(positions, item::AUX_VALUE, input) {
            // C: aux channel start after main channels
            let aux_channel = input
                .cfg
                .aux_channel
                .wrapping_add(NON_AUX_CHANNEL_COUNT - 1);
            // C-FIX(F-082): Vergleich über die Differenz mit Vorzeichen; C vergleicht
            // dort streng grösser.
            let due = match self.aux_refresh_time_us {
                None => true,
                Some(t) => now_us.wrapping_sub(t) as i32 > 0,
            };
            if due {
                let channel = constrain_f(
                    input.channel(aux_channel),
                    NORMALISED_RANGE_MIN,
                    NORMALISED_RANGE_MAX,
                );
                self.aux_value = scale_rangef(
                    channel,
                    NORMALISED_RANGE_MIN,
                    NORMALISED_RANGE_MAX,
                    0.0,
                    f32::from(input.cfg.aux_scale),
                ) as u16;
                self.aux_refresh_time_us = Some(now_us.wrapping_add(REFRESH_1S));
            }
        }

        self.last_time_us = now_us;

        refresh_stats_required
    }

    /// Setzt den Zeilenzähler der Statistik zurück, damit er neu bestimmt wird.
    /// C: src/main/osd/osd.c:1110 (`osdRenderStatsReset`)
    fn render_stats_reset(&mut self) {
        self.stats_row_count = 0;
    }

    /// Beginnt das Zeichnen der Statistik von vorn.
    /// C: src/main/osd/osd.c:1116 (`osdRenderStatsBegin`)
    fn render_stats_begin(&mut self) {
        self.stats_row = 0;
        self.stats_index = 0;
    }

    /// Zeichnet die nächste Zeile der Statistik; `true`: alles gezeichnet.
    /// C: src/main/osd/osd.c:1122 (`osdRenderStatsContinue`)
    fn render_stats_continue(
        &mut self,
        screen: &mut dyn Display,
        input: &Input,
        totals: &Totals,
    ) -> bool {
        let (cols, rows) = screen.size();
        let mid_col = cols / 2;

        if self.stats_row == 0 {
            let mut display_label = false;

            // Ist rowCount 0, läuft gerade die erste Analyse der aktiven Zeilen
            if self.stats_row_count > 0 {
                let available_rows = i32::from(rows);
                let mut display_rows = i32::from(self.stats_row_count).min(available_rows);
                if i32::from(self.stats_row_count) < available_rows {
                    display_label = true;
                    display_rows += 1;
                }
                // Die Statistik senkrecht zentrieren
                self.stats_row = ((available_rows - display_rows) / 2) as u8;
            }

            if display_label {
                // C: strlen("--- STATS ---") / 2 = 6
                write_text(
                    screen,
                    mid_col.wrapping_sub(6),
                    self.stats_row,
                    b"--- STATS ---",
                );
                self.stats_row = self.stats_row.wrapping_add(1);
                return false;
            }
        }

        let mut rendered_stat = false;

        while usize::from(self.stats_index) < stat::COUNT {
            let index = self.stats_index;
            // Für den nächsten Aufruf vorbereiten
            self.stats_index = self.stats_index.wrapping_add(1);

            // Nach etwas zu Zeichnendem suchen
            let Some(&s) = stat::ORDER.get(usize::from(index)) else {
                break;
            };
            if stat_enabled(input, s) && self.display_stat(screen, s, input, totals) {
                self.stats_row = self.stats_row.wrapping_add(1);
                rendered_stat = true;
                break;
            }
        }

        let more_space_available = self.stats_row < rows;

        if rendered_stat && more_space_available {
            return false;
        }

        if self.stats_row_count == 0 {
            self.stats_row_count = self.stats_row;
        }

        true
    }

    /// Eine Zeile der Statistik auf den Bildschirm bringen; `true`: die Zeile
    /// wird gezeigt. C: src/main/osd/osd.c:839 (`osdDisplayStat`), die Ausgabe
    /// über `osdDisplayStatisticLabel` (src/main/osd/osd.c:815)
    fn display_stat(
        &mut self,
        screen: &mut dyn Display,
        s: u8,
        input: &Input,
        totals: &Totals,
    ) -> bool {
        let (cols, _) = screen.size();
        let mid_col = cols / 2;
        let row = self.stats_row;
        let Some(line) = stats::line(s, &self.stats, input, totals) else {
            return false;
        };
        if s == stat::RTC_DATE_TIME {
            // C: displayWrite(midCol - 13, row, …, buff); das Datum steht allein
            write_text(screen, mid_col.wrapping_sub(13), row, line.value.as_bytes());
        } else {
            write_text(screen, mid_col.wrapping_sub(13), row, line.label.as_bytes());
            write_text(screen, mid_col.wrapping_add(5), row, b":");
            write_text(screen, mid_col.wrapping_add(7), row, line.value.as_bytes());
        }
        true
    }

    /// Ein Teilschritt des Statistik-Zeichnens; `true`: fertig.
    /// C: src/main/osd/osd.c:1180 (`osdRefreshStats`)
    pub fn refresh(&mut self, screen: &mut dyn Display, input: &Input, totals: &Totals) -> bool {
        let mut completed = false;

        match self.phase {
            Phase::InitialClear => {
                self.render_stats_begin();
                if self.stats_row_count > 0 {
                    self.phase = Phase::Render;
                } else {
                    self.phase = Phase::Count;
                }
                screen.clear(false); // C: DISPLAY_CLEAR_NONE
            }
            Phase::Count => {
                // Noch keine Zeilenzahl gesetzt: einmal durchgehen, um zu
                // bestimmen, wie viele Zeilen tatsächlich angezeigt werden.
                if self.render_stats_continue(screen, input, totals) {
                    self.phase = Phase::Clear;
                }
            }
            Phase::Clear => {
                self.render_stats_begin();
                // Dann den Bildschirm löschen und mit der normalen Anzeige
                // fortfahren, die auch über die Überschrift und die senkrechte
                // Zentrierung entscheidet.
                screen.clear(false); // C: DISPLAY_CLEAR_NONE
                self.phase = Phase::Render;
            }
            Phase::Render => {
                completed = self.render_stats_continue(screen, input, totals);
            }
        }

        if completed {
            self.phase = Phase::InitialClear;
        }

        completed
    }

    /// `true`: Die Pause ist gerade zu Ende, die Laufzeit dieses Schritts zählt
    /// nicht. C: src/main/osd/osd.c:1338 (`osdProcessStats2`)
    pub fn step2(&mut self, screen: &mut dyn Display, input: &Input, now_us: u32) -> bool {
        screen.begin(); // C: displayBeginTransaction(RESET_DRAWING)

        if let Some(end) = self.resume_refresh_at {
            // C: cmp32(currentTimeUs, resumeRefreshAt) < 0
            if (now_us.wrapping_sub(end) as i32) < 0 {
                // In der Pause prüfen die Knüppel und der CRASHFLIP-Schalter auf
                // Aktivität, um die Anzeige fortzusetzen.
                if !input.data.armed()
                    && (input.channel(3) > STICK_DEFLECTION // C: IS_HI(THROTTLE)
                        || input.channel(1) > STICK_DEFLECTION // C: IS_HI(PITCH)
                        || input.data.active(BOX_CRASHFLIP))
                {
                    self.resume_refresh_at = Some(now_us);
                }
                return false;
            }
            // Pause zu Ende
            screen.clear(false); // C: DISPLAY_CLEAR_NONE
            self.resume_refresh_at = None;
            self.stats_enabled = false;
            self.stats.armed_time_us = 0;
            // C: schedulerIgnoreTaskExecTime(); die Reglerdaten (`osdEscDataCombined`)
            // liefert hier der Aufrufer über `Input`.
            return true;
        }
        false
    }

    /// C: src/main/osd/osd.c:1366 (`osdProcessStats3`)
    pub fn step3(&mut self, positions: &[u16; item::COUNT], input: &Input, totals: &Totals) {
        self.g_force = 0.0;
        if input.data.has(sensors::ACC)
            && (visible(positions, item::G_FORCE, input) || stat_enabled(input, stat::MAX_G_FORCE))
        {
            // Die G-Kraft nur berechnen, wenn das Element sichtbar oder die
            // Statistik eingeschaltet ist
            self.g_force = totals.acc_magnitude;
        }
    }

    /// Pause läuft, Elemente werden nicht gezeichnet. C: `resumeRefreshAt != 0`
    pub fn paused(&self) -> bool {
        self.resume_refresh_at.is_some()
    }

    /// C: src/main/osd/osd.c:1693 (`osdSuppressStats`)
    pub fn suppress_stats(&mut self, flag: bool) {
        self.suppress_stats_display = flag;
    }

    /// Die gesammelten Höchst- und Tiefstwerte. C: `stats`
    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// Trägt `fly_time_us`, `launch_time_us`, `armed_time_us`, `g_force` und
    /// `aux_value` in `values` ein. C: `osdFlyTime`, `osdLaunchTime`,
    /// `stats.armed_time`, `osdGForce`, `osdAuxValue`
    pub fn export(&self, values: &mut Values) {
        values.fly_time_us = self.fly_time_us;
        values.launch_time_us = self.launch_time_us;
        values.armed_time_us = self.stats.armed_time_us;
        values.g_force = self.g_force;
        values.aux_value = self.aux_value;
    }
}
