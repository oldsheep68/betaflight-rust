// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_gps_rescue_multirotor.c
//! Die Menüs `GPS RESCUE` und `GPS RESCUE PID` gegen C: zufällige Startwerte und Tasten,
//! nach jedem Schritt Bildschirm, Einstellungen und Aufträge gleich; dazu die Grenzen jeder
//! Wertezeile und die Kopien beim Öffnen und Verlassen bestimmt gegen C.

mod common;
use common::*;

use bf_cms::menu::Menu;
use bf_cms::menus::gps_rescue::{MENU, PID};
use bf_cms::row::Key;
use bf_config::gen_cli::{Mode, CLI_VALUES, LOOKUP};
use bf_config::gen_pg::{AutopilotConfig, GpsRescueConfig};
use bf_config::pg::Config;
use bf_oracle::Rng;

/// Die Namen der Zeile ALTITUDE MODE stehen in `LOOKUP[11]`. Die Zählung stimmt, wenn
/// `gps_rescue_alt_mode` in `gen_cli.rs` dieselbe Tabelle benutzt.
#[test]
fn lookup_table_altitude_mode() {
    assert_eq!(
        LOOKUP[11],
        ["MAX_ALT", "FIXED_ALT", "CURRENT_ALT"].as_slice()
    );
    let mode = CLI_VALUES
        .iter()
        .find(|v| v.name == "gps_rescue_alt_mode")
        .map(|v| v.mode);
    assert_eq!(mode, Some(Mode::Lookup { table: 11 }));
}

/// Zufällige Startwerte, innerhalb der Grenzen des Menüs. C liest bei einem Wert ausserhalb
/// etwa hinter `lookupTableRescueAltitudeMode` hinaus; darum bleiben alle Werte im erlaubten Bereich.
#[derive(Clone, Copy)]
struct Start {
    min_start_dist_m: u16,
    altitude_mode: u8,
    initial_climb_m: u16,
    ascend_rate: u16,
    return_altitude_m: u16,
    ground_speed_cm_s: u16,
    descent_distance_m: u16,
    descend_rate: u16,
    min_sats: u8,
    allow_arming_without_fix: u8,
    max_angle: u8,
    landing_altitude_m: u8,
    throttle_min: u16,
    throttle_max: u16,
    hover_throttle: u16,
    altitude_p: u8,
    altitude_i: u8,
    altitude_d: u8,
    altitude_a: u8,
    altitude_f: u8,
    position_p: u8,
    position_i: u8,
    position_d: u8,
    position_cutoff: u8,
}

impl Start {
    fn random(rng: &mut Rng) -> Self {
        Self {
            min_start_dist_m: pick(rng, 5, 30) as u16,
            altitude_mode: pick(rng, 0, 2) as u8,
            initial_climb_m: pick(rng, 0, 100) as u16,
            ascend_rate: pick(rng, 50, 2500) as u16,
            return_altitude_m: pick(rng, 5, 1000) as u16,
            ground_speed_cm_s: pick(rng, 200, 3000) as u16,
            descent_distance_m: pick(rng, 5, 500) as u16,
            descend_rate: pick(rng, 25, 500) as u16,
            min_sats: pick(rng, 5, 50) as u8,
            allow_arming_without_fix: pick(rng, 0, 1) as u8,
            max_angle: pick(rng, 10, 70) as u8,
            landing_altitude_m: pick(rng, 5, 15) as u8,
            throttle_min: pick(rng, 1050, 1400) as u16,
            throttle_max: pick(rng, 1400, 2000) as u16,
            hover_throttle: pick(rng, 1100, 1700) as u16,
            altitude_p: pick(rng, 0, 200) as u8,
            altitude_i: pick(rng, 0, 200) as u8,
            altitude_d: pick(rng, 0, 200) as u8,
            altitude_a: pick(rng, 0, 200) as u8,
            altitude_f: pick(rng, 0, 200) as u8,
            position_p: pick(rng, 0, 200) as u8,
            position_i: pick(rng, 0, 200) as u8,
            position_d: pick(rng, 0, 200) as u8,
            position_cutoff: pick(rng, 10, 255) as u8,
        }
    }

    fn apply(&self, c: &mut Config) {
        let g = c.get_mut::<GpsRescueConfig>();
        g.minStartDistM = self.min_start_dist_m;
        g.altitudeMode = self.altitude_mode;
        g.initialClimbM = self.initial_climb_m;
        g.ascendRate = self.ascend_rate;
        g.returnAltitudeM = self.return_altitude_m;
        g.groundSpeedCmS = self.ground_speed_cm_s;
        g.descentDistanceM = self.descent_distance_m;
        g.descendRate = self.descend_rate;
        g.minSats = self.min_sats;
        g.allowArmingWithoutFix = self.allow_arming_without_fix;
        let a = c.get_mut::<AutopilotConfig>();
        a.maxAngle = self.max_angle;
        a.landingAltitudeM = self.landing_altitude_m;
        a.throttleMin = self.throttle_min;
        a.throttleMax = self.throttle_max;
        a.hoverThrottle = self.hover_throttle;
        a.altitudeP = self.altitude_p;
        a.altitudeI = self.altitude_i;
        a.altitudeD = self.altitude_d;
        a.altitudeA = self.altitude_a;
        a.altitudeF = self.altitude_f;
        a.positionP = self.position_p;
        a.positionI = self.position_i;
        a.positionD = self.position_d;
        a.positionCutoff = self.position_cutoff;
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
    run(30, 16, &MENU, "cmsx_menuGpsRescue", 4000, 1590);
}

#[test]
fn pid_30x16() {
    run(30, 16, &PID, "cms_menuGpsRescuePid", 4000, 1591);
}

#[test]
fn menu_53x20() {
    run(53, 20, &MENU, "cmsx_menuGpsRescue", 1500, 1592);
}

#[test]
fn pid_53x20() {
    run(53, 20, &PID, "cms_menuGpsRescuePid", 1500, 1593);
}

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

/// Die Wertezeilen von `cmsx_menuGpsRescue` mit den Grenzen aus C
/// (src/main/cms/cms_menu_gps_rescue_multirotor.c:200-216, Konstanten aus src/main/pg/gps_rescue.h,
/// src/main/pg/gps_rescue_multirotor.h und src/main/pg/autopilot.h). Der Schritt ist überall 1.
#[rustfmt::skip]
fn menu_rows() -> [Row; 13] {
    [
        row!("MIN START DIST  M", 5, 30, GpsRescueConfig, minStartDistM), // GPS_RESCUE_MIN_START_DIST_MIN_M .. GPS_RESCUE_MIN_START_DIST_MAX_M (ohne USE_WING)
        row!("INITAL CLIMB    M", 0, 100, GpsRescueConfig, initialClimbM), // 0 .. GPS_RESCUE_INITIAL_CLIMB_MAX_M
        row!("ASCEND RATE  CM/S", 50, 2500, GpsRescueConfig, ascendRate), // GPS_RESCUE_ASCEND_RATE_MIN .. GPS_RESCUE_ASCEND_RATE_MAX
        row!("RETURN ALT      M", 5, 1000, GpsRescueConfig, returnAltitudeM), // GPS_RESCUE_RETURN_ALT_MIN_M .. GPS_RESCUE_RETURN_ALT_MAX_M
        row!("RETURN SPEED CM/S", 200, 3000, GpsRescueConfig, groundSpeedCmS), // 200 .. GPS_RESCUE_GROUND_SPEED_MAX
        row!("PITCH ANGLE MAX", 10, 70, AutopilotConfig, maxAngle), // AUTOPILOT_MAX_ANGLE_MIN .. AUTOPILOT_MAX_ANGLE_MAX
        row!("DESCENT DIST    M", 5, 500, GpsRescueConfig, descentDistanceM), // GPS_RESCUE_DESCENT_DIST_MIN_M .. GPS_RESCUE_DESCENT_DIST_MAX_M
        row!("DESCENT RATE CM/S", 25, 500, GpsRescueConfig, descendRate), // GPS_RESCUE_DESCEND_RATE_MIN .. GPS_RESCUE_DESCEND_RATE_MAX
        row!("LANDING ALT     M", 5, 15, AutopilotConfig, landingAltitudeM), // 5 .. 15 steht so in C
        row!("THROTTLE MIN", 1050, 1400, AutopilotConfig, throttleMin), // AUTOPILOT_THROTTLE_MIN_MIN .. AUTOPILOT_THROTTLE_MIN_MAX
        row!("THROTTLE MAX", 1400, 2000, AutopilotConfig, throttleMax), // AUTOPILOT_THROTTLE_MAX_MIN .. AUTOPILOT_THROTTLE_MAX_MAX
        row!("THROTTLE HOV", 1100, 1700, AutopilotConfig, hoverThrottle), // 1100 .. AUTOPILOT_HOVER_THROTTLE_MAX
        row!("SATS REQUIRED", 5, 50, GpsRescueConfig, minSats), // GPS_RESCUE_MIN_SATS_MIN .. GPS_RESCUE_MIN_SATS_MAX
    ]
}

/// Die Wertezeilen von `cms_menuGpsRescuePid` mit den Grenzen aus C
/// (src/main/cms/cms_menu_gps_rescue_multirotor.c:113-124). Der Schritt ist überall 1.
#[rustfmt::skip]
fn pid_rows() -> [Row; 9] {
    [
        row!("ALTITUDE P", 0, 200, AutopilotConfig, altitudeP), // 0 .. AUTOPILOT_PID_GAIN_MAX
        row!("ALTITUDE I", 0, 200, AutopilotConfig, altitudeI), // 0 .. AUTOPILOT_PID_GAIN_MAX
        row!("ALTITUDE D", 0, 200, AutopilotConfig, altitudeD), // 0 .. AUTOPILOT_PID_GAIN_MAX
        row!("ALTITUDE A", 0, 200, AutopilotConfig, altitudeA), // 0 .. 200 steht so in C
        row!("ALTITUDE F", 0, 200, AutopilotConfig, altitudeF), // 0 .. 200 steht so in C
        row!("POSITION P", 0, 200, AutopilotConfig, positionP), // 0 .. AUTOPILOT_PID_GAIN_MAX
        row!("POSITION I", 0, 200, AutopilotConfig, positionI), // 0 .. AUTOPILOT_PID_GAIN_MAX
        row!("POSITION D", 0, 200, AutopilotConfig, positionD), // 0 .. AUTOPILOT_PID_GAIN_MAX
        row!("SMOOTHING", 10, 255, AutopilotConfig, positionCutoff), // 10 .. 255 steht so in C
    ]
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
/// Rechts auf `min + 1` zählen und Links wieder auf `min` zurückgehen; auf `max` umgekehrt
/// (Rechts halten, Links auf `max - 1`, Rechts zurück). Weicht eine Grenze oder der Schritt in
/// Rust auch nur um 1 von C ab, läuft spätestens hier der Vergleich auseinander.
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

#[test]
fn bounds_menu() {
    bounds(&MENU, "cmsx_menuGpsRescue", &menu_rows());
}

#[test]
fn bounds_pid() {
    bounds(&PID, "cms_menuGpsRescuePid", &pid_rows());
}

/// Die Auswahl ALTITUDE MODE gegen C (C: `OSD_TAB_t` mit max 2 und `lookupTableRescueAltitudeMode`):
/// Von 0 aus muss Links halten, dreimal Rechts bis 2 und dort halten, dann dreimal Links zurück
/// auf 0; die Namen der Stufen stehen dabei auf dem Bildschirm.
#[test]
fn bounds_tab() {
    let tab = row!("ALTITUDE MODE", 0, 2, GpsRescueConfig, altitudeMode);
    boundary(
        &MENU,
        "cmsx_menuGpsRescue",
        &tab,
        0,
        &[
            Key::Left,
            Key::Right,
            Key::Right,
            Key::Right,
            Key::Left,
            Key::Left,
            Key::Left,
        ],
    );
}

/// Öffnen und Verlassen ohne Änderung lässt jede Einstellung unverändert: `on_enter` liest die
/// Konfiguration in die Kopien, `on_exit` schreibt sie zurück. Je Feld ein eigener Wert innerhalb
/// der Grenzen, damit auch ein vertauschtes Feld auffällt; nach jedem Schritt vergleicht
/// [`Bench`] Bildschirm und Einstellungen mit C.
fn copies(menu: &'static Menu, name: &str, rows: &[Row], extra: &[Row]) {
    let all: Vec<&Row> = rows.iter().chain(extra).collect();
    let start: Vec<i64> = all
        .iter()
        .enumerate()
        .map(|(i, r)| r.min + (i as i64 * 7) % (r.max - r.min + 1))
        .collect();
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        for (r, &v) in all.iter().zip(&start) {
            (r.set)(c, v);
        }
    });
    for (r, &v) in all.iter().zip(&start) {
        assert_eq!((r.get)(&b.config), v, "Startwert für {:?}", r.text);
    }
    b.open(menu, name);
    b.paint(); // Bildschirm mit den Kopien gegen C
    b.key(Key::Esc); // on_exit schreibt die Kopien zurück, compare_config prüft gegen C
    for (r, &v) in all.iter().zip(&start) {
        assert_eq!((r.get)(&b.config), v, "nach dem Verlassen bei {:?}", r.text);
    }
}

#[test]
fn copies_menu() {
    let tab = row!("ALTITUDE MODE", 0, 2, GpsRescueConfig, altitudeMode);
    let bool_row = row!(
        "ARM WITHOUT FIX",
        0,
        1,
        GpsRescueConfig,
        allowArmingWithoutFix
    );
    copies(&MENU, "cmsx_menuGpsRescue", &menu_rows(), &[tab, bool_row]);
}

#[test]
fn copies_pid() {
    copies(&PID, "cms_menuGpsRescuePid", &pid_rows(), &[]);
}
