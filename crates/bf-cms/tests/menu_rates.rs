// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Die Menüs `RATE` und `LAUNCH CONTROL` gegen C: zufällige Startwerte und Tasten, nach
//! jedem Schritt Bildschirm, Einstellungen und Aufträge gleich; dazu die Grenzen jeder
//! Wertezeile gegen C, die Kopien beim Öffnen und Verlassen, die Menütabellen gegen die
//! C-Quellen, die Auswahlnamen und die Überschrift mit Profilname.

mod common;
use common::*;

use bf_cms::menu::{Kind, Menu, Names};
use bf_cms::menus::rates::{LAUNCH, MENU};
use bf_cms::row::Key;
use bf_config::gen_cli::{Mode, CLI_VALUES, LOOKUP};
use bf_config::gen_pg::{ControlRateProfiles, PidProfiles, SystemConfig};
use bf_config::pg::Config;
use bf_oracle::Rng;

/// Symbole der Menüs in C.
const RATE_NAME: &str = "cms_menu_imu.c:cmsx_menuRateProfile";
const LAUNCH_NAME: &str = "cms_menu_imu.c:cmsx_menuLaunchControl";

/// Die Namen der Zeile THR LIM TYPE stehen in `LOOKUP[42]` (`lookupTableThrottleLimitType`,
/// src/main/cli/settings.c:408), die der Zeile MODE in `LOOKUP[49]`
/// (`osdLaunchControlModeNames`, src/main/fc/core.c:243). Die Zählung stimmt, wenn
/// `throttle_limit_type` und `launch_control_mode` in `gen_cli.rs` dieselben Tabellen
/// benutzen.
#[test]
fn lookup_tables() {
    assert_eq!(LOOKUP[42], ["OFF", "SCALE", "CLIP"].as_slice());
    let mode = CLI_VALUES
        .iter()
        .find(|v| v.name == "throttle_limit_type")
        .map(|v| v.mode);
    assert_eq!(mode, Some(Mode::Lookup { table: 42 }));
    assert_eq!(LOOKUP[49], ["NORMAL", "PITCHONLY", "FULL"].as_slice());
    let mode = CLI_VALUES
        .iter()
        .find(|v| v.name == "launch_control_mode")
        .map(|v| v.mode);
    assert_eq!(mode, Some(Mode::Lookup { table: 49 }));
}

/// Zufälliger Profilname mit 0 bis 8 Zeichen, mit 0 aufgefüllt. C liest mit `strlen`
/// bis zur ersten 0; ohne 0 im Feld läse es hinter dem Feld hinaus.
fn random_name(rng: &mut Rng) -> [u8; 9] {
    const LETTERS: &[u8; 52] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut name = [0u8; 9];
    let len = pick(rng, 0, 8) as usize;
    for c in name.iter_mut().take(len) {
        *c = LETTERS[pick(rng, 0, 51) as usize];
    }
    name
}

/// Zufällige Startwerte, innerhalb der Grenzen der Menüs und der Namenslisten. C liest bei
/// einem Wert ausserhalb etwa hinter `lookupTableThrottleLimitType` oder
/// `osdLaunchControlModeNames` hinaus; darum bleiben die Auswahlen im erlaubten Bereich
/// (THR LIM TYPE und MODE 0..=2, ALLOW RESET 0..=1). Das aktive Profil bleibt 0, weil
/// `state.imu.pid` von aussen nicht zu setzen ist; andere Profile prüft T-1598.
#[derive(Clone, Copy)]
struct Start {
    rc_rates: [u8; 3],
    rates: [u8; 3],
    rc_expo: [u8; 3],
    thr_mid: u8,
    thr_expo: u8,
    thr_hover: u8,
    thr_lim_type: u8,
    thr_lim_percent: u8,
    rate_name: [u8; 9],
    launch_mode: u8,
    allow_reset: u8,
    trigger_throttle: u8,
    angle_limit: u8,
    iterm_gain: u8,
    pid_name: [u8; 9],
}

impl Start {
    fn random(rng: &mut Rng) -> Self {
        let axis = |rng: &mut Rng, lo: i32, hi: i32| pick(rng, lo, hi) as u8;
        Self {
            rc_rates: [axis(rng, 1, 255), axis(rng, 1, 255), axis(rng, 1, 255)],
            rates: [axis(rng, 0, 255), axis(rng, 0, 255), axis(rng, 0, 255)],
            rc_expo: [axis(rng, 0, 100), axis(rng, 0, 100), axis(rng, 0, 100)],
            thr_mid: axis(rng, 0, 100),
            thr_expo: axis(rng, 0, 100),
            thr_hover: axis(rng, 0, 100),
            thr_lim_type: axis(rng, 0, 2),
            thr_lim_percent: axis(rng, 25, 100),
            rate_name: random_name(rng),
            launch_mode: axis(rng, 0, 2),
            allow_reset: axis(rng, 0, 1),
            trigger_throttle: axis(rng, 0, 90),
            angle_limit: axis(rng, 0, 80),
            iterm_gain: axis(rng, 0, 200),
            pid_name: random_name(rng),
        }
    }

    fn apply(&self, c: &mut Config) {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        let r = c.get_at_mut::<ControlRateProfiles>(0);
        r.rcRates = self.rc_rates;
        r.rates = self.rates;
        r.rcExpo = self.rc_expo;
        r.thrMid8 = self.thr_mid;
        r.thrExpo8 = self.thr_expo;
        r.thrHover8 = self.thr_hover;
        r.throttle_limit_type = self.thr_lim_type;
        r.throttle_limit_percent = self.thr_lim_percent;
        r.profileName = self.rate_name;
        let p = c.get_at_mut::<PidProfiles>(0);
        p.launchControlMode = self.launch_mode;
        p.launchControlAllowTriggerReset = self.allow_reset;
        p.launchControlThrottlePercent = self.trigger_throttle;
        p.launchControlAngleLimit = self.angle_limit;
        p.launchControlGain = self.iterm_gain;
        p.profileName = self.pid_name;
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
fn rate_30x16() {
    run(30, 16, &MENU, RATE_NAME, 5000, 15950);
}

#[test]
fn launch_30x16() {
    run(30, 16, &LAUNCH, LAUNCH_NAME, 5000, 15951);
}

#[test]
fn rate_53x20() {
    run(53, 20, &MENU, RATE_NAME, 1500, 15952);
}

#[test]
fn launch_53x20() {
    run(53, 20, &LAUNCH, LAUNCH_NAME, 1500, 15953);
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

/// Wie [`row!`], aber für ein Feld aus einem Array, etwa `rcRates[0]` (Achse Roll).
macro_rules! row_axis {
    ($text:literal, $min:expr, $max:expr, $pg:ty, $field:ident, $axis:expr) => {
        Row {
            text: $text,
            min: $min,
            max: $max,
            get: |c: &Config| i64::from(c.get::<$pg>().$field[$axis]),
            set: |c: &mut Config, v: i64| c.get_mut::<$pg>().$field[$axis] = v as _,
        }
    };
}

/// Die Wertezeilen von `cmsx_menuRateProfile` mit den Grenzen aus C
/// (src/main/cms/cms_menu_imu.c:410-432, Konstanten aus src/main/fc/rc_controls.h:86-100).
/// Der Schritt ist überall 1, der Faktor der Gleitkommazeilen 10.
#[rustfmt::skip]
fn rate_rows() -> [Row; 14] {
    [
        row_axis!("RC R RATE", 1, 255, ControlRateProfiles, rcRates, 0), // 1 .. CONTROL_RATE_CONFIG_RC_RATES_MAX
        row_axis!("RC P RATE", 1, 255, ControlRateProfiles, rcRates, 1), // 1 .. CONTROL_RATE_CONFIG_RC_RATES_MAX
        row_axis!("RC Y RATE", 1, 255, ControlRateProfiles, rcRates, 2), // 1 .. CONTROL_RATE_CONFIG_RC_RATES_MAX
        row_axis!("ROLL SUPER", 0, 255, ControlRateProfiles, rates, 0), // 0 .. CONTROL_RATE_CONFIG_RATE_MAX
        row_axis!("PITCH SUPER", 0, 255, ControlRateProfiles, rates, 1), // 0 .. CONTROL_RATE_CONFIG_RATE_MAX
        row_axis!("YAW SUPER", 0, 255, ControlRateProfiles, rates, 2), // 0 .. CONTROL_RATE_CONFIG_RATE_MAX
        row_axis!("RC R EXPO", 0, 100, ControlRateProfiles, rcExpo, 0),
        row_axis!("RC P EXPO", 0, 100, ControlRateProfiles, rcExpo, 1),
        row_axis!("RC Y EXPO", 0, 100, ControlRateProfiles, rcExpo, 2),
        row!("THR MID", 0, 100, ControlRateProfiles, thrMid8), // 0 .. CONTROL_RATE_CONFIG_THR_MID_MAX
        row!("THR EXPO", 0, 100, ControlRateProfiles, thrExpo8), // 0 .. CONTROL_RATE_CONFIG_THR_EXPO_MAX
        row!("THR HOVER", 0, 100, ControlRateProfiles, thrHover8), // 0 .. CONTROL_RATE_CONFIG_THR_HOVER_MAX
        row!("THR LIM TYPE", 0, 2, ControlRateProfiles, throttle_limit_type), // THROTTLE_LIMIT_TYPE_COUNT - 1
        row!("THR LIM %", 25, 100, ControlRateProfiles, throttle_limit_percent), // CONTROL_RATE_CONFIG_THROTTLE_LIMIT_PERCENT_MIN .. …_MAX
    ]
}

/// Die Wertezeilen von `cmsx_menuLaunchControl` mit den Grenzen aus C
/// (src/main/cms/cms_menu_imu.c:486-492, `LAUNCH_CONTROL_THROTTLE_TRIGGER_MAX` = 90 aus
/// src/main/fc/core.h:63). Der Schritt ist überall 1.
#[rustfmt::skip]
fn launch_rows() -> [Row; 5] {
    [
        row!("MODE", 0, 2, PidProfiles, launchControlMode), // LAUNCH_CONTROL_MODE_COUNT - 1
        row!("ALLOW RESET", 0, 1, PidProfiles, launchControlAllowTriggerReset),
        row!("TRIGGER THROTTLE", 0, 90, PidProfiles, launchControlThrottlePercent), // 0 .. LAUNCH_CONTROL_THROTTLE_TRIGGER_MAX
        row!("ANGLE LIMIT", 0, 80, PidProfiles, launchControlAngleLimit),
        row!("ITERM GAIN", 0, 200, PidProfiles, launchControlGain),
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
/// Rechts um einen Schritt zählen und Links wieder auf `min` zurückgehen; auf `max` umgekehrt
/// (Rechts halten, Links um einen Schritt, Rechts zurück). Weicht eine Grenze oder der Schritt
/// in Rust auch nur um 1 von C ab, läuft spätestens hier der Vergleich auseinander.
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
fn bounds_rate() {
    bounds(&MENU, RATE_NAME, &rate_rows());
}

#[test]
fn bounds_launch() {
    bounds(&LAUNCH, LAUNCH_NAME, &launch_rows());
}

/// Öffnen und Verlassen ohne Änderung lässt jede Einstellung unverändert: `on_enter` liest die
/// Konfiguration in die Kopien, `on_exit` schreibt sie zurück. Je Feld ein eigener Wert
/// innerhalb der Grenzen, damit auch ein vertauschtes Feld auffällt; nach jedem Schritt
/// vergleicht [`Bench`] Bildschirm und Einstellungen mit C.
fn copies(menu: &'static Menu, name: &str, rows: &[Row], start: &[i64]) {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        for (r, &v) in rows.iter().zip(start) {
            (r.set)(c, v);
        }
    });
    for (r, &v) in rows.iter().zip(start) {
        assert_eq!((r.get)(&b.config), v, "Startwert für {:?}", r.text);
    }
    b.open(menu, name);
    b.paint(); // Bildschirm mit den Kopien gegen C
    b.key(Key::Esc); // on_exit schreibt die Kopien zurück, compare_config prüft gegen C
    for (r, &v) in rows.iter().zip(start) {
        assert_eq!((r.get)(&b.config), v, "nach dem Verlassen bei {:?}", r.text);
    }
}

/// Wie [`copies`], aber für das Ratenmenü mit der ganzen Profilkopie: Auch die Felder ohne
/// eigene Zeile (`rates_type`, `rate_limit`, `profileName`, `quickRatesRcExpo`) muss das
/// `memcpy` in C hin und zurück tragen; sie bekommen je einen eigenen Wert.
#[test]
fn copies_rate() {
    let rows = rate_rows();
    let start: Vec<i64> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| r.min + (i as i64 * 7) % (r.max - r.min + 1))
        .collect();
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        let r = c.get_mut::<ControlRateProfiles>();
        r.rates_type = 3; // RATES_TYPE_ACTUAL, 0 .. RATES_TYPE_COUNT - 1
        r.rate_limit = [200, 1000, 1998]; // 200 .. 1998 je Achse (CLI-Grenzen)
        r.profileName = *b"rate\0\0\0\0\0";
        r.quickRatesRcExpo = 1; // 0 .. 1 (lookupTableOffOn)
        for (row, &v) in rows.iter().zip(&start) {
            (row.set)(c, v);
        }
    });
    for (r, &v) in rows.iter().zip(&start) {
        assert_eq!((r.get)(&b.config), v, "Startwert für {:?}", r.text);
    }
    b.open(&MENU, RATE_NAME);
    b.paint();
    b.key(Key::Esc);
    for (r, &v) in rows.iter().zip(&start) {
        assert_eq!((r.get)(&b.config), v, "nach dem Verlassen bei {:?}", r.text);
    }
    let r = b.config.get::<ControlRateProfiles>();
    assert_eq!(r.rates_type, 3, "rates_type nach dem Verlassen");
    assert_eq!(
        r.rate_limit,
        [200, 1000, 1998],
        "rate_limit nach dem Verlassen"
    );
    assert_eq!(
        &r.profileName, b"rate\0\0\0\0\0",
        "profileName nach dem Verlassen"
    );
    assert_eq!(r.quickRatesRcExpo, 1, "quickRatesRcExpo nach dem Verlassen");
}

#[test]
fn copies_launch() {
    let rows = launch_rows();
    let start: Vec<i64> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| r.min + (i as i64 * 7) % (r.max - r.min + 1))
        .collect();
    copies(&LAUNCH, LAUNCH_NAME, &rows, &start);
}

/// Die Menütabellen gegen die C-Quellen: Texte, Arten, Grenzen und Namen je Zeile.
#[test]
fn tables_match_c() {
    // --- RATE: cmsx_menuRateProfileEntries (src/main/cms/cms_menu_imu.c:408-433) ---
    {
        let e = MENU.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "-- RATE --",
                "RC R RATE",
                "RC P RATE",
                "RC Y RATE",
                "ROLL SUPER",
                "PITCH SUPER",
                "YAW SUPER",
                "RC R EXPO",
                "RC P EXPO",
                "RC Y EXPO",
                "THR MID",
                "THR EXPO",
                "THR HOVER",
                "THR LIM TYPE",
                "THR LIM %",
                "BACK"
            ]
        );
        // Überschrift mit Laufzeit-Text (C: rateProfileIndexString als Daten der Zeile)
        assert!(matches!(e[0].kind, Kind::Label(Some(_))), "Überschrift");
        // Gleitkommazeilen: (Index, Minimum, Maximum, Schritt, Faktor) aus C.
        let floats: [(usize, u8, u8, u8, u16); 9] = [
            (1, 1, 255, 1, 10), // RC R RATE, 1 .. CONTROL_RATE_CONFIG_RC_RATES_MAX
            (2, 1, 255, 1, 10), // RC P RATE
            (3, 1, 255, 1, 10), // RC Y RATE
            (4, 0, 255, 1, 10), // ROLL SUPER, 0 .. CONTROL_RATE_CONFIG_RATE_MAX
            (5, 0, 255, 1, 10), // PITCH SUPER
            (6, 0, 255, 1, 10), // YAW SUPER
            (7, 0, 100, 1, 10), // RC R EXPO
            (8, 0, 100, 1, 10), // RC P EXPO
            (9, 0, 100, 1, 10), // RC Y EXPO
        ];
        for (i, min, max, step, factor) in floats {
            match &e[i].kind {
                Kind::Float(n, f) => {
                    assert_eq!(
                        (n.min, n.max, n.step, *f),
                        (min, max, step, factor),
                        "Grenzen bei {}",
                        e[i].text
                    );
                }
                _ => panic!("{} ist keine Gleitkommazeile", e[i].text),
            }
        }
        // Zahlzeilen: (Index, Minimum, Maximum) aus C, Schritt überall 1.
        for (i, min, max) in [
            (10usize, 0u8, 100u8), // THR MID, 0 .. CONTROL_RATE_CONFIG_THR_MID_MAX
            (11, 0, 100),          // THR EXPO, 0 .. CONTROL_RATE_CONFIG_THR_EXPO_MAX
            (12, 0, 100),          // THR HOVER, 0 .. CONTROL_RATE_CONFIG_THR_HOVER_MAX
            (14, 25, 100), // THR LIM %, CONTROL_RATE_CONFIG_THROTTLE_LIMIT_PERCENT_MIN .. …_MAX
        ] {
            match &e[i].kind {
                Kind::U8(n) => {
                    assert_eq!(
                        (n.min, n.max, n.step),
                        (min, max, 1),
                        "Grenzen bei {}",
                        e[i].text
                    );
                }
                _ => panic!("{} ist keine Zahlzeile", e[i].text),
            }
        }
        // Auswahl THR LIM TYPE: Maximum und Namen aus C.
        match &e[13].kind {
            Kind::Tab {
                max,
                names: Names::Fixed(l),
                ..
            } => {
                assert_eq!(*max, 2, "Maximum bei THR LIM TYPE"); // THROTTLE_LIMIT_TYPE_COUNT - 1
                assert_eq!(*l, LOOKUP[42], "Namen bei THR LIM TYPE");
            }
            _ => panic!("THR LIM TYPE ist keine Auswahl"),
        }
        assert!(matches!(e[15].kind, Kind::Back), "BACK");
        // C setzt an keiner Zeile Marken oder einen Funktionszeiger.
        for x in e {
            assert_eq!(x.flags, 0, "Marken bei {}", x.text);
            assert!(x.changed.is_none(), "Funktion bei {}", x.text);
            assert!(x.shown.is_none(), "Bedingung bei {}", x.text);
        }
    }

    // --- LAUNCH CONTROL: cmsx_menuLaunchControlEntries (cms_menu_imu.c:484-495) ---
    {
        let e = LAUNCH.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "-- LAUNCH CONTROL --",
                "MODE",
                "ALLOW RESET",
                "TRIGGER THROTTLE",
                "ANGLE LIMIT",
                "ITERM GAIN",
                "BACK"
            ]
        );
        // Überschrift ohne Laufzeit-Text: C hängt `pidProfileIndexString` an, das
        // `cmsx_launchControlOnEnter` nie setzt (beim direkten Öffnen leer).
        assert!(matches!(e[0].kind, Kind::Label(None)), "Überschrift");
        match &e[1].kind {
            Kind::Tab {
                max,
                names: Names::Fixed(l),
                ..
            } => {
                assert_eq!(*max, 2, "Maximum bei MODE"); // LAUNCH_CONTROL_MODE_COUNT - 1
                assert_eq!(*l, LOOKUP[49], "Namen bei MODE");
            }
            _ => panic!("MODE ist keine Auswahl"),
        }
        assert!(matches!(e[2].kind, Kind::Bool(_)), "ALLOW RESET");
        for (i, min, max) in [
            (3usize, 0u8, 90u8), // TRIGGER THROTTLE, 0 .. LAUNCH_CONTROL_THROTTLE_TRIGGER_MAX
            (4, 0, 80),          // ANGLE LIMIT
            (5, 0, 200),         // ITERM GAIN
        ] {
            match &e[i].kind {
                Kind::U8(n) => {
                    assert_eq!(
                        (n.min, n.max, n.step),
                        (min, max, 1),
                        "Grenzen bei {}",
                        e[i].text
                    );
                }
                _ => panic!("{} ist keine Zahlzeile", e[i].text),
            }
        }
        assert!(matches!(e[6].kind, Kind::Back), "BACK");
        for x in e {
            assert_eq!(x.flags, 0, "Marken bei {}", x.text);
            assert!(x.changed.is_none(), "Funktion bei {}", x.text);
            assert!(x.shown.is_none(), "Bedingung bei {}", x.text);
        }
    }
}

/// Die Überschrift des Ratenmenüs zeigt Nummer und Name des Profils, in Grossbuchstaben. C:
/// `setProfileIndexString` (src/main/cms/cms_menu_imu.c:79-95) in `cmsx_RateProfileOnEnter`;
/// Nummer und Name kommen beide aus `controlRateProfiles(rateProfileIndex)`.
#[test]
fn heading_profile_name() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        c.get_at_mut::<ControlRateProfiles>(0).profileName = *b"test\0\0\0\0\0";
    });
    b.screen.symbols = true;
    b.open(&MENU, RATE_NAME); // vergleicht den Bildschirm mit C
    b.paint();
    assert!(b.screen.text().contains("1 (TEST)"), "{}", b.screen.text());
}

/// Die Überschrift ist beim Öffnen eingefroren, wie C sie in `cmsx_RateProfileOnEnter`
/// (src/main/cms/cms_menu_imu.c:398-406) genau einmal in `rateProfileIndexString` schreibt.
/// Ändert sich der Profilname von aussen, während das Menü offen ist (etwa über MSP), zeigt C
/// weiterhin den alten Namen; ein live lesendes `heading` würde den neuen zeigen. Der Test
/// scheitert vor der Korrektur in `rates.rs` (dort las `heading` live aus der Konfiguration).
#[test]
fn heading_frozen_while_open() {
    // 30 x 8: breit genug für die volle Überschrift, niedrig genug für Seitenwechsel.
    let mut b = Bench::new(30, 8, |c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        c.get_at_mut::<ControlRateProfiles>(0).profileName = *b"test\0\0\0\0\0";
    });
    b.screen.symbols = true;
    b.open(&MENU, RATE_NAME);
    b.paint();
    // Externer Eingriff wie MSP2TEXT_RATE_PROFILE_NAME, während das Menü offen ist
    b.set(|c| {
        c.get_at_mut::<ControlRateProfiles>(0).profileName = *b"other\0\0\0\0";
    });
    // Seitenwechsel löschen den Bildschirm und zeichnen die Überschrift neu
    for _ in 0..20 {
        b.key(Key::Down);
    }
    for _ in 0..20 {
        b.key(Key::Up);
    }
    b.paint();
    // Erneutes Öffnen übernimmt den neuen Namen auf beiden Seiten. Esc schliesst das bei
    // `bf_cms_start` geöffnete Wurzelmenü in C nicht, darum startet der Vergleich neu.
    b.restart();
    b.screen.symbols = true;
    b.open(&MENU, RATE_NAME);
    b.paint();
    let text = b.screen.text();
    assert!(text.contains("OTH") && !text.contains("TES"), "{text}");
}
