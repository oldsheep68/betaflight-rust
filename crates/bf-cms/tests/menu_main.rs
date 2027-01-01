// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_main.c, cms_menu_quick.c,
// cms_menu_saveexit.c und cms_menu_vtx_common.c
//! Hauptmenü, FEATURES, Hinweis-Menü, Schnellmenü, SAVE/EXIT und VTX-Hinweis gegen C:
//! Bildschirm, Einstellungen und Aufträge nach jedem Schritt, der ganze Baum über Tasten
//! und über die Knüppel.

mod common;
use common::*;

use bf_cms::menu::{Ctx, Flow, Info, Kind, Menu, Requests};
use bf_cms::menus::{firmware, main, quick, save_exit, vtx};
use bf_cms::row::Key;
use bf_config::gen_pg::{
    AccelerometerConfig, BatteryConfig, BatteryProfiles, ControlRateProfiles, OsdConfig,
    PidProfiles, StatsConfig, SystemConfig, VtxSettingsConfig,
};
use bf_config::pg::Config;
use bf_io::data::sensors;
use bf_io::osd::Text;
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use std::ffi::c_void;

/// Stellt den Bildschirm so ein wie der C-Shim: MSP-Gerät, das OSD-Symbole unterstützt
/// (src/main/drivers/display.c:234). `quick_menu` ist `osd_use_quick_menu`. Damit C
/// keinen Sender findet, stehen `vtx_type` und `vtx_uart` auf 0
/// (src/main/io/vtx_smartaudio.c:693-694 bricht dann die Einrichtung ab), und der
/// Sender-Zeiger in C wird zusätzlich geleert (`vtxDevice`,
/// src/main/drivers/vtx_common.c:36).
fn bench(cols: u8, rows: u8, quick_menu: u8) -> Bench {
    let mut b = Bench::new(cols, rows, |c| {
        c.get_mut::<OsdConfig>().osd_use_quick_menu = quick_menu;
        let v = c.get_mut::<VtxSettingsConfig>();
        v.vtx_type = 0;
        v.vtx_uart = 0;
    });
    b.screen.symbols = true;
    // Firmware-Texte auf die Build-Konstanten, wie C sie nach `toupper` in
    // `cmsDisplayWrite` zeigt (src/main/cms/cms.c:376); `read_info` setzt sie nicht.
    b.info.firmware = ["BTFL", "2026.12.2", "NOREVISION", "SITL"];
    b.fc.write("vtx_common.c:vtxDevice", core::ptr::null_mut::<c_void>());
    b
}

/// Rechts, ausser auf den Zeilen, die in C eine echte Kalibrierung starten: GYRO und
/// BARO im Kalibrierungs-Menü sowie START CALIBRATION im ACC-Menü. Der Vergleich bildet
/// eine laufende Messung nicht ab, darum bleibt die Taste dort aus (C:
/// src/main/cms/cms_menu_firmware.c:89-133). Alle anderen Zeilen wie in [`Bench::walk`].
fn press_right(b: &mut Bench) {
    match b.c_row().as_deref() {
        Some("GYRO") | Some("BARO") | Some("START CALIBRATION") => {}
        _ => b.press(Key::Right),
    }
}

/// Wie [`Bench::walk`], mit [`press_right`] statt des nackten Rechts und mit der Taste
/// Speichern, die seit dieser Aufgabe auf beiden Seiten das echte SAVE/EXIT-Menü öffnet.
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
                (0..n).for_each(|_| press_right(b));
                b.paint();
            }
            70..=92 => {
                let n = if pick(rng, 0, 3) == 0 { 12 } else { 1 };
                (0..n).for_each(|_| b.press(Key::Left));
                b.paint();
            }
            93..=96 => b.key(Key::Esc),
            97 => b.key(Key::SaveMenu),
            _ => (0..pick(rng, 1, 25)).for_each(|_| b.paint()),
        }
    }
}

/// Ein Lauf mit zufälligen Tasten ab einem Menü auf einem Bildschirm.
fn run_walk(
    cols: u8,
    rows: u8,
    quick_menu: u8,
    menu: &'static Menu,
    name: &str,
    keys: usize,
    seed: u32,
) {
    let mut rng = Rng::new(seed);
    let mut b = bench(cols, rows, quick_menu);
    random_profiles(&mut b, &mut rng);
    walk(&mut b, menu, name, keys, &mut rng);
}

/// 30 000 Tasten ab `cmsx_menuMain` durch den ganzen Baum auf 30 x 16.
#[test]
fn main_walk_30x16() {
    run_walk(30, 16, 0, &main::MENU, "cmsx_menuMain", 30_000, 1600);
}

/// 5000 Tasten ab `cmsx_menuMain` auf 53 x 20, mit Schnellmenü-Schalter an.
#[test]
fn main_walk_53x20() {
    run_walk(53, 20, 1, &main::MENU, "cmsx_menuMain", 5_000, 1601);
}

/// 5000 Tasten ab `cmsx_menuMain` auf 21 x 8 (kleine Schrift).
#[test]
fn main_walk_21x8() {
    run_walk(21, 8, 0, &main::MENU, "cmsx_menuMain", 5_000, 1602);
}

/// 15 000 Tasten ab `cmsx_menuQuick` durch den Baum auf 30 x 16.
#[test]
fn quick_walk_30x16() {
    run_walk(30, 16, 1, &quick::MENU, "cmsx_menuQuick", 15_000, 1603);
}

/// 5000 Tasten ab `cmsx_menuQuick` auf 53 x 20, mit Schnellmenü-Schalter aus.
#[test]
fn quick_walk_53x20() {
    run_walk(53, 20, 0, &quick::MENU, "cmsx_menuQuick", 5_000, 1604);
}

/// 5000 Tasten ab `cmsx_menuQuick` auf 21 x 8 (kleine Schrift).
#[test]
fn quick_walk_21x8() {
    run_walk(21, 8, 1, &quick::MENU, "cmsx_menuQuick", 5_000, 1605);
}

// ---------------------------------------------------------------------------
// Nur mit den Knüppeln: öffnen, Wert ändern, speichern, wieder öffnen
// ---------------------------------------------------------------------------

/// Knüppel in der Mitte.
const MID: [f32; 8] = [0.0; 8];
/// Menü öffnen: Gas mittig, Gier links, Nick oben (src/main/cms/cms.c:1516).
const OPEN: [f32; 8] = [0.0, 1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
/// Nick unten: Taste Ab.
const DOWN: [f32; 8] = [0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
/// Roll rechts: Taste Rechts.
const RIGHT: [f32; 8] = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
/// Gier rechts: Taste Speichern (SAVE/EXIT-Menü).
const SAVE: [f32; 8] = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];

/// `n` Durchläufe mit Knüppeln in der Mitte. Zehn Durchläufe à 50 ms lassen jede Pause
/// ablaufen (BUTTON_TIME 250 ms, BUTTON_PAUSE 500 ms, src/main/cms/cms.c:1054-1055).
fn wait(b: &mut Bench, n: usize, steps: &mut usize) {
    b.sticks(MID);
    for _ in 0..n {
        b.step();
        *steps += 1;
    }
}

/// Ein Tastendruck über die Knüppel: die Richtung einen Durchlauf halten (die Pause ist
/// nach [`wait`] abgelaufen, die Taste wird verarbeitet), dann loslassen und zehn
/// Durchläufe warten, bis die Pause nach der Taste wieder abgelaufen ist.
fn tap(b: &mut Bench, dir: [f32; 8], steps: &mut usize) {
    b.sticks(dir);
    b.step();
    *steps += 1;
    wait(b, 10, steps);
}

/// Ein Durchlauf nur mit Knüppeln: öffnen, Wert ändern, speichern, wieder öffnen.
/// `quick_menu` wählt das Startmenü wie `osd_use_quick_menu` in C
/// (src/main/cms/cms.c:905-911). Die Zähler für Speichern und Neustart vergleicht
/// [`Bench::step`] bei jedem Durchlauf mit C. Liefert die Zahl der verbrauchten
/// Durchläufe über `steps` zurück.
fn sticks_cycle(b: &mut Bench, rng: &mut Rng, quick_menu: u8, steps: &mut usize) {
    // Öffnen und die Pause danach ablaufen lassen.
    b.sticks(OPEN);
    b.step();
    *steps += 1;
    wait(b, 10, steps);
    if quick_menu != 0 {
        // Schnellmenü: Zeiger steht auf RPM LIM (Zeile 1). Ein bis vier mal ab auf eine
        // der Wertzeilen THR LIM TYPE, THR LIM %, MTR OUT LIM %, FORCE CELLS (2..5).
        for _ in 0..pick(rng, 1, 4) {
            tap(b, DOWN, steps);
        }
        tap(b, RIGHT, steps); // Wert ändern
                              // Speichern über die Taste: das SAVE/EXIT-Menü öffnet.
        tap(b, SAVE, steps);
    } else {
        // Hauptmenü: zwei Wege, beide enden im SAVE/EXIT-Menü.
        if pick(rng, 0, 1) == 0 {
            // Fünf mal ab auf SAVE/EXIT (Zeile 6) und rechts: das Menü öffnet.
            for _ in 0..5 {
                tap(b, DOWN, steps);
            }
            tap(b, RIGHT, steps);
        } else {
            // PROFILE öffnen (Zeile 1), PID PROF ändern, dann die Taste Speichern.
            tap(b, RIGHT, steps);
            tap(b, RIGHT, steps);
            tap(b, SAVE, steps);
        }
    }
    // Im SAVE/EXIT-Menü steht der Zeiger auf EXIT (Zeile 1); null bis zwei mal ab auf
    // SAVE&EXIT (2) oder SAVE&REBOOT (3), dann rechts: verlassen, speichern, neu starten.
    for _ in 0..pick(rng, 0, 2) {
        tap(b, DOWN, steps);
    }
    tap(b, RIGHT, steps);
    // Kurz in der Mitte warten, dann öffnet der nächste Durchlauf wieder.
    wait(b, 2, steps);
}

/// 4000 Durchläufe nur mit Knüppeln je Schalterstellung.
#[test]
fn sticks_open_change_save_reopen() {
    for (quick_menu, seed) in [(0u8, 1610u32), (1, 1611)] {
        let mut rng = Rng::new(seed);
        let mut b = bench(30, 16, quick_menu);
        let mut steps = 0;
        while steps < 4000 {
            sticks_cycle(&mut b, &mut rng, quick_menu, &mut steps);
        }
        // Die Zähler müssen nach allen Durchläufen noch gleich C sein; `step` hat das
        // bei jedem Durchlauf geprüft, hier noch der Endstand. Dass sie überhaupt
        // stehen, zeigt, dass die Durchläufe wirklich öffneten und speicherten.
        b.compare();
        let saves = b.fc.read::<u32>("bf_cms_saves");
        let resets = b.fc.read::<u32>("bf_cms_resets");
        assert!(saves > 0, "quick_menu={quick_menu}: nie gespeichert");
        assert!(resets > 0, "quick_menu={quick_menu}: nie neu gestartet");
        eprintln!(
            "quick_menu={quick_menu}: {steps} Durchläufe, {saves} gespeichert, {resets} Neustarts"
        );
    }
}

// ---------------------------------------------------------------------------
// Hinweis-Menü (SETUP MENU)
// ---------------------------------------------------------------------------

/// Stellt die Bedingungen für das Hinweis-Menü her: ACC-Kalibrierung ausstehend
/// (`accHasBeenCalibrated` falsch über `accZero_values_calibrationCompleted`,
/// src/main/sensors/acceleration_init.c:97-103) und 850 verbrauchte mAh. `hasUsedMAh`
/// (src/main/sensors/battery.c:659-665) verlangt dazu `isBatteryContinueEnabled`,
/// `getBatteryState() == BATTERY_OK` und eine Zellenspannung unter
/// `vbatfullcellvoltage`; die Statiken in `sensors/battery.c` setzt der Test mit
/// `fc.write`.
fn setup_popup(b: &mut Bench) {
    b.set(|c| {
        c.get_mut::<AccelerometerConfig>()
            .accZero_values_calibrationCompleted = 0;
        c.get_mut::<StatsConfig>().stats_mah_used = 850;
        c.get_mut::<BatteryConfig>().isBatteryContinueEnabled = 1;
        c.get_mut::<SystemConfig>().activeBatteryProfile = 0;
        c.get_at_mut::<BatteryProfiles>(0).vbatfullcellvoltage = 410;
    });
    // Statiken in sensors/battery.c: BATTERY_OK (0), eine Zelle, 4,00 V je Zelle
    // (displayFiltered steht am Anfang von voltageMeter_t, src/main/sensors/voltage.h:50).
    b.fc.write("battery.c:batteryState", 0u8);
    b.fc.write("battery.c:batteryCellCount", 1u8);
    b.fc.write("battery.c:voltageMeter", 400u16);
    // Wie `setupPopupMenuBuild` in C (src/main/cms/cms_menu_main.c:157): den Arming-
    // Status neu bewerten, damit ARMING_DISABLED_ACC_CALIBRATION steht.
    b.fc.call("updateArmingStatus");
    b.read_info();
}

/// Das Hinweis-Menü öffnet sich statt des Hauptmenüs, mit beiden Zeilen, und verhält
/// sich danach wie C: Kalibrierungs-Menü öffnen, mAh übernehmen, wieder öffnen.
#[test]
fn popup_acc_and_mah() {
    let mut b = bench(30, 16, 0);
    setup_popup(&mut b);
    assert!(b.info.used_mah, "hasUsedMAh muss stehen");
    assert!(
        b.info.acc_needed,
        "ARMING_DISABLED_ACC_CALIBRATION muss stehen"
    );
    assert!(
        b.info.sensors & sensors::ACC != 0,
        "ACC-Sensor muss vorhanden sein"
    );

    // Öffnen: statt des Hauptmenüs erscheint das Hinweis-Menü.
    b.open(&main::MENU, "cmsx_menuMain");
    b.paint();
    let text = b.screen.text();
    assert!(
        text.contains("-- SETUP MENU --"),
        "Überschrift fehlt:\n{text}"
    );
    assert!(text.contains("CALIBRATE ACC"), "ACC-Zeile fehlt:\n{text}");
    assert!(text.contains("REQUIRED"), "Status REQUIRED fehlt:\n{text}");
    assert!(
        text.contains("RESTORE   850 MAH"),
        "MAH-Zeile fehlt:\n{text}"
    );
    assert!(text.contains("EXIT"), "EXIT-Zeile fehlt:\n{text}");
    assert!(
        !text.contains("-- MAIN --"),
        "Hauptmenü darf nicht offen sein:\n{text}"
    );

    // Rechts auf CALIBRATE ACC öffnet das Kalibrierungs-Menü des ACC (C:
    // cmsCalibrateAccMenu, src/main/cms/cms_menu_firmware.c:151-160). Der Zeiger steht
    // nach dem Öffnen auf CALIBRATE ACC.
    b.key(Key::Right);
    let text = b.screen.text();
    assert!(
        text.contains("--- CALIBRATE ACC ---"),
        "ACC-Kalibrierungs-Menü fehlt:\n{text}"
    );
    // Ein Esc geht zurück ins Hinweis-Menü.
    b.key(Key::Esc);
    let text = b.screen.text();
    assert!(
        text.contains("-- SETUP MENU --"),
        "Zurück im Hinweis-Menü:\n{text}"
    );

    // Rechts auf RESTORE übernimmt die mAh und verlässt das Menü (C: cmsRestoreMah,
    // src/main/cms/cms_menu_main.c:141-152). Die Aufträge prüft der Test direkt nach
    // der Taste, denn das Zeichnen danach überschreibt sie mit leeren.
    b.key(Key::Down); // auf RESTORE
    b.press(Key::Right);
    assert!(!b.cms.in_menu(), "Menü muss nach RESTORE geschlossen sein");
    assert_eq!(b.ask.restore_mah, Some(850), "Auftrag setMAhDrawn");
    assert_eq!(
        b.config.get::<StatsConfig>().stats_mah_used,
        0,
        "Zähler auf 0"
    );
    b.paint();

    // Wieder öffnen: die MAH-Zeile ist weg (hasUsedMAh falsch), die ACC-Zeile bleibt.
    b.read_info();
    assert!(
        !b.info.used_mah,
        "hasUsedMAh ist nach dem Übernehmen falsch"
    );
    b.open(&main::MENU, "cmsx_menuMain");
    b.paint();
    let text = b.screen.text();
    assert!(
        text.contains("-- SETUP MENU --"),
        "Hinweis-Menü fehlt:\n{text}"
    );
    assert!(text.contains("CALIBRATE ACC"), "ACC-Zeile fehlt:\n{text}");
    assert!(
        !text.contains("RESTORE"),
        "MAH-Zeile darf weg sein:\n{text}"
    );

    // EXIT geht eine Ebene zurück ins Hauptmenü (C: OME_Back auf dem Stapel).
    b.key(Key::Down);
    b.key(Key::Right);
    let text = b.screen.text();
    assert!(text.contains("-- MAIN --"), "Zurück im Hauptmenü:\n{text}");
}

/// Das Hinweis-Menü mit zufälligen Tasten gegen C, solange beide Bedingungen stehen.
#[test]
fn popup_walk_matches_c() {
    let mut rng = Rng::new(1620);
    let mut b = bench(30, 16, 0);
    setup_popup(&mut b);
    assert!(b.info.used_mah);
    // 2000 Tasten ab dem Hauptmenü; das Hinweis-Menü öffnet bei jedem Öffnen wieder,
    // solange die ACC-Kalibrierung aussteht. Rechts auf START CALIBRATION bleibt aus
    // (press_right), damit C keine echte Messung startet.
    walk(&mut b, &main::MENU, "cmsx_menuMain", 2_000, &mut rng);
}

// ---------------------------------------------------------------------------
// Menütabellen und Wahl des SAVE/EXIT-Menüs
// ---------------------------------------------------------------------------

/// Die Menütabellen gegen die C-Quelle: Texte und Arten je Zeile.
#[test]
fn tables_match_c() {
    // Hauptmenü (src/main/cms/cms_menu_main.c:219-233)
    let texts: Vec<&str> = main::MENU.entries.iter().map(|e| e.text).collect();
    assert_eq!(
        texts,
        [
            "-- MAIN --",
            "PROFILE",
            "FEATURES",
            "OSD",
            "FC&FIRMWARE",
            "MISC",
            "SAVE/EXIT"
        ]
    );
    assert!(main::MENU.on_enter.is_some(), "Hauptmenü hat on_enter");
    assert!(
        matches!(main::MENU.entries[6].kind, Kind::Call(_, None)),
        "SAVE/EXIT ist ein Aufruf"
    );

    // FEATURES (src/main/cms/cms_menu_main.c:86-111)
    let texts: Vec<&str> = main::FEATURES.entries.iter().map(|e| e.text).collect();
    assert_eq!(
        texts,
        [
            "--- FEATURES ---",
            "BLACKBOX",
            "VTX",
            "LED STRIP",
            "POWER",
            "FAILSAFE",
            "PERSISTENT STATS",
            "BACK"
        ]
    );
    assert!(
        matches!(main::FEATURES.entries[2].kind, Kind::Call(_, None)),
        "VTX ist ein Aufruf"
    );

    // Hinweis-Menü (src/main/cms/cms_menu_main.c:159-175): feste Zeilen mit only_if
    let texts: Vec<&str> = main::POPUP.entries.iter().map(|e| e.text).collect();
    assert_eq!(texts, ["-- SETUP MENU --", "CALIBRATE ACC", "", "EXIT"]);
    assert!(
        main::POPUP.entries[1].shown.is_some(),
        "CALIBRATE ACC hat only_if"
    );
    assert!(
        main::POPUP.entries[2].shown.is_some(),
        "RESTORE hat only_if"
    );
    assert!(
        main::POPUP.entries[2].label.is_some(),
        "RESTORE hat ein label"
    );
    assert!(
        matches!(main::POPUP.entries[3].kind, Kind::Back),
        "EXIT ist BACK"
    );

    // Schnellmenü (src/main/cms/cms_menu_quick.c:92-111)
    let texts: Vec<&str> = quick::MENU.entries.iter().map(|e| e.text).collect();
    assert_eq!(
        texts,
        [
            "-- QUICK --",
            "RPM LIM",
            "THR LIM TYPE",
            "THR LIM %",
            "MTR OUT LIM %",
            "FORCE CELLS",
            "VTX",
            "MAIN",
            "EXIT",
            "SAVE&REBOOT"
        ]
    );
    assert!(quick::MENU.on_enter.is_some() && quick::MENU.on_exit.is_some());

    // SAVE/EXIT (src/main/cms/cms_menu_saveexit.c:37-45 und 58-66)
    let texts: Vec<&str> = save_exit::NORMAL.entries.iter().map(|e| e.text).collect();
    assert_eq!(
        texts,
        [
            "-- SAVE/EXIT --",
            "EXIT",
            "SAVE&EXIT",
            "SAVE&REBOOT",
            "BACK"
        ]
    );
    let texts: Vec<&str> = save_exit::REBOOT.entries.iter().map(|e| e.text).collect();
    assert_eq!(
        texts,
        [
            "-- SAVE/EXIT (REBOOT REQD)",
            "EXIT&REBOOT",
            "SAVE&REBOOT",
            "BACK"
        ]
    );

    // VTX-Hinweis (src/main/cms/cms_menu_vtx_common.c:70-77)
    let texts: Vec<&str> = vtx::ERROR.entries.iter().map(|e| e.text).collect();
    assert_eq!(texts, ["", "", "", "BACK"]);
}

/// Menüfunktionen ohne den Vergleich mit C aufrufen, Muster wie in `tests/menu_imu.rs`.
struct Rig {
    config: Config,
    state: bf_cms::menus::State,
    info: Info<'static>,
    ask: Requests,
}

impl Rig {
    fn new() -> Self {
        Self {
            config: test_config(),
            state: bf_cms::menus::State::default(),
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

/// `choose` wählt das Reboot-Menü, wenn `Info::reboot_required` oder der Auftrag
/// desselben Durchlaufs steht, sonst das normale (C: `getSaveExitMenu`,
/// src/main/cms/cms_menu_saveexit.c:78-86).
#[test]
fn choose_save_exit_menu() {
    let mut rig = Rig::new();
    assert!(core::ptr::eq(
        save_exit::choose(&rig.ctx()),
        &save_exit::NORMAL
    ));

    let mut rig = Rig::new();
    rig.info.reboot_required = true;
    assert!(core::ptr::eq(
        save_exit::choose(&rig.ctx()),
        &save_exit::REBOOT
    ));

    let mut rig = Rig::new();
    rig.ask.reboot_required = true;
    assert!(core::ptr::eq(
        save_exit::choose(&rig.ctx()),
        &save_exit::REBOOT
    ));
}

/// `vtx::select` öffnet ohne Sender immer das Hinweis-Menü (C: `cmsSelectVtx`,
/// src/main/cms/cms_menu_vtx_common.c:93-136).
#[test]
fn vtx_select_opens_error() {
    let mut rig = Rig::new();
    let mut screen = TestMenu::new(30, 16);
    let flow = {
        let mut ctx = rig.ctx();
        vtx::select(&mut ctx, &mut screen)
    };
    match flow {
        bf_cms::menu::Flow::Open(m) => assert!(core::ptr::eq(m, &vtx::ERROR)),
        _ => panic!("vtx::select öffnet nicht das Hinweis-Menü"),
    }
}

// ---------------------------------------------------------------------------
// Verträge, die der Vergleich mit C nicht erreicht
// ---------------------------------------------------------------------------

/// Die Zeile CALIBRATE ACC öffnet das Kalibrierungs-Menü nur mit vorhandenem ACC-Sensor.
/// C: `cmsCalibrateAccMenu` prüft `sensors(SENSOR_ACC)`
/// (src/main/cms/cms_menu_firmware.c:151-160). `sensors::ACC` ist Bit 1, darum
/// unterscheiden sich `!= 0` und `!= 1` nur ohne ACC; in den Walk-Tests ist immer ein ACC
/// vorhanden, darum ruft der Test die Funktion der Zeile direkt auf.
#[test]
fn popup_calibrate_acc_needs_sensor() {
    let run = match &main::POPUP.entries[1].kind {
        Kind::Call(run, _) => *run,
        _ => panic!("CALIBRATE ACC ist ein Aufruf"),
    };
    // Andere Sensoren ja, ACC nein: es öffnet nichts.
    let mut rig = Rig::new();
    rig.info.sensors = sensors::GYRO | sensors::BARO;
    let flow = {
        let mut screen = TestMenu::new(30, 16);
        let mut ctx = rig.ctx();
        run(&mut ctx, &mut screen)
    };
    assert!(
        matches!(flow, Flow::Stay),
        "ohne ACC-Sensor darf nichts öffnen: {flow:?}"
    );
    // Mit ACC-Sensor öffnet das Kalibrierungs-Menü des Firmware-Menüs.
    let mut rig = Rig::new();
    rig.info.sensors = sensors::GYRO | sensors::ACC;
    let flow = {
        let mut screen = TestMenu::new(30, 16);
        let mut ctx = rig.ctx();
        run(&mut ctx, &mut screen)
    };
    match flow {
        Flow::Open(m) => assert!(
            core::ptr::eq(m, &firmware::CALIBRATE_ACC),
            "falsches Menü geöffnet"
        ),
        _ => panic!("mit ACC-Sensor muss das Kalibrierungs-Menü öffnen: {flow:?}"),
    }
}

/// Der Statustext der Zeile CALIBRATE ACC. C: `setupPopupMenuOnDisplayUpdate`
/// (src/main/cms/cms_menu_main.c:180-196): laufende Messung `  ACTIVE`, sonst `COMPLETE`
/// nach erfolgreicher Kalibrierung, sonst `REQUIRED`.
#[test]
fn popup_acc_status_texts() {
    let say = match &main::POPUP.entries[1].kind {
        Kind::Call(_, Some(say)) => *say,
        _ => panic!("CALIBRATE ACC hat einen Statustext"),
    };
    let mut rig = Rig::new();
    rig.info.acc_done = false;
    let mut text = Text::new();
    say(&rig.ctx(), &mut text);
    assert_eq!(text.as_bytes(), &b"  ACTIVE"[..]);
    rig.info.acc_done = true;
    rig.info.acc_calibrated = false;
    let mut text = Text::new();
    say(&rig.ctx(), &mut text);
    assert_eq!(text.as_bytes(), &b"REQUIRED"[..]);
    rig.info.acc_calibrated = true;
    let mut text = Text::new();
    say(&rig.ctx(), &mut text);
    assert_eq!(text.as_bytes(), &b"COMPLETE"[..]);
}

/// `on_enter` des Hauptmenüs setzt die Merker des Hinweis-Menüs und öffnet es, wenn einer
/// steht. C: `mainMenuOnEnter` mit `setupPopupMenuBuild`
/// (src/main/cms/cms_menu_main.c:154-178 und 210-217): die ACC-Zeile verlangt
/// `sensors(SENSOR_ACC)` und ARMING_DISABLED_ACC_CALIBRATION, die MAH-Zeile `hasUsedMAh()`.
/// Ohne ACC-Sensor darf der Merker nicht stehen; `sensors::ACC` ist Bit 1, darum ist
/// dieser Fall im Vergleich mit C nicht erreichbar (dort steht das Arming-Flag nie ohne
/// Sensor), und die Walk-Tests haben immer einen ACC.
#[test]
fn main_enter_sets_popup_merker() {
    let enter = main::MENU.on_enter.expect("Hauptmenü hat on_enter");

    // Nichts ausstehend: das Hauptmenü bleibt, kein Merker.
    let mut rig = Rig::new();
    let flow = {
        let mut ctx = rig.ctx();
        enter(&mut ctx)
    };
    assert!(matches!(flow, Flow::Stay), "{flow:?}");
    assert!(!rig.state.main.acc_needed && !rig.state.main.used_mah);

    // Kalibrierung ausstehend, aber kein ACC-Sensor: keine ACC-Zeile, kein Hinweis-Menü.
    let mut rig = Rig::new();
    rig.info.acc_needed = true;
    rig.info.sensors = sensors::GYRO;
    let flow = {
        let mut ctx = rig.ctx();
        enter(&mut ctx)
    };
    assert!(
        matches!(flow, Flow::Stay),
        "ohne ACC-Sensor kein Hinweis-Menü: {flow:?}"
    );
    assert!(!rig.state.main.acc_needed, "Merker ohne ACC-Sensor");

    // Mit ACC-Sensor: Merker steht, das Hinweis-Menü öffnet.
    let mut rig = Rig::new();
    rig.info.acc_needed = true;
    rig.info.sensors = sensors::ACC;
    let flow = {
        let mut ctx = rig.ctx();
        enter(&mut ctx)
    };
    match flow {
        Flow::Open(m) => assert!(core::ptr::eq(m, &main::POPUP), "falsches Menü"),
        _ => panic!("Hinweis-Menü muss öffnen: {flow:?}"),
    }
    assert!(rig.state.main.acc_needed && !rig.state.main.used_mah);

    // Verbrauchte mAh allein öffnen das Hinweis-Menü, auch ohne ACC-Sensor.
    let mut rig = Rig::new();
    rig.info.used_mah = true;
    let flow = {
        let mut ctx = rig.ctx();
        enter(&mut ctx)
    };
    match flow {
        Flow::Open(m) => assert!(core::ptr::eq(m, &main::POPUP), "falsches Menü"),
        _ => panic!("Hinweis-Menü muss öffnen: {flow:?}"),
    }
    assert!(rig.state.main.used_mah && !rig.state.main.acc_needed);

    // Die Zeilen bleiben stehen, auch wenn die Kalibrierung fertig ist: `shown` liest den
    // Merker, nicht die aktuellen Anzeigewerte.
    let mut rig = Rig::new();
    rig.info.acc_needed = true;
    rig.info.sensors = sensors::ACC;
    {
        let mut ctx = rig.ctx();
        enter(&mut ctx);
    }
    rig.info.acc_needed = false;
    rig.info.acc_done = true;
    rig.info.acc_calibrated = true;
    let ctx = rig.ctx();
    let acc_shown = main::POPUP.entries[1]
        .shown
        .expect("CALIBRATE ACC hat only_if");
    assert!(acc_shown(&ctx), "ACC-Zeile muss stehen bleiben");
    let mah_shown = main::POPUP.entries[2].shown.expect("RESTORE hat only_if");
    assert!(!mah_shown(&ctx), "MAH-Zeile ohne Merker");
}

/// Verlassen des Schnellmenüs schreibt die ganzen Kopien in die beim Öffnen gemerkten
/// Profile zurück und fordert mit `pidInitConfig(currentPidProfile)` das Neueinrichten der
/// Regler an. C: `quickMenuOnEnter` und `cmsx_RateProfileWriteback`
/// (src/main/cms/cms_menu_quick.c:60-89). Der Vergleich mit C prüft die Aufträge nicht,
/// darum steht die Forderung hier direkt; die Grenzwerte stehen an den Zeilen.
#[test]
fn quick_exit_writeback_and_pid_init() {
    let mut rig = Rig::new();
    assert!(rig.config.count::<ControlRateProfiles>() > 1);
    assert!(rig.config.count::<BatteryProfiles>() > 1);
    assert!(rig.config.count::<PidProfiles>() > 1);
    // Aktiv ist jeweils Profil 1, Profil 0 hat andere Werte.
    {
        let s = rig.config.get_mut::<SystemConfig>();
        s.pidProfileIndex = 1;
        s.activeRateProfile = 1;
        s.activeBatteryProfile = 1;
    }
    rig.config
        .get_at_mut::<ControlRateProfiles>(0)
        .throttle_limit_percent = 30;
    rig.config
        .get_at_mut::<ControlRateProfiles>(1)
        .throttle_limit_percent = 40;
    rig.config
        .get_at_mut::<BatteryProfiles>(0)
        .forceBatteryCellCount = 3;
    rig.config
        .get_at_mut::<BatteryProfiles>(1)
        .forceBatteryCellCount = 4;
    rig.config.get_at_mut::<PidProfiles>(0).motor_output_limit = 90;
    rig.config.get_at_mut::<PidProfiles>(1).motor_output_limit = 95;

    // Öffnen kopiert die aktiven Profile und den Limitwert (C: quickMenuOnEnter).
    let enter = quick::MENU.on_enter.expect("Schnellmenü hat on_enter");
    let flow = {
        let mut ctx = rig.ctx();
        enter(&mut ctx)
    };
    assert!(matches!(flow, Flow::Stay), "{flow:?}");
    assert_eq!(rig.state.quick.rate_index, 1);
    assert_eq!(rig.state.quick.battery_index, 1);
    assert_eq!(rig.state.quick.pid_index, 1);
    assert_eq!(rig.state.quick.rate_profile.throttle_limit_percent, 40);
    assert_eq!(rig.state.quick.battery_profile.forceBatteryCellCount, 4);
    assert_eq!(rig.state.quick.motor_output_limit, 95);

    // Grenzwerte der Wertzeilen (C: src/main/cms/cms_menu_quick.c:99-103,
    // src/main/drivers/motor_types.h:28-29, src/main/fc/controlrate_profile.h:43-46).
    let num = |row: usize| match &quick::MENU.entries[row].kind {
        Kind::U8(n) => *n,
        _ => panic!("Zeile {row} ist eine U8-Zeile"),
    };
    match &quick::MENU.entries[2].kind {
        Kind::Tab { max, .. } => assert_eq!(*max, 2, "THR LIM TYPE: 0 bis COUNT-1"),
        _ => panic!("THR LIM TYPE ist eine Auswahl"),
    }
    let n = num(3);
    assert_eq!((n.min, n.max, n.step), (25, 100, 1), "THR LIM %");
    let n = num(4);
    assert_eq!((n.min, n.max, n.step), (1, 100, 1), "MTR OUT LIM %");
    let n = num(5);
    assert_eq!((n.min, n.max, n.step), (0, 24, 1), "FORCE CELLS");

    // Werte über die Zugriffsfunktionen der Zeilen ändern, wie eine Taste es tut.
    {
        let mut ctx = rig.ctx();
        match &quick::MENU.entries[2].kind {
            Kind::Tab { at, .. } => *(*at)(&mut ctx) = 2,
            _ => panic!("THR LIM TYPE ist eine Auswahl"),
        }
        *(num(3).at)(&mut ctx) = 77;
        *(num(4).at)(&mut ctx) = 55;
        *(num(5).at)(&mut ctx) = 7;
    }

    // Verlassen schreibt zurück und fordert das Neueinrichten der Regler an.
    let exit = quick::MENU.on_exit.expect("Schnellmenü hat on_exit");
    {
        let mut ctx = rig.ctx();
        let flow = exit(&mut ctx, false);
        assert!(matches!(flow, Flow::Stay), "{flow:?}");
    }
    assert!(rig.ask.pid_init, "pidInitConfig muss angefordert werden");
    // Zurückgeschrieben in die beim Öffnen gemerkten Profile.
    assert_eq!(
        rig.config
            .get_at::<ControlRateProfiles>(1)
            .throttle_limit_type,
        2
    );
    assert_eq!(
        rig.config
            .get_at::<ControlRateProfiles>(1)
            .throttle_limit_percent,
        77
    );
    assert_eq!(rig.config.get_at::<PidProfiles>(1).motor_output_limit, 55);
    assert_eq!(
        rig.config
            .get_at::<BatteryProfiles>(1)
            .forceBatteryCellCount,
        7
    );
    // Die nicht aktiven Profile bleiben unverändert.
    assert_eq!(
        rig.config
            .get_at::<ControlRateProfiles>(0)
            .throttle_limit_percent,
        30
    );
    assert_eq!(rig.config.get_at::<PidProfiles>(0).motor_output_limit, 90);
    assert_eq!(
        rig.config
            .get_at::<BatteryProfiles>(0)
            .forceBatteryCellCount,
        3
    );
}

/// Das Verlassen des Schnellmenüs über die Taste Esc läuft über `on_exit` und fordert
/// `pidInitConfig` an; der Vergleich mit C sieht die Aufträge nicht, darum steht die
/// Forderung hier direkt am Bench.
#[test]
fn quick_leave_requests_pid_init() {
    let mut b = bench(30, 16, 1);
    b.open(&quick::MENU, "cmsx_menuQuick");
    b.paint();
    b.press(Key::Esc);
    assert!(
        b.ask.pid_init,
        "Verlassen des Schnellmenüs muss pidInitConfig anfordern"
    );
}

/// Nullbelegung der Kopien des Schnellmenüs gegen die Statiken in C. C: die statischen
/// Variablen in src/main/cms/cms_menu_quick.c:52-58 sind mit dem Laden des Programms null
/// (statische Speicherduur) und bleiben es, bis `quickMenuOnEnter` sie beim ersten Öffnen
/// überschreibt. Darum ist dieser Zustand in keinem Ablauf des Vergleichs sichtbar, und die
/// Walk-Tests bemerken eine falsche Nullbelegung nicht. Rust: [`quick::Copies::default`]
/// muss feldweise den C-Statiken gleichen, sonst schrieb `on_exit` falsche Werte in die
/// Profile, liefe es je ohne vorheriges `on_enter`. Gelesen werden die Statiken aus dem
/// gebooteten C, bevor irgendein Menü geöffnet wurde.
#[test]
fn quick_copies_default_match_c_statics() {
    let b = bench(30, 16, 1);
    let d = quick::Copies::default();
    let c =
        b.fc.read::<ControlRateProfiles>("cms_menu_quick.c:rateProfile");
    assert_eq!(d.rate_profile.thrMid8, c.thrMid8, "thrMid8");
    assert_eq!(d.rate_profile.thrExpo8, c.thrExpo8, "thrExpo8");
    assert_eq!(d.rate_profile.rates_type, c.rates_type, "rates_type");
    assert_eq!(d.rate_profile.rcRates, c.rcRates, "rcRates");
    assert_eq!(d.rate_profile.rcExpo, c.rcExpo, "rcExpo");
    assert_eq!(d.rate_profile.rates, c.rates, "rates");
    assert_eq!(
        d.rate_profile.throttle_limit_type, c.throttle_limit_type,
        "throttle_limit_type"
    );
    assert_eq!(
        d.rate_profile.throttle_limit_percent, c.throttle_limit_percent,
        "throttle_limit_percent"
    );
    assert_eq!(d.rate_profile.rate_limit, c.rate_limit, "rate_limit");
    assert_eq!(d.rate_profile.profileName, c.profileName, "profileName");
    assert_eq!(
        d.rate_profile.quickRatesRcExpo, c.quickRatesRcExpo,
        "quickRatesRcExpo"
    );
    assert_eq!(d.rate_profile.thrHover8, c.thrHover8, "thrHover8");
    assert_eq!(d.rate_profile._pad31, c._pad31, "_pad31");
    assert_eq!(
        d.rate_index,
        b.fc.read::<u8>("cms_menu_quick.c:rateProfileIndex"),
        "rateProfileIndex"
    );
    let c =
        b.fc.read::<BatteryProfiles>("cms_menu_quick.c:cmsx_batteryProfile");
    assert_eq!(
        d.battery_profile.vbatmaxcellvoltage, c.vbatmaxcellvoltage,
        "vbatmaxcellvoltage"
    );
    assert_eq!(
        d.battery_profile.vbatmincellvoltage, c.vbatmincellvoltage,
        "vbatmincellvoltage"
    );
    assert_eq!(
        d.battery_profile.vbatwarningcellvoltage, c.vbatwarningcellvoltage,
        "vbatwarningcellvoltage"
    );
    assert_eq!(
        d.battery_profile.vbatfullcellvoltage, c.vbatfullcellvoltage,
        "vbatfullcellvoltage"
    );
    assert_eq!(
        d.battery_profile.batteryCapacity, c.batteryCapacity,
        "batteryCapacity"
    );
    assert_eq!(
        d.battery_profile.forceBatteryCellCount, c.forceBatteryCellCount,
        "forceBatteryCellCount"
    );
    assert_eq!(
        d.battery_profile.consumptionWarningPercentage, c.consumptionWarningPercentage,
        "consumptionWarningPercentage"
    );
    assert_eq!(
        d.battery_profile.profileName, c.profileName,
        "profileName (Akku)"
    );
    assert_eq!(d.battery_profile._pad21, c._pad21, "_pad21");
    assert_eq!(
        d.battery_index,
        b.fc.read::<u8>("cms_menu_quick.c:batteryProfileIndex"),
        "batteryProfileIndex"
    );
    assert_eq!(
        d.motor_output_limit,
        b.fc.read::<u8>("cms_menu_quick.c:cmsx_motorOutputLimit"),
        "cmsx_motorOutputLimit"
    );
    assert_eq!(
        d.pid_index,
        b.fc.read::<u8>("cms_menu_quick.c:pidProfileIndex"),
        "pidProfileIndex"
    );
}

/// Die RESTORE-Zeile mit einem sechsstelligen mAh-Wert: `%5d` wird breiter als fünf Stellen,
/// der Text ist 18 Zeichen lang. C schreibt ihn mit `tfp_sprintf` in `batteryContinueAmount[18]`
/// (src/main/cms/cms_menu_main.c:81 und 191) und dabei das abschliessende NUL ein Byte hinter
/// den Puffer (Fehler in C, siehe spec/evidence/review/T-1600.md); Rust schreibt in `Text`
/// (31 Byte). Bildschirm und Text müssen gleich C sein.
#[test]
fn popup_restore_mah_six_digits() {
    let mut b = bench(30, 16, 0);
    setup_popup(&mut b);
    b.set(|c| c.get_mut::<StatsConfig>().stats_mah_used = 100_000);
    b.read_info();
    assert!(b.info.used_mah, "hasUsedMAh muss stehen");
    b.open(&main::MENU, "cmsx_menuMain");
    b.paint();
    let text = b.screen.text();
    assert!(
        text.contains("RESTORE 100000 MAH"),
        "MAH-Zeile fehlt:\n{text}"
    );
}
