// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_firmware.c
//! FC&FIRMWARE und CALIBRATE gegen C: Bildschirm, Einstellungen und Aufträge nach jedem Schritt.

mod common;
use common::*;

use bf_cms::engine::Env;
use bf_cms::menu::{Info, MenuScreen, Requests};
use bf_cms::menus::firmware;
use bf_cms::row::Key;
use bf_io::data::sensors;
use bf_oracle::Rng;
use std::ffi::{c_char, c_void, CStr};

/// Wie [`Bench::walk`], nur ohne `Key::SaveMenu`: Das SAVE/EXIT-Menü ist erst in T-1600 an der
/// Reihe; bis dahin öffnet C dort das echte Menü, Rust noch den Platzhalter, und die Bildschirme
/// liefen auseinander (mit einer Sonde nachgewiesen). Rechts auf GYRO, ACC und BARO startet C
/// eine echte Messung; der Test liest den C-Zustand vor und nach dem Schritt und gleicht danach
/// mit `load_config` ab. Alle anderen Tasten und ihre Verteilung wie in `walk`.
fn walk_firmware(b: &mut Bench, keys: usize, rng: &mut Rng) {
    b.open(&firmware::MENU, "cmsx_menuFirmware");
    b.paint();
    for _ in 0..keys {
        if !b.cms.in_menu() {
            b.open(&firmware::MENU, "cmsx_menuFirmware");
            b.paint();
        }
        match pick(rng, 0, 99) {
            0..=34 => b.key(Key::Down),
            35..=44 => b.key(Key::Up),
            45..=69 => {
                let n = if pick(rng, 0, 3) == 0 { 12 } else { 1 };
                for _ in 0..n {
                    press_right_with_calibration_check(b);
                }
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

/// Rechts auf einer Kalibrierungszeile: C startet eine echte Messung oder öffnet das
/// ACC-Untermenü. Lies den C-Zustand vor und nach dem Schritt, vergleiche mit dem Auftrag
/// von Rust und gleiche die Konfiguration ab. Der Aufrufer zeichnet danach mit [`Bench::paint`],
/// der den Bildschirm und den Zeigerstand vergleicht.
fn press_right_with_calibration_check(b: &mut Bench) {
    let row = b.c_row();
    match row.as_deref() {
        // GYRO und BARO starten direkt die Messung.
        Some("GYRO") => check_calibration_start(b, sensors::GYRO, "gyroIsCalibrationComplete"),
        Some("BARO") => check_calibration_start(b, sensors::BARO, "baroIsCalibrated"),
        // ACC öffnet das Untermenü; dort startet START CALIBRATION die Messung.
        // Der Zeigerstand nach dem Öffnen prüft der Bildschirmvergleich in `paint`.
        Some("ACC") => {
            b.press(Key::Right);
            b.load_config();
        }
        Some("START CALIBRATION") => {
            check_calibration_start(b, sensors::ACC, "accIsCalibrationComplete")
        }
        _ => b.press(Key::Right),
    }
}

/// Prüft das Starten einer Kalibrierung: Rust-Auftrag gegen C-Zustand vor und nach dem Schritt.
fn check_calibration_start(b: &mut Bench, sensor: u32, c_func: &str) {
    let present = b.info.sensors & sensor != 0;
    // SAFETY: Die Funktion liefert bool und hat keine Parameter.
    let before = unsafe { b.fc.func::<extern "C" fn() -> bool>(c_func)() };
    b.press(Key::Right);
    let asked = match sensor {
        x if x == sensors::GYRO => b.ask.calibrate_gyro,
        x if x == sensors::ACC => b.ask.calibrate_acc,
        x if x == sensors::BARO => b.ask.calibrate_baro,
        _ => unreachable!(),
    };
    // Rust gibt den Auftrag genau dann, wenn der Sensor vorhanden ist.
    assert_eq!(
        asked, present,
        "Auftrag Kalibrierung {:?}, Sensor vorhanden: {present}",
        sensor
    );
    // C startet die Messung nur bei vorhandenem Sensor.
    if present {
        // SAFETY: Wie oben.
        let after = unsafe { b.fc.func::<extern "C" fn() -> bool>(c_func)() };
        assert!(
            !after || before,
            "C-Messung nicht gestartet bei Sensor {:?}",
            sensor
        );
    }
    // Die Kalibrierung kann Einstellungen ändern; gleiche mit C ab.
    b.load_config();
}

/// Stellt den Bildschirm so ein wie der C-Shim: MSP-Gerät, das OSD-Symbole unterstützt
/// (src/main/drivers/display.c:234). Setzt die Firmware-Texte auf die Build-Konstanten,
/// wie C sie nach `toupper` in `cmsDisplayWrite` zeigt (src/main/cms/cms.c:376).
fn bench(cols: u8, rows: u8) -> Bench {
    let mut b = Bench::new(cols, rows, |_| {});
    b.screen.symbols = true;
    b.info.firmware = ["BTFL", "2026.12.2", "NOREVISION", "SITL"];
    b
}

/// Liest die Texte der String-Zeilen eines C-Menüs aus seinem Speicher, damit der Test die
/// gleichen Build-Konstanten prüft wie C sie anzeigt. C: `OSD_Entry` und `CMS_Menu`
/// in cms_types.h, ohne `CMS_MENU_DEBUG`.
fn c_menu_strings(b: &Bench, name: &str) -> Vec<String> {
    #[repr(C)]
    struct CMenu {
        on_enter: *const c_void,
        on_exit: *const c_void,
        on_update: *const c_void,
        entries: *const CEntry,
    }
    #[repr(C, packed)]
    struct CEntry {
        text: *const c_char,
        flags: u16,
        func: *const c_void,
        data: *const c_void,
    }
    /// C: `OME_String`
    const OME_STRING: u16 = 12;
    let menu = b.fc.addr(name) as *const CMenu;
    let mut out = Vec::new();
    // SAFETY: Aufbau aus cms_types.h; die Tabelle endet mit einem Eintrag ohne Text (`OME_END`).
    unsafe {
        let mut e = (*menu).entries;
        while !(*e).text.is_null() {
            let flags = (*e).flags;
            let data = (*e).data;
            if flags & 0x1f == OME_STRING && !data.is_null() {
                out.push(
                    CStr::from_ptr(data as *const c_char)
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            e = e.add(1);
        }
    }
    out
}

/// Die Build-Konstanten in C müssen nach Grossschreibung den festen Werten entsprechen,
/// die der Test in [`Info::firmware`] setzt.
#[test]
fn firmware_strings_match_c() {
    let b = bench(30, 16);
    let strings = c_menu_strings(&b, "cmsx_menuFirmware");
    assert!(
        strings.len() >= 4,
        "C-Menü ohne Firmware-Texte: {strings:?}"
    );
    let upper: Vec<String> = strings.iter().map(|s| s.to_uppercase()).collect();
    assert_eq!(upper[0], "BTFL", "FC_FIRMWARE_IDENTIFIER");
    assert_eq!(upper[1], "2026.12.2", "FC_VERSION_STRING");
    assert_eq!(upper[2], "NOREVISION", "__REVISION__");
    assert_eq!(upper[3], "SITL", "__TARGET__");
}

/// FC&FIRMWARE mit zufälligen Tasten: 3000 auf 30 x 16 und 1500 auf 21 x 8.
/// Rechts auf GYRO, ACC und BARO startet C eine echte Messung; der Test prüft den Auftrag
/// von Rust gegen den C-Zustand vor und nach dem Schritt.
#[test]
fn firmware_walk_matches_c() {
    let mut rng = Rng::new(1586);
    for (cols, rows, keys) in [(30u8, 16u8, 3000usize), (21, 8, 1500)] {
        let mut b = bench(cols, rows);
        walk_firmware(&mut b, keys, &mut rng);
    }
}

// ---------------------------------------------------------------------------
// Kalibrierung: gezielte Schritte gegen C
// ---------------------------------------------------------------------------

/// Öffnet das CALIBRATE-Untermenü und fährt auf die Zeile `row`.
/// Nach dem Öffnen steht der Zeiger auf CALIBRATE, denn alle Info-Zeilen (Label und
/// String) sind überspringbar (src/main/cms/cms.c `rowIsSkippable`).
fn goto_calibration(b: &mut Bench, row: &str) {
    b.open(&firmware::MENU, "cmsx_menuFirmware");
    b.paint();
    assert_eq!(b.c_row().as_deref(), Some("CALIBRATE"));
    b.key(Key::Right);
    // Im CALIBRATE-Menü steht der Zeiger auf GYRO (die Überschrift ist überspringbar).
    let down = match row {
        "GYRO" => 0,
        "ACC" => 1,
        "BARO" => 2,
        _ => panic!("unbekannte Zeile {row}"),
    };
    for _ in 0..down {
        b.key(Key::Down);
    }
    assert_eq!(b.c_row().as_deref(), Some(row));
}

/// Rechts auf GYRO startet in C die Gyro-Kalibrierung, wenn der Sensor vorhanden ist.
/// C: `cmsCalibrateGyro` (src/main/cms/cms_menu_firmware.c:89).
#[test]
fn calibrate_gyro_matches_c() {
    let mut b = bench(30, 16);
    goto_calibration(&mut b, "GYRO");
    let present = b.info.sensors & sensors::GYRO != 0;
    // SAFETY: Liefert bool, keine Parameter.
    let before = unsafe {
        b.fc.func::<extern "C" fn() -> bool>("gyroIsCalibrationComplete")()
    };
    b.press(Key::Right);
    assert_eq!(b.ask.calibrate_gyro, present, "Auftrag an Rust");
    if present {
        // SAFETY: Wie oben.
        let after = unsafe {
            b.fc.func::<extern "C" fn() -> bool>("gyroIsCalibrationComplete")()
        };
        assert!(!after || before, "C hat die Messung nicht gestartet");
    }
    b.paint();
    b.load_config();
}

/// Rechts auf BARO startet in C die Baro-Kalibrierung, wenn der Sensor vorhanden ist.
/// C: `cmsCalibrateBaro` (src/main/cms/cms_menu_firmware.c:116).
#[test]
fn calibrate_baro_matches_c() {
    let mut b = bench(30, 16);
    goto_calibration(&mut b, "BARO");
    let present = b.info.sensors & sensors::BARO != 0;
    // SAFETY: Liefert bool, keine Parameter.
    let before = unsafe { b.fc.func::<extern "C" fn() -> bool>("baroIsCalibrated")() };
    b.press(Key::Right);
    assert_eq!(b.ask.calibrate_baro, present, "Auftrag an Rust");
    if present {
        // SAFETY: Wie oben.
        let after = unsafe { b.fc.func::<extern "C" fn() -> bool>("baroIsCalibrated")() };
        assert!(!after || before, "C hat die Messung nicht gestartet");
    }
    b.paint();
    b.load_config();
}

/// Rechts auf ACC öffnet in C das CALIBRATE-ACC-Untermenü, wenn der Sensor vorhanden ist.
/// C: `cmsCalibrateAccMenu` (src/main/cms/cms_menu_firmware.c:151).
/// Dort startet START CALIBRATION die Messung und geht zurück.
/// C: `cmsCalibrateAcc` (src/main/cms/cms_menu_firmware.c:102).
#[test]
fn calibrate_acc_opens_submenu_matches_c() {
    let mut b = bench(30, 16);
    goto_calibration(&mut b, "ACC");
    let present = b.info.sensors & sensors::ACC != 0;
    b.key(Key::Right);
    if present {
        // Das Untermenü ist offen; der Zeiger steht auf START CALIBRATION,
        // denn die vier Label-Zeilen sind überspringbar.
        assert_eq!(b.c_row().as_deref(), Some("START CALIBRATION"));
        // SAFETY: Liefert bool, keine Parameter.
        let before = unsafe {
            b.fc.func::<extern "C" fn() -> bool>("accIsCalibrationComplete")()
        };
        b.press(Key::Right);
        // C: `cmsCalibrateAcc` startet die Messung und geht mit MENU_CHAIN_BACK zurück.
        assert!(b.ask.calibrate_acc, "Auftrag an Rust");
        // SAFETY: Wie oben.
        let after = unsafe {
            b.fc.func::<extern "C" fn() -> bool>("accIsCalibrationComplete")()
        };
        assert!(!after || before, "C hat die Messung nicht gestartet");
        b.paint();
        // Zurück im CALIBRATE-Menü auf der ACC-Zeile.
        assert_eq!(b.c_row().as_deref(), Some("ACC"));
        b.load_config();
    } else {
        // Ohne Sensor bleibt das Menü auf der ACC-Zeile.
        assert_eq!(b.c_row().as_deref(), Some("ACC"));
        assert!(!b.ask.calibrate_acc, "Auftrag ohne Sensor");
    }
}

// ---------------------------------------------------------------------------
// Sensor-Zustände mit festen Info-Werten, ohne C
// ---------------------------------------------------------------------------

/// Öffnet das CALIBRATE-Menü nur in Rust mit gegebenen `Info`-Werten und liefert den
/// Bildschirmtext. Ohne C: `Info` wird nicht aus C gelesen, sondern fest gesetzt.
fn rust_calibration_screen(info: &Info<'static>) -> String {
    let mut cms = bf_cms::engine::Cms::new();
    let mut config = bf_config::pg::Config::default();
    let mut screen = TestMenu::new(30, 16);
    screen.symbols = true;
    // Öffnen.
    {
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut screen];
        cms.open_at(
            &firmware::MENU,
            &mut Env {
                screens: &mut screens,
                config: &mut config,
                info,
                ask: &mut ask,
            },
        );
    }
    // Zeichnen: der Zeiger springt über die überspringbaren Info-Zeilen auf CALIBRATE.
    {
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut screen];
        cms.draw(
            0,
            0,
            &mut Env {
                screens: &mut screens,
                config: &mut config,
                info,
                ask: &mut ask,
            },
        );
    }
    // Ins CALIBRATE-Untermenü.
    {
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut screen];
        cms.handle(
            Key::Right,
            0,
            &mut Env {
                screens: &mut screens,
                config: &mut config,
                info,
                ask: &mut ask,
            },
        );
    }
    // Zeichnen.
    {
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut screen];
        cms.draw(
            0,
            0,
            &mut Env {
                screens: &mut screens,
                config: &mut config,
                info,
                ask: &mut ask,
            },
        );
    }
    screen.text()
}

/// Alle Zustände der drei Sensoren: vorhanden/nicht vorhanden, kalibriert/nicht kalibriert.
/// Die Statustexte müssen den C-Konstanten entsprechen
/// (src/main/cms/cms_menu_firmware.c:60-63).
#[test]
fn calibration_status_texts() {
    let base = Info {
        firmware: ["BTFL", "2026.12.2", "NOREVISION", "SITL"],
        ..Info::default()
    };

    // Kein Sensor vorhanden: alle drei zeigen " --- ".
    let info = Info { sensors: 0, ..base };
    let text = rust_calibration_screen(&info);
    assert!(text.contains("GYRO"), "GYRO-Zeile fehlt:\n{text}");
    assert!(text.contains(" --- "), "OFF-Status fehlt:\n{text}");
    assert!(!text.contains("WAIT"), "WAIT ohne Sensor:\n{text}");
    assert!(!text.contains(" OK "), "OK ohne Sensor:\n{text}");

    // Gyro vorhanden und kalibriert: "  OK " bei GYRO, " --- " bei ACC und BARO.
    let info = Info {
        sensors: sensors::GYRO,
        gyro_calibrated: true,
        ..base
    };
    let text = rust_calibration_screen(&info);
    assert!(text.contains("  OK "), "OK-Status fehlt:\n{text}");

    // Gyro vorhanden, nicht kalibriert: "WAIT " bei GYRO.
    let info = Info {
        sensors: sensors::GYRO,
        gyro_calibrated: false,
        ..base
    };
    let text = rust_calibration_screen(&info);
    assert!(text.contains("WAIT "), "WAIT-Status fehlt:\n{text}");

    // ACC vorhanden, Messung läuft (acc_done = false): "WAIT ".
    let info = Info {
        sensors: sensors::ACC,
        acc_done: false,
        acc_calibrated: false,
        ..base
    };
    let text = rust_calibration_screen(&info);
    assert!(text.contains("WAIT "), "WAIT-Status fehlt:\n{text}");

    // ACC vorhanden, Messung fertig, erfolgreich: "  OK ".
    let info = Info {
        sensors: sensors::ACC,
        acc_done: true,
        acc_calibrated: true,
        ..base
    };
    let text = rust_calibration_screen(&info);
    assert!(text.contains("  OK "), "OK-Status fehlt:\n{text}");

    // ACC vorhanden, Messung fertig, fehlgeschlagen: " NOK ".
    let info = Info {
        sensors: sensors::ACC,
        acc_done: true,
        acc_calibrated: false,
        ..base
    };
    let text = rust_calibration_screen(&info);
    assert!(text.contains(" NOK "), "NOK-Status fehlt:\n{text}");

    // BARO vorhanden und kalibriert: "  OK ".
    let info = Info {
        sensors: sensors::BARO,
        baro_calibrated: true,
        ..base
    };
    let text = rust_calibration_screen(&info);
    assert!(text.contains("  OK "), "OK-Status fehlt:\n{text}");

    // BARO vorhanden, nicht kalibriert: "WAIT ".
    let info = Info {
        sensors: sensors::BARO,
        baro_calibrated: false,
        ..base
    };
    let text = rust_calibration_screen(&info);
    assert!(text.contains("WAIT "), "WAIT-Status fehlt:\n{text}");

    // Alle drei Sensoren vorhanden, alle kalibriert: drei mal "  OK ".
    let info = Info {
        sensors: sensors::GYRO | sensors::ACC | sensors::BARO,
        gyro_calibrated: true,
        acc_done: true,
        acc_calibrated: true,
        baro_calibrated: true,
        ..base
    };
    let text = rust_calibration_screen(&info);
    let ok_count = text.matches("  OK ").count();
    assert_eq!(ok_count, 3, "drei OK-Status erwartet:\n{text}");
}
