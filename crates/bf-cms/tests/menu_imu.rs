// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_imu.c
//! Das Menü `-- PROFILE --` gegen C: zufällige Profile und Profilnamen, zufällige Tasten
//! durch alle Untermenüs, nach jedem Schritt Bildschirm, Einstellungen und Aufträge
//! gleich; dazu die Menütabelle gegen die C-Quelle, der Profilwechsel beim Ändern der
//! Auswahlzeilen und beim Verlassen sowie die Profilnamen in den Auswahlzeilen. Die
//! Grenzen der Profilnummern (Namen und Wechsel bei 4 und darüber) prüft die Rust-Seite
//! allein, denn C liesse dort outside der Felder lesen (undefiniert).

mod common;
use common::*;

use bf_cms::menu::{Ctx, Entry, Info, Kind, Menu, Names, Requests};
use bf_cms::menus::imu::MENU;
use bf_cms::menus::{filters, pids, profile_misc, rates, simplified, State};
use bf_cms::row::Key;
use bf_cms::Text;
use bf_config::gen_pg::{ControlRateProfiles, GyroConfig, PidProfiles, SystemConfig};
use bf_config::pg::Config;
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;

/// Symbol des Menüs in C; `cmsx_menuImu` ist nicht `static`, darum ohne Dateinamen.
const NAME: &str = "cmsx_menuImu";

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

/// Zufällige Profilnamen für alle vier PID- und Ratenprofile, dazu zufällige
/// Kennzeichen in den Profilen, damit ein Wechsel sichtbar ist. Die vereinfachten
/// Regler bleiben aus, damit keine Zeile gesperrt ist.
fn random_setup(b: &mut Bench, rng: &mut Rng) {
    let pid_names: [[u8; 9]; 4] = [
        random_name(rng),
        random_name(rng),
        random_name(rng),
        random_name(rng),
    ];
    let rate_names: [[u8; 9]; 4] = [
        random_name(rng),
        random_name(rng),
        random_name(rng),
        random_name(rng),
    ];
    let pid_marks: [u8; 4] = [
        pick(rng, 0, 200) as u8,
        pick(rng, 0, 200) as u8,
        pick(rng, 0, 200) as u8,
        pick(rng, 0, 200) as u8,
    ];
    let rate_marks: [u8; 4] = [
        pick(rng, 0, 100) as u8,
        pick(rng, 0, 100) as u8,
        pick(rng, 0, 100) as u8,
        pick(rng, 0, 100) as u8,
    ];
    let (pid, rate) = (pick(rng, 0, 3) as u8, pick(rng, 0, 3) as u8);
    b.set(|c| {
        for i in 0..4usize {
            let p = c.get_at_mut::<PidProfiles>(i);
            p.profileName = pid_names[i];
            p.pid_0_P = pid_marks[i];
            p.simplified_pids_mode = 0;
            p.simplified_dterm_filter = 0;
            let r = c.get_at_mut::<ControlRateProfiles>(i);
            r.profileName = rate_names[i];
            r.thrMid8 = rate_marks[i];
        }
        c.get_mut::<GyroConfig>().simplified_gyro_filter = 0;
        let s = c.get_mut::<SystemConfig>();
        s.pidProfileIndex = pid;
        s.activeRateProfile = rate;
    });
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

/// Ein Lauf mit zufälligen Profilen und Profilnamen auf einem Bildschirm.
fn run(cols: u8, rows: u8, keys: usize, seed: u32) {
    let mut rng = Rng::new(seed);
    let mut b = Bench::new(cols, rows, |_| {});
    b.screen.symbols = true;
    random_setup(&mut b, &mut rng);
    walk(&mut b, &MENU, NAME, keys, &mut rng);
}

#[test]
fn walk_30x16() {
    run(30, 16, 20_000, 15980);
}

#[test]
fn walk_53x20() {
    run(53, 20, 5_000, 15981);
}

/// Die Menütabelle gegen die C-Quelle `cmsx_menuImuEntries`
/// (src/main/cms/cms_menu_imu.c:1045-1071): Texte, Arten und Ziele je Zeile.
#[test]
fn tables_match_c() {
    let e = MENU.entries;
    let texts: Vec<&str> = e.iter().map(|x| x.text).collect();
    assert_eq!(
        texts,
        [
            "-- PROFILE --",
            "PID PROF",
            "PID",
            "SIMPLIFIED TUNING",
            "MISC PP",
            "FILT PP",
            "RATE PROF",
            "RATE",
            "FILT GLB",
            "DYN FILT",
            "COPY PROF",
            "BACK"
        ]
    );
    assert!(matches!(e[0].kind, Kind::Label(None)), "Überschrift");
    assert!(MENU.on_enter.is_some() && MENU.on_exit.is_some());

    // PID PROF: Auswahl 0 bis PID_PROFILE_COUNT - 1 = 3, Namen zur Laufzeit
    match &e[1].kind {
        Kind::Tab {
            max,
            names: Names::Run(_),
            ..
        } => assert_eq!(*max, 3, "Maximum bei PID PROF"),
        _ => panic!("PID PROF ist keine Auswahl mit Laufzeit-Namen"),
    }
    assert!(e[1].changed.is_some(), "PID PROF hat on_change");

    // Untermenüs: (Index, Ziel)
    for (i, target) in [
        (2usize, &pids::MENU as *const Menu),
        (3, &simplified::MENU as *const Menu),
        (4, &profile_misc::MENU as *const Menu),
        (5, &filters::PROFILE as *const Menu),
        (7, &rates::MENU as *const Menu),
        (8, &filters::GLOBAL as *const Menu),
        (9, &filters::DYNAMIC as *const Menu),
        (10, &filters::COPY as *const Menu),
    ] {
        match &e[i].kind {
            Kind::Submenu(m, None) => {
                assert!(core::ptr::eq(*m, target), "Untermenü bei {}", e[i].text)
            }
            _ => panic!("{} ist kein Untermenü", e[i].text),
        }
    }

    // RATE PROF: Auswahl 0 bis CONTROL_RATE_PROFILE_COUNT - 1 = 3, Namen zur Laufzeit
    match &e[6].kind {
        Kind::Tab {
            max,
            names: Names::Run(_),
            ..
        } => assert_eq!(*max, 3, "Maximum bei RATE PROF"),
        _ => panic!("RATE PROF ist keine Auswahl mit Laufzeit-Namen"),
    }
    assert!(e[6].changed.is_some(), "RATE PROF hat on_change");

    assert!(matches!(e[11].kind, Kind::Back), "BACK");
}

/// Stellt den Zeiger mit `Down` auf die Zeile mit `text`, über Seiten hinweg.
fn goto_row(b: &mut Bench, text: &str) {
    for _ in 0..64 {
        if b.c_row().as_deref() == Some(text) {
            return;
        }
        b.key(Key::Down);
    }
    panic!("Zeile {text:?} nicht erreicht");
}

/// Der Profilwechsel beim Ändern der Auswahlzeile `PID PROF`: C ruft
/// `cmsx_profileIndexOnChange` (src/main/cms/cms_menu_imu.c:141-149), das
/// `pidProfileIndex = tmpPidProfileIndex` setzt und `changePidProfile` aufruft.
/// `changePidProfile` (src/main/config/config.c:893-906) schreibt
/// `systemConfigMutable()->pidProfileIndex` und richtet Regler, Mischer und Raten neu
/// ein. Rust schreibt die Nummer und meldet `ask.pid_profile`; `press` vergleicht die
/// Konfiguration gegen C, die Assertion prüft den Auftrag.
#[test]
fn pid_profile_switch_on_change() {
    let mut rng = Rng::new(15982);
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    random_setup(&mut b, &mut rng);
    b.set(|c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        c.get_mut::<SystemConfig>().activeRateProfile = 0;
    });
    b.open(&MENU, NAME);
    goto_row(&mut b, "PID PROF");
    // Rechts: 0 -> 1, der Wechsel wird sofort wirksam
    b.press(Key::Right);
    assert_eq!(b.config.get::<SystemConfig>().pidProfileIndex, 1);
    assert_eq!(b.ask.pid_profile, Some(1));
    // Noch mal rechts: 1 -> 2
    b.press(Key::Right);
    assert_eq!(b.config.get::<SystemConfig>().pidProfileIndex, 2);
    assert_eq!(b.ask.pid_profile, Some(2));
    // Links zurück: 2 -> 1
    b.press(Key::Left);
    assert_eq!(b.config.get::<SystemConfig>().pidProfileIndex, 1);
    assert_eq!(b.ask.pid_profile, Some(1));
}

/// Wie [`pid_profile_switch_on_change`] für `RATE PROF`. C:
/// `cmsx_rateProfileIndexOnChange` (src/main/cms/cms_menu_imu.c:151-159) mit
/// `changeControlRateProfile` (src/main/fc/controlrate_profile.c:83-90).
#[test]
fn rate_profile_switch_on_change() {
    let mut rng = Rng::new(15983);
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    random_setup(&mut b, &mut rng);
    b.set(|c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        c.get_mut::<SystemConfig>().activeRateProfile = 0;
    });
    b.open(&MENU, NAME);
    goto_row(&mut b, "RATE PROF");
    b.press(Key::Right);
    assert_eq!(b.config.get::<SystemConfig>().activeRateProfile, 1);
    assert_eq!(b.ask.rate_profile, Some(1));
    b.press(Key::Right);
    assert_eq!(b.config.get::<SystemConfig>().activeRateProfile, 2);
    assert_eq!(b.ask.rate_profile, Some(2));
    b.press(Key::Left);
    assert_eq!(b.config.get::<SystemConfig>().activeRateProfile, 1);
    assert_eq!(b.ask.rate_profile, Some(1));
}

/// Das Verlassen des Menüs ruft in C `cmsx_menuImu_onExit`
/// (src/main/cms/cms_menu_imu.c:125-139), das `changePidProfile(pidProfileIndex)` und
/// `changeControlRateProfile(rateProfileIndex)` mit den übernommenen Nummern aufruft.
/// Ohne vorherige Änderung sind das die beim Öffnen gelesenen aktiven Profile.
#[test]
fn profile_switch_on_exit() {
    let mut rng = Rng::new(15984);
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    random_setup(&mut b, &mut rng);
    b.set(|c| {
        let s = c.get_mut::<SystemConfig>();
        s.pidProfileIndex = 2;
        s.activeRateProfile = 3;
    });
    b.open(&MENU, NAME);
    b.paint();
    // Ohne Änderung verlässt Esc das Menü; on_exit schreibt die gelesenen Nummern
    b.press(Key::Esc);
    assert_eq!(b.config.get::<SystemConfig>().pidProfileIndex, 2);
    assert_eq!(b.config.get::<SystemConfig>().activeRateProfile, 3);
    assert_eq!(b.ask.pid_profile, Some(2));
    assert_eq!(b.ask.rate_profile, Some(3));
}

/// Nach einem Wechsel in der Zeile schreibt `on_exit` beim Verlassen die übernommene
/// Nummer. C: `cmsx_menuImu_onExit` benutzt `pidProfileIndex`, das bei jeder Änderung
/// der Zeile durch `cmsx_profileIndexOnChange` verfolgt wird.
#[test]
fn exit_uses_committed_not_shown() {
    let mut rng = Rng::new(15985);
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    random_setup(&mut b, &mut rng);
    b.set(|c| {
        c.get_mut::<SystemConfig>().pidProfileIndex = 0;
        c.get_mut::<SystemConfig>().activeRateProfile = 0;
    });
    b.open(&MENU, NAME);
    goto_row(&mut b, "PID PROF");
    // Wechsel zu Profil 1, dann zu 2; on_change feuert bei jeder Änderung
    b.press(Key::Right);
    assert_eq!(b.config.get::<SystemConfig>().pidProfileIndex, 1);
    b.press(Key::Right);
    assert_eq!(b.config.get::<SystemConfig>().pidProfileIndex, 2);
    // Esc verlässt das Menü; on_exit schreibt die übernommene Nummer 2
    b.press(Key::Esc);
    assert_eq!(b.config.get::<SystemConfig>().pidProfileIndex, 2);
    assert_eq!(b.ask.pid_profile, Some(2));
}

/// Die Auswahlzeilen zeigen die Profilnamen aus der Konfiguration: `2 (NAME)` mit
/// Namen, `2` ohne. C baut die Texte in `cmsx_menuImu_onEnter` mit
/// `setProfileIndexString` (src/main/cms/cms_menu_imu.c:79-95); Rust baut sie bei
/// jedem Zeichnen über `Names::Run` und `profile_name`.
#[test]
fn profile_names_displayed() {
    let mut b = Bench::new(53, 20, |c| {
        let s = c.get_mut::<SystemConfig>();
        s.pidProfileIndex = 1;
        s.activeRateProfile = 2;
        for i in 0..4usize {
            c.get_at_mut::<PidProfiles>(i).profileName = *b"pid\0\0\0\0\0\0";
            c.get_at_mut::<ControlRateProfiles>(i).profileName = *b"rate\0\0\0\0\0";
        }
        c.get_at_mut::<PidProfiles>(1).profileName = *b"one\0\0\0\0\0\0";
        c.get_at_mut::<ControlRateProfiles>(2).profileName = *b"two\0\0\0\0\0\0";
    });
    b.screen.symbols = true;
    b.open(&MENU, NAME);
    b.paint();
    let text = b.screen.text();
    // PID PROF zeigt das aktive Profil 1 mit seinem Namen
    assert!(text.contains("2 (ONE)"), "PID PROF: {}", text);
    // RATE PROF zeigt das aktive Ratenprofil 2 mit seinem Namen
    assert!(text.contains("3 (TWO)"), "RATE PROF: {}", text);
}

/// Die Auswahlzeilen zeigen auch die Namen der nicht aktiven Profile, wenn man
/// durchschaltet. C hat in `cmsx_menuImu_onEnter` für jedes Profil einen Puffer
/// gebaut; Rust liest den Namen bei jedem Zeichnen aus der Konfiguration.
#[test]
fn profile_names_all_profiles() {
    let mut b = Bench::new(53, 20, |c| {
        let s = c.get_mut::<SystemConfig>();
        s.pidProfileIndex = 0;
        s.activeRateProfile = 0;
        c.get_at_mut::<PidProfiles>(0).profileName = *b"zero\0\0\0\0\0";
        c.get_at_mut::<PidProfiles>(1).profileName = *b"one\0\0\0\0\0\0";
        c.get_at_mut::<PidProfiles>(2).profileName = *b"two\0\0\0\0\0\0";
        c.get_at_mut::<PidProfiles>(3).profileName = *b"three\0\0\0\0";
        for i in 0..4usize {
            c.get_at_mut::<ControlRateProfiles>(i).profileName = [0u8; 9];
        }
    });
    b.screen.symbols = true;
    b.open(&MENU, NAME);
    goto_row(&mut b, "PID PROF");
    b.paint();
    assert!(b.screen.text().contains("1 (ZERO)"), "{}", b.screen.text());
    b.key(Key::Right);
    assert!(b.screen.text().contains("2 (ONE)"), "{}", b.screen.text());
    b.key(Key::Right);
    assert!(b.screen.text().contains("3 (TWO)"), "{}", b.screen.text());
    b.key(Key::Right);
    assert!(b.screen.text().contains("4 (THREE)"), "{}", b.screen.text());
    // Rechts bleibt auf 3 stehen (Maximum)
    b.key(Key::Right);
    assert!(b.screen.text().contains("4 (THREE)"), "{}", b.screen.text());
}

/// Die Auswahlzeilen zeigen die beim Öffnen gepufferten Namen, auch wenn ein Untermenü
/// sie in der Konfiguration ändert. C puffert die fertigen Texte in `cmsx_menuImu_onEnter`
/// (src/main/cms/cms_menu_imu.c:108-129); `cmsMenuBack` (src/main/cms/cms.c:637) ruft
/// `onEnter` beim Zurückkehren nicht erneut auf. COPY PROF kopiert mit `pidCopyProfile`
/// (src/main/flight/pid_init.c:583-589) und `copyControlRateProfile`
/// (src/main/fc/controlrate_profile.c:93-100) das ganze Profil inklusive `profileName`.
/// Würden `pid_name`/`rate_name` live aus der Konfiguration lesen statt aus dem Puffer,
/// zeigte der Bildschirm nach dem Kopieren den neuen Namen, C aber den alten.
#[test]
fn profile_names_stay_buffered() {
    let mut b = Bench::new(53, 20, |c| {
        let s = c.get_mut::<SystemConfig>();
        s.pidProfileIndex = 0;
        s.activeRateProfile = 0;
        c.get_at_mut::<PidProfiles>(0).profileName = *b"zero\0\0\0\0\0";
        c.get_at_mut::<PidProfiles>(1).profileName = *b"one\0\0\0\0\0\0";
        c.get_at_mut::<ControlRateProfiles>(0).profileName = *b"rzero\0\0\0\0";
        c.get_at_mut::<ControlRateProfiles>(1).profileName = *b"rone\0\0\0\0\0";
    });
    b.screen.symbols = true;
    b.open(&MENU, NAME);
    // COPY PROF: Profil 0 nach Profil 1 kopieren; der Name von Profil 1 wird "zero"/"rzero"
    goto_row(&mut b, "COPY PROF");
    b.key(Key::Right);
    goto_row(&mut b, "CPY PID PROF TO");
    b.key(Key::Right);
    b.key(Key::Right);
    goto_row(&mut b, "COPY PP");
    b.key(Key::Right);
    goto_row(&mut b, "CPY RATE PROF TO");
    b.key(Key::Right);
    b.key(Key::Right);
    goto_row(&mut b, "COPY RP");
    b.key(Key::Right);
    // Zurück im PROFILE-Menü läuft onEnter nicht erneut, die Puffer behalten die alten Namen
    b.key(Key::Esc);
    goto_row(&mut b, "PID PROF");
    b.key(Key::Right);
    assert!(b.screen.text().contains("2 (ONE)"), "{}", b.screen.text());
    goto_row(&mut b, "RATE PROF");
    b.key(Key::Right);
    assert!(b.screen.text().contains("2 (RONE)"), "{}", b.screen.text());
}

/// Öffnen und Verlassen ohne Änderung lässt die Profilnummern unverändert und
/// fordert den Wechsel an: `on_enter` liest die aktiven Profile, `on_exit` schreibt
/// sie zurück und meldet `ask.pid_profile` und `ask.rate_profile`.
#[test]
fn copies_roundtrip() {
    let mut rng = Rng::new(15986);
    let mut b = Bench::new(30, 16, |_| {});
    b.screen.symbols = true;
    random_setup(&mut b, &mut rng);
    let (pid, rate) = (
        b.config.get::<SystemConfig>().pidProfileIndex,
        b.config.get::<SystemConfig>().activeRateProfile,
    );
    b.open(&MENU, NAME);
    b.paint();
    b.press(Key::Esc);
    assert_eq!(b.config.get::<SystemConfig>().pidProfileIndex, pid);
    assert_eq!(b.config.get::<SystemConfig>().activeRateProfile, rate);
    assert_eq!(b.ask.pid_profile, Some(pid));
    assert_eq!(b.ask.rate_profile, Some(rate));
}

/// Menüfunktionen ohne den Vergleich mit C aufrufen. C liesse bei einer Profilnummer
/// ausserhalb 0..4 outside der Felder `pidProfileNamePtrs` und `rateProfileNamePtrs`
/// lesen (undefiniert); die Grenztests prüfen darum die Rust-Seite allein gegen die
/// Verträge im Code. Muster wie in `tests/row.rs`.
struct Rig {
    config: Config,
    state: State,
    info: Info<'static>,
    ask: Requests,
}

impl Rig {
    fn new() -> Self {
        Self {
            config: test_config(),
            state: State::default(),
            info: Info::default(),
            ask: Requests::default(),
        }
    }

    fn ctx(&mut self) -> Ctx<'_> {
        Ctx {
            config: &mut self.config,
            state: &mut self.state,
            info: &self.info,
            ask: &mut self.ask,
            cleared: false,
            no_save: false,
        }
    }
}

/// Die Namensfunktion einer Auswahlzeile aus der Menütabelle.
fn tab_run(entry: &Entry) -> fn(&Ctx, u8, &mut Text) {
    match &entry.kind {
        Kind::Tab {
            names: Names::Run(run),
            ..
        } => *run,
        _ => panic!("{} ist keine Auswahl mit Laufzeit-Namen", entry.text),
    }
}

/// Die Auswahlzeilen zeigen `Nummer (NAME)` aus den beim Öffnen gepufferten Namen: die
/// Nummer aus dem Zeilenwert, den Namen aus dem Profil derselben Nummer. C baut die
/// Texte in `cmsx_menuImu_onEnter` mit `setProfileIndexString`
/// (src/main/cms/cms_menu_imu.c:79-95) und liest sie über `pidProfileNamePtrs[val]`
/// beziehungsweise `rateProfileNamePtrs[val]`. Bei `val` ausserhalb 0..4 läse C outside
/// der Felder (undefiniert); Rust bleibt mit dem Namen auf dem letzten Profil, damit
/// der Zugriff im Feld bleibt. Die Grenze `PID_PROFILE_COUNT - 1` beziehungsweise
/// `CONTROL_RATE_PROFILE_COUNT - 1` in `pid_name` und `rate_name` ist darum entscheidend:
/// ein `+ 1` statt `- 1` liesse ab Nummer 4 outside des Feldes greifen.
#[test]
fn profile_names_boundary() {
    let mut rig = Rig::new();
    // Vier verschiedene Namen, damit eine falsche Nummer oder ein vertauschtes Feld auffällt
    for (i, name) in rig.state.imu.pid_names.iter_mut().enumerate() {
        *name = [b'a' + i as u8, 0, 0, 0, 0, 0, 0, 0, 0];
    }
    for (i, name) in rig.state.imu.rate_names.iter_mut().enumerate() {
        *name = [b'w' + i as u8, 0, 0, 0, 0, 0, 0, 0, 0];
    }
    // Ein leerer Name zeigt nur die Nummer, wie `setProfileIndexString` ohne Namen
    rig.state.imu.pid_names[2] = [0; 9];

    let pid_run = tab_run(&MENU.entries[1]);
    let rate_run = tab_run(&MENU.entries[6]);
    let pid_cases: &[(u8, &[u8])] = &[
        (0, b"1 (A)"),
        (1, b"2 (B)"),
        (2, b"3"),
        (3, b"4 (D)"),
        // Ausserhalb der vier Profile: Nummer wie übergeben, Name vom letzten Profil
        (4, b"5 (D)"),
        (5, b"6 (D)"),
        (255, b"0 (D)"),
    ];
    for &(index, want) in pid_cases {
        let mut text = Text::new();
        pid_run(&rig.ctx(), index, &mut text);
        assert_eq!(text.as_bytes(), want, "PID-Name bei Nummer {index}");
    }
    let rate_cases: &[(u8, &[u8])] =
        &[(0, b"1 (W)"), (3, b"4 (Z)"), (4, b"5 (Z)"), (255, b"0 (Z)")];
    for &(index, want) in rate_cases {
        let mut text = Text::new();
        rate_run(&rig.ctx(), index, &mut text);
        assert_eq!(text.as_bytes(), want, "Raten-Name bei Nummer {index}");
    }
}

/// Der Profilwechsel schreibt die Nummer nur unter vier in die Konfiguration. C prüft
/// in `changePidProfile` (src/main/config/config.c:893-906) `pidProfileIndex <
/// PID_PROFILE_COUNT` und in `changeControlRateProfile`
/// (src/main/fc/controlrate_profile.c:83-90) `controlRateProfileIndex <
/// CONTROL_RATE_PROFILE_COUNT`; die Nummer 4 verändert die Konfiguration darum nicht,
/// ein `<=` statt `<` würde sie schreiben. Der Auftrag an den Aufrufer meldet die
/// Nummer nach der Vereinbarung in `requests` in beiden Fällen. Geprüft werden beide
/// Wege: `on_exit` mit den übernommenen Nummern (C: `cmsx_menuImu_onExit`,
/// src/main/cms/cms_menu_imu.c:125-139) und `on_change` mit der in der Zeile
/// gezeigten (C: `cmsx_profileIndexOnChange` und `cmsx_rateProfileIndexOnChange`,
/// ebd. 141-159).
#[test]
fn profile_switch_boundary() {
    for (pid, rate) in [(3u8, 3u8), (4, 4), (5, 5), (255, 255)] {
        let want_pid = if pid < 4 { pid } else { 1 };
        let want_rate = if rate < 4 { rate } else { 1 };

        // on_exit mit den übernommenen Nummern
        let mut rig = Rig::new();
        {
            let s = rig.config.get_mut::<SystemConfig>();
            s.pidProfileIndex = 1;
            s.activeRateProfile = 1;
        }
        rig.state.imu.pid = pid;
        rig.state.imu.rate = rate;
        let on_exit = match MENU.on_exit {
            Some(f) => f,
            None => panic!("MENU hat kein on_exit"),
        };
        {
            let mut ctx = rig.ctx();
            on_exit(&mut ctx, false);
        }
        let s = rig.config.get::<SystemConfig>();
        assert_eq!(
            s.pidProfileIndex, want_pid,
            "pidProfileIndex nach on_exit mit {pid}"
        );
        assert_eq!(
            s.activeRateProfile, want_rate,
            "activeRateProfile nach on_exit mit {rate}"
        );
        assert_eq!(
            rig.ask.pid_profile,
            Some(pid),
            "Auftrag PID nach on_exit mit {pid}"
        );
        assert_eq!(
            rig.ask.rate_profile,
            Some(rate),
            "Auftrag Rate nach on_exit mit {rate}"
        );

        // on_change mit der in der Zeile gezeigten Nummer
        let mut rig = Rig::new();
        {
            let s = rig.config.get_mut::<SystemConfig>();
            s.pidProfileIndex = 1;
            s.activeRateProfile = 1;
        }
        rig.state.imu.pid_shown = pid;
        rig.state.imu.rate_shown = rate;
        let mut screen = TestMenu::new(30, 16);
        for (row, what) in [(1usize, "PID PROF"), (6, "RATE PROF")] {
            let changed = match MENU.entries[row].changed {
                Some(f) => f,
                None => panic!("{what} hat kein on_change"),
            };
            let mut ctx = rig.ctx();
            changed(&mut ctx, &mut screen);
        }
        let s = rig.config.get::<SystemConfig>();
        assert_eq!(
            s.pidProfileIndex, want_pid,
            "pidProfileIndex nach on_change mit {pid}"
        );
        assert_eq!(
            s.activeRateProfile, want_rate,
            "activeRateProfile nach on_change mit {rate}"
        );
        assert_eq!(
            rig.state.imu.pid, pid,
            "übernommene PID-Nummer nach on_change mit {pid}"
        );
        assert_eq!(
            rig.state.imu.rate, rate,
            "übernommene Raten-Nummer nach on_change mit {rate}"
        );
        assert_eq!(
            rig.ask.pid_profile,
            Some(pid),
            "Auftrag PID nach on_change mit {pid}"
        );
        assert_eq!(
            rig.ask.rate_profile,
            Some(rate),
            "Auftrag Rate nach on_change mit {rate}"
        );
    }
}
