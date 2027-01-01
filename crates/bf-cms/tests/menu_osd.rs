// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_osd.c
//! Die Menüs `OSD`, `ACTIV ELEM`, `TIMERS` und `ALARMS` gegen C: zufällige Startwerte und
//! Tasten, nach jedem Schritt Bildschirm, Einstellungen und Aufträge gleich; dazu die Zeilen
//! des Elementemenüs und die Auswahlnamen gegen C, die Grenzen jeder Wertezeile gegen C, die
//! Kopien beim Öffnen und Verlassen, die Menütabellen gegen die C-Quellen und das Verlassen
//! mit der Profilnummer. Was der Vergleichsbau nicht enthält (`USE_MAX7456`), prüft ein
//! eigener Aufbau gegen den Vertrag aus C.

mod common;
use common::*;

use bf_cms::engine::{Cms, Env};
use bf_cms::menu::{flag, Info, Kind, Menu, MenuScreen, Names, Requests};
use bf_cms::menus::osd::{Copies, ACTIVE, ALARMS, MENU, TIMERS};
use bf_cms::row::Key;
use bf_config::gen_cli::{Mode, CLI_VALUES, LOOKUP};
use bf_config::gen_pg::{BatteryConfig, DisplayPortProfileMax7456, OsdConfig, OsdElementConfig};
use bf_config::pg::Config;
use bf_io::osd::item;
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;

/// Die Namen der Zeile BACKGROUND stehen in `LOOKUP[65]`. Die Zählung stimmt, wenn
/// `osd_menu_background` in `gen_cli.rs` dieselbe Tabelle benutzt.
#[test]
fn lookup_table_background() {
    assert_eq!(
        LOOKUP[65],
        ["TRANSPARENT", "BLACK", "GRAY", "LIGHT_GRAY"].as_slice()
    );
    let mode = CLI_VALUES
        .iter()
        .find(|v| v.name == "osd_menu_background")
        .map(|v| v.mode);
    assert_eq!(mode, Some(Mode::Lookup { table: 65 }));
}

/// Zufällige Startwerte, innerhalb der Grenzen der Menüs und der Namenslisten. C liest bei
/// einem Wert ausserhalb etwa hinter `osdTimerSourceNames` oder
/// `lookupTableCMSMenuBackgroundType` hinaus; darum bleiben die Auswahlen im erlaubten
/// Bereich (Timerquelle 0..=4, Genauigkeit 0..=2, Hintergrund 0..=3).
#[derive(Clone, Copy)]
struct Start {
    rssi_alarm: u8,
    link_quality_alarm: u16,
    rssi_dbm_alarm: i16,
    rsnr_alarm: i16,
    cap_alarm: u16,
    alt_alarm: u16,
    distance_alarm: u16,
    vbat_warn: u8,
    vbat_crit: u8,
    timer_src: [u8; 2],
    timer_prec: [u8; 2],
    timer_alarm: [u8; 2],
    profile_index: u8,
    background: u8,
    item_pos: [u16; item::COUNT],
}

impl Start {
    fn random(rng: &mut Rng) -> Self {
        let mut item_pos = [0u16; item::COUNT];
        for v in &mut item_pos {
            *v = rng.next_u32() as u16;
        }
        Self {
            rssi_alarm: pick(rng, 5, 90) as u8,
            link_quality_alarm: pick(rng, 5, 300) as u16,
            rssi_dbm_alarm: pick(rng, -130, 20) as i16,
            rsnr_alarm: pick(rng, -30, 20) as i16,
            cap_alarm: pick(rng, 50, 30000) as u16,
            alt_alarm: pick(rng, 1, 200) as u16,
            distance_alarm: pick(rng, 0, 65535) as u16,
            vbat_warn: pick(rng, 0, 200) as u8,
            vbat_crit: pick(rng, 0, 200) as u8,
            timer_src: [pick(rng, 0, 4) as u8, pick(rng, 0, 4) as u8],
            timer_prec: [pick(rng, 0, 2) as u8, pick(rng, 0, 2) as u8],
            timer_alarm: [rng.next_u32() as u8, rng.next_u32() as u8],
            // 0..=5, damit auch der Zweig `Nummer > 3` beim Verlassen vorkommt
            profile_index: pick(rng, 0, 5) as u8,
            background: pick(rng, 0, 3) as u8,
            item_pos,
        }
    }

    fn apply(&self, c: &mut Config) {
        let o = c.get_mut::<OsdConfig>();
        o.rssi_alarm = self.rssi_alarm;
        o.link_quality_alarm = self.link_quality_alarm;
        o.rssi_dbm_alarm = self.rssi_dbm_alarm;
        o.rsnr_alarm = self.rsnr_alarm;
        o.cap_alarm = self.cap_alarm;
        o.alt_alarm = self.alt_alarm;
        o.distance_alarm = self.distance_alarm;
        o.osdProfileIndex = self.profile_index;
        o.cms_background_type = self.background;
        for (t, ((&src, &prec), &alarm)) in o.timers.iter_mut().zip(
            self.timer_src
                .iter()
                .zip(self.timer_prec.iter())
                .zip(self.timer_alarm.iter()),
        ) {
            // Wie `OSD_TIMER(src, prec, alarm)` (src/main/osd/osd.h:115)
            *t = u16::from(src & 0x0F) | (u16::from(prec & 0x0F) << 4) | (u16::from(alarm) << 8);
        }
        let b = c.get_mut::<BatteryConfig>();
        b.vbatDurationForWarning = self.vbat_warn;
        b.vbatDurationForCritical = self.vbat_crit;
        c.get_mut::<OsdElementConfig>().item_pos = self.item_pos;
    }
}

/// Wie [`Bench::walk`], aber ohne `Key::SaveMenu`: Die Taste öffnet auf beiden Seiten das
/// Speichern-Menü, in Rust noch den Platzhalter aus `menus::save_exit.rs` (T-1600), in C das
/// echte `-- SAVE/EXIT --`. Die Bilder können dann nicht gleich sein, ohne dass eines der
/// beiden Menüs hier etwas dafür könnte. Alles andere ist wie in [`Bench::walk`].
fn walk(b: &mut Bench, menu: &'static Menu, name: &str, keys: usize, rng: &mut Rng) {
    b.open(menu, name);
    b.paint();
    for _ in 0..keys {
        if !b.cms.in_menu() {
            b.open(menu, name);
            b.paint();
        }
        match pick(rng, 0, 99) {
            0..=34 => b.key(Key::Down),
            35..=44 => b.key(Key::Up),
            45..=69 => {
                let n = if pick(rng, 0, 3) == 0 { 12 } else { 1 };
                (0..n).for_each(|_| b.press(Key::Right));
                b.paint();
            }
            70..=92 => {
                let n = if pick(rng, 0, 3) == 0 { 12 } else { 1 };
                (0..n).for_each(|_| b.press(Key::Left));
                b.paint();
            }
            93..=96 => b.key(Key::Esc),
            _ => (0..pick(rng, 1, 25)).for_each(|_| b.paint()),
        }
    }
}

/// Ein Menü mit zufälligen Startwerten auf einem Bildschirm.
fn run(cols: u8, rows: u8, menu: &'static Menu, name: &str, keys: usize, seed: u32) {
    let mut rng = Rng::new(seed);
    let start = Start::random(&mut rng);
    let mut b = Bench::new(cols, rows, move |c| start.apply(c));
    // Der C-Bildschirm meldet sich als MSP und unterstützt OSD-Symbole (0x75/0x76).
    b.screen.symbols = true;
    walk(&mut b, menu, name, keys, &mut rng);
}

#[test]
fn menu_30x16() {
    run(30, 16, &MENU, "cmsx_menuOsd", 4000, 1592);
}

#[test]
fn active_30x16() {
    run(
        30,
        16,
        &ACTIVE,
        "cms_menu_osd.c:menuOsdActiveElems",
        4000,
        1593,
    );
}

#[test]
fn timers_30x16() {
    run(30, 16, &TIMERS, "cms_menu_osd.c:menuTimers", 4000, 1594);
}

#[test]
fn alarms_30x16() {
    run(30, 16, &ALARMS, "cms_menu_osd.c:menuAlarms", 4000, 1595);
}

#[test]
fn active_53x20() {
    run(
        53,
        20,
        &ACTIVE,
        "cms_menu_osd.c:menuOsdActiveElems",
        3000,
        1596,
    );
}

/// Die Zeilen des Elementemenüs in der Reihenfolge von C (src/main/cms/cms_menu_osd.c:77-200),
/// wie der Vergleichsbau sie enthält: ohne `CORE TEMPERATURE` (`USE_ADC_INTERNAL` fehlt dort,
/// in Rust steht die Zeile hinter `has_core_sensor`), ohne `WP …` (`ENABLE_FLIGHT_PLAN`),
/// ohne `LAP TIME …` (`USE_GPS_LAP_TIMER`) und ohne `SERIAL TEXT` (`ENABLE_OSD_CUSTOM_TEXT`
/// ist im Vergleichsbau 0).
#[rustfmt::skip]
const ELEMENT_ROWS: &[&str] = &[
    "RSSI", "RSSI DBM", "RSNR", "BATTERY VOLTAGE", "BATTERY USAGE", "AVG CELL VOLTAGE",
    "BATTERY EFFICIENCY", "CROSSHAIRS", "HORIZON", "HORIZON SIDEBARS", "UP/DOWN REFERENCE",
    "TIMER 1", "TIMER 2", "REMAINING TIME ESTIMATE", "RTC DATETIME", "ADJUSTMENT RANGE",
    "ANTI GRAVITY", "FLY MODE", "CRAFT NAME", "THROTTLE", "VTX CHAN", "CURRENT (A)", "USED MAH",
    "GPS SPEED", "GPS SATS", "GPS LAT", "GPS LON", "HOME DIR", "HOME DIST", "FLIGHT DIST",
    "COMPASS BAR", "ESC TEMPERATURE", "ESC RPM", "ALTITUDE", "POWER", "ROLL PID", "PITCH PID",
    "YAW PID", "PROFILES", "PID PROFILE NAME", "RATE PROFILE NAME", "OSD PROFILE NAME",
    "DEBUG", "DEBUG2", "WARNINGS", "DISARMED", "PIT ANG", "ROL ANG", "HEADING",
    "POS HOLD READY", "VARIO", "G-FORCE", "MOTOR DIAGNOSTIC", "LOG STATUS", "FLIP ARROW",
    "LINK QUALITY", "STICK OVERLAY LEFT", "STICK OVERLAY RIGHT", "PILOT NAME", "RC CHANNELS",
    "CAMERA FRAME", "TOTAL FLIGHTS", "AUX VALUE", "LIDAR DIST", "BACK",
];

/// Zahl und Reihenfolge der Zeilen im Elementemenü gegen C: mit `Down` bis zur letzten Seite
/// und zurück zum Anfang gehen, nach jedem Schritt den Text der Zeile lesen, auf der der
/// Zeiger in C steht ([`Bench::c_row`]). Die Überschrift überspringt der Zeiger beim Zeichnen
/// (C: `rowIsSkippable` in src/main/cms/cms.c:691), darum steht sie nicht in der Liste.
/// Dabei wird auch geprüft, ob C die Zeile `SERIAL TEXT` hat (`ENABLE_OSD_CUSTOM_TEXT`): im
/// Vergleichsbau hat er sie nicht, darum darf sie hier nie auftauchen.
#[test]
fn element_rows_match_c() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.open(&ACTIVE, "cms_menu_osd.c:menuOsdActiveElems");
    b.paint();
    let mut rows: Vec<String> = Vec::new();
    // Ein Umlauf sind 65 Zeilen (64 Elemente + BACK); zwei Umläufe zum sicheren Erkennen.
    for _ in 0..2 * (ELEMENT_ROWS.len() + 2) {
        let text = b.c_row().unwrap_or_default();
        if rows.last() != Some(&text) {
            rows.push(text);
        }
        b.key(Key::Down);
    }
    let cycle = &rows[..ELEMENT_ROWS.len()];
    assert_eq!(
        cycle, ELEMENT_ROWS,
        "Zeilen des Elementemenüs in C:\n{:?}",
        rows
    );
    assert!(
        !rows.iter().any(|r| r == "SERIAL TEXT"),
        "C hat die Zeile SERIAL TEXT, Rust nicht"
    );
    assert!(
        !rows.iter().any(|r| r == "CORE TEMPERATURE"),
        "C hat die Zeile CORE TEMPERATURE ohne Kerntemperatursensor"
    );
}

// ---------------------------------------------------------------------------
// Grenzen der Wertezeilen gegen C
// ---------------------------------------------------------------------------

/// Eine Wertezeile mit ihren Grenzen aus C und ihrem Feld in der Konfiguration.
struct Row {
    text: &'static str,
    min: i64,
    max: i64,
    get: fn(&Config) -> i64,
    set: fn(&mut Config, i64),
}

macro_rules! row {
    ($text:literal, $min:expr, $max:expr, $pg:ty, $field:ident) => {
        Row {
            text: $text,
            min: $min,
            max: $max,
            get: |c: &Config| i64::from(c.get::<$pg>().$field),
            set: |c: &mut Config, v: i64| c.get_mut::<$pg>().$field = v as _,
        }
    };
}

/// Stellt den Zeiger mit `Down` auf die Zeile mit `text`, über Seiten hinweg. Den Text der
/// Zeile, auf der der Zeiger in C steht, liefert [`Bench::c_row`].
fn goto_row(b: &mut Bench, text: &str) {
    for _ in 0..64 {
        if b.c_row().as_deref() == Some(text) {
            return;
        }
        b.key(Key::Down);
    }
    panic!("Zeile {text:?} nicht erreicht");
}

/// Prüft einen Wert gegen C: Startwert `start` in der Konfiguration, Menü öffnen, zur Zeile,
/// dann die Tasten `keys`. Nach jeder Taste vergleicht [`Bench`] Bildschirm, Einstellungen und
/// Aufträge mit C.
fn boundary(menu: &'static Menu, name: &str, row: &Row, start: i64, keys: &[Key]) {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| (row.set)(c, start));
    assert_eq!((row.get)(&b.config), start, "Startwert für {:?}", row.text);
    b.open(menu, name);
    goto_row(&mut b, row.text);
    for &key in keys {
        b.key(key);
    }
}

/// Untere und obere Grenze jeder Wertezeile gegen C. Auf `min` muss Links den Wert halten,
/// Rechts um den Schritt weiterzählen und Links wieder auf `min` zurückgehen; auf `max`
/// umgekehrt (Rechts halten, Links um den Schritt, Rechts zurück). Weicht eine Grenze oder
/// der Schritt in Rust auch nur um 1 von C ab, läuft spätestens hier der Vergleich
/// auseinander: der Wert auf dem Bildschirm und nach dem Verlassen in der Konfiguration.
fn bounds(menu: &'static Menu, name: &str, rows: &[Row]) {
    for row in rows {
        boundary(
            menu,
            name,
            row,
            row.min,
            &[Key::Left, Key::Right, Key::Left],
        );
        boundary(
            menu,
            name,
            row,
            row.max,
            &[Key::Right, Key::Left, Key::Right],
        );
    }
}

/// Die Wertezeilen von `menuAlarms` mit den Grenzen aus C
/// (src/main/cms/cms_menu_osd.c:259-268; `CRSF_RSSI_MIN` −130, `CRSF_SNR_MIN` −30,
/// `CRSF_SNR_MAX` 20 aus src/main/rx/crsf.h:57-60).
#[rustfmt::skip]
fn alarm_rows() -> [Row; 9] {
    [
        row!("RSSI", 5, 90, OsdConfig, rssi_alarm),
        row!("LINK QUALITY", 5, 300, OsdConfig, link_quality_alarm),
        row!("RSSI DBM", -130, 20, OsdConfig, rssi_dbm_alarm), // CRSF_RSSI_MIN .. CRSF_SNR_MAX (C-Fund, siehe osd.rs)
        row!("RSNR", -30, 20, OsdConfig, rsnr_alarm),         // CRSF_SNR_MIN .. CRSF_SNR_MAX
        row!("MAIN BAT", 50, 30000, OsdConfig, cap_alarm),
        row!("MAX ALT", 1, 200, OsdConfig, alt_alarm),
        row!("MAX DISTANCE", 0, 65535, OsdConfig, distance_alarm), // 0 .. UINT16_MAX
        row!("VBAT WARN DUR", 0, 200, BatteryConfig, vbatDurationForWarning),
        row!("VBAT CRIT DUR", 0, 200, BatteryConfig, vbatDurationForCritical),
    ]
}

#[test]
fn bounds_alarms() {
    bounds(&ALARMS, "cms_menu_osd.c:menuAlarms", &alarm_rows());
}

/// Die Wertezeilen des OSD-Menüs an den Grenzen gegen C: OSD PROFILE 1..3 mit Schritt 1
/// (C: src/main/cms/cms_menu_osd.c:410) und BACKGROUND als Auswahl 0..3 (C: Zeile 433,
/// `DISPLAY_BACKGROUND_COUNT - 1`). Bei BACKGROUND schreibt die Änderung sofort in die
/// Konfiguration und an den Bildschirm (C: `cmsx_osdBackgroundUpdate`), beides vergleicht
/// [`Bench`].
#[test]
fn bounds_menu() {
    bounds(
        &MENU,
        "cmsx_menuOsd",
        &[
            row!("OSD PROFILE", 1, 3, OsdConfig, osdProfileIndex),
            row!("BACKGROUND", 0, 3, OsdConfig, cms_background_type),
        ],
    );
}

/// Die Zeilen des Timer-Menüs an den Grenzen gegen C (src/main/cms/cms_menu_osd.c:318-327):
/// Quelle 0..4 und Genauigkeit 0..2 als Auswahlen, Alarm 0..255 mit Schritt 1. Die
/// Startwerte stehen als ganzes Timer-Wort in `OsdConfig::timers` (C: `OSD_TIMER`,
/// src/main/osd/osd.h:115).
#[test]
fn bounds_timers() {
    // Auswahlen: von 0 aus hält Links, Rechts zählt bis über die Grenze und hält dort,
    // Links zählt zurück bis unter 0 und hält dort. Ein falscher Maximalwert liesse C
    // hinter der Namestabelle lesen.
    for (text, max) in [
        ("1 SRC", 4usize),
        ("1 PREC", 2),
        ("2 SRC", 4),
        ("2 PREC", 2),
    ] {
        let mut b = Bench::new(30, 16, |_| {});
        b.screen.symbols = true;
        b.set(|c| c.get_mut::<OsdConfig>().timers = [0, 0]);
        b.open(&TIMERS, "cms_menu_osd.c:menuTimers");
        goto_row(&mut b, text);
        b.key(Key::Left);
        for _ in 0..=max {
            b.key(Key::Right);
        }
        for _ in 0..=max {
            b.key(Key::Left);
        }
    }
    // Alarm: untere und obere Grenze mit dem Muster aus [`bounds`].
    for (text, timer) in [("1 ALARM", 0usize), ("2 ALARM", 1usize)] {
        for (start, keys) in [
            (0u16, &[Key::Left, Key::Right, Key::Left][..]),
            (0xFF00, &[Key::Right, Key::Left, Key::Right][..]),
        ] {
            let mut b = Bench::new(30, 16, |_| {});
            b.screen.symbols = true;
            b.set(move |c| c.get_mut::<OsdConfig>().timers[timer] = start);
            b.open(&TIMERS, "cms_menu_osd.c:menuTimers");
            goto_row(&mut b, text);
            for &key in keys {
                b.key(key);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Kopien beim Öffnen und Verlassen
// ---------------------------------------------------------------------------

/// Die Kopien beim Start: C initialisiert die statischen Variablen in `cms_menu_osd.c` mit 0
/// (src/main/cms/cms_menu_osd.c:57, 212-220, 284-286, 343-352). Da jedes Menü seine Kopien
/// beim Öffnen aus der Konfiguration überschreibt, fällt ein falscher Startwert in keinem
/// Menüvergleich auf; darum prüft dieser Test `Default` direkt gegen den Vertrag.
#[test]
fn copies_default_zero() {
    let c = Copies::default();
    assert_eq!(c.item_pos, [0; item::COUNT], "osdConfig_item_pos");
    assert_eq!(c.rssi_alarm, 0, "osdConfig_rssi_alarm");
    assert_eq!(c.link_quality_alarm, 0, "osdConfig_link_quality_alarm");
    assert_eq!(c.rssi_dbm_alarm, 0, "osdConfig_rssi_dbm_alarm");
    assert_eq!(c.rsnr_alarm, 0, "osdConfig_rsnr_alarm");
    assert_eq!(c.cap_alarm, 0, "osdConfig_cap_alarm");
    assert_eq!(c.alt_alarm, 0, "osdConfig_alt_alarm");
    assert_eq!(c.distance_alarm, 0, "osdConfig_distance_alarm");
    assert_eq!(
        c.vbatDurationForWarning, 0,
        "batteryConfig_vbatDurationForWarning"
    );
    assert_eq!(
        c.vbatDurationForCritical, 0,
        "batteryConfig_vbatDurationForCritical"
    );
    // OSD_TIMER_COUNT = 2 (src/main/osd/osd.h:307)
    assert_eq!(c.timer_source, [0; 2], "timerSource");
    assert_eq!(c.timer_precision, [0; 2], "timerPrecision");
    assert_eq!(c.timer_alarm, [0; 2], "timerAlarm");
    assert_eq!(c.osdProfileIndex, 0, "osdConfig_osdProfileIndex");
    assert_eq!(c.invert, 0, "displayPortProfileMax7456_invert");
    assert_eq!(
        c.blackBrightness, 0,
        "displayPortProfileMax7456_blackBrightness"
    );
    assert_eq!(
        c.whiteBrightness, 0,
        "displayPortProfileMax7456_whiteBrightness"
    );
    assert_eq!(c.cms_background_type, 0, "osdMenuBackgroundType");
}

/// Öffnen und Verlassen ohne Änderung lässt jede Einstellung unverändert: `on_enter` liest
/// die Konfiguration in die Kopien, `on_exit` schreibt sie zurück. Je Feld ein eigener Wert
/// innerhalb der Grenzen, damit auch ein vertauschtes Feld auffällt; nach jedem Schritt
/// vergleicht [`Bench`] Bildschirm und Einstellungen mit C.
#[test]
fn copies_alarms() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        let o = c.get_mut::<OsdConfig>();
        o.rssi_alarm = 17;
        o.link_quality_alarm = 123;
        o.rssi_dbm_alarm = -70;
        o.rsnr_alarm = 4;
        o.cap_alarm = 1234;
        o.alt_alarm = 55;
        o.distance_alarm = 4321;
        let bat = c.get_mut::<BatteryConfig>();
        bat.vbatDurationForWarning = 33;
        bat.vbatDurationForCritical = 44;
    });
    b.open(&ALARMS, "cms_menu_osd.c:menuAlarms");
    b.paint();
    b.key(Key::Esc); // on_exit schreibt die Kopien zurück
    let o = b.config.get::<OsdConfig>();
    assert_eq!(o.rssi_alarm, 17, "rssi_alarm");
    assert_eq!(o.link_quality_alarm, 123, "link_quality_alarm");
    assert_eq!(o.rssi_dbm_alarm, -70, "rssi_dbm_alarm");
    assert_eq!(o.rsnr_alarm, 4, "rsnr_alarm");
    assert_eq!(o.cap_alarm, 1234, "cap_alarm");
    assert_eq!(o.alt_alarm, 55, "alt_alarm");
    assert_eq!(o.distance_alarm, 4321, "distance_alarm");
    let bat = b.config.get::<BatteryConfig>();
    assert_eq!(bat.vbatDurationForWarning, 33, "vbatDurationForWarning");
    assert_eq!(bat.vbatDurationForCritical, 44, "vbatDurationForCritical");
}

/// Die Timer-Bitfelder: `on_enter` zerlegt `OsdConfig::timers` in Quelle, Genauigkeit und
/// Alarm (C: `OSD_TIMER_SRC` …, src/main/osd/osd.h:116-118), `on_exit` setzt sie mit
/// `OSD_TIMER` (src/main/osd/osd.h:115) wieder zusammen.
#[test]
fn copies_timers() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    // OSD_TIMER(3, 2, 0xAB) und OSD_TIMER(1, 0, 0xCD)
    b.set(|c| c.get_mut::<OsdConfig>().timers = [0xAB23, 0xCD01]);
    b.open(&TIMERS, "cms_menu_osd.c:menuTimers");
    b.paint(); // Bildschirm mit den zerlegten Kopien gegen C
    b.press(Key::Esc); // on_exit packt die Kopien wieder
    assert_eq!(
        b.config.get::<OsdConfig>().timers,
        [0xAB23, 0xCD01],
        "unveraendert nach dem Verlassen"
    );
    // Ändern und Verlassen: die Kopie geht gepackt in die Konfiguration.
    goto_row(&mut b, "1 SRC");
    b.key(Key::Right); // Quelle 3 -> 4
    b.press(Key::Esc);
    assert_eq!(
        b.config.get::<OsdConfig>().timers,
        [0xAB24, 0xCD01],
        "OSD_TIMER(4, 2, 0xAB) nach dem Aendern"
    );
}

/// Die Elementpositionen: `on_enter` kopiert `item_pos`, `on_exit` schreibt es zurück und
/// fordert die Neuberechnung an (C: `osdAnalyzeActiveElements()`, in Rust `osd_elements`).
/// Dazu eine Bearbeitung: Rechts startet sie am ersten Profil, Hoch setzt dessen Bit
/// (C: `OSD_PROFILE_FLAG(1)` = 1 << 11, src/main/osd/osd.h:67-71).
#[test]
fn copies_active() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    // Auffällige Werte ohne Profilbits (Bits ab 11 bleiben frei).
    let mut pos = [0u16; item::COUNT];
    for (i, v) in pos.iter_mut().enumerate() {
        *v = i as u16;
    }
    b.set(|c| c.get_mut::<OsdElementConfig>().item_pos = pos);
    b.open(&ACTIVE, "cms_menu_osd.c:menuOsdActiveElems");
    b.paint();
    b.press(Key::Esc); // on_exit schreibt die Kopien zurück
    assert_eq!(
        b.config.get::<OsdElementConfig>().item_pos,
        pos,
        "unveraendert nach dem Verlassen"
    );
    assert!(b.ask.osd_elements, "C: osdAnalyzeActiveElements()");

    goto_row(&mut b, "RSSI");
    b.key(Key::Right); // Bearbeitung an, erstes Profil
    b.key(Key::Up); // Profilbit setzen
    b.key(Key::Esc); // Bearbeitung aus
    b.press(Key::Esc); // on_exit schreibt zurück
    let rssi = item::RSSI_VALUE as usize;
    assert_eq!(
        b.config.get::<OsdElementConfig>().item_pos[rssi],
        pos[rssi] | (1 << 11),
        "Profilbit bei RSSI"
    );
    assert!(b.ask.osd_elements, "C: osdAnalyzeActiveElements()");
}

/// Öffnen und Verlassen des OSD-Menüs ohne Änderung: `on_enter` liest Profilnummer und
/// Hintergrund (C-FIX(F-102): immer), `on_exit` schreibt nur die Profilnummer zurück
/// (C: `cmsx_menuOsdOnExit`). Ohne MAX7456 bleibt `DisplayPortProfileMax7456` in der
/// Konfiguration unangetastet, solange man die Zeilen nicht ändert.
#[test]
fn copies_menu() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        let o = c.get_mut::<OsdConfig>();
        o.osdProfileIndex = 2;
        o.cms_background_type = 1;
        let m = c.get_mut::<DisplayPortProfileMax7456>();
        m.invert = 1;
        m.blackBrightness = 2;
        m.whiteBrightness = 3;
    });
    b.open(&MENU, "cmsx_menuOsd");
    b.paint();
    b.press(Key::Esc);
    let o = b.config.get::<OsdConfig>();
    assert_eq!(o.osdProfileIndex, 2, "osdProfileIndex");
    assert_eq!(o.cms_background_type, 1, "cms_background_type");
    let m = b.config.get::<DisplayPortProfileMax7456>();
    assert_eq!(
        (m.invert, m.blackBrightness, m.whiteBrightness),
        (1, 2, 3),
        "DisplayPortProfileMax7456 ohne MAX7456 unangetastet"
    );
    assert_eq!(b.ask.osd_profile, Some(2), "Auftrag beim Verlassen");
}

// ---------------------------------------------------------------------------
// Verlassen mit der Profilnummer
// ---------------------------------------------------------------------------

/// Das Verlassen des OSD-Menüs gegen C: `cmsx_menuOsdOnExit` ruft `changeOsdProfileIndex`
/// (src/main/cms/cms_menu_osd.c:378), das die Nummer nur bis `OSD_PROFILE_COUNT` (3,
/// src/main/osd/osd.c:323) in die Konfiguration schreibt und die Umstellung auslöst. Der
/// Auftrag `osd_profile` muss darum genau für 0..=3 kommen. Esc oben im Menü ruft `on_exit`
/// auf, ohne das Menü zu schliessen (C: `cmsMenuBack` ohne Stapel).
#[test]
fn exit_profile_index() {
    for index in 0..=5u8 {
        let mut b = Bench::new(30, 16, |_| {});
        b.screen.symbols = true;
        b.set(|c| c.get_mut::<OsdConfig>().osdProfileIndex = index);
        assert_eq!(
            b.config.get::<OsdConfig>().osdProfileIndex,
            index,
            "Startwert {index}"
        );
        b.open(&MENU, "cmsx_menuOsd");
        b.press(Key::Esc);
        let writes = index <= 3; // C: `if (profileIndex <= OSD_PROFILE_COUNT)`
        assert_eq!(
            b.ask.osd_profile,
            writes.then_some(index),
            "Auftrag bei Index {index}"
        );
        assert_eq!(
            b.config.get::<OsdConfig>().osdProfileIndex,
            index,
            "Einstellung bei Index {index}"
        );
    }
}

/// Die Kopie über 3 beim Verlassen: C schreibt dann nicht, die Konfiguration behält ihren
/// Wert und es gibt keinen Auftrag. Hier steht die Kopie auf 4 und die Konfiguration auf 5,
/// darum fällt auch ein Schreiben in die Konfiguration auf ([`Bench::compare_config`]).
#[test]
fn exit_profile_over_max() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| c.get_mut::<OsdConfig>().osdProfileIndex = 5);
    b.open(&MENU, "cmsx_menuOsd");
    goto_row(&mut b, "OSD PROFILE");
    b.key(Key::Left); // Kopie 5 -> 4 (C-FIX(F-098): MAX(5 - 1, 1))
    b.press(Key::Esc);
    assert_eq!(
        b.config.get::<OsdConfig>().osdProfileIndex,
        5,
        "C schreibt bei 4 nicht"
    );
    assert_eq!(b.ask.osd_profile, None, "kein Auftrag bei 4");
}

/// Ändern der Nummer und Verlassen: die Kopie geht in die Konfiguration und löst den
/// Auftrag aus (C: `cmsx_menuOsdOnExit` mit `changeOsdProfileIndex`).
#[test]
fn exit_profile_edited() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| c.get_mut::<OsdConfig>().osdProfileIndex = 1);
    b.open(&MENU, "cmsx_menuOsd");
    b.paint();
    assert_eq!(
        b.c_row().as_deref(),
        Some("OSD PROFILE"),
        "Zeiger nach dem Oeffnen"
    );
    b.key(Key::Right); // Kopie 1 -> 2
    b.press(Key::Esc); // on_exit schreibt die Kopie zurück
    assert_eq!(b.config.get::<OsdConfig>().osdProfileIndex, 2);
    assert_eq!(b.ask.osd_profile, Some(2));
}

// ---------------------------------------------------------------------------
// Die Menütabellen gegen die C-Quellen
// ---------------------------------------------------------------------------

/// Die Tabellen der vier Menüs gegen die C-Quellen: Text, Reihenfolge, Art, Grenzen und
/// Schritt je Zeile (src/main/cms/cms_menu_osd.c:78-200, 258-270, 318-327, 408-435).
/// Der Vergleichsbau enthält `USE_MAX7456` und `USE_ADC_INTERNAL` nicht; die Zeilen INVERT,
/// BRT BLACK, BRT WHITE und CORE TEMPERATURE erscheinen darum in keinem Bildschirmvergleich,
/// und ihre Grenzen prüft dieser Test direkt an der Tabelle.
#[test]
fn tables_match_c() {
    // --- ACTIVE: menuOsdActiveElemsEntries (C: Zeilen 78-200) ---
    {
        let e = ACTIVE.entries;
        // Wie C, plus CORE TEMPERATURE hinter ADJUSTMENT RANGE (C: Zeile 107 hinter
        // USE_ADC_INTERNAL, hier hinter has_core_sensor).
        let mut want = vec!["--- ACTIV ELEM ---"];
        for &t in ELEMENT_ROWS {
            want.push(t);
            if t == "ADJUSTMENT RANGE" {
                want.push("CORE TEMPERATURE");
            }
        }
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(texts, want, "Zeilen von menuOsdActiveElemsEntries");
        assert!(matches!(e[0].kind, Kind::Label(_)), "Ueberschrift");
        assert!(matches!(e[e.len() - 1].kind, Kind::Back), "BACK");
        for entry in &e[1..e.len() - 1] {
            assert!(matches!(entry.kind, Kind::Visible(_)), "{}", entry.text);
            assert!(
                entry.flags & flag::DYNAMIC != 0,
                "DYNAMIC bei {}",
                entry.text
            );
            assert!(entry.changed.is_none(), "kein func bei {}", entry.text);
        }
        // Nur CORE TEMPERATURE hat eine Bedingung (C: `#ifdef USE_ADC_INTERNAL`).
        let beding: Vec<&str> = e
            .iter()
            .filter(|x| x.shown.is_some())
            .map(|x| x.text)
            .collect();
        assert_eq!(beding, ["CORE TEMPERATURE"]);
    }

    // --- ALARMS: menuAlarmsEntries (C: Zeilen 258-270) ---
    {
        let e = ALARMS.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "--- ALARMS ---",
                "RSSI",
                "LINK QUALITY",
                "RSSI DBM",
                "RSNR",
                "MAIN BAT",
                "MAX ALT",
                "MAX DISTANCE",
                "VBAT WARN DUR",
                "VBAT CRIT DUR",
                "BACK"
            ]
        );
        // (Text, Art, Minimum, Maximum, Schritt) aus C.
        let want: [(&str, &str, i64, i64, i64); 9] = [
            ("RSSI", "u8", 5, 90, 5),
            ("LINK QUALITY", "u16", 5, 300, 5),
            ("RSSI DBM", "i16", -130, 20, 5), // CRSF_RSSI_MIN .. CRSF_SNR_MAX (C-Fund)
            ("RSNR", "i16", -30, 20, 5),      // CRSF_SNR_MIN .. CRSF_SNR_MAX
            ("MAIN BAT", "u16", 50, 30000, 50),
            ("MAX ALT", "u16", 1, 200, 1),
            ("MAX DISTANCE", "u16", 0, 65535, 10), // 0 .. UINT16_MAX
            ("VBAT WARN DUR", "u8", 0, 200, 1),
            ("VBAT CRIT DUR", "u8", 0, 200, 1),
        ];
        for (entry, w) in e[1..10].iter().zip(want.iter()) {
            assert_eq!(entry.text, w.0);
            let got = match &entry.kind {
                Kind::U8(n) => ("u8", i64::from(n.min), i64::from(n.max), i64::from(n.step)),
                Kind::U16(n) => ("u16", i64::from(n.min), i64::from(n.max), i64::from(n.step)),
                Kind::I16(n) => ("i16", i64::from(n.min), i64::from(n.max), i64::from(n.step)),
                _ => panic!("{} hat eine unbekannte Art", entry.text),
            };
            assert_eq!(got, (w.1, w.2, w.3, w.4), "Grenzen bei {}", entry.text);
            assert!(
                entry.shown.is_none() && entry.changed.is_none(),
                "{}",
                entry.text
            );
        }
        assert!(matches!(e[10].kind, Kind::Back), "BACK");
    }

    // --- TIMERS: menuTimersEntries (C: Zeilen 318-327) ---
    {
        let e = TIMERS.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "--- TIMERS ---",
                "1 SRC",
                "1 PREC",
                "1 ALARM",
                "2 SRC",
                "2 PREC",
                "2 ALARM",
                "BACK"
            ]
        );
        // Auswahlen: Quelle bis OSD_TIMER_SRC_COUNT - 1 = 4, Genauigkeit bis
        // OSD_TIMER_PREC_COUNT - 1 = 2; Namen aus C (src/main/osd/osd.c:114 und
        // src/main/cms/cms_menu_osd.c:314), mit den Leerzeichen am Ende.
        for (i, max, names) in [
            (
                1usize,
                4u8,
                &[
                    "ON TIME  ",
                    "TOTAL ARM",
                    "LAST ARM ",
                    "ON/ARM   ",
                    "LAUNCH TIME",
                ][..],
            ),
            (2, 2, &["SCND", "HDTH", "TNTH"][..]),
            (
                4,
                4,
                &[
                    "ON TIME  ",
                    "TOTAL ARM",
                    "LAST ARM ",
                    "ON/ARM   ",
                    "LAUNCH TIME",
                ][..],
            ),
            (5, 2, &["SCND", "HDTH", "TNTH"][..]),
        ] {
            match &e[i].kind {
                Kind::Tab {
                    max: m,
                    names: Names::Fixed(n),
                    ..
                } => {
                    assert_eq!(*m, max, "Maximum bei {}", e[i].text);
                    assert_eq!(*n, names, "Namen bei {}", e[i].text);
                }
                _ => panic!("{} ist keine Auswahl", e[i].text),
            }
            assert!(
                e[i].shown.is_none() && e[i].changed.is_none(),
                "{}",
                e[i].text
            );
        }
        // Alarm: OME_UINT8 {0, 0xFF, 1} (C: Zeilen 321 und 325).
        for i in [3usize, 6] {
            match &e[i].kind {
                Kind::U8(n) => assert_eq!((n.min, n.max, n.step), (0, 255, 1), "{}", e[i].text),
                _ => panic!("{} ist keine U8-Zeile", e[i].text),
            }
        }
        assert!(matches!(e[7].kind, Kind::Back), "BACK");
    }

    // --- MENU: cmsx_menuOsdEntries (C: Zeilen 408-435) ---
    {
        let e = MENU.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "---OSD---",
                "OSD PROFILE",
                "ACTIVE ELEM",
                "TIMERS",
                "ALARMS",
                "INVERT",
                "BRT BLACK",
                "BRT WHITE",
                "BACKGROUND",
                "BACK"
            ]
        );
        // OSD PROFILE: OME_UINT8 {1, 3, 1} (C: Zeile 410).
        match &e[1].kind {
            Kind::U8(n) => assert_eq!((n.min, n.max, n.step), (1, 3, 1), "OSD PROFILE"),
            _ => panic!("OSD PROFILE ist keine U8-Zeile"),
        }
        assert!(
            e[1].shown.is_none() && e[1].changed.is_none(),
            "OSD PROFILE"
        );
        // Untermenüs (C: Zeilen 412-414, `cmsMenuChange` ist die Art Submenu).
        for (i, menu) in [(2usize, &ACTIVE), (3, &TIMERS), (4, &ALARMS)] {
            match &e[i].kind {
                Kind::Submenu(m, None) => assert!(core::ptr::eq(*m, menu), "{}", e[i].text),
                _ => panic!("{} ist kein Untermenü", e[i].text),
            }
            assert!(
                e[i].shown.is_none() && e[i].changed.is_none(),
                "{}",
                e[i].text
            );
        }
        // INVERT, BRT BLACK, BRT WHITE stehen in C hinter `#ifdef USE_MAX7456`
        // (Zeilen 395-397) und rufen bei Aenderung `cmsx_max7456Update` (Zeilen 385-393).
        match &e[5].kind {
            Kind::Bool(_) => {}
            _ => panic!("INVERT ist keine Bool-Zeile"),
        }
        for i in [5usize, 6, 7] {
            assert!(e[i].shown.is_some(), "{} nur mit MAX7456", e[i].text);
            assert!(
                e[i].changed.is_some(),
                "{} mit cmsx_max7456Update",
                e[i].text
            );
        }
        for i in [6usize, 7] {
            match &e[i].kind {
                Kind::U8(n) => assert_eq!((n.min, n.max, n.step), (0, 3, 1), "{}", e[i].text),
                _ => panic!("{} ist keine U8-Zeile", e[i].text),
            }
        }
        // BACKGROUND: OME_TAB bis DISPLAY_BACKGROUND_COUNT - 1 = 3 mit
        // lookupTableCMSMenuBackgroundType, bei Aenderung `cmsx_osdBackgroundUpdate`
        // (C: Zeilen 432-433).
        match &e[8].kind {
            Kind::Tab { max, names, .. } => {
                assert_eq!(*max, 3, "BACKGROUND");
                match names {
                    Names::Fixed(n) => assert_eq!(*n, LOOKUP[65], "Namen bei BACKGROUND"),
                    _ => panic!("BACKGROUND ohne feste Namen"),
                }
            }
            _ => panic!("BACKGROUND ist keine Auswahl"),
        }
        assert!(e[8].shown.is_none() && e[8].changed.is_some(), "BACKGROUND");
        assert!(matches!(e[9].kind, Kind::Back), "BACK");
    }
}

// ---------------------------------------------------------------------------
// MAX7456: nur gegen den Vertrag aus C, der Vergleichsbau enthält USE_MAX7456 nicht
// ---------------------------------------------------------------------------

/// Rein Rust-Prüfaufbau für Menüteie, die der Vergleichsbau nicht enthält. C steht hier
/// nicht daneben; gemessen wird gegen den Vertrag aus den C-Quellen.
struct Rig {
    cms: Cms,
    screen: TestMenu,
    config: Config,
    info: Info<'static>,
    ask: Requests,
}

impl Rig {
    fn new(max7456: bool) -> Self {
        let info = Info {
            has_max7456: max7456,
            ..Default::default()
        };
        Self {
            cms: Cms::new(),
            screen: TestMenu::new(30, 16),
            config: test_config(),
            info,
            ask: Requests::default(),
        }
    }
}

/// Öffnet ein Menü wie [`Bench::open`], nur auf der Rust-Seite.
fn r_open(r: &mut Rig, menu: &'static Menu) {
    let mut screens: [&mut dyn MenuScreen; 1] = [&mut r.screen];
    r.cms.open_at(
        menu,
        &mut Env {
            screens: &mut screens,
            config: &mut r.config,
            info: &r.info,
            ask: &mut r.ask,
        },
    );
}

/// Eine Taste wie [`Bench::press`], nur auf der Rust-Seite.
fn r_key(r: &mut Rig, key: Key) {
    let mut screens: [&mut dyn MenuScreen; 1] = [&mut r.screen];
    r.cms.handle(
        key,
        0,
        &mut Env {
            screens: &mut screens,
            config: &mut r.config,
            info: &r.info,
            ask: &mut r.ask,
        },
    );
}

/// Zeichnen wie [`Bench::paint`], nur auf der Rust-Seite.
fn r_paint(r: &mut Rig) {
    let mut screens: [&mut dyn MenuScreen; 1] = [&mut r.screen];
    r.cms.draw(
        1_000_000,
        1_000,
        &mut Env {
            screens: &mut screens,
            config: &mut r.config,
            info: &r.info,
            ask: &mut r.ask,
        },
    );
}

/// Taste und Zeichnen wie [`Bench::key`].
fn r_press(r: &mut Rig, key: Key) {
    r_key(r, key);
    r_paint(r);
}

/// Text der Zeile, auf der der Zeiger steht: die Zeile des am weitesten links stehenden `>`.
/// (Untermenüs schreiben ihr `>` hinter den Text; der Zeiger steht in der linken Spalte.)
fn cursor_text(screen: &TestMenu) -> String {
    let cols = usize::from(screen.cols);
    let mut at: Option<usize> = None;
    for (i, &(c, _)) in screen.cells.iter().enumerate() {
        if c == b'>' && at.is_none_or(|j| i % cols < j % cols) {
            at = Some(i);
        }
    }
    let Some(i) = at else {
        return String::new();
    };
    let y = i / cols;
    screen.cells[y * cols..(y + 1) * cols]
        .iter()
        .map(|&(c, _)| char::from(c))
        .collect::<String>()
        .trim()
        .to_string()
}

/// Bewegt den Zeiger mit `Down` auf eine Zeile mit `text`.
fn r_goto(r: &mut Rig, text: &str) {
    for _ in 0..16 {
        if cursor_text(&r.screen).contains(text) {
            return;
        }
        r_press(r, Key::Down);
    }
    panic!("Zeile {text:?} nicht erreicht");
}

/// Die Zeilen INVERT, BRT BLACK und BRT WHITE nur mit MAX7456 (C: `#ifdef USE_MAX7456` in
/// src/main/cms/cms_menu_osd.c:395-397). Der Vergleichsbau enthält USE_MAX7456 nicht, darum
/// läuft dieser Test nur gegen den Vertrag aus C: BRT BLACK und BRT WHITE haben die Grenzen
/// 0..3 mit Schritt 1, und `cmsx_max7456Update` (C: Zeilen 385-393) schreibt bei jeder
/// Änderung alle drei Werte in `DisplayPortProfileMax7456` und löscht den Bildschirm.
#[test]
fn max7456_rows() {
    let mut r = Rig::new(true);
    {
        let m = r.config.get_mut::<DisplayPortProfileMax7456>();
        m.invert = 0;
        m.blackBrightness = 1;
        m.whiteBrightness = 2;
    }
    r_open(&mut r, &MENU);
    r_paint(&mut r);
    assert!(
        cursor_text(&r.screen).contains("OSD PROFILE"),
        "Startzeile:\n{}",
        r.screen.text()
    );
    // on_enter liest die Kopien, die Konfiguration bleibt unverändert.
    let m = r.config.get::<DisplayPortProfileMax7456>();
    assert_eq!((m.invert, m.blackBrightness, m.whiteBrightness), (0, 1, 2));

    // INVERT: OME_Bool; bei jeder Änderung schreibt cmsx_max7456Update alle drei Werte.
    r_goto(&mut r, "INVERT");
    let calls = r.screen.calls.len();
    r_press(&mut r, Key::Right);
    let m = r.config.get::<DisplayPortProfileMax7456>();
    assert_eq!(
        (m.invert, m.blackBrightness, m.whiteBrightness),
        (1, 1, 2),
        "INVERT an"
    );
    assert!(
        r.screen.calls[calls..].contains('w'),
        "Bildschirm nach INVERT geloescht"
    );
    r_press(&mut r, Key::Left);
    assert_eq!(
        r.config.get::<DisplayPortProfileMax7456>().invert,
        0,
        "INVERT aus"
    );

    // BRT BLACK: 0..3 mit Schritt 1, Startwert 1 aus on_enter.
    r_goto(&mut r, "BRT BLACK");
    r_press(&mut r, Key::Left);
    assert_eq!(
        r.config.get::<DisplayPortProfileMax7456>().blackBrightness,
        0,
        "BRT BLACK untere Grenze"
    );
    for want in [1u8, 2, 3] {
        r_press(&mut r, Key::Right);
        assert_eq!(
            r.config.get::<DisplayPortProfileMax7456>().blackBrightness,
            want,
            "BRT BLACK Schritt"
        );
    }
    r_press(&mut r, Key::Right);
    assert_eq!(
        r.config.get::<DisplayPortProfileMax7456>().blackBrightness,
        3,
        "BRT BLACK obere Grenze"
    );
    // Die Aktualisierung schreibt alle drei Werte (C: cmsx_max7456Update).
    let m = r.config.get::<DisplayPortProfileMax7456>();
    assert_eq!(
        (m.invert, m.whiteBrightness),
        (0, 2),
        "BRT BLACK schreibt alle drei"
    );

    // BRT WHITE: 0..3 mit Schritt 1, Startwert 2 aus on_enter.
    r_goto(&mut r, "BRT WHITE");
    r_press(&mut r, Key::Left);
    assert_eq!(
        r.config.get::<DisplayPortProfileMax7456>().whiteBrightness,
        1
    );
    r_press(&mut r, Key::Left);
    assert_eq!(
        r.config.get::<DisplayPortProfileMax7456>().whiteBrightness,
        0,
        "BRT WHITE untere Grenze"
    );
    r_press(&mut r, Key::Right);
    assert_eq!(
        r.config.get::<DisplayPortProfileMax7456>().whiteBrightness,
        1,
        "BRT WHITE Schritt"
    );
    for want in [2u8, 3] {
        r_press(&mut r, Key::Right);
        assert_eq!(
            r.config.get::<DisplayPortProfileMax7456>().whiteBrightness,
            want,
            "BRT WHITE Schritt"
        );
    }
    r_press(&mut r, Key::Right);
    assert_eq!(
        r.config.get::<DisplayPortProfileMax7456>().whiteBrightness,
        3,
        "BRT WHITE obere Grenze"
    );
}

/// Ohne MAX7456 fehlen INVERT, BRT BLACK und BRT WHITE (C: `#ifdef USE_MAX7456`). Den Fall
/// vergleichen die Walk-Tests mit C; hier steht die Gegenprobe für den Fall mit MAX7456
/// daneben ([`max7456_rows`]).
#[test]
fn max7456_hidden() {
    let mut r = Rig::new(false);
    r_open(&mut r, &MENU);
    r_paint(&mut r);
    let text = r.screen.text();
    assert!(!text.contains("INVERT"), "INVERT ohne MAX7456:\n{text}");
    assert!(!text.contains("BRT"), "BRT ohne MAX7456:\n{text}");
    assert!(text.contains("BACKGROUND"), "BACKGROUND bleibt:\n{text}");
}
