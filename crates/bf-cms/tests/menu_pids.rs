// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Die Menüs `PID` und `SIMPLIFIED TUNING` gegen C: zufällige Startwerte und Tasten, nach
//! jedem Schritt Bildschirm, Einstellungen und Aufträge gleich; dazu die Grenzen jeder
//! Wertezeile gegen C, die Kopien beim Öffnen und Verlassen, die Menütabellen gegen die
//! C-Quellen, die Auswahlnamen, die Überschrift mit Profilname, die gesperrten Zeilen der
//! vereinfachten Regler und das Rechnen beim Verlassen.

mod common;
use common::*;

use bf_cms::menu::{flag, Kind, Menu, Names};
use bf_cms::menus::pids::MENU as PID;
use bf_cms::menus::simplified::MENU as SIMPLIFIED;
use bf_cms::row::Key;
use bf_config::gen_cli::{Mode, CLI_VALUES, LOOKUP};
use bf_config::gen_pg::{GyroConfig, PidProfiles, SystemConfig};
use bf_config::pg::Config;
use bf_oracle::Rng;

/// Symbol des Menüs in C.
const PID_NAME: &str = "cms_menu_imu.c:cmsx_menuPid";
const SIMPLIFIED_NAME: &str = "cms_menu_imu.c:cmsx_menuSimplifiedTuning";

/// Die Namen der Zeile PID TUNING stehen in `LOOKUP[64]` (`lookupTableSimplifiedTuningPidsMode`,
/// src/main/cli/settings.c:549). Die Zählung stimmt, wenn `simplified_pids_mode` in
/// `gen_cli.rs` dieselbe Tabelle benutzt. GYRO TUNING und DTERM TUNING benutzen
/// `lookupTableOffOn` (`LOOKUP[0]`, src/main/cli/settings.c:161).
#[test]
fn lookup_tables() {
    assert_eq!(LOOKUP[64], ["OFF", "RP", "RPY"].as_slice());
    let mode = CLI_VALUES
        .iter()
        .find(|v| v.name == "simplified_pids_mode")
        .map(|v| v.mode);
    assert_eq!(mode, Some(Mode::Lookup { table: 64 }));
    assert_eq!(LOOKUP[0], ["OFF", "ON"].as_slice());
    for name in ["simplified_gyro_filter", "simplified_dterm_filter"] {
        let mode = CLI_VALUES.iter().find(|v| v.name == name).map(|v| v.mode);
        assert_eq!(mode, Some(Mode::Lookup { table: 0 }), "{name}");
    }
}

/// Zufällige Startwerte, innerhalb der Grenzen der Menüs und der Namenslisten. C liest bei
/// einem Wert ausserhalb etwa hinter `lookupTableSimplifiedTuningPidsMode` oder
/// `lookupTableOffOn` hinaus; darum bleiben die Auswahlen im erlaubten Bereich (PID TUNING
/// 0..=2, GYRO TUNING und DTERM TUNING 0..=1). Das aktive Profil bleibt 0, weil
/// `state.imu.pid` von aussen nicht zu setzen ist; andere Profile prüft T-1598.
#[derive(Clone, Copy)]
struct Start {
    pids_mode: u8,
    /// P, I, D, F je Achse (Roll, Pitch, Yaw)
    pid: [(u8, u8, u8, u16); 3],
    master_multiplier: u8,
    roll_pitch_ratio: u8,
    i_gain: u8,
    d_gain: u8,
    pi_gain: u8,
    d_max_gain: u8,
    feedforward_gain: u8,
    pitch_pi_gain: u8,
    dterm_filter: u8,
    dterm_filter_multiplier: u8,
    gyro_filter: u8,
    gyro_filter_multiplier: u8,
}

impl Start {
    fn random(rng: &mut Rng, pids_mode: u8) -> Self {
        let gain = |rng: &mut Rng| pick(rng, 0, 200) as u8;
        Self {
            pids_mode,
            pid: [
                (gain(rng), gain(rng), gain(rng), pick(rng, 0, 1000) as u16),
                (gain(rng), gain(rng), gain(rng), pick(rng, 0, 1000) as u16),
                (gain(rng), gain(rng), gain(rng), pick(rng, 0, 1000) as u16),
            ],
            master_multiplier: gain(rng),
            roll_pitch_ratio: gain(rng),
            i_gain: gain(rng),
            d_gain: gain(rng),
            pi_gain: gain(rng),
            d_max_gain: gain(rng),
            feedforward_gain: gain(rng),
            pitch_pi_gain: gain(rng),
            dterm_filter: pick(rng, 0, 1) as u8,
            dterm_filter_multiplier: gain(rng),
            gyro_filter: pick(rng, 0, 1) as u8,
            gyro_filter_multiplier: gain(rng),
        }
    }

    fn apply(&self, c: &mut Config) {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        let p = c.get_at_mut::<PidProfiles>(0);
        p.pid_0_P = self.pid[0].0;
        p.pid_0_I = self.pid[0].1;
        p.pid_0_D = self.pid[0].2;
        p.pid_0_F = self.pid[0].3;
        p.pid_1_P = self.pid[1].0;
        p.pid_1_I = self.pid[1].1;
        p.pid_1_D = self.pid[1].2;
        p.pid_1_F = self.pid[1].3;
        p.pid_2_P = self.pid[2].0;
        p.pid_2_I = self.pid[2].1;
        p.pid_2_D = self.pid[2].2;
        p.pid_2_F = self.pid[2].3;
        p.simplified_pids_mode = self.pids_mode;
        p.simplified_master_multiplier = self.master_multiplier;
        p.simplified_roll_pitch_ratio = self.roll_pitch_ratio;
        p.simplified_i_gain = self.i_gain;
        p.simplified_d_gain = self.d_gain;
        p.simplified_pi_gain = self.pi_gain;
        p.simplified_d_max_gain = self.d_max_gain;
        p.simplified_feedforward_gain = self.feedforward_gain;
        p.simplified_pitch_pi_gain = self.pitch_pi_gain;
        p.simplified_dterm_filter = self.dterm_filter;
        p.simplified_dterm_filter_multiplier = self.dterm_filter_multiplier;
        let g = c.get_mut::<GyroConfig>();
        g.simplified_gyro_filter = self.gyro_filter;
        g.simplified_gyro_filter_multiplier = self.gyro_filter_multiplier;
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
fn run(cols: u8, rows: u8, menu: &'static Menu, name: &str, keys: usize, seed: u32, mode: u8) {
    let mut rng = Rng::new(seed);
    let start = Start::random(&mut rng, mode);
    let mut b = Bench::new(cols, rows, move |c| start.apply(c));
    // Der C-Bildschirm meldet sich als MSP und unterstützt OSD-Symbole (0x75/0x76).
    b.screen.symbols = true;
    walk(&mut b, menu, name, keys, &mut rng);
}

#[test]
fn pid_30x16_off() {
    run(30, 16, &PID, PID_NAME, 5000, 1594, 0);
}

#[test]
fn pid_30x16_rp() {
    run(30, 16, &PID, PID_NAME, 5000, 1595, 1);
}

#[test]
fn pid_30x16_rpy() {
    run(30, 16, &PID, PID_NAME, 5000, 1596, 2);
}

/// Auf einem kleinen Bildschirm blättert das PID-Menü um; jeder Seitenwechsel löscht den
/// Bildschirm und zeichnet die Überschrift aus `Copies::heading` neu (siehe
/// [`heading_frozen_while_open`]). Auf 30 x 16 passt es auf eine Seite.
#[test]
fn pid_16x8_rpy() {
    run(16, 8, &PID, PID_NAME, 2000, 5594, 2);
}

/// Wie [`pid_16x8_rpy`] für das SIMPLIFIED-TUNING-Menü, das auch auf 30 x 16 umblättert.
#[test]
fn simplified_16x8_rpy() {
    run(16, 8, &SIMPLIFIED, SIMPLIFIED_NAME, 2000, 5595, 2);
}

#[test]
fn simplified_30x16_off() {
    run(30, 16, &SIMPLIFIED, SIMPLIFIED_NAME, 5000, 1597, 0);
}

#[test]
fn simplified_30x16_rp() {
    run(30, 16, &SIMPLIFIED, SIMPLIFIED_NAME, 5000, 1598, 1);
}

#[test]
fn simplified_30x16_rpy() {
    run(30, 16, &SIMPLIFIED, SIMPLIFIED_NAME, 5000, 1599, 2);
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

/// Die Wertezeilen von `cmsx_menuPid` mit den Grenzen aus C
/// (src/main/cms/cms_menu_imu.c:207-224). Der Schritt ist überall 1.
#[rustfmt::skip]
fn pid_rows() -> [Row; 12] {
    [
        row!("ROLL  P", 0, 200, PidProfiles, pid_0_P),
        row!("ROLL  I", 0, 200, PidProfiles, pid_0_I),
        row!("ROLL  D", 0, 200, PidProfiles, pid_0_D),
        row!("ROLL  F", 0, 1000, PidProfiles, pid_0_F), // 0 .. F_GAIN_MAX
        row!("PITCH P", 0, 200, PidProfiles, pid_1_P),
        row!("PITCH I", 0, 200, PidProfiles, pid_1_I),
        row!("PITCH D", 0, 200, PidProfiles, pid_1_D),
        row!("PITCH F", 0, 1000, PidProfiles, pid_1_F), // 0 .. F_GAIN_MAX
        row!("YAW   P", 0, 200, PidProfiles, pid_2_P),
        row!("YAW   I", 0, 200, PidProfiles, pid_2_I),
        row!("YAW   D", 0, 200, PidProfiles, pid_2_D),
        row!("YAW   F", 0, 1000, PidProfiles, pid_2_F), // 0 .. F_GAIN_MAX
    ]
}

/// Die Wertezeilen von `cmsx_menuSimplifiedTuning` mit den Grenzen aus C
/// (src/main/cms/cms_menu_imu.c:338-362). Der Schritt ist 5 bei den Gleitkommazeilen und 1
/// bei den Auswahlen.
#[rustfmt::skip]
fn simplified_rows() -> [Row; 13] {
    [
        row!("PID TUNING", 0, 2, PidProfiles, simplified_pids_mode), // PID_SIMPLIFIED_TUNING_MODE_COUNT - 1
        row!("D GAINS", 0, 200, PidProfiles, simplified_d_gain), // SIMPLIFIED_TUNING_PIDS_MIN .. SIMPLIFIED_TUNING_MAX
        row!("P&I GAINS", 0, 200, PidProfiles, simplified_pi_gain),
        row!("FF GAINS", 0, 200, PidProfiles, simplified_feedforward_gain),
        row!("D MAX", 0, 200, PidProfiles, simplified_d_max_gain),
        row!("I GAINS", 0, 200, PidProfiles, simplified_i_gain),
        row!("PITCH:ROLL D", 0, 200, PidProfiles, simplified_roll_pitch_ratio),
        row!("PITCH:ROLL P,I&FF", 0, 200, PidProfiles, simplified_pitch_pi_gain),
        row!("MASTER MULT", 0, 200, PidProfiles, simplified_master_multiplier),
        row!("GYRO TUNING", 0, 1, GyroConfig, simplified_gyro_filter),
        row!("GYRO MULT", 10, 200, GyroConfig, simplified_gyro_filter_multiplier), // SIMPLIFIED_TUNING_FILTERS_MIN .. SIMPLIFIED_TUNING_MAX
        row!("DTERM TUNING", 0, 1, PidProfiles, simplified_dterm_filter),
        row!("DTERM MULT", 10, 200, PidProfiles, simplified_dterm_filter_multiplier),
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
/// Aufträge mit C. `mode` setzt `simplified_pids_mode`, damit die Zeilen des PID-Menüs
/// erreichbar sind (bei RP und RPY sind sie gesperrt).
fn boundary(menu: &'static Menu, name: &str, row: &Row, start: i64, mode: u8, keys: &[Key]) {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        c.get_at_mut::<PidProfiles>(0).simplified_pids_mode = mode;
        (row.set)(c, start);
    });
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
fn bounds(menu: &'static Menu, name: &str, rows: &[Row], mode: u8) {
    for row in rows {
        boundary(
            menu,
            name,
            row,
            row.min,
            mode,
            &[Key::Left, Key::Right, Key::Left],
        );
        boundary(
            menu,
            name,
            row,
            row.max,
            mode,
            &[Key::Right, Key::Left, Key::Right],
        );
    }
}

#[test]
fn bounds_pid() {
    bounds(&PID, PID_NAME, &pid_rows(), 0);
}

#[test]
fn bounds_simplified() {
    bounds(&SIMPLIFIED, SIMPLIFIED_NAME, &simplified_rows(), 0);
}

/// Öffnen und Verlassen ohne Änderung lässt jede Einstellung unverändert: `on_enter` liest die
/// Konfiguration in die Kopien, `on_exit` schreibt sie zurück. Je Feld ein eigener Wert
/// innerhalb der Grenzen, damit auch ein vertauschtes Feld auffällt; nach jedem Schritt
/// vergleicht [`Bench`] Bildschirm und Einstellungen mit C.
fn copies(menu: &'static Menu, name: &str, rows: &[Row], start: &[i64], mode: u8, pid_init: bool) {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        // Zuerst der Mode, dann die Zeilen: Bei der Zeile PID TUNING überschreibt der
        // Startwert den Mode, bei den anderen Menüs bleibt er stehen.
        c.get_at_mut::<PidProfiles>(0).simplified_pids_mode = mode;
        for (r, &v) in rows.iter().zip(start) {
            (r.set)(c, v);
        }
    });
    for (r, &v) in rows.iter().zip(start) {
        assert_eq!((r.get)(&b.config), v, "Startwert für {:?}", r.text);
    }
    b.open(menu, name);
    b.paint(); // Bildschirm mit den Kopien gegen C
    b.press(Key::Esc); // on_exit schreibt die Kopien zurück, compare_config prüft gegen C
    assert_eq!(b.ask.pid_init, pid_init, "Auftrag pid_init beim Verlassen");
    for (r, &v) in rows.iter().zip(start) {
        assert_eq!((r.get)(&b.config), v, "nach dem Verlassen bei {:?}", r.text);
    }
}

#[test]
fn copies_pid() {
    let rows = pid_rows();
    let start: Vec<i64> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| r.min + (i as i64 * 7) % (r.max - r.min + 1))
        .collect();
    copies(&PID, PID_NAME, &rows, &start, 0, true);
}

#[test]
fn copies_simplified() {
    let rows = simplified_rows();
    let mut start: Vec<i64> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| r.min + (i as i64 * 7) % (r.max - r.min + 1))
        .collect();
    // PID TUNING auf RPY: Wäre apply beim Verlassen ohne Änderung gelaufen, wären die
    // PID-Werte neu gerechnet und der Vergleich mit C liefe auseinander.
    start[0] = 2;
    copies(&SIMPLIFIED, SIMPLIFIED_NAME, &rows, &start, 2, false);
}

/// Die Menütabellen gegen die C-Quellen: Texte, Arten, Grenzen und Marken je Zeile.
#[test]
fn tables_match_c() {
    // --- PID: cmsx_menuPidEntries (src/main/cms/cms_menu_imu.c:205-226) ---
    {
        let e = PID.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "-- PID --",
                "ROLL  P",
                "ROLL  I",
                "ROLL  D",
                "ROLL  F",
                "PITCH P",
                "PITCH I",
                "PITCH D",
                "PITCH F",
                "YAW   P",
                "YAW   I",
                "YAW   D",
                "YAW   F",
                "BACK"
            ]
        );
        // Überschrift mit Laufzeit-Text (C: pidProfileIndexString als Daten der Zeile)
        assert!(matches!(e[0].kind, Kind::Label(Some(_))), "Überschrift");
        // (Text, Art, Minimum, Maximum, Marken) aus C; der Schritt ist überall 1.
        let want: [(&str, &str, i64, i64, u16); 12] = [
            ("ROLL  P", "u8", 0, 200, flag::SLIDER_RP),
            ("ROLL  I", "u8", 0, 200, flag::SLIDER_RP),
            ("ROLL  D", "u8", 0, 200, flag::SLIDER_RP),
            ("ROLL  F", "u16", 0, 1000, flag::SLIDER_RP), // 0 .. F_GAIN_MAX
            ("PITCH P", "u8", 0, 200, flag::SLIDER_RP),
            ("PITCH I", "u8", 0, 200, flag::SLIDER_RP),
            ("PITCH D", "u8", 0, 200, flag::SLIDER_RP),
            ("PITCH F", "u16", 0, 1000, flag::SLIDER_RP),
            ("YAW   P", "u8", 0, 200, flag::SLIDER_RPY),
            ("YAW   I", "u8", 0, 200, flag::SLIDER_RPY),
            ("YAW   D", "u8", 0, 200, flag::SLIDER_RPY),
            ("YAW   F", "u16", 0, 1000, flag::SLIDER_RPY),
        ];
        for (entry, w) in e[1..13].iter().zip(want.iter()) {
            assert_eq!(entry.text, w.0);
            let (art, min, max, step) = match &entry.kind {
                Kind::U8(n) => ("u8", i64::from(n.min), i64::from(n.max), i64::from(n.step)),
                Kind::U16(n) => ("u16", i64::from(n.min), i64::from(n.max), i64::from(n.step)),
                _ => panic!("{} hat eine unbekannte Art", entry.text),
            };
            assert_eq!(
                (art, min, max, step),
                (w.1, w.2, w.3, 1),
                "Grenzen bei {}",
                entry.text
            );
            assert_eq!(
                entry.flags & (flag::SLIDER_RP | flag::SLIDER_RPY),
                w.4,
                "Marken bei {}",
                entry.text
            );
        }
        assert!(matches!(e[13].kind, Kind::Back), "BACK");
    }

    // --- SIMPLIFIED TUNING: cmsx_menuSimplifiedTuningEntries (cms_menu_imu.c:336-364) ---
    {
        let e = SIMPLIFIED.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "-- SIMPLIFIED PID --",
                "PID TUNING",
                "-- BASIC --",
                "D GAINS",
                "P&I GAINS",
                "FF GAINS",
                "-- EXPERT --",
                "D MAX",
                "I GAINS",
                "PITCH:ROLL D",
                "PITCH:ROLL P,I&FF",
                "MASTER MULT",
                "-- SIMPLIFIED FILTER --",
                "GYRO TUNING",
                "GYRO MULT",
                "DTERM TUNING",
                "DTERM MULT",
                "BACK"
            ]
        );
        for &i in &[0usize, 2, 6, 12] {
            assert!(matches!(e[i].kind, Kind::Label(None)), "Überschrift {i}");
        }
        // Auswahlen: (Index, Maximum, Namen) aus C.
        for (i, max, names) in [
            (1usize, 2u8, LOOKUP[64]),
            (13, 1, LOOKUP[0]),
            (15, 1, LOOKUP[0]),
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
        // Gleitkommazeilen: (Index, Minimum, Maximum, Schritt, Faktor) aus C.
        let floats: [(usize, u8, u8, u8, u16); 10] = [
            (3, 0, 200, 5, 10),   // D GAINS
            (4, 0, 200, 5, 10),   // P&I GAINS
            (5, 0, 200, 5, 10),   // FF GAINS
            (7, 0, 200, 5, 10),   // D MAX
            (8, 0, 200, 5, 10),   // I GAINS
            (9, 0, 200, 5, 10),   // PITCH:ROLL D
            (10, 0, 200, 5, 10),  // PITCH:ROLL P,I&FF
            (11, 0, 200, 5, 10),  // MASTER MULT
            (14, 10, 200, 5, 10), // GYRO MULT
            (16, 10, 200, 5, 10), // DTERM MULT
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
        assert!(matches!(e[17].kind, Kind::Back), "BACK");
    }
}

/// Die Überschrift zeigt Nummer und Name des Profils, in Grossbuchstaben. C:
/// `setProfileIndexString` (src/main/cms/cms_menu_imu.c:79-95) in `cmsx_PidOnEnter`;
/// die Nummer kommt aus `pidProfileIndex`, der Name aus `currentPidProfile`.
#[test]
fn heading_profile_name() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        let p = c.get_at_mut::<PidProfiles>(0);
        p.profileName = *b"test\0\0\0\0\0";
        p.simplified_pids_mode = 0;
    });
    b.screen.symbols = true;
    b.open(&PID, PID_NAME); // vergleicht den Bildschirm mit C
    b.paint();
    assert!(b.screen.text().contains("1 (TEST)"), "{}", b.screen.text());
}

/// Gesperrte Zeilen der vereinfachten Regler: Bei RP tragen die Zeilen mit `SLIDER_RP` ein
/// 'S' und der Zeiger überspringt sie, bei RPY auch die mit `SLIDER_RPY`. C:
/// `rowSliderOverride` und `rowIsSkippable` (src/main/cms/cms.c:666-706).
#[test]
fn locked_rows_rp() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_at_mut::<PidProfiles>(0).simplified_pids_mode = 1;
    });
    b.screen.symbols = true;
    b.open(&PID, PID_NAME);
    b.paint();
    // Roll und Pitch (SLIDER_RP) sind gesperrt, Yaw (SLIDER_RPY) nicht.
    assert_eq!(
        b.screen.text().matches('S').count(),
        8,
        "{}",
        b.screen.text()
    );
    assert_eq!(b.c_row().as_deref(), Some("YAW   P"));
}

#[test]
fn locked_rows_rpy() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_at_mut::<PidProfiles>(0).simplified_pids_mode = 2;
    });
    b.screen.symbols = true;
    b.open(&PID, PID_NAME);
    b.paint();
    assert_eq!(
        b.screen.text().matches('S').count(),
        12,
        "{}",
        b.screen.text()
    );
    assert_eq!(b.c_row().as_deref(), Some("BACK"));
}

/// Zwischen zwei Bildern steht der Zeiger auch auf einer gesperrten Zeile; C prüft das in
/// `cmsHandleKey` nicht und ändert den Wert dort trotzdem (src/main/cms/cms.c:1058-1230).
/// Erst das nächste Bild schiebt den Zeiger weiter.
#[test]
fn locked_row_changes_before_draw() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_at_mut::<PidProfiles>(0).simplified_pids_mode = 1;
    });
    b.screen.symbols = true;
    b.open(&PID, PID_NAME);
    b.paint();
    assert_eq!(
        b.c_row().as_deref(),
        Some("YAW   P"),
        "Zeiger nach dem Bild"
    );
    // Sechs mal Down ohne Bild: über Yaw, BACK und den Seitenwechsel auf ROLL P.
    for _ in 0..6 {
        b.press(Key::Down);
    }
    assert_eq!(b.c_row().as_deref(), Some("ROLL  P"));
    b.press(Key::Right); // ändert den Wert auf der gesperrten Zeile, wie C
    b.paint();
    assert_eq!(
        b.c_row().as_deref(),
        Some("YAW   P"),
        "Zeiger springt weiter"
    );
}

/// Eine Änderung wird beim Verlassen geschrieben und gerechnet: `on_exit` übernimmt die
/// Kopien und ruft `applySimplifiedTuning` (C: `cmsx_simplifiedTuningOnExit`,
/// src/main/cms/cms_menu_imu.c:289-334). Der Vergleich nach jeder Taste prüft das gegen C;
/// hier steht die Wirkung zusätzlich im Bild.
#[test]
fn simplified_apply_on_change() {
    let mut b = Bench::new(30, 16, |c| {
        let p = c.get_at_mut::<PidProfiles>(0);
        p.simplified_pids_mode = 2;
        p.simplified_master_multiplier = 100;
        p.pid_0_P = 45;
    });
    b.screen.symbols = true;
    b.open(&SIMPLIFIED, SIMPLIFIED_NAME);
    goto_row(&mut b, "MASTER MULT");
    b.key(Key::Right); // 100 -> 105
    b.press(Key::Esc); // on_exit schreibt und rechnet, compare_config prüft gegen C
    let p = b.config.get_at::<PidProfiles>(0);
    assert_eq!(p.simplified_master_multiplier, 105);
    assert_ne!(p.pid_0_P, 45, "apply hat die PIDs neu gerechnet");
}

/// Die Überschrift friert beim Öffnen ein wie C: `cmsx_PidOnEnter` schreibt
/// `pidProfileIndexString` genau einmal (src/main/cms/cms_menu_imu.c:182). Eine Änderung des
/// Profilnamens von aussen, während das Menü offen ist (etwa MSP2TEXT_PID_PROFILE_NAME,
/// src/main/msp/msp.c:4589), darf die Anzeige nicht ändern — auch nicht nach einem
/// Seitenwechsel, der den Bildschirm löscht und die Überschrift neu zeichnet. Erst das
/// erneute Öffnen übernimmt den neuen Namen. Der kleine Bildschirm erzwingt Seitenwechsel;
/// auf 30 x 16 passt das PID-Menü auf eine Seite, dort wird die Überschrift nie neu
/// gezeichnet. Vor der Korrektur las Rust den Namen bei jedem Zeichnen live und der
/// Vergleich lief hier auseinander (C: `1 (TES…`, Rust: `1 (OTH…`).
#[test]
fn heading_frozen_while_open() {
    let mut b = Bench::new(16, 8, |c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        let p = c.get_at_mut::<PidProfiles>(0);
        p.profileName = *b"test\0\0\0\0\0";
        p.simplified_pids_mode = 0;
    });
    b.screen.symbols = true;
    b.open(&PID, PID_NAME);
    b.paint();
    // Externer Eingriff wie MSP2TEXT_PID_PROFILE_NAME, während das Menü offen ist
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
    // Erneutes Öffnen übernimmt den neuen Namen auf beiden Seiten. Esc schließt das bei
    // `bf_cms_start` geöffnete Wurzelmenü in C nicht (cmsMenuBack kehrt bei menuStackIdx 0
    // nach onExit zurück), darum startet der Vergleich neu.
    b.restart();
    b.screen.symbols = true;
    b.open(&PID, PID_NAME);
    b.paint();
    let text = b.screen.text();
    assert!(text.contains("OTH") && !text.contains("TES"), "{text}");
}
