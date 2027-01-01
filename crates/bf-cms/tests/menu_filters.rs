// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Die Menüs `FILTER GLB`, `DYN FILT`, `FILTER PP` und `COPY PROFILE` gegen C: zufällige
//! Startwerte und Tasten, nach jedem Schritt Bildschirm, Einstellungen und Aufträge gleich;
//! dazu die Grenzen jeder Wertezeile gegen C, die Kopien beim Öffnen und Verlassen, die
//! Menütabellen gegen die C-Quellen und die Kopieraktionen mit ihren Auswahlzeilen.

mod common;
use common::*;

use bf_cms::menu::{flag, Kind, Menu, Names};
use bf_cms::menus::filters::{COPY, DYNAMIC, GLOBAL, PROFILE};
use bf_cms::row::Key;
use bf_config::gen_pg::{
    ControlRateProfiles, DynNotchConfig, GyroConfig, PidProfiles, SystemConfig,
};
use bf_config::pg::Config;
use bf_oracle::Rng;

/// Symbole der Menüs in C. `cmsx_menuCopyProfile` ist in C nicht `static`, darum ohne
/// Dateinamen; die anderen drei sind modulintern.
const GLOBAL_NAME: &str = "cms_menu_imu.c:cmsx_menuFilterGlobal";
const DYNAMIC_NAME: &str = "cms_menu_imu.c:cmsx_menuDynFilt";
const PROFILE_NAME: &str = "cms_menu_imu.c:cmsx_menuFilterPerProfile";
const COPY_NAME: &str = "cmsx_menuCopyProfile";

/// Zufällige Startwerte, innerhalb der Grenzen der Menüs. Bei den Notch-Filtern bleibt die
/// Grenzfrequenz über der Abschneidefrequenz und bei den dynamischen Tiefpässen die
/// untere über der oberen nicht: Die Prüfung beim Start (`validateAndFixGyroConfig`,
/// `validateAndFixConfig` in src/main/config/config.c) setzt sonst die Grenzfrequenz auf 0.
/// Das aktive Profil bleibt 0, weil `state.imu.pid` von aussen nicht zu setzen ist; andere
/// Profile prüft T-1598. Die Kennzeichen in den Profilen 1 bis 3 machen ein Kopieren
/// sichtbar.
#[derive(Clone, Copy)]
struct Start {
    gyro_lpf1_static_hz: u16,
    gyro_lpf2_static_hz: u16,
    gyro_soft_notch_hz_1: u16,
    gyro_soft_notch_cutoff_1: u16,
    gyro_soft_notch_hz_2: u16,
    gyro_soft_notch_cutoff_2: u16,
    gyro_lpf1_dyn_min_hz: u16,
    gyro_lpf1_dyn_max_hz: u16,
    gyro_lpf1_dyn_expo: u8,
    simplified_gyro_filter: u8,
    dyn_notch_count: u8,
    dyn_notch_q: u16,
    dyn_notch_min_hz: u16,
    dyn_notch_max_hz: u16,
    dterm_lpf1_dyn_min_hz: u16,
    dterm_lpf1_dyn_max_hz: u16,
    dterm_lpf1_dyn_expo: u8,
    dterm_lpf1_static_hz: u16,
    dterm_lpf2_static_hz: u16,
    dterm_notch_hz: u16,
    dterm_notch_cutoff: u16,
    yaw_lowpass_hz: u16,
    simplified_dterm_filter: u8,
    /// (pid_0_P, yaw_lowpass_hz) der PID-Profile 1 bis 3
    other_pid: [(u8, u16); 3],
    /// (thrMid8, rcRates[0]) der Ratenprofile 1 bis 3
    other_rate: [(u8, u8); 3],
}

impl Start {
    fn random(rng: &mut Rng) -> Self {
        // Grenzfrequenz 1..=max, Abschneidefrequenz darunter.
        let notch = |rng: &mut Rng, max: i32| {
            let hz = pick(rng, 1, max) as u16;
            let cutoff = pick(rng, 0, i32::from(hz) - 1) as u16;
            (hz, cutoff)
        };
        // Obere Grenzfrequenz, untere höchstens so gross.
        let dyn_lp = |rng: &mut Rng| {
            let max = pick(rng, 0, 1000) as u16;
            let min = pick(rng, 0, i32::from(max)) as u16;
            (min, max)
        };
        let (hz1, cutoff1) = notch(rng, 500);
        let (hz2, cutoff2) = notch(rng, 500);
        let (dn_hz, dn_cutoff) = notch(rng, 1000);
        let (g_min, g_max) = dyn_lp(rng);
        let (d_min, d_max) = dyn_lp(rng);
        Self {
            gyro_lpf1_static_hz: pick(rng, 0, 1000) as u16,
            gyro_lpf2_static_hz: pick(rng, 0, 1000) as u16,
            gyro_soft_notch_hz_1: hz1,
            gyro_soft_notch_cutoff_1: cutoff1,
            gyro_soft_notch_hz_2: hz2,
            gyro_soft_notch_cutoff_2: cutoff2,
            gyro_lpf1_dyn_min_hz: g_min,
            gyro_lpf1_dyn_max_hz: g_max,
            gyro_lpf1_dyn_expo: pick(rng, 0, 10) as u8,
            simplified_gyro_filter: pick(rng, 0, 1) as u8,
            dyn_notch_count: pick(rng, 0, 7) as u8,
            dyn_notch_q: pick(rng, 1, 1000) as u16,
            dyn_notch_min_hz: pick(rng, 20, 250) as u16,
            dyn_notch_max_hz: pick(rng, 200, 1000) as u16,
            dterm_lpf1_dyn_min_hz: d_min,
            dterm_lpf1_dyn_max_hz: d_max,
            dterm_lpf1_dyn_expo: pick(rng, 0, 10) as u8,
            dterm_lpf1_static_hz: pick(rng, 0, 1000) as u16,
            dterm_lpf2_static_hz: pick(rng, 0, 1000) as u16,
            dterm_notch_hz: dn_hz,
            dterm_notch_cutoff: dn_cutoff,
            yaw_lowpass_hz: pick(rng, 0, 500) as u16,
            simplified_dterm_filter: pick(rng, 0, 1) as u8,
            other_pid: [
                (pick(rng, 0, 200) as u8, pick(rng, 0, 500) as u16),
                (pick(rng, 0, 200) as u8, pick(rng, 0, 500) as u16),
                (pick(rng, 0, 200) as u8, pick(rng, 0, 500) as u16),
            ],
            other_rate: [
                (pick(rng, 0, 100) as u8, pick(rng, 0, 200) as u8),
                (pick(rng, 0, 100) as u8, pick(rng, 0, 200) as u8),
                (pick(rng, 0, 100) as u8, pick(rng, 0, 200) as u8),
            ],
        }
    }

    fn apply(&self, c: &mut Config) {
        {
            let s = c.get_mut::<SystemConfig>();
            s.pidProfileIndex = 0;
            s.activeRateProfile = 0;
        }
        {
            let g = c.get_mut::<GyroConfig>();
            g.gyro_lpf1_static_hz = self.gyro_lpf1_static_hz;
            g.gyro_lpf2_static_hz = self.gyro_lpf2_static_hz;
            g.gyro_soft_notch_hz_1 = self.gyro_soft_notch_hz_1;
            g.gyro_soft_notch_cutoff_1 = self.gyro_soft_notch_cutoff_1;
            g.gyro_soft_notch_hz_2 = self.gyro_soft_notch_hz_2;
            g.gyro_soft_notch_cutoff_2 = self.gyro_soft_notch_cutoff_2;
            g.gyro_lpf1_dyn_min_hz = self.gyro_lpf1_dyn_min_hz;
            g.gyro_lpf1_dyn_max_hz = self.gyro_lpf1_dyn_max_hz;
            g.gyro_lpf1_dyn_expo = self.gyro_lpf1_dyn_expo;
            g.simplified_gyro_filter = self.simplified_gyro_filter;
        }
        {
            let d = c.get_mut::<DynNotchConfig>();
            d.dyn_notch_count = self.dyn_notch_count;
            d.dyn_notch_q = self.dyn_notch_q;
            d.dyn_notch_min_hz = self.dyn_notch_min_hz;
            d.dyn_notch_max_hz = self.dyn_notch_max_hz;
        }
        {
            let p = c.get_at_mut::<PidProfiles>(0);
            p.dterm_lpf1_dyn_min_hz = self.dterm_lpf1_dyn_min_hz;
            p.dterm_lpf1_dyn_max_hz = self.dterm_lpf1_dyn_max_hz;
            p.dterm_lpf1_dyn_expo = self.dterm_lpf1_dyn_expo;
            p.dterm_lpf1_static_hz = self.dterm_lpf1_static_hz;
            p.dterm_lpf2_static_hz = self.dterm_lpf2_static_hz;
            p.dterm_notch_hz = self.dterm_notch_hz;
            p.dterm_notch_cutoff = self.dterm_notch_cutoff;
            p.yaw_lowpass_hz = self.yaw_lowpass_hz;
            p.simplified_dterm_filter = self.simplified_dterm_filter;
            p.simplified_pids_mode = 0;
        }
        for (i, &(pid, yaw)) in self.other_pid.iter().enumerate() {
            let p = c.get_at_mut::<PidProfiles>(i + 1);
            p.pid_0_P = pid;
            p.yaw_lowpass_hz = yaw;
        }
        for (i, &(thr, rc)) in self.other_rate.iter().enumerate() {
            let r = c.get_at_mut::<ControlRateProfiles>(i + 1);
            r.thrMid8 = thr;
            r.rcRates[0] = rc;
        }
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

/// Ein Menü mit zufälligen Startwerten auf einem Bildschirm; `filters` setzt die
/// vereinfachten Filter (Gyro, D-Term), die die Zeilen mit `SLIDER_GYRO` beziehungsweise
/// `SLIDER_DTERM` sperren.
fn run(
    cols: u8,
    rows: u8,
    menu: &'static Menu,
    name: &str,
    keys: usize,
    seed: u32,
    filters: (u8, u8),
) {
    let mut rng = Rng::new(seed);
    let mut start = Start::random(&mut rng);
    start.simplified_gyro_filter = filters.0;
    start.simplified_dterm_filter = filters.1;
    let mut b = Bench::new(cols, rows, move |c| start.apply(c));
    // Der C-Bildschirm meldet sich als MSP und unterstützt OSD-Symbole (0x75/0x76).
    b.screen.symbols = true;
    walk(&mut b, menu, name, keys, &mut rng);
}

#[test]
fn global_30x16_gyro0_dterm0() {
    run(30, 16, &GLOBAL, GLOBAL_NAME, 4000, 15970, (0, 0));
}

#[test]
fn global_30x16_gyro1_dterm0() {
    run(30, 16, &GLOBAL, GLOBAL_NAME, 4000, 15971, (1, 0));
}

#[test]
fn global_30x16_gyro0_dterm1() {
    run(30, 16, &GLOBAL, GLOBAL_NAME, 4000, 15972, (0, 1));
}

#[test]
fn global_30x16_gyro1_dterm1() {
    run(30, 16, &GLOBAL, GLOBAL_NAME, 4000, 15973, (1, 1));
}

#[test]
fn dynamic_30x16_gyro0_dterm0() {
    run(30, 16, &DYNAMIC, DYNAMIC_NAME, 4000, 15974, (0, 0));
}

#[test]
fn dynamic_30x16_gyro1_dterm0() {
    run(30, 16, &DYNAMIC, DYNAMIC_NAME, 4000, 15975, (1, 0));
}

#[test]
fn dynamic_30x16_gyro0_dterm1() {
    run(30, 16, &DYNAMIC, DYNAMIC_NAME, 4000, 15976, (0, 1));
}

#[test]
fn dynamic_30x16_gyro1_dterm1() {
    run(30, 16, &DYNAMIC, DYNAMIC_NAME, 4000, 15977, (1, 1));
}

#[test]
fn profile_30x16_gyro0_dterm0() {
    run(30, 16, &PROFILE, PROFILE_NAME, 4000, 15978, (0, 0));
}

#[test]
fn profile_30x16_gyro1_dterm0() {
    run(30, 16, &PROFILE, PROFILE_NAME, 4000, 15979, (1, 0));
}

#[test]
fn profile_30x16_gyro0_dterm1() {
    run(30, 16, &PROFILE, PROFILE_NAME, 4000, 15980, (0, 1));
}

#[test]
fn profile_30x16_gyro1_dterm1() {
    run(30, 16, &PROFILE, PROFILE_NAME, 4000, 15981, (1, 1));
}

#[test]
fn copy_30x16_gyro0_dterm0() {
    run(30, 16, &COPY, COPY_NAME, 4000, 15982, (0, 0));
}

#[test]
fn copy_30x16_gyro1_dterm0() {
    run(30, 16, &COPY, COPY_NAME, 4000, 15983, (1, 0));
}

#[test]
fn copy_30x16_gyro0_dterm1() {
    run(30, 16, &COPY, COPY_NAME, 4000, 15984, (0, 1));
}

#[test]
fn copy_30x16_gyro1_dterm1() {
    run(30, 16, &COPY, COPY_NAME, 4000, 15985, (1, 1));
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

/// Die Wertezeilen von `cmsx_menuFilterGlobal` mit den Grenzen aus C
/// (src/main/cms/cms_menu_imu.c:781-790). Der Schritt ist überall 1.
#[rustfmt::skip]
fn global_rows() -> [Row; 6] {
    [
        row!("GYRO LPF1", 0, 1000, GyroConfig, gyro_lpf1_static_hz), // 0 .. LPF_MAX_HZ
        row!("GYRO LPF2", 0, 1000, GyroConfig, gyro_lpf2_static_hz), // 0 .. LPF_MAX_HZ
        row!("GYRO NF1", 0, 500, GyroConfig, gyro_soft_notch_hz_1),
        row!("GYRO NF1C", 0, 500, GyroConfig, gyro_soft_notch_cutoff_1),
        row!("GYRO NF2", 0, 500, GyroConfig, gyro_soft_notch_hz_2),
        row!("GYRO NF2C", 0, 500, GyroConfig, gyro_soft_notch_cutoff_2),
    ]
}

/// Die Wertezeilen von `cmsx_menuDynFilt` mit den Grenzen aus C
/// (src/main/cms/cms_menu_imu.c:873-888). Der Schritt ist überall 1. Die D-Term-Werte
/// liegen im Profil 0, weil das aktive Profil und `state.imu.pid` in allen Tests 0 sind.
#[rustfmt::skip]
fn dynamic_rows() -> [Row; 10] {
    [
        row!("NOTCH COUNT", 0, 7, DynNotchConfig, dyn_notch_count), // 0 .. DYN_NOTCH_COUNT_MAX
        row!("NOTCH Q", 1, 1000, DynNotchConfig, dyn_notch_q), // DYN_NOTCH_Q_MIN .. DYN_NOTCH_Q_MAX
        row!("NOTCH MIN HZ", 20, 250, DynNotchConfig, dyn_notch_min_hz), // DYN_NOTCH_MIN_HZ_MIN .. …_MAX
        row!("NOTCH MAX HZ", 200, 1000, DynNotchConfig, dyn_notch_max_hz), // DYN_NOTCH_MAX_HZ_MIN .. …_MAX
        row!("GYRO DLPF MIN", 0, 1000, GyroConfig, gyro_lpf1_dyn_min_hz), // 0 .. DYN_LPF_MAX_HZ
        row!("GYRO DLPF MAX", 0, 1000, GyroConfig, gyro_lpf1_dyn_max_hz), // 0 .. DYN_LPF_MAX_HZ
        row!("GYRO DLPF EXPO", 0, 10, GyroConfig, gyro_lpf1_dyn_expo),
        row!("DTERM DLPF MIN", 0, 1000, PidProfiles, dterm_lpf1_dyn_min_hz), // 0 .. DYN_LPF_MAX_HZ
        row!("DTERM DLPF MAX", 0, 1000, PidProfiles, dterm_lpf1_dyn_max_hz), // 0 .. DYN_LPF_MAX_HZ
        row!("DTERM DLPF EXPO", 0, 10, PidProfiles, dterm_lpf1_dyn_expo), // 0 .. DTERM_LPF1_DYN_EXPO_MAX
    ]
}

/// Die Wertezeilen von `cmsx_menuFilterPerProfile` mit den Grenzen aus C
/// (src/main/cms/cms_menu_imu.c:947-953). Der Schritt ist überall 1.
#[rustfmt::skip]
fn profile_rows() -> [Row; 5] {
    [
        row!("DTERM LPF1", 0, 1000, PidProfiles, dterm_lpf1_static_hz), // 0 .. LPF_MAX_HZ
        row!("DTERM LPF2", 0, 1000, PidProfiles, dterm_lpf2_static_hz), // 0 .. LPF_MAX_HZ
        row!("DTERM NF", 0, 1000, PidProfiles, dterm_notch_hz), // 0 .. LPF_MAX_HZ
        row!("DTERM NFCO", 0, 1000, PidProfiles, dterm_notch_cutoff), // 0 .. LPF_MAX_HZ
        row!("YAW LPF", 0, 500, PidProfiles, yaw_lowpass_hz), // 0 .. YAW_LOWPASS_HZ_MAX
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

/// Schaltet die vereinfachten Filter aus, damit keine Zeile gesperrt ist, und setzt den
/// Startwert der Zeile.
fn prepare(c: &mut Config) {
    c.get_mut::<GyroConfig>().simplified_gyro_filter = 0;
    c.get_mut::<SystemConfig>().pidProfileIndex = 0;
    c.get_mut::<SystemConfig>().activeRateProfile = 0;
    let p = c.get_at_mut::<PidProfiles>(0);
    p.simplified_dterm_filter = 0;
    p.simplified_pids_mode = 0;
}

/// Prüft einen Wert gegen C: Startwert `start` in der Konfiguration, Menü öffnen, zur Zeile,
/// dann die Tasten `keys`. Nach jeder Taste vergleicht [`Bench`] Bildschirm, Einstellungen und
/// Aufträge mit C.
fn boundary(menu: &'static Menu, name: &str, row: &Row, start: i64, keys: &[Key]) {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        prepare(c);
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
fn bounds_global() {
    bounds(&GLOBAL, GLOBAL_NAME, &global_rows());
}

#[test]
fn bounds_dynamic() {
    bounds(&DYNAMIC, DYNAMIC_NAME, &dynamic_rows());
}

#[test]
fn bounds_profile() {
    bounds(&PROFILE, PROFILE_NAME, &profile_rows());
}

/// Öffnen und Verlassen ohne Änderung lässt jede Einstellung unverändert: `on_enter` liest die
/// Konfiguration in die Kopien, `on_exit` schreibt sie zurück. Je Feld ein eigener Wert
/// innerhalb der Grenzen, damit auch ein vertauschtes Feld auffällt; nach jedem Schritt
/// vergleicht [`Bench`] Bildschirm und Einstellungen mit C. none der Menüs fordert das
/// Einrichten der Regler an, darum bleibt `pid_init` aus.
fn copies(menu: &'static Menu, name: &str, rows: &[Row], start: &[i64]) {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| {
        prepare(c);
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
    assert!(!b.ask.pid_init, "Auftrag pid_init beim Verlassen");
    assert!(!b.ask.esc_endpoints, "Auftrag esc_endpoints beim Verlassen");
    for (r, &v) in rows.iter().zip(start) {
        assert_eq!((r.get)(&b.config), v, "nach dem Verlassen bei {:?}", r.text);
    }
}

/// Startwerte je Zeile: ein eigener Wert innerhalb der Grenzen.
fn start_values(rows: &[Row]) -> Vec<i64> {
    rows.iter()
        .enumerate()
        .map(|(i, r)| r.min + (i as i64 * 7) % (r.max - r.min + 1))
        .collect()
}

#[test]
fn copies_global() {
    let rows = global_rows();
    copies(&GLOBAL, GLOBAL_NAME, &rows, &start_values(&rows));
}

#[test]
fn copies_dynamic() {
    let rows = dynamic_rows();
    copies(&DYNAMIC, DYNAMIC_NAME, &rows, &start_values(&rows));
}

#[test]
fn copies_profile() {
    let rows = profile_rows();
    copies(&PROFILE, PROFILE_NAME, &rows, &start_values(&rows));
}

/// Die Menütabellen gegen die C-Quellen: Texte, Arten, Grenzen und Marken je Zeile.
#[test]
fn tables_match_c() {
    // --- FILTER GLB: cmsx_menuFilterGlobalEntries (src/main/cms/cms_menu_imu.c:779-794) ---
    {
        let e = GLOBAL.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "-- FILTER GLB  --",
                "GYRO LPF1",
                "GYRO LPF2",
                "GYRO NF1",
                "GYRO NF1C",
                "GYRO NF2",
                "GYRO NF2C",
                "BACK"
            ]
        );
        assert!(matches!(e[0].kind, Kind::Label(None)), "Überschrift");
        assert!(GLOBAL.on_enter.is_some() && GLOBAL.on_exit.is_some());
        // (Text, Minimum, Maximum, Marken) aus C; der Schritt ist überall 1.
        let want: [(&str, i64, i64, u16); 6] = [
            ("GYRO LPF1", 0, 1000, flag::SLIDER_GYRO), // 0 .. LPF_MAX_HZ
            ("GYRO LPF2", 0, 1000, flag::SLIDER_GYRO), // 0 .. LPF_MAX_HZ
            ("GYRO NF1", 0, 500, 0),
            ("GYRO NF1C", 0, 500, 0),
            ("GYRO NF2", 0, 500, 0),
            ("GYRO NF2C", 0, 500, 0),
        ];
        for (entry, w) in e[1..7].iter().zip(want.iter()) {
            assert_eq!(entry.text, w.0);
            match &entry.kind {
                Kind::U16(n) => assert_eq!(
                    (i64::from(n.min), i64::from(n.max), i64::from(n.step)),
                    (w.1, w.2, 1),
                    "Grenzen bei {}",
                    entry.text
                ),
                _ => panic!("{} hat eine unbekannte Art", entry.text),
            }
            assert_eq!(
                entry.flags & flag::SLIDER_GYRO,
                w.3,
                "Marken bei {}",
                entry.text
            );
        }
        assert!(matches!(e[7].kind, Kind::Back), "BACK");
    }

    // --- DYN FILT: cmsx_menuDynFiltEntries (src/main/cms/cms_menu_imu.c:871-893) ---
    {
        let e = DYNAMIC.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "-- DYN FILT --",
                "NOTCH COUNT",
                "NOTCH Q",
                "NOTCH MIN HZ",
                "NOTCH MAX HZ",
                "GYRO DLPF MIN",
                "GYRO DLPF MAX",
                "GYRO DLPF EXPO",
                "DTERM DLPF MIN",
                "DTERM DLPF MAX",
                "DTERM DLPF EXPO",
                "BACK"
            ]
        );
        assert!(matches!(e[0].kind, Kind::Label(None)), "Überschrift");
        assert!(DYNAMIC.on_enter.is_some() && DYNAMIC.on_exit.is_some());
        // (Index, Art, Minimum, Maximum, Marken) aus C; der Schritt ist überall 1.
        let want: [(usize, &str, i64, i64, u16); 10] = [
            (1, "u8", 0, 7, 0),                     // 0 .. DYN_NOTCH_COUNT_MAX
            (2, "u16", 1, 1000, 0),                 // DYN_NOTCH_Q_MIN .. DYN_NOTCH_Q_MAX
            (3, "u16", 20, 250, 0),                 // DYN_NOTCH_MIN_HZ_MIN .. …_MAX
            (4, "u16", 200, 1000, 0),               // DYN_NOTCH_MAX_HZ_MIN .. …_MAX
            (5, "u16", 0, 1000, flag::SLIDER_GYRO), // 0 .. DYN_LPF_MAX_HZ
            (6, "u16", 0, 1000, flag::SLIDER_GYRO), // 0 .. DYN_LPF_MAX_HZ
            (7, "u8", 0, 10, 0),
            (8, "u16", 0, 1000, flag::SLIDER_DTERM), // 0 .. DYN_LPF_MAX_HZ
            (9, "u16", 0, 1000, flag::SLIDER_DTERM), // 0 .. DYN_LPF_MAX_HZ
            (10, "u8", 0, 10, 0),                    // 0 .. DTERM_LPF1_DYN_EXPO_MAX
        ];
        for (i, art, min, max, mark) in want {
            let entry = &e[i];
            let (a, lo, hi, step) = match &entry.kind {
                Kind::U8(n) => ("u8", i64::from(n.min), i64::from(n.max), i64::from(n.step)),
                Kind::U16(n) => ("u16", i64::from(n.min), i64::from(n.max), i64::from(n.step)),
                _ => panic!("{} hat eine unbekannte Art", entry.text),
            };
            assert_eq!(
                (a, lo, hi, step),
                (art, min, max, 1),
                "Grenzen bei {}",
                entry.text
            );
            assert_eq!(
                entry.flags & (flag::SLIDER_GYRO | flag::SLIDER_DTERM),
                mark,
                "Marken bei {}",
                entry.text
            );
        }
        assert!(matches!(e[11].kind, Kind::Back), "BACK");
    }

    // --- FILTER PP: cmsx_menuFilterPerProfileEntries (src/main/cms/cms_menu_imu.c:945-957) ---
    {
        let e = PROFILE.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "-- FILTER PP  --",
                "DTERM LPF1",
                "DTERM LPF2",
                "DTERM NF",
                "DTERM NFCO",
                "YAW LPF",
                "BACK"
            ]
        );
        assert!(matches!(e[0].kind, Kind::Label(None)), "Überschrift");
        assert!(PROFILE.on_enter.is_some() && PROFILE.on_exit.is_some());
        let want: [(&str, i64, i64, u16); 5] = [
            ("DTERM LPF1", 0, 1000, flag::SLIDER_DTERM), // 0 .. LPF_MAX_HZ
            ("DTERM LPF2", 0, 1000, flag::SLIDER_DTERM), // 0 .. LPF_MAX_HZ
            ("DTERM NF", 0, 1000, 0),                    // 0 .. LPF_MAX_HZ
            ("DTERM NFCO", 0, 1000, 0),                  // 0 .. LPF_MAX_HZ
            ("YAW LPF", 0, 500, 0),                      // 0 .. YAW_LOWPASS_HZ_MAX
        ];
        for (entry, w) in e[1..6].iter().zip(want.iter()) {
            assert_eq!(entry.text, w.0);
            match &entry.kind {
                Kind::U16(n) => assert_eq!(
                    (i64::from(n.min), i64::from(n.max), i64::from(n.step)),
                    (w.1, w.2, 1),
                    "Grenzen bei {}",
                    entry.text
                ),
                _ => panic!("{} hat eine unbekannte Art", entry.text),
            }
            assert_eq!(
                entry.flags & flag::SLIDER_DTERM,
                w.3,
                "Marken bei {}",
                entry.text
            );
        }
        assert!(matches!(e[6].kind, Kind::Back), "BACK");
    }

    // --- COPY PROFILE: cmsx_menuCopyProfileEntries (src/main/cms/cms_menu_imu.c:1019-1030) ---
    {
        let e = COPY.entries;
        let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
        assert_eq!(
            texts,
            [
                "-- COPY PROFILE --",
                "CPY PID PROF TO",
                "COPY PP",
                "CPY RATE PROF TO",
                "COPY RP",
                "BACK"
            ]
        );
        assert!(matches!(e[0].kind, Kind::Label(None)), "Überschrift");
        assert!(COPY.on_enter.is_some());
        // C: `.onExit = NULL`
        assert!(COPY.on_exit.is_none(), "on_exit bei COPY PROFILE");
        // Die Namen stehen in C in der lokalen Tabelle `cmsx_ProfileNames`
        // (src/main/cms/cms_menu_imu.c:975-980), nicht in einer Lookup-Tabelle aus
        // `settings.c`; darum gibt es kein Gegenstück in `LOOKUP`. Beide Auswahlzeilen
        // zählen 0 bis 3 (C: `OSD_TAB_t` mit `max = 3`, ebd. 982-983).
        for i in [1usize, 3] {
            match &e[i].kind {
                Kind::Tab {
                    max,
                    names: Names::Fixed(l),
                    ..
                } => {
                    assert_eq!(*max, 3, "Maximum bei {}", e[i].text);
                    assert_eq!(
                        *l,
                        ["-", "1", "2", "3"].as_slice(),
                        "Namen bei {}",
                        e[i].text
                    );
                }
                _ => panic!("{} ist keine Auswahl", e[i].text),
            }
        }
        for i in [2usize, 4] {
            assert!(
                matches!(e[i].kind, Kind::Call(_, None)),
                "Aufruf bei {}",
                e[i].text
            );
        }
        assert!(matches!(e[5].kind, Kind::Back), "BACK");
    }
}

/// Kennzeichen in allen vier PID- und Ratenprofilen, damit ein Kopieren sichtbar ist.
/// Das aktive Profil ist jeweils 0.
fn mark_profiles(c: &mut Config) {
    prepare(c);
    for i in 0..4usize {
        {
            let p = c.get_at_mut::<PidProfiles>(i);
            p.pid_0_P = 10 + i as u8;
            p.yaw_lowpass_hz = 100 + 10 * i as u16;
        }
        {
            let r = c.get_at_mut::<ControlRateProfiles>(i);
            r.thrMid8 = 20 + i as u8;
            r.rcRates[0] = 30 + i as u8;
        }
    }
}

/// `COPY PP` kopiert das aktive PID-Profil auf das gewählte Ziel. C: `cmsx_CopyPidProfile`
/// mit `pidCopyProfile` (src/main/cms/cms_menu_imu.c:995-1005, src/main/flight/pid_init.c:583-589):
/// Quelle ist die aktive Nummer aus `SystemConfig`, Ziel die Auswahl − 1.
#[test]
fn copy_pid_profile() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(mark_profiles);
    b.open(&COPY, COPY_NAME);
    goto_row(&mut b, "CPY PID PROF TO");
    b.key(Key::Right); // `-` -> `1`
    b.key(Key::Right); // `1` -> `2`, Ziel ist Profil 1
    goto_row(&mut b, "COPY PP");
    b.key(Key::Right); // kopiert Profil 0 nach 1, compare_config prüft gegen C
    for i in 0..4usize {
        let p = b.config.get_at::<PidProfiles>(i);
        let (pid, yaw) = if i == 1 {
            (10, 100)
        } else {
            (10 + i as u8, 100 + 10 * i as u16)
        };
        assert_eq!((p.pid_0_P, p.yaw_lowpass_hz), (pid, yaw), "PID-Profil {i}");
    }
}

/// Ziel gleich dem aktiven Profil: C kopiert nicht (`dstPidProfileIndex != srcPidProfileIndex`
/// in `pidCopyProfile`), die Profile bleiben unverändert.
#[test]
fn copy_pid_onto_active_is_noop() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(mark_profiles);
    b.open(&COPY, COPY_NAME);
    goto_row(&mut b, "CPY PID PROF TO");
    b.key(Key::Right); // `-` -> `1`, Ziel ist Profil 0, das aktive
    goto_row(&mut b, "COPY PP");
    b.key(Key::Right);
    for i in 0..4usize {
        let p = b.config.get_at::<PidProfiles>(i);
        assert_eq!(
            (p.pid_0_P, p.yaw_lowpass_hz),
            (10 + i as u8, 100 + 10 * i as u16),
            "PID-Profil {i}"
        );
    }
}

/// `COPY RP` kopiert das aktive Ratenprofil auf das gewählte Ziel. C:
/// `cmsx_CopyControlRateProfile` mit `copyControlRateProfile`
/// (src/main/cms/cms_menu_imu.c:1007-1017, src/main/fc/controlrate_profile.c:93-100).
#[test]
fn copy_rate_profile() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(mark_profiles);
    b.open(&COPY, COPY_NAME);
    goto_row(&mut b, "CPY RATE PROF TO");
    b.key(Key::Right); // `-` -> `1`
    b.key(Key::Right); // `1` -> `2`, Ziel ist Ratenprofil 1
    b.key(Key::Right); // `2` -> `3`, Ziel ist Ratenprofil 2
    goto_row(&mut b, "COPY RP");
    b.key(Key::Right); // kopiert Ratenprofil 0 nach 2, compare_config prüft gegen C
    for i in 0..4usize {
        let r = b.config.get_at::<ControlRateProfiles>(i);
        let (thr, rc) = if i == 2 {
            (20, 30)
        } else {
            (20 + i as u8, 30 + i as u8)
        };
        assert_eq!((r.thrMid8, r.rcRates[0]), (thr, rc), "Ratenprofil {i}");
    }
}

/// Ziel gleich dem aktiven Ratenprofil: C kopiert nicht, die Profile bleiben unverändert.
#[test]
fn copy_rate_onto_active_is_noop() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(mark_profiles);
    b.open(&COPY, COPY_NAME);
    goto_row(&mut b, "CPY RATE PROF TO");
    b.key(Key::Right); // `-` -> `1`, Ziel ist Ratenprofil 0, das aktive
    goto_row(&mut b, "COPY RP");
    b.key(Key::Right);
    for i in 0..4usize {
        let r = b.config.get_at::<ControlRateProfiles>(i);
        assert_eq!(
            (r.thrMid8, r.rcRates[0]),
            (20 + i as u8, 30 + i as u8),
            "Ratenprofil {i}"
        );
    }
}

/// Ohne gewähltes Ziel (`-`) tut `COPY PP` nichts. C: `if (cmsx_dstPidProfile > 0)`
/// (src/main/cms/cms_menu_imu.c:999).
#[test]
fn copy_without_destination_is_noop() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(mark_profiles);
    b.open(&COPY, COPY_NAME);
    goto_row(&mut b, "COPY PP");
    b.key(Key::Right);
    goto_row(&mut b, "COPY RP");
    b.key(Key::Right);
    for i in 0..4usize {
        let p = b.config.get_at::<PidProfiles>(i);
        assert_eq!(p.pid_0_P, 10 + i as u8, "PID-Profil {i}");
        let r = b.config.get_at::<ControlRateProfiles>(i);
        assert_eq!(r.thrMid8, 20 + i as u8, "Ratenprofil {i}");
    }
}

/// Stellt das aktive PID- und Ratenprofil auf `active` und gibt allen vier Profilen
/// erkennbare, verschiedene Werte. Die vereinfachten Filter bleiben aus, damit keine
/// Zeile gesperrt ist. Das Profil der Menükopien (`state.imu.pid`, C: das statische
/// `pidProfileIndex` in src/main/cms/cms_menu_imu.c:69) bleibt 0, weil die Menüs hier
/// direkt geöffnet werden und das PROFILE-Menü nie durchlaufen wurde; nur das aktive
/// Profil (`currentPidProfile`) ist `active`.
fn active_profiles(c: &mut Config, active: u8) {
    {
        let s = c.get_mut::<SystemConfig>();
        s.pidProfileIndex = active;
        s.activeRateProfile = active;
    }
    c.get_mut::<GyroConfig>().simplified_gyro_filter = 0;
    for i in 0..4usize {
        {
            let p = c.get_at_mut::<PidProfiles>(i);
            p.simplified_dterm_filter = 0;
            p.simplified_pids_mode = 0;
            p.dterm_lpf1_dyn_min_hz = 100 + 10 * i as u16;
            p.dterm_lpf1_dyn_max_hz = 500 + 10 * i as u16;
            p.dterm_lpf1_dyn_expo = i as u8;
            p.dterm_lpf1_static_hz = 200 + 10 * i as u16;
            p.dterm_lpf2_static_hz = 300 + 10 * i as u16;
            p.dterm_notch_hz = 400 + 10 * i as u16;
            p.dterm_notch_cutoff = 40 + 10 * i as u16;
            p.yaw_lowpass_hz = 100 + 10 * i as u16;
            p.pid_0_P = 10 + i as u8;
        }
        {
            let r = c.get_at_mut::<ControlRateProfiles>(i);
            r.thrMid8 = 20 + i as u8;
            r.rcRates[0] = 30 + i as u8;
        }
    }
}

/// Aktives Profil (2) ungleich dem Profil der Kopien (0): `cmsx_menuDynFilt_onEnter`
/// liest die D-Term-Werte aus `pidProfiles(pidProfileIndex)`, dem statischen Index 0
/// (src/main/cms/cms_menu_imu.c:835), `cmsx_menuDynFilt_onExit` schreibt sie nach
/// `currentPidProfile`, dem aktiven Profil 2 (ebd. 859). Rust muss aus `state.imu.pid`
/// lesen und nach `active_pid_mut` schreiben. Las Rust beim Öffnen das aktive Profil
/// lesen, wich der Bildschirmvergleich ab; schriebe es beim Verlassen dorthin statt ins
/// aktive Profil, der Konfigurationsvergleich.
#[test]
fn dynamic_reads_menu_profile_writes_active() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| active_profiles(c, 2));
    b.open(&DYNAMIC, DYNAMIC_NAME);
    // Die Anzeige zeigt die Werte von Profil 0 (100), nicht die des aktiven Profils 2 (120).
    goto_row(&mut b, "DTERM DLPF MIN");
    b.key(Key::Right); // Kopie 100 -> 101
    b.key(Key::Esc); // on_exit schreibt nach dem aktiven Profil 2
    assert_eq!(
        b.config.get_at::<PidProfiles>(0).dterm_lpf1_dyn_min_hz,
        100,
        "Profil 0 unverändert"
    );
    assert_eq!(
        b.config.get_at::<PidProfiles>(2).dterm_lpf1_dyn_min_hz,
        101,
        "Profil 2 hat den geänderten Wert"
    );
    assert_eq!(
        b.config.get_at::<PidProfiles>(1).dterm_lpf1_dyn_min_hz,
        110,
        "Profil 1 unverändert"
    );
}

/// Wie [`dynamic_reads_menu_profile_writes_active`] für `cmsx_menuFilterPerProfile`:
/// gelesen aus `pidProfiles(pidProfileIndex)` (src/main/cms/cms_menu_imu.c:918),
/// geschrieben nach `currentPidProfile` (ebd. 934).
#[test]
fn profile_reads_menu_profile_writes_active() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| active_profiles(c, 2));
    b.open(&PROFILE, PROFILE_NAME);
    goto_row(&mut b, "DTERM LPF1");
    b.key(Key::Right); // Kopie 200 -> 201
    b.key(Key::Esc); // on_exit schreibt nach dem aktiven Profil 2
    assert_eq!(
        b.config.get_at::<PidProfiles>(0).dterm_lpf1_static_hz,
        200,
        "Profil 0 unverändert"
    );
    assert_eq!(
        b.config.get_at::<PidProfiles>(2).dterm_lpf1_static_hz,
        201,
        "Profil 2 hat den geänderten Wert"
    );
}

/// `cmsx_CopyPidProfile` kopiert von `getCurrentPidProfileIndex()`, dem aktiven Profil 2
/// (src/main/cms/cms_menu_imu.c:1001, src/main/config/config.c:138), nicht vom Profil der
/// Kopien 0; Ziel ist die Auswahl minus 1 (`pidCopyProfile`, src/main/flight/pid_init.c:583).
#[test]
fn copy_pid_from_active_profile() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| active_profiles(c, 2));
    b.open(&COPY, COPY_NAME);
    goto_row(&mut b, "CPY PID PROF TO");
    b.key(Key::Right); // `-` -> `1`
    b.key(Key::Right); // `1` -> `2`, Ziel ist Profil 1
    goto_row(&mut b, "COPY PP");
    b.key(Key::Right); // kopiert Profil 2 nach 1
    for i in 0..4usize {
        let p = b.config.get_at::<PidProfiles>(i);
        let (pid, yaw) = if i == 1 {
            (12, 120) // Marken des aktiven Profils 2
        } else {
            (10 + i as u8, 100 + 10 * i as u16)
        };
        assert_eq!((p.pid_0_P, p.yaw_lowpass_hz), (pid, yaw), "PID-Profil {i}");
    }
}

/// Wie [`copy_pid_from_active_profile`] für `cmsx_CopyControlRateProfile` mit
/// `getCurrentControlRateProfileIndex()` (src/main/cms/cms_menu_imu.c:1013,
/// src/main/config/config.c:148, `copyControlRateProfile`
/// src/main/fc/controlrate_profile.c:93).
#[test]
fn copy_rate_from_active_profile() {
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    b.set(|c| active_profiles(c, 2));
    b.open(&COPY, COPY_NAME);
    goto_row(&mut b, "CPY RATE PROF TO");
    b.key(Key::Right); // `-` -> `1`
    b.key(Key::Right); // `1` -> `2`, Ziel ist Ratenprofil 1
    goto_row(&mut b, "COPY RP");
    b.key(Key::Right); // kopiert Ratenprofil 2 nach 1
    for i in 0..4usize {
        let r = b.config.get_at::<ControlRateProfiles>(i);
        let (thr, rc) = if i == 1 {
            (22, 32) // Marken des aktiven Ratenprofils 2
        } else {
            (20 + i as u8, 30 + i as u8)
        };
        assert_eq!((r.thrMid8, r.rcRates[0]), (thr, rc), "Ratenprofil {i}");
    }
}
