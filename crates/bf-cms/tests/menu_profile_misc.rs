// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Das Menü `MISC PP` gegen C: zufällige Startwerte und Tasten, nach jedem Schritt
//! Bildschirm, Einstellungen und Aufträge gleich; dazu die Grenzen jeder Wertezeile gegen
//! C, die Kopien beim Öffnen und Verlassen, die Menütabellen gegen die C-Quellen, die
//! Auswahlnamen, die Überschrift mit Profilname (auch im Untermenü `LAUNCH CONTROL`) und
//! das Kürzen von `ANGLE FF` auf acht Bit (C-Fund).

mod common;
use common::*;

use bf_cms::menu::{flag, Kind, Menu, Names};
use bf_cms::menus::profile_misc::{LAUNCH, MENU};
use bf_cms::row::Key;
use bf_config::gen_cli::{Mode, CLI_VALUES, LOOKUP};
use bf_config::gen_pg::{PidProfiles, SystemConfig};
use bf_config::pg::Config;
use bf_oracle::Rng;

/// Symbol des Menüs in C.
const NAME: &str = "cms_menu_imu.c:cmsx_menuProfileOther";

/// Die Namen der Auswahlzeilen stehen in `LOOKUP[44]` (`lookupTableItermRelax`,
/// src/main/cli/settings.c:428), `LOOKUP[45]` (`lookupTableItermRelaxType`, ebd. 431) und
/// `LOOKUP[57]` (`lookupTableFeedforwardAveraging`, ebd. 518). Die Zählung stimmt, wenn
/// `iterm_relax`, `iterm_relax_type` und `feedforward_averaging` in `gen_cli.rs` dieselben
/// Tabellen benutzen. Auffällig ist `FF AVERAGING`: die C-Tabelle hat vier Namen, die
/// Menüzeile erlaubt aber `max = 4` (src/main/cms/cms_menu_imu.c:676) — bei Wert 4 liest C
/// hinter der Tabelle heraus und zeigt im Vergleichsbau `"AUTO"` (C-Fund, siehe
/// `FF_AVERAGING_NAMES` in `menus/profile_misc.rs`; upstream behoben mit PR #15814).
#[test]
fn lookup_tables() {
    assert_eq!(
        LOOKUP[44],
        ["OFF", "RP", "RPY", "RP_INC", "RPY_INC"].as_slice()
    );
    let mode = CLI_VALUES
        .iter()
        .find(|v| v.name == "iterm_relax")
        .map(|v| v.mode);
    assert_eq!(mode, Some(Mode::Lookup { table: 44 }));
    assert_eq!(LOOKUP[45], ["GYRO", "SETPOINT"].as_slice());
    let mode = CLI_VALUES
        .iter()
        .find(|v| v.name == "iterm_relax_type")
        .map(|v| v.mode);
    assert_eq!(mode, Some(Mode::Lookup { table: 45 }));
    assert_eq!(
        LOOKUP[57],
        ["OFF", "2_POINT", "3_POINT", "4_POINT"].as_slice()
    );
    let mode = CLI_VALUES
        .iter()
        .find(|v| v.name == "feedforward_averaging")
        .map(|v| v.mode);
    assert_eq!(mode, Some(Mode::Lookup { table: 57 }));
    // Die Zählung der Zeile FF AVERAGING: vier Namen, aber Maximum 4 (C-Fund).
    let e = &MENU.entries[2];
    match &e.kind {
        Kind::Tab {
            max,
            names: Names::Fixed(l),
            ..
        } => {
            assert_eq!(*max, 4, "Maximum bei FF AVERAGING");
            assert_eq!(
                l.len(),
                5,
                "Namen bei FF AVERAGING inklusive Nachbartabelle"
            );
            assert_eq!(&l[..4], LOOKUP[57], "die vier echten Namen");
            assert_eq!(l[4], "AUTO", "was C bei Wert 4 hinter der Tabelle liest");
        }
        _ => panic!("FF AVERAGING ist keine Auswahl"),
    }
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
/// einem Wert ausserhalb etwa hinter `lookupTableFeedforwardAveraging` hinaus; darum
/// bleiben die Auswahlen im erlaubten Bereich (FF AVERAGING 0..=3, I_RELAX 0..=4,
/// I_RELAX TYPE 0..=1, MODE 0..=2). Das aktive Profil bleibt 0, weil `state.imu.pid` von
/// aussen nicht zu setzen ist; andere Profile prüft T-1598.
#[derive(Clone, Copy)]
struct Start {
    feedforward_transition: u8,
    feedforward_averaging: u8,
    feedforward_smooth_factor: u8,
    feedforward_jitter_factor: u8,
    feedforward_boost: u8,
    pid_3_p: u8,
    pid_3_f: u16,
    pid_3_i: u8,
    pid_3_d: u8,
    angle_limit: u8,
    angle_earth_ref: u8,
    horizon_limit_degrees: u8,
    anti_gravity_gain: u8,
    throttle_boost: u8,
    thrust_linearization: u8,
    motor_output_limit: u8,
    auto_profile_cell_count: i8,
    d_max: [u8; 3],
    d_max_gain: u8,
    d_max_advance: u8,
    vbat_sag_compensation: u8,
    iterm_relax: u8,
    iterm_relax_type: u8,
    iterm_relax_cutoff: u8,
    tpa_rate: u8,
    tpa_breakpoint: u16,
    tpa_low_rate: i8,
    tpa_low_breakpoint: u16,
    tpa_low_always: u8,
    landing_disarm_threshold: u8,
    launch_mode: u8,
    launch_allow_reset: u8,
    launch_trigger_throttle: u8,
    launch_angle_limit: u8,
    launch_gain: u8,
    profile_name: [u8; 9],
}

impl Start {
    fn random(rng: &mut Rng) -> Self {
        let axis = |rng: &mut Rng, lo: i32, hi: i32| pick(rng, lo, hi) as u8;
        Self {
            feedforward_transition: axis(rng, 0, 100),
            feedforward_averaging: axis(rng, 0, 3),
            feedforward_smooth_factor: axis(rng, 0, 95),
            feedforward_jitter_factor: axis(rng, 0, 20),
            feedforward_boost: axis(rng, 0, 50),
            pid_3_p: axis(rng, 0, 200),
            pid_3_f: pick(rng, 0, 200) as u16,
            pid_3_i: axis(rng, 0, 100),
            pid_3_d: axis(rng, 10, 200),
            angle_limit: axis(rng, 10, 80),
            angle_earth_ref: axis(rng, 0, 100),
            horizon_limit_degrees: axis(rng, 10, 250),
            anti_gravity_gain: axis(rng, 0, 250),
            throttle_boost: axis(rng, 0, 100),
            thrust_linearization: axis(rng, 0, 150),
            motor_output_limit: axis(rng, 1, 100),
            auto_profile_cell_count: pick(rng, -1, 8) as i8,
            d_max: [axis(rng, 0, 100), axis(rng, 0, 100), axis(rng, 0, 100)],
            d_max_gain: axis(rng, 0, 100),
            d_max_advance: axis(rng, 0, 200),
            vbat_sag_compensation: axis(rng, 0, 150),
            iterm_relax: axis(rng, 0, 4),
            iterm_relax_type: axis(rng, 0, 1),
            iterm_relax_cutoff: axis(rng, 1, 50),
            tpa_rate: axis(rng, 0, 100),
            tpa_breakpoint: pick(rng, 1000, 2000) as u16,
            tpa_low_rate: pick(rng, 0, 100) as i8,
            tpa_low_breakpoint: pick(rng, 1000, 2000) as u16,
            tpa_low_always: axis(rng, 0, 1),
            landing_disarm_threshold: axis(rng, 0, 150),
            launch_mode: axis(rng, 0, 2),
            launch_allow_reset: axis(rng, 0, 1),
            launch_trigger_throttle: axis(rng, 0, 90),
            launch_angle_limit: axis(rng, 0, 80),
            launch_gain: axis(rng, 0, 200),
            profile_name: random_name(rng),
        }
    }

    fn apply(&self, c: &mut Config) {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        let p = c.get_at_mut::<PidProfiles>(0);
        p.feedforward_transition = self.feedforward_transition;
        p.feedforward_averaging = self.feedforward_averaging;
        p.feedforward_smooth_factor = self.feedforward_smooth_factor;
        p.feedforward_jitter_factor = self.feedforward_jitter_factor;
        p.feedforward_boost = self.feedforward_boost;
        p.pid_3_P = self.pid_3_p;
        p.pid_3_F = self.pid_3_f;
        p.pid_3_I = self.pid_3_i;
        p.pid_3_D = self.pid_3_d;
        p.angle_limit = self.angle_limit;
        p.angle_earth_ref = self.angle_earth_ref;
        p.horizon_limit_degrees = self.horizon_limit_degrees;
        p.anti_gravity_gain = self.anti_gravity_gain;
        p.throttle_boost = self.throttle_boost;
        p.thrustLinearization = self.thrust_linearization;
        p.motor_output_limit = self.motor_output_limit;
        p.auto_profile_cell_count = self.auto_profile_cell_count;
        p.d_max = self.d_max;
        p.d_max_gain = self.d_max_gain;
        p.d_max_advance = self.d_max_advance;
        p.vbat_sag_compensation = self.vbat_sag_compensation;
        p.iterm_relax = self.iterm_relax;
        p.iterm_relax_type = self.iterm_relax_type;
        p.iterm_relax_cutoff = self.iterm_relax_cutoff;
        p.tpa_rate = self.tpa_rate;
        p.tpa_breakpoint = self.tpa_breakpoint;
        p.tpa_low_rate = self.tpa_low_rate;
        p.tpa_low_breakpoint = self.tpa_low_breakpoint;
        p.tpa_low_always = self.tpa_low_always;
        p.landing_disarm_threshold = self.landing_disarm_threshold;
        p.launchControlMode = self.launch_mode;
        p.launchControlAllowTriggerReset = self.launch_allow_reset;
        p.launchControlThrottlePercent = self.launch_trigger_throttle;
        p.launchControlAngleLimit = self.launch_angle_limit;
        p.launchControlGain = self.launch_gain;
        p.profileName = self.profile_name;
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
fn run(cols: u8, rows: u8, keys: usize, seed: u32, mode: u8) {
    let mut rng = Rng::new(seed);
    let start = Start::random(&mut rng);
    let mut b = Bench::new(cols, rows, move |c| {
        start.apply(c);
        c.get_at_mut::<PidProfiles>(0).simplified_pids_mode = mode;
    });
    // Der C-Bildschirm meldet sich als MSP und unterstützt OSD-Symbole (0x75/0x76).
    b.screen.symbols = true;
    walk(&mut b, &MENU, NAME, keys, &mut rng);
}

#[test]
fn misc_30x16_off() {
    run(30, 16, 8000, 15960, 0);
}

#[test]
fn misc_30x16_rp() {
    run(30, 16, 8000, 15961, 1);
}

#[test]
fn misc_30x16_rpy() {
    run(30, 16, 8000, 15962, 2);
}

#[test]
fn misc_21x8_off() {
    run(21, 8, 2000, 15963, 0);
}

#[test]
fn misc_21x8_rp() {
    run(21, 8, 2000, 15964, 1);
}

#[test]
fn misc_21x8_rpy() {
    run(21, 8, 2000, 15965, 2);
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

/// Wie [`row!`], aber für ein Feld aus einem Array, etwa `d_max[0]` (Achse Roll).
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

/// Die Wertezeilen von `cmsx_menuProfileOther` mit den Grenzen aus C
/// (src/main/cms/cms_menu_imu.c:671-729). Der Schritt ist 1, bei `TPA BRKPT` und
/// `TPA LOW BRKPT` 10; der Faktor der Gleitkommazeilen steht in `tables_match_c`.
/// `FF AVERAGING` hat in C das Maximum 4 bei vier Namen (C-Fund, siehe `lookup_tables`).
#[rustfmt::skip]
fn misc_rows() -> [Row; 31] {
    [
        row!("FF TRANSITION", 0, 100, PidProfiles, feedforward_transition), // 0 .. FEEDFORWARD_TRANSITION_MAX
        row!("FF AVERAGING", 0, 4, PidProfiles, feedforward_averaging), // max 4 bei vier Namen (C-Fund)
        row!("FF SMOOTHNESS", 0, 95, PidProfiles, feedforward_smooth_factor), // 0 .. FEEDFORWARD_SMOOTH_FACTOR_MAX
        row!("FF JITTER", 0, 20, PidProfiles, feedforward_jitter_factor), // 0 .. FEEDFORWARD_JITTER_FACTOR_MAX
        row!("FF BOOST", 0, 50, PidProfiles, feedforward_boost), // 0 .. FEEDFORWARD_BOOST_MAX
        row!("ANGLE P", 0, 200, PidProfiles, pid_3_P), // 0 .. ANGLE_P_GAIN_MAX
        row!("ANGLE FF", 0, 200, PidProfiles, pid_3_F),
        row!("ANGLE LIMIT", 10, 80, PidProfiles, angle_limit), // ANGLE_LIMIT_MIN .. ANGLE_LIMIT_MAX
        row!("ANGLE E_REF", 0, 100, PidProfiles, angle_earth_ref),
        row!("HORZN STR", 0, 100, PidProfiles, pid_3_I), // 0 .. HORIZON_LEVEL_STRENGTH_MAX
        row!("HORZN LIM_STK", 10, 200, PidProfiles, pid_3_D), // HORIZON_LIMIT_STICKS_MIN .. …_MAX
        row!("HORZN LIM_DEG", 10, 250, PidProfiles, horizon_limit_degrees),
        row!("AG GAIN", 0, 250, PidProfiles, anti_gravity_gain), // ANTI_GRAVITY_GAIN_OFF .. …_MAX
        row!("THR BOOST", 0, 100, PidProfiles, throttle_boost), // 0 .. THROTTLE_BOOST_MAX
        row!("THR LINEAR", 0, 150, PidProfiles, thrustLinearization), // 0 .. THRUST_LINEARIZATION_MAX
        row!("I_RELAX", 0, 4, PidProfiles, iterm_relax), // ITERM_RELAX_COUNT - 1
        row!("I_RELAX TYPE", 0, 1, PidProfiles, iterm_relax_type), // ITERM_RELAX_TYPE_COUNT - 1
        row!("I_RELAX CUTOFF", 1, 50, PidProfiles, iterm_relax_cutoff), // ITERM_RELAX_CUTOFF_MIN .. …_MAX
        row!("MTR OUT LIM %", 1, 100, PidProfiles, motor_output_limit), // MOTOR_OUTPUT_LIMIT_PERCENT_MIN .. …_MAX
        row!("AUTO CELL CNT", -1, 8, PidProfiles, auto_profile_cell_count), // AUTO_PROFILE_CELL_COUNT_CHANGE .. MAX_AUTO_DETECT_CELL_COUNT
        row_axis!("D_MAX ROLL", 0, 100, PidProfiles, d_max, 0),
        row_axis!("D_MAX PITCH", 0, 100, PidProfiles, d_max, 1),
        row_axis!("D_MAX YAW", 0, 100, PidProfiles, d_max, 2),
        row!("D_MAX GAIN", 0, 100, PidProfiles, d_max_gain), // 0 .. D_MAX_GAIN_MAX
        row!("D_MAX ADV", 0, 200, PidProfiles, d_max_advance), // 0 .. D_MAX_ADVANCE_MAX
        row!("VBAT_SAG_COMP", 0, 150, PidProfiles, vbat_sag_compensation), // 0 .. VBAT_SAG_COMPENSATION_MAX
        row!("TPA RATE", 0, 100, PidProfiles, tpa_rate), // 0 .. TPA_MAX
        row!("TPA BRKPT", 1000, 2000, PidProfiles, tpa_breakpoint),
        row!("TPA LOW RATE", 0, 100, PidProfiles, tpa_low_rate), // TPA_LOW_RATE_MIN .. TPA_MAX
        row!("TPA LOW BRKPT", 1000, 2000, PidProfiles, tpa_low_breakpoint),
        row!("EZDISARM THR", 0, 150, PidProfiles, landing_disarm_threshold),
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
/// dann die Tasten `keys`. Nach jeder Taste vergleicht [`Bench`] Bildschirm, Einstellungen
/// und Aufträge mit C. `simplified_pids_mode` bleibt 0, damit auch die D_MAX-Zeilen mit
/// ihren Slider-Marken erreichbar sind.
fn boundary(row: &Row, start: i64, keys: &[Key]) {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        c.get_at_mut::<PidProfiles>(0).simplified_pids_mode = 0;
        (row.set)(c, start);
    });
    assert_eq!((row.get)(&b.config), start, "Startwert für {:?}", row.text);
    b.open(&MENU, NAME);
    goto_row(&mut b, row.text);
    for &key in keys {
        b.key(key);
    }
}

/// Untere und obere Grenze jeder Wertezeile gegen C. Auf `min` muss Links den Wert halten,
/// Rechts um einen Schritt zählen und Links wieder auf `min` zurückgehen; auf `max`
/// umgekehrt (Rechts halten, Links um einen Schritt, Rechts zurück). Weicht eine Grenze
/// oder der Schritt in Rust auch nur um 1 von C ab, läuft spätestens hier der Vergleich
/// auseinander.
#[test]
fn bounds_misc() {
    for row in &misc_rows() {
        boundary(row, row.min, &[Key::Left, Key::Right, Key::Left]);
        boundary(row, row.max, &[Key::Right, Key::Left, Key::Right]);
    }
    // Die boolesche Zeile TPA LOW ALWYS setzt C absolut: Rechts 1, Links 0.
    let row = Row {
        text: "TPA LOW ALWYS",
        min: 0,
        max: 1,
        get: |c: &Config| i64::from(c.get::<PidProfiles>().tpa_low_always),
        set: |c: &mut Config, v: i64| c.get_mut::<PidProfiles>().tpa_low_always = v as u8,
    };
    boundary(&row, 0, &[Key::Left, Key::Right, Key::Left]);
    boundary(&row, 1, &[Key::Right, Key::Left, Key::Right]);
}

/// Öffnen und Verlassen ohne Änderung lässt jede Einstellung unverändert: `on_enter` liest
/// die Konfiguration in die Kopien, `on_exit` schreibt sie zurück. Je Feld ein eigener Wert
/// innerhalb der Grenzen, damit auch ein vertauschtes Feld auffällt; nach jedem Schritt
/// vergleicht [`Bench`] Bildschirm und Einstellungen mit C. Beim Verlassen fordert das Menü
/// das Einrichten an (C-FIX(F-100): erst schreiben, dann `pid_init` und `esc_endpoints`).
#[test]
fn copies_roundtrip() {
    let rows = misc_rows();
    let start: Vec<i64> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| r.min + (i as i64 * 7) % (r.max - r.min + 1))
        .collect();
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        c.get_at_mut::<PidProfiles>(0).simplified_pids_mode = 0;
        for (r, &v) in rows.iter().zip(&start) {
            (r.set)(c, v);
        }
    });
    for (r, &v) in rows.iter().zip(&start) {
        assert_eq!((r.get)(&b.config), v, "Startwert für {:?}", r.text);
    }
    b.open(&MENU, NAME);
    b.paint(); // Bildschirm mit den Kopien gegen C
    b.press(Key::Esc); // on_exit schreibt die Kopien zurück, compare_config prüft gegen C
    assert!(b.ask.pid_init, "Auftrag pid_init beim Verlassen");
    assert!(b.ask.esc_endpoints, "Auftrag esc_endpoints beim Verlassen");
    for (r, &v) in rows.iter().zip(&start) {
        assert_eq!((r.get)(&b.config), v, "nach dem Verlassen bei {:?}", r.text);
    }
}

/// Die Menütabellen gegen die C-Quellen: Texte, Arten, Grenzen und Marken je Zeile.
#[test]
fn tables_match_c() {
    let e = MENU.entries;
    let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
    assert_eq!(
        texts,
        [
            "-- OTHER PP --",
            "FF TRANSITION",
            "FF AVERAGING",
            "FF SMOOTHNESS",
            "FF JITTER",
            "FF BOOST",
            "ANGLE P",
            "ANGLE FF",
            "ANGLE LIMIT",
            "ANGLE E_REF",
            "HORZN STR",
            "HORZN LIM_STK",
            "HORZN LIM_DEG",
            "AG GAIN",
            "THR BOOST",
            "THR LINEAR",
            "I_RELAX",
            "I_RELAX TYPE",
            "I_RELAX CUTOFF",
            "LAUNCH CONTROL",
            "MTR OUT LIM %",
            "AUTO CELL CNT",
            "D_MAX ROLL",
            "D_MAX PITCH",
            "D_MAX YAW",
            "D_MAX GAIN",
            "D_MAX ADV",
            "VBAT_SAG_COMP",
            "TPA RATE",
            "TPA BRKPT",
            "TPA LOW RATE",
            "TPA LOW BRKPT",
            "TPA LOW ALWYS",
            "EZDISARM THR",
            "BACK"
        ]
    );
    // Überschrift mit Laufzeit-Text (C: pidProfileIndexString als Daten der Zeile)
    assert!(matches!(e[0].kind, Kind::Label(Some(_))), "Überschrift");
    // (Index, Art, Minimum, Maximum, Schritt) aus C; der Faktor steht bei den Gleitkomma-
    // zeilen daneben. Marken nur bei den D_MAX-Zeilen.
    #[rustfmt::skip]
    let want: &[(usize, &str, i64, i64, i64, u16)] = &[
        (1, "float", 0, 100, 1, 10),   // FF TRANSITION
        (3, "u8", 0, 95, 1, 0),        // FF SMOOTHNESS
        (4, "u8", 0, 20, 1, 0),        // FF JITTER
        (5, "u8", 0, 50, 1, 0),        // FF BOOST
        (6, "u8", 0, 200, 1, 0),       // ANGLE P
        (7, "u8", 0, 200, 1, 0),       // ANGLE FF
        (8, "u8", 10, 80, 1, 0),       // ANGLE LIMIT
        (9, "u8", 0, 100, 1, 0),       // ANGLE E_REF
        (10, "u8", 0, 100, 1, 0),      // HORZN STR
        (11, "u8", 10, 200, 1, 0),     // HORZN LIM_STK
        (12, "u8", 10, 250, 1, 0),     // HORZN LIM_DEG
        (13, "float", 0, 250, 1, 100), // AG GAIN
        (14, "u8", 0, 100, 1, 0),      // THR BOOST
        (15, "u8", 0, 150, 1, 0),      // THR LINEAR
        (18, "u8", 1, 50, 1, 0),       // I_RELAX CUTOFF
        (20, "u8", 1, 100, 1, 0),      // MTR OUT LIM %
        (21, "i8", -1, 8, 1, 0),       // AUTO CELL CNT
        (22, "u8", 0, 100, 1, 0),      // D_MAX ROLL
        (23, "u8", 0, 100, 1, 0),      // D_MAX PITCH
        (24, "u8", 0, 100, 1, 0),      // D_MAX YAW
        (25, "u8", 0, 100, 1, 0),      // D_MAX GAIN
        (26, "u8", 0, 200, 1, 0),      // D_MAX ADV
        (27, "u8", 0, 150, 1, 0),      // VBAT_SAG_COMP
        (28, "float", 0, 100, 1, 10),  // TPA RATE
        (29, "u16", 1000, 2000, 10, 0),// TPA BRKPT
        (30, "i8", 0, 100, 1, 0),      // TPA LOW RATE
        (31, "u16", 1000, 2000, 10, 0),// TPA LOW BRKPT
        (33, "u8", 0, 150, 1, 0),      // EZDISARM THR
    ];
    for &(i, art, min, max, step, factor) in want {
        let (a, n_min, n_max, n_step, n_factor) = match &e[i].kind {
            Kind::U8(n) => (
                "u8",
                i64::from(n.min),
                i64::from(n.max),
                i64::from(n.step),
                0,
            ),
            Kind::I8(n) => (
                "i8",
                i64::from(n.min),
                i64::from(n.max),
                i64::from(n.step),
                0,
            ),
            Kind::U16(n) => (
                "u16",
                i64::from(n.min),
                i64::from(n.max),
                i64::from(n.step),
                0,
            ),
            Kind::Float(n, f) => (
                "float",
                i64::from(n.min),
                i64::from(n.max),
                i64::from(n.step),
                i64::from(*f),
            ),
            _ => panic!("{} hat eine unbekannte Art", e[i].text),
        };
        assert_eq!(
            (a, n_min, n_max, n_step, n_factor),
            (art, min, max, step, i64::from(factor)),
            "Grenzen bei {}",
            e[i].text
        );
    }
    // Auswahlen: (Index, Maximum, Namen) aus C.
    for (i, max, names) in [
        (
            2usize,
            4u8,
            &["OFF", "2_POINT", "3_POINT", "4_POINT", "AUTO"][..],
        ),
        (16, 4, LOOKUP[44]),
        (17, 1, LOOKUP[45]),
    ] {
        match &e[i].kind {
            Kind::Tab {
                max: m,
                names: Names::Fixed(l),
                ..
            } => {
                assert_eq!(*m, max, "Maximum bei {}", e[i].text);
                assert_eq!(*l, names, "Namen bei {}", e[i].text);
            }
            _ => panic!("{} ist keine Auswahl", e[i].text),
        }
    }
    // Untermenü und boolesche Zeile
    match &e[19].kind {
        Kind::Submenu(m, None) => assert!(core::ptr::eq(*m, &LAUNCH), "LAUNCH CONTROL"),
        _ => panic!("LAUNCH CONTROL ist kein Untermenü"),
    }
    assert!(matches!(e[32].kind, Kind::Bool(_)), "TPA LOW ALWYS");
    // Marken der D_MAX-Zeilen (C: SLIDER_RP, SLIDER_RP, SLIDER_RPY)
    for (i, f) in [
        (22usize, flag::SLIDER_RP),
        (23, flag::SLIDER_RP),
        (24, flag::SLIDER_RPY),
    ] {
        assert_eq!(
            e[i].flags & (flag::SLIDER_RP | flag::SLIDER_RPY),
            f,
            "Marken bei {}",
            e[i].text
        );
    }
    assert!(matches!(e[34].kind, Kind::Back), "BACK");

    // Das Untermenü LAUNCH CONTROL gegen cmsx_menuLaunchControlEntries
    // (src/main/cms/cms_menu_imu.c:484-506).
    let l = LAUNCH.entries;
    let ltexts: Vec<&str> = l.iter().map(|x| x.text).collect();
    assert_eq!(
        ltexts,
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
    // Überschrift mit Laufzeit-Text: C trägt hier denselben Puffer pidProfileIndexString
    // wie das Menü MISC PP, das ihn beim Öffnen setzt.
    assert!(
        matches!(l[0].kind, Kind::Label(Some(_))),
        "Überschrift LAUNCH"
    );
    match &l[1].kind {
        Kind::Tab {
            max,
            names: Names::Fixed(n),
            ..
        } => {
            assert_eq!(*max, 2, "Maximum bei MODE");
            assert_eq!(*n, LOOKUP[49], "Namen bei MODE");
        }
        _ => panic!("MODE ist keine Auswahl"),
    }
    assert!(matches!(l[2].kind, Kind::Bool(_)), "ALLOW RESET");
    for (i, min, max) in [(3usize, 0u8, 90u8), (4, 0, 80), (5, 0, 200)] {
        match &l[i].kind {
            Kind::U8(n) => assert_eq!(
                (n.min, n.max, n.step),
                (min, max, 1),
                "Grenzen bei {}",
                l[i].text
            ),
            _ => panic!("{} hat eine unbekannte Art", l[i].text),
        }
    }
    assert!(matches!(l[6].kind, Kind::Back), "BACK LAUNCH");
}

/// Die Überschrift zeigt Nummer und Name des Profils, in Grossbuchstaben. C:
/// `setProfileIndexString` (src/main/cms/cms_menu_imu.c:79-95) in
/// `cmsx_profileOtherOnEnter`; die Nummer kommt aus `pidProfileIndex`, der Name aus
/// `currentPidProfile`. Dasselbe Bild zeigt die Kopfzeile des Untermenüs
/// `LAUNCH CONTROL`, weil beide Zeilen in C denselben Puffer als Daten haben.
#[test]
fn heading_profile_name() {
    let mut b = Bench::new(53, 20, |c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        let p = c.get_at_mut::<PidProfiles>(0);
        p.profileName = *b"test\0\0\0\0\0";
        p.simplified_pids_mode = 0;
    });
    b.screen.symbols = true;
    b.open(&MENU, NAME); // vergleicht den Bildschirm mit C
    b.paint();
    assert!(b.screen.text().contains("1 (TEST)"), "{}", b.screen.text());
    // Ins Untermenü LAUNCH CONTROL und dort dieselbe Überschrift.
    goto_row(&mut b, "LAUNCH CONTROL");
    b.key(Key::Right);
    assert!(
        b.screen.text().contains("-- LAUNCH CONTROL -- 1 (TEST)"),
        "{}",
        b.screen.text()
    );
}

/// `ANGLE FF` kürzt in C das 16-Bit-Feld `pid[PID_LEVEL].F` auf die 8-Bit-Kopie
/// `cmsx_angleFF` und löscht beim Zurückschreiben das hohe Byte (C-Fund, siehe
/// `Copies::pid_3_F` in `menus/profile_misc.rs`). Rust bildet das nach: Startwert 300
/// (0x012C) wird beim Öffnen zu 44 angezeigt und beim Verlassen als 44 gespeichert — auf
/// beiden Seiten gleich, der Vergleich nach jeder Taste prüft es gegen C.
#[test]
fn angle_ff_truncates() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        let p = c.get_at_mut::<PidProfiles>(0);
        p.simplified_pids_mode = 0;
        p.pid_3_F = 300;
    });
    assert_eq!(b.config.get_at::<PidProfiles>(0).pid_3_F, 300);
    b.open(&MENU, NAME);
    goto_row(&mut b, "ANGLE FF");
    b.paint(); // beide Seiten zeigen 44, der Vergleich läuft in paint
    assert!(b.screen.text().contains("44"), "{}", b.screen.text());
    b.press(Key::Esc); // on_exit schreibt 44 statt 300, compare_config prüft gegen C
    assert_eq!(b.config.get_at::<PidProfiles>(0).pid_3_F, 44);
}

/// Wert 4 der Zeile `FF AVERAGING`: C erlaubt ihn (Maximum 4) und liest den Namen hinter
/// der vier-elementigen Tabelle heraus; im Vergleichsbau steht dort `"AUTO"` (C-Fund, siehe
/// `lookup_tables`). Rust zeigt denselben Text und speichert denselben Wert.
#[test]
fn ff_averaging_value_four() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        let p = c.get_at_mut::<PidProfiles>(0);
        p.simplified_pids_mode = 0;
        p.feedforward_averaging = 3;
    });
    b.open(&MENU, NAME);
    goto_row(&mut b, "FF AVERAGING");
    b.key(Key::Right); // 3 -> 4, auf beiden Seiten
    assert!(b.screen.text().contains("AUTO"), "{}", b.screen.text());
    b.key(Key::Right); // bleibt auf 4 stehen
    b.press(Key::Esc);
    assert_eq!(b.config.get_at::<PidProfiles>(0).feedforward_averaging, 4);
}

/// Die Überschrift ist beim Öffnen eingefroren, wie C sie in `cmsx_profileOtherOnEnter`
/// (src/main/cms/cms_menu_imu.c:557) genau einmal mit `setProfileIndexString` in den
/// statischen Puffer `pidProfileIndexString` schreibt (ebd. 70, 79-95); beide Kopfzeilen
/// (`-- OTHER PP --` ebd. 672 und `-- LAUNCH CONTROL --` ebd. 485) lesen diesen Puffer.
/// Ändert sich der Profilname von aussen, während das Menü offen ist (etwa über MSP),
/// zeigt C weiterhin den alten Namen; ein live lesendes `heading` würde den neuen zeigen.
/// Der Test scheitert vor der Korrektur in `profile_misc.rs` (dort las `heading` live aus
/// der Konfiguration), wie derselbe Befund in `rates.rs` (T-1595) und `pids.rs` (T-1594).
#[test]
fn heading_frozen_while_open() {
    // 30 x 8: breit genug für die volle Überschrift, niedrig genug für Seitenwechsel.
    let mut b = Bench::new(30, 8, |c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        let p = c.get_at_mut::<PidProfiles>(0);
        p.simplified_pids_mode = 0;
        p.profileName = *b"test\0\0\0\0\0";
    });
    b.screen.symbols = true;
    b.open(&MENU, NAME);
    b.paint();
    // Externer Eingriff wie eine MSP-Nachricht, während das Menü offen ist
    b.set(|c| {
        c.get_at_mut::<PidProfiles>(0).profileName = *b"other\0\0\0\0";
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
    b.open(&MENU, NAME);
    b.paint();
    let text = b.screen.text();
    assert!(text.contains("OTH") && !text.contains("TES"), "{text}");
}

/// Beim Verlassen schreibt C in `pidProfilesMutable(pidProfileIndex)`
/// (src/main/cms/cms_menu_imu.c:616), also in das Profil, für das das Menü geöffnet wurde,
/// nicht in das aktive. Der Test öffnet das Menü bei aktivem Profil 1: In C steht der
/// statische `pidProfileIndex` dabei auf 0 (frisch geladene Bibliothek, das Menü wird
/// direkt geöffnet, `cmsx_menuImu_onEnter` lief nie), in Rust ist `state.imu.pid` 0.
/// Beide Seiten lesen darum Profil 0 und schreiben beim Verlassen dorthin zurück; ein
/// `exit`, das ins aktive Profil schriebe, würde Profil 1 verändern. Wie `launch_exit`
/// in derselben Datei und `rates::launch_exit` bildet Rust das nach.
#[test]
fn exit_writes_opened_profile() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 1;
        let p0 = c.get_at_mut::<PidProfiles>(0);
        p0.simplified_pids_mode = 0;
        p0.angle_limit = 20;
        p0.profileName = *b"zero\0\0\0\0\0";
        let p1 = c.get_at_mut::<PidProfiles>(1);
        p1.simplified_pids_mode = 0;
        p1.angle_limit = 60;
        p1.profileName = *b"one\0\0\0\0\0\0";
    });
    b.screen.symbols = true;
    // Beide Seiten zeigen die Nummer des geöffneten Profils (0) mit dem Namen des
    // aktiven (1): C mischt `pidProfileIndex` und `currentPidProfile` in der Überschrift.
    b.open(&MENU, NAME);
    b.paint();
    assert!(b.screen.text().contains("1 (ONE)"), "{}", b.screen.text());
    goto_row(&mut b, "ANGLE LIMIT");
    b.key(Key::Right); // Kopie 20 -> 21 auf beiden Seiten
    b.key(Key::Right); // 21 -> 22
    b.key(Key::Esc); // on_exit schreibt zurück, compare_config prüft gegen C
    assert_eq!(
        b.config.get_at::<PidProfiles>(0).angle_limit,
        22,
        "Profil 0 wurde beschrieben"
    );
    assert_eq!(
        b.config.get_at::<PidProfiles>(1).angle_limit,
        60,
        "Profil 1 bleibt unverändert"
    );
}
