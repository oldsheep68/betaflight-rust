// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms.c
//! Den Kern des Menüs gegen C: öffnen, blättern, zeichnen, verlassen.
//!
//! Die Tabellen bilden die C-Menüs nach. Weil C beim PID-Menü mit Kopien arbeitet und sie beim
//! Verlassen zurückschreibt, vergleicht der PID-Test nur Bildschirm und Pause, nicht die
//! Einstellungen; dazu werden `handle` und `cmsHandleKey` selbst aufgerufen.
//!
//! Verglichen werden dort Bildschirm und Pause; [`common_bench_opens`] nutzt [`Bench::open`] mit allen Vergleichen.

mod common;

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use bf_cms::engine::{Cms, Env};
use bf_cms::menu::{flag, Ctx, Entry, Exit, Flow, Kind, Menu, MenuScreen, Num, Requests};
use bf_cms::menus::{active_pid, active_pid_mut};
use bf_cms::row::Key;
use bf_cms::{Display, Screen, Text};
use bf_config::gen_pg::{OsdConfig, SystemConfig};
use bf_oracle::Rng;
use common::{lines, Bench, TestMenu, PERIOD_US};

/// C: `F_GAIN_MAX` (src/main/flight/pid.h:43)
const F_GAIN_MAX: u16 = 1000;

// ---------------------------------------------------------------------------
// Hilfsschichten: Tasten und Zeichnen ohne Einstellungsvergleich
// ---------------------------------------------------------------------------

/// Zeit in Mikrosekunden, wie `Bench::now`.
fn now_us(b: &Bench) -> u32 {
    b.fc.time() as u32
}

/// Zeit in Millisekunden, wie `Bench::millis`.
fn millis(b: &Bench) -> u32 {
    (b.fc.time() / 1000) as u32
}

/// `cmsHandleKey` auf der C-Seite.
fn c_handle(b: &Bench, key: Key) -> u16 {
    let ptr: *mut c_void = b.fc.read("pCurrentDisplay");
    // SAFETY: Signatur aus cms.c.
    unsafe {
        b.fc.func::<extern "C" fn(*mut c_void, u8) -> u16>("cms.c:cmsHandleKey")(ptr, key as u8)
    }
}

/// `cmsDrawMenu` auf der C-Seite.
fn c_draw(b: &Bench) {
    let ptr: *mut c_void = b.fc.read("pCurrentDisplay");
    let us = now_us(b);
    // SAFETY: Signatur aus cms.c.
    unsafe {
        b.fc.func::<extern "C" fn(*mut c_void, u32)>("cms.c:cmsDrawMenu")(ptr, us)
    };
}

/// Verarbeitet die Aufträge, soweit das von aussen geht. `saves`, `resets` und `blocked` sind in
/// [`Bench`] privat; die verglichenen Abläufe lösen sie nicht aus.
fn take_visible(b: &mut Bench, ask: Requests) {
    b.info.reboot_required |= ask.reboot_required;
    b.ask = ask;
}

/// `Cms::handle` auf der Rust-Seite.
fn r_handle(b: &mut Bench, key: Key) -> u16 {
    let ms = millis(b);
    let mut ask = Requests::default();
    let r = {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut b.screen];
        b.cms.handle(
            key,
            ms,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        )
    };
    take_visible(b, ask);
    r
}

/// `Cms::draw` auf der Rust-Seite.
fn r_draw(b: &mut Bench) {
    // C kann in `cmsHandleKey` den Kalibrierungszustand geändert haben; Rust muss beim Zeichnen
    // denselben Stand sehen, den C in `cmsDrawMenu` vorgefunden hat.
    b.read_info();
    let (us, ms) = (now_us(b), millis(b));
    let mut ask = Requests::default();
    {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut b.screen];
        b.cms.draw(
            us,
            ms,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        )
    };
    take_visible(b, ask);
}

/// Bildschirm auf beiden Seiten vergleichen.
fn compare_screen(b: &Bench, what: &str) {
    let c = b.c_cells();
    assert!(
        c == b.screen.cells,
        "{what}\nC:\n{}Rust:\n{}",
        lines(&c, b.screen.cols),
        b.screen.text()
    );
}

/// Öffnet ein Menü auf beiden Seiten und vergleicht nur den Bildschirm. C: `bf_cms_start`.
fn open_screen_only(b: &mut Bench, menu: &'static Menu, name: &str) {
    let ptr = b.fc.addr(name);
    // SAFETY: Signatur aus der Änderung an cms.c in build.rs.
    unsafe { b.fc.func::<extern "C" fn(*const c_void)>("bf_cms_start")(ptr) };
    // Rust-Seite
    {
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut b.screen];
        b.cms.open_at(
            menu,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
        take_visible(b, ask);
    }
    compare_screen(b, &format!("öffnen {name}"));
}

/// Eine Taste auf beiden Seiten, dann zeichnen auf beiden Seiten. Vergleicht Pause und Bildschirm,
/// nicht die Einstellungen.
fn key_screen_only(b: &mut Bench, key: Key) {
    b.read_info();
    let c = c_handle(b, key);
    let r = r_handle(b, key);
    assert_eq!(r, c, "Pause nach {key:?}");
    c_draw(b);
    r_draw(b);
    compare_screen(b, &format!("nach {key:?}"));
    b.fc.set_time(b.fc.time() + PERIOD_US);
}

/// Nur zeichnen auf beiden Seiten und vergleichen.
fn paint_screen_only(b: &mut Bench) {
    b.read_info();
    c_draw(b);
    r_draw(b);
    compare_screen(b, "nach Zeichnen");
    b.fc.set_time(b.fc.time() + PERIOD_US);
}

// ---------------------------------------------------------------------------
// PID-Menü: Bildet `cms_menu_imu.c:cmsx_menuPid` nach, Werte direkt aus der Konfiguration
// ---------------------------------------------------------------------------

fn at_pid_0_p<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_0_P
}
fn at_pid_0_i<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_0_I
}
fn at_pid_0_d<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_0_D
}
fn at_pid_0_f<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut active_pid_mut(ctx.config).pid_0_F
}
fn at_pid_1_p<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_1_P
}
fn at_pid_1_i<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_1_I
}
fn at_pid_1_d<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_1_D
}
fn at_pid_1_f<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut active_pid_mut(ctx.config).pid_1_F
}
fn at_pid_2_p<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_2_P
}
fn at_pid_2_i<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_2_I
}
fn at_pid_2_d<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_2_D
}
fn at_pid_2_f<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut active_pid_mut(ctx.config).pid_2_F
}

/// Profilnummer als Text. C: `setProfileIndexString` ohne `USE_PROFILE_NAMES`
fn say_profile(ctx: &Ctx, out: &mut Text) {
    let index = ctx.config.get::<SystemConfig>().pidProfileIndex;
    out.push(b'1'.wrapping_add(index));
}

/// Bildet `cmsx_menuPidEntries` nach. C arbeitet mit Kopien (`tempPid`), die `onEnter` aus der
/// Konfiguration liest und `onExit` zurückschreibt; hier stehen die Werte direkt in der
/// Konfiguration. Darum vergleicht der Test nur Bildschirm und Pause.
static PID_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::new("-- PID --", Kind::Label(Some(say_profile))),
        Entry::new(
            "ROLL  P",
            Kind::U8(Num {
                at: at_pid_0_p,
                min: 0,
                max: 200,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RP),
        Entry::new(
            "ROLL  I",
            Kind::U8(Num {
                at: at_pid_0_i,
                min: 0,
                max: 200,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RP),
        Entry::new(
            "ROLL  D",
            Kind::U8(Num {
                at: at_pid_0_d,
                min: 0,
                max: 200,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RP),
        Entry::new(
            "ROLL  F",
            Kind::U16(Num {
                at: at_pid_0_f,
                min: 0,
                max: F_GAIN_MAX,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RP),
        Entry::new(
            "PITCH P",
            Kind::U8(Num {
                at: at_pid_1_p,
                min: 0,
                max: 200,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RP),
        Entry::new(
            "PITCH I",
            Kind::U8(Num {
                at: at_pid_1_i,
                min: 0,
                max: 200,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RP),
        Entry::new(
            "PITCH D",
            Kind::U8(Num {
                at: at_pid_1_d,
                min: 0,
                max: 200,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RP),
        Entry::new(
            "PITCH F",
            Kind::U16(Num {
                at: at_pid_1_f,
                min: 0,
                max: F_GAIN_MAX,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RP),
        Entry::new(
            "YAW   P",
            Kind::U8(Num {
                at: at_pid_2_p,
                min: 0,
                max: 200,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RPY),
        Entry::new(
            "YAW   I",
            Kind::U8(Num {
                at: at_pid_2_i,
                min: 0,
                max: 200,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RPY),
        Entry::new(
            "YAW   D",
            Kind::U8(Num {
                at: at_pid_2_d,
                min: 0,
                max: 200,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RPY),
        Entry::new(
            "YAW   F",
            Kind::U16(Num {
                at: at_pid_2_f,
                min: 0,
                max: F_GAIN_MAX,
                step: 1,
            }),
        )
        .with(flag::SLIDER_RPY),
        Entry::back(),
    ],
};

/// PID-Menü gegen C: je Modus und Bildschirmgrösse 3000 zufällige Tasten, nur Bildschirm und
/// Pause vergleichen.
#[test]
fn pid_menu_matches_c() {
    let mut rng = Rng::new(1572);
    for mode in 0..3u8 {
        for (cols, rows) in [(30u8, 16u8), (53, 20), (21, 8), (13, 9)] {
            let mut b = Bench::new(cols, rows, |c| {
                active_pid_mut(c).simplified_pids_mode = mode;
            });
            // Der C-Bildschirm meldet sich als MSP und unterstützt OSD-Symbole (0x75/0x76).
            b.screen.symbols = true;
            open_screen_only(&mut b, &PID_MENU, "cms_menu_imu.c:cmsx_menuPid");
            paint_screen_only(&mut b);
            for _ in 0..3000 {
                if !b.cms.in_menu() {
                    open_screen_only(&mut b, &PID_MENU, "cms_menu_imu.c:cmsx_menuPid");
                    paint_screen_only(&mut b);
                }
                let key = match rng.next_u32() % 4 {
                    0 => Key::Up,
                    1 => Key::Down,
                    2 => Key::Left,
                    _ => Key::Right,
                };
                key_screen_only(&mut b, key);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Firmware-Menü: Bildet `cmsx_menuFirmware` nach, viele Zeilen ohne Zeiger
// ---------------------------------------------------------------------------

/// Sensor-Bits. C: `sensors/sensors.h`
const SENSOR_GYRO: u32 = 1 << 0;
const SENSOR_ACC: u32 = 1 << 1;
const SENSOR_BARO: u32 = 1 << 2;

fn say_fw_id(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.firmware[0].as_bytes());
}
fn say_fw_ver(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.firmware[1].as_bytes());
}
fn say_git_rev(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.firmware[2].as_bytes());
}
fn say_target(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.firmware[3].as_bytes());
}
fn say_mfr(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.manufacturer);
}
fn say_board(ctx: &Ctx, out: &mut Text) {
    out.push_bytes(ctx.info.board);
}

/// Status der Gyro-Kalibrierung. C: `cmsx_CalibrationOnDisplayUpdate` in cms_menu_firmware.c
fn say_gyro_status(ctx: &Ctx, out: &mut Text) {
    let s: &[u8] = if ctx.info.sensors & SENSOR_GYRO == 0 {
        b" --- "
    } else if ctx.info.gyro_calibrated {
        b"  OK "
    } else {
        b"WAIT "
    };
    out.push_bytes(s);
}

/// Status der ACC-Kalibrierung. C: `cmsx_CalibrationOnDisplayUpdate`
fn say_acc_status(ctx: &Ctx, out: &mut Text) {
    let s: &[u8] = if ctx.info.sensors & SENSOR_ACC == 0 {
        b" --- "
    } else if !ctx.info.acc_done {
        b"WAIT "
    } else if ctx.info.acc_calibrated {
        b"  OK "
    } else {
        b" NOK "
    };
    out.push_bytes(s);
}

/// Status der Baro-Kalibrierung. C: `cmsx_CalibrationOnDisplayUpdate`
fn say_baro_status(ctx: &Ctx, out: &mut Text) {
    let s: &[u8] = if ctx.info.sensors & SENSOR_BARO == 0 {
        b" --- "
    } else if ctx.info.baro_calibrated {
        b"  OK "
    } else {
        b"WAIT "
    };
    out.push_bytes(s);
}

/// C: `cmsCalibrateGyro`
fn calibrate_gyro(ctx: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    if ctx.info.sensors & SENSOR_GYRO != 0 {
        ctx.ask.calibrate_gyro = true;
    }
    Flow::Stay
}

/// C: `cmsCalibrateBaro`
fn calibrate_baro(ctx: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    if ctx.info.sensors & SENSOR_BARO != 0 {
        ctx.ask.calibrate_baro = true;
    }
    Flow::Stay
}

/// C: `cmsCalibrateAccMenu`
fn calibrate_acc_menu(ctx: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    if ctx.info.sensors & SENSOR_ACC != 0 {
        Flow::Open(&CALIBRATE_ACC_MENU)
    } else {
        Flow::Stay
    }
}

/// C: `cmsCalibrateAcc`
fn calibrate_acc(ctx: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    if ctx.info.sensors & SENSOR_ACC != 0 {
        ctx.ask.calibrate_acc = true;
    }
    Flow::Back
}

/// Bildet `menuCalibrateAccEntries` aus `cms_menu_firmware.c` nach.
static CALIBRATE_ACC_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("--- CALIBRATE ACC ---"),
        Entry::title("PLACE ON A LEVEL SURFACE"),
        Entry::title("MAKE SURE CRAFT IS STILL"),
        Entry::title(" "),
        Entry::call("START CALIBRATION", calibrate_acc),
        Entry::back(),
    ],
};

/// Bildet `menuCalibrationEntries` aus `cms_menu_firmware.c` nach. Die Statustexte stehen in C in
/// Puffern, die `onDisplayUpdate` bei jedem Zeichnen aus den Sensorwerten füllt; hier entstehen
/// sie beim Zeichnen aus [`Info`], das der Test vor jedem Zeichnen frisch aus C liest.
static CALIBRATION_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("--- CALIBRATE ---"),
        Entry::new("GYRO", Kind::Call(calibrate_gyro, Some(say_gyro_status))).with(flag::DYNAMIC),
        Entry::new("ACC", Kind::Call(calibrate_acc_menu, Some(say_acc_status))).with(flag::DYNAMIC),
        Entry::new("BARO", Kind::Call(calibrate_baro, Some(say_baro_status))).with(flag::DYNAMIC),
        Entry::back(),
    ],
};

/// Bildet `menuFirmwareEntries` aus `cms_menu_firmware.c` nach. Bis auf CALIBRATE und BACK sind
/// alle Zeilen Texte ohne Zeiger; auf kleinen Bildschirmen rutscht der Zeiger hinter die Seite.
static FIRMWARE_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("--- INFO ---"),
        Entry::new("FWID", Kind::Str(say_fw_id)),
        Entry::new("FWVER", Kind::Str(say_fw_ver)),
        Entry::new("GITREV", Kind::Str(say_git_rev)),
        Entry::new("TARGET", Kind::Str(say_target)),
        Entry::new("MFR", Kind::Str(say_mfr)),
        Entry::new("BOARD", Kind::Str(say_board)),
        Entry::title("--- SETUP ---"),
        Entry::submenu("CALIBRATE", &CALIBRATION_MENU),
        Entry::back(),
    ],
};

/// Liest die Texte der String-Zeilen eines C-Menüs aus seinem Speicher, damit die Rust-Tabelle
/// dieselben Build-Konstanten zeigt wie C (`FC_FIRMWARE_IDENTIFIER` und Verwandte sind in C
/// Präprozessor-Konstanten und als Funktionen nicht zu erreichen). C: `OSD_Entry` und `CMS_Menu`
/// in cms_types.h, ohne `CMS_MENU_DEBUG`.
fn c_menu_strings(b: &Bench, name: &str) -> Vec<String> {
    use std::ffi::CStr;
    #[repr(C)]
    struct CMenu {
        on_enter: *const c_void,
        on_exit: *const c_void,
        on_update: *const c_void,
        entries: *const CEntry,
    }
    #[repr(C, packed)]
    struct CEntry {
        text: *const std::ffi::c_char,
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
                    CStr::from_ptr(data as *const std::ffi::c_char)
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            e = e.add(1);
        }
    }
    out
}

/// Firmware-Menü gegen C: viele Textzeilen, der Zeiger rutscht auf 21 x 8 hinter die Seite.
#[test]
fn firmware_menu_matches_c() {
    let mut rng = Rng::new(1573);
    for (cols, rows) in [(30u8, 16u8), (53, 20), (21, 8), (13, 9)] {
        let mut b = Bench::new(cols, rows, |_| {});
        // Der C-Bildschirm meldet sich als MSP und unterstützt OSD-Symbole (0x75/0x76).
        b.screen.symbols = true;
        // Die Build-Konstanten aus dem C-Menü übernehmen; MFR und BOARD liefert `read_info`.
        let strings = c_menu_strings(&b, "cmsx_menuFirmware");
        assert!(
            strings.len() >= 4,
            "C-Menü ohne Firmware-Texte: {strings:?}"
        );
        b.info.firmware = [
            Box::leak(strings[0].clone().into_boxed_str()),
            Box::leak(strings[1].clone().into_boxed_str()),
            Box::leak(strings[2].clone().into_boxed_str()),
            Box::leak(strings[3].clone().into_boxed_str()),
        ];
        open_screen_only(&mut b, &FIRMWARE_MENU, "cmsx_menuFirmware");
        paint_screen_only(&mut b);
        for _ in 0..500 {
            if !b.cms.in_menu() {
                open_screen_only(&mut b, &FIRMWARE_MENU, "cmsx_menuFirmware");
                paint_screen_only(&mut b);
            }
            let key = match rng.next_u32() % 4 {
                0 => Key::Up,
                1 => Key::Down,
                2 => Key::Left,
                _ => Key::Right,
            };
            key_screen_only(&mut b, key);
        }
    }
}

// ---------------------------------------------------------------------------
// Untermenüs: eigene Tabellen ohne C, feste Erwartung
// ---------------------------------------------------------------------------

/// Zähler für `on_exit`-Aufrufe.
static EXIT_COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn count_exit(_: &mut Ctx, _: bool) -> Flow {
    EXIT_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Flow::Stay
}

fn stay_enter(_: &mut Ctx) -> Flow {
    Flow::Stay
}

/// Eine Ebene des Untermenü-Stapels. Je Ebene ein eigenes Menü mit Verweis auf die nächste.
static LEVEL9: Menu = Menu {
    on_enter: Some(stay_enter),
    on_exit: Some(count_exit),
    on_update: None,
    entries: &[Entry::title("LEVEL 9"), Entry::back()],
};
static LEVEL8: Menu = Menu {
    on_enter: Some(stay_enter),
    on_exit: Some(count_exit),
    on_update: None,
    entries: &[
        Entry::title("LEVEL 8"),
        Entry::submenu("TO 9", &LEVEL9),
        Entry::back(),
    ],
};
static LEVEL7: Menu = Menu {
    on_enter: Some(stay_enter),
    on_exit: Some(count_exit),
    on_update: None,
    entries: &[
        Entry::title("LEVEL 7"),
        Entry::submenu("TO 8", &LEVEL8),
        Entry::back(),
    ],
};
static LEVEL6: Menu = Menu {
    on_enter: Some(stay_enter),
    on_exit: Some(count_exit),
    on_update: None,
    entries: &[
        Entry::title("LEVEL 6"),
        Entry::submenu("TO 7", &LEVEL7),
        Entry::back(),
    ],
};
static LEVEL5: Menu = Menu {
    on_enter: Some(stay_enter),
    on_exit: Some(count_exit),
    on_update: None,
    entries: &[
        Entry::title("LEVEL 5"),
        Entry::submenu("TO 6", &LEVEL6),
        Entry::back(),
    ],
};
static LEVEL4: Menu = Menu {
    on_enter: Some(stay_enter),
    on_exit: Some(count_exit),
    on_update: None,
    entries: &[
        Entry::title("LEVEL 4"),
        Entry::submenu("TO 5", &LEVEL5),
        Entry::back(),
    ],
};
static LEVEL3: Menu = Menu {
    on_enter: Some(stay_enter),
    on_exit: Some(count_exit),
    on_update: None,
    entries: &[
        Entry::title("LEVEL 3"),
        Entry::submenu("TO 4", &LEVEL4),
        Entry::back(),
    ],
};
static LEVEL2: Menu = Menu {
    on_enter: Some(stay_enter),
    on_exit: Some(count_exit),
    on_update: None,
    entries: &[
        Entry::title("LEVEL 2"),
        Entry::submenu("TO 3", &LEVEL3),
        Entry::back(),
    ],
};
static LEVEL1: Menu = Menu {
    on_enter: Some(stay_enter),
    on_exit: Some(count_exit),
    on_update: None,
    entries: &[
        Entry::title("LEVEL 1"),
        Entry::submenu("TO 2", &LEVEL2),
        Entry::back(),
    ],
};
static LEVEL0: Menu = Menu {
    on_enter: Some(stay_enter),
    on_exit: Some(count_exit),
    on_update: None,
    entries: &[
        Entry::title("LEVEL 0"),
        Entry::submenu("TO 1", &LEVEL1),
        Entry::back(),
    ],
};

/// Öffnet ein Menü nur auf der Rust-Seite.
fn rust_open_at(b: &mut Bench, menu: &'static Menu) {
    let mut ask = Requests::default();
    {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut b.screen];
        b.cms.open_at(
            menu,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
    }
    take_visible(b, ask);
}

/// Eine Taste nur auf der Rust-Seite, liefert die Pause.
fn rust_key_only(b: &mut Bench, key: Key) -> u16 {
    let ms = millis(b);
    let mut ask = Requests::default();
    let r = {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut b.screen];
        b.cms.handle(
            key,
            ms,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        )
    };
    take_visible(b, ask);
    r
}

/// Zeichnet nur auf der Rust-Seite.
fn paint_rust_only(b: &mut Bench) {
    let (us, ms) = (now_us(b), millis(b));
    let mut ask = Requests::default();
    {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut b.screen];
        b.cms.draw(
            us,
            ms,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        )
    };
    take_visible(b, ask);
    b.fc.set_time(b.fc.time() + PERIOD_US);
}

/// Untermenü bis 10 Ebenen: hineingehen, an jeder Stelle zurück, auf allen vier Wegen verlassen.
#[test]
fn submenu_stack() {
    EXIT_COUNT.store(0, std::sync::atomic::Ordering::Relaxed);
    let mut b = Bench::new(30, 16, |_| {});
    b.cms = Cms::new();
    b.screen = TestMenu::new(30, 16);

    // Öffnen auf Ebene 0; nach dem ersten Zeichnen steht der Zeiger auf «TO 1» (Zeile 1),
    // denn die Überschrift in Zeile 0 wird übersprungen.
    rust_open_at(&mut b, &LEVEL0);
    assert!(b.cms.in_menu());
    paint_rust_only(&mut b);
    assert!(b.screen.text().contains("LEVEL 0"));

    // 9 Ebenen hinunter (0 → 9): der Zeiger steht nach dem Zeichnen schon auf dem Untermenü.
    // Auf LEVEL 9 bleibt er auf BACK stehen, darum führt ein zehntes Rechts zurück.
    for level in 0..9usize {
        rust_key_only(&mut b, Key::Right);
        paint_rust_only(&mut b);
        assert!(
            b.screen.text().contains(&format!("LEVEL {}", level + 1)),
            "Ebene {} nicht erreicht\n{}",
            level + 1,
            b.screen.text()
        );
    }
    assert!(b.screen.text().contains("LEVEL 9"));

    // An jeder Stelle zurück: 9 mal «Esc», dann ist Ebene 0 wieder da
    for level in (0..9usize).rev() {
        rust_key_only(&mut b, Key::Esc);
        paint_rust_only(&mut b);
        assert!(
            b.screen.text().contains(&format!("LEVEL {level}")),
            "Rückkehr zu Ebene {level} fehlgeschlagen\n{}",
            b.screen.text()
        );
    }

    // Verlassen auf allen vier Wegen:
    // 1. Esc an der untersten Ebene (Stapel leer): Menü bleibt offen (C: cmsMenuBack ohne Stapel)
    rust_key_only(&mut b, Key::Esc);
    assert!(b.cms.in_menu(), "Esc ohne Stapel lässt das Menü offen");

    // 2. Back-Zeile mit beliebiger Taste: Menü bleibt offen (Stapel leer)
    // Nach dem Esc steht der Zeiger wieder auf «TO 1»; eine Zeile tiefer ist BACK.
    rust_key_only(&mut b, Key::Down);
    paint_rust_only(&mut b);
    rust_key_only(&mut b, Key::Left); // Back geht bei jeder Taste
    assert!(b.cms.in_menu(), "Back ohne Stapel lässt das Menü offen");

    // 3.-6. Exit-Zeilen: Menü mit Kind::Exit auf vier Wegen verlassen
    static EXIT_MENU: Menu = Menu {
        on_enter: None,
        on_exit: Some(count_exit),
        on_update: None,
        entries: &[
            Entry::title("EXIT TEST"),
            Entry::new("LEAVE", Kind::Exit(Exit::Leave)),
            Entry::new("SAVE", Kind::Exit(Exit::PopupSave)),
            Entry::new("SAVE REBOOT", Kind::Exit(Exit::PopupSaveReboot)),
            Entry::new("EXIT REBOOT", Kind::Exit(Exit::PopupExitReboot)),
            Entry::back(),
        ],
    };

    // Leave: schliesst ohne zu speichern
    b.cms = Cms::new();
    b.screen = TestMenu::new(30, 16);
    b.ask = Requests::default();
    rust_open_at(&mut b, &EXIT_MENU);
    paint_rust_only(&mut b);
    // Zeiger steht nach dem Zeichnen auf LEAVE (Zeile 1, Überschrift wird übersprungen)
    let pause = rust_key_only(&mut b, Key::Right);
    assert_eq!(pause, 500, "Exit mit Right gibt BUTTON_PAUSE");
    assert!(!b.cms.in_menu(), "Leave schliesst das Menü");
    assert!(!b.ask.save, "Leave speichert nicht");
    assert!(!b.ask.reboot, "Leave startet nicht neu");

    // PopupSave: speichert, on_exit wird aufgerufen
    EXIT_COUNT.store(0, std::sync::atomic::Ordering::Relaxed);
    b.cms = Cms::new();
    b.screen = TestMenu::new(30, 16);
    b.ask = Requests::default();
    rust_open_at(&mut b, &EXIT_MENU);
    paint_rust_only(&mut b);
    rust_key_only(&mut b, Key::Down); // LEAVE → SAVE
    rust_key_only(&mut b, Key::Right);
    assert!(!b.cms.in_menu(), "PopupSave schliesst das Menü");
    assert!(b.ask.save, "PopupSave speichert");
    assert!(
        EXIT_COUNT.load(std::sync::atomic::Ordering::Relaxed) >= 1,
        "on_exit wurde aufgerufen"
    );

    // PopupSaveReboot: speichert und startet neu
    b.cms = Cms::new();
    b.screen = TestMenu::new(30, 16);
    b.ask = Requests::default();
    rust_open_at(&mut b, &EXIT_MENU);
    paint_rust_only(&mut b);
    rust_key_only(&mut b, Key::Down); // LEAVE → SAVE
    rust_key_only(&mut b, Key::Down); // SAVE → SAVE REBOOT
    rust_key_only(&mut b, Key::Right);
    assert!(!b.cms.in_menu());
    assert!(b.ask.save, "PopupSaveReboot speichert");
    assert!(b.ask.reboot, "PopupSaveReboot startet neu");
    assert!(
        b.screen.text().contains("REBOOTING..."),
        "Neustart-Meldung steht auf dem Bildschirm"
    );

    // PopupExitReboot: startet neu ohne zu speichern
    b.cms = Cms::new();
    b.screen = TestMenu::new(30, 16);
    b.ask = Requests::default();
    rust_open_at(&mut b, &EXIT_MENU);
    paint_rust_only(&mut b);
    for _ in 0..3 {
        rust_key_only(&mut b, Key::Down);
    }
    rust_key_only(&mut b, Key::Right);
    assert!(!b.cms.in_menu());
    assert!(!b.ask.save, "PopupExitReboot speichert nicht");
    assert!(b.ask.reboot, "PopupExitReboot startet neu");
}

// ---------------------------------------------------------------------------
// Kleiner Puffer: room 40, 60, 100; am Ende steht dasselbe Bild samt Pfeilen
// ---------------------------------------------------------------------------

fn say_line1(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 1");
}
fn say_line2(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 2");
}
fn say_line3(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 3");
}
fn say_line4(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 4");
}
fn say_line5(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 5");
}
fn say_line6(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 6");
}
fn say_line7(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 7");
}
fn say_line8(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 8");
}
fn say_line9(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 9");
}
fn say_line10(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 10");
}
fn say_line11(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 11");
}
fn say_line12(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 12");
}
fn say_line13(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 13");
}
fn say_line14(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 14");
}
fn say_line15(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 15");
}
fn say_line16(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 16");
}
fn say_line17(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 17");
}
fn say_line18(_: &Ctx, out: &mut Text) {
    out.push_bytes(b"Value 18");
}

/// Ein Menü mit mehr Zeilen als auf eine Seite passen, damit Pfeile nötig sind.
static PAGED_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("--- PAGE TEST ---"),
        Entry::new("LINE 1", Kind::Str(say_line1)),
        Entry::new("LINE 2", Kind::Str(say_line2)),
        Entry::new("LINE 3", Kind::Str(say_line3)),
        Entry::new("LINE 4", Kind::Str(say_line4)),
        Entry::new("LINE 5", Kind::Str(say_line5)),
        Entry::new("LINE 6", Kind::Str(say_line6)),
        Entry::new("LINE 7", Kind::Str(say_line7)),
        Entry::new("LINE 8", Kind::Str(say_line8)),
        Entry::new("LINE 9", Kind::Str(say_line9)),
        Entry::new("LINE 10", Kind::Str(say_line10)),
        Entry::new("LINE 11", Kind::Str(say_line11)),
        Entry::new("LINE 12", Kind::Str(say_line12)),
        Entry::new("LINE 13", Kind::Str(say_line13)),
        Entry::new("LINE 14", Kind::Str(say_line14)),
        Entry::new("LINE 15", Kind::Str(say_line15)),
        Entry::new("LINE 16", Kind::Str(say_line16)),
        Entry::new("LINE 17", Kind::Str(say_line17)),
        Entry::new("LINE 18", Kind::Str(say_line18)),
        Entry::back(),
    ],
};

/// Kleiner Ausgabepuffer: mit room 40, 60 und 100 muss am Ende dasselbe Bild samt Pfeilen stehen.
#[test]
fn small_buffer() {
    for room in [40u32, 60, 100] {
        let mut b = Bench::new(30, 16, |_| {});
        b.cms = Cms::new();
        b.screen = TestMenu::new(30, 16);
        b.screen.room = room;
        b.fc.write("bf_screen_room", room);
        b.fc.write("bf_screen_counts", true);

        rust_open_at(&mut b, &PAGED_MENU);
        // Genug Durchläufe, damit alles gezeichnet ist
        for _ in 0..20 {
            paint_rust_only(&mut b);
        }
        let text = b.screen.text();
        // Die erste Seite muss vollständig dastehen
        assert!(text.contains("PAGE TEST"), "Überschrift bei room={room}");
        assert!(text.contains("LINE 1"), "Zeile 1 bei room={room}");
        // Pfeil nach unten, weil es weitere Seiten gibt (30x16: items=14, 20 Einträge → 2 Seiten);
        // SYM_ARROW_SMALL_DOWN (0x76) ist zufällig der Buchstabe 'v'.
        let cells = &b.screen.cells;
        let has_down_arrow = cells.iter().any(|(c, _)| *c == b'v');
        assert!(
            has_down_arrow,
            "Pfeil nach unten fehlt bei room={room}\n{}",
            text
        );
    }
}

// ---------------------------------------------------------------------------
// Zwei Bildschirme: Key::Menu wechselt, gibt den ersten frei, behält die Zeile
// ---------------------------------------------------------------------------

/// Zwei Bildschirme: `Key::Menu` im offenen Menü wechselt den Bildschirm.
#[test]
fn two_screens() {
    let mut b = Bench::new(30, 16, |_| {});
    b.cms = Cms::new();
    let mut screen2 = TestMenu::new(30, 16);
    screen2.room = 1024;

    // Menü auf dem ersten Bildschirm öffnen
    {
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 2] = [&mut b.screen, &mut screen2];
        b.cms.open_at(
            &PID_MENU,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
        take_visible(&mut b, ask);
    }
    assert!(b.cms.in_menu());
    assert_eq!(b.cms.screen(), 0);
    assert_eq!(b.screen.grabs, 1, "erster Bildschirm ist grabbed");
    assert_eq!(screen2.grabs, 0, "zweiter Bildschirm ist frei");
    assert_eq!(b.ask.block_arming, Some(true), "Öffnen sperrt das Armen");
    assert!(b.ask.osd_resume, "Öffnen setzt osd_resume");

    // Ein paar Zeilen nach unten, damit die Zeilennummer nicht 0 ist
    for _ in 0..3 {
        let ms = millis(&b);
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 2] = [&mut b.screen, &mut screen2];
        b.cms.handle(
            Key::Down,
            ms,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
        take_visible(&mut b, ask);
    }

    // Key::Menu wechselt den Bildschirm
    {
        let ms = millis(&b);
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 2] = [&mut b.screen, &mut screen2];
        let pause = b.cms.handle(
            Key::Menu,
            ms,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
        take_visible(&mut b, ask);
        assert_eq!(pause, 500, "Menu gibt BUTTON_PAUSE");
    }
    assert!(
        b.ask.osd_resume,
        "Bildschirmwechsel setzt osd_resume (C: resumeRefreshAt = 0)"
    );

    assert!(b.cms.in_menu(), "Menü bleibt offen");
    assert_eq!(b.cms.screen(), 1, "jetzt auf Bildschirm 1");
    assert_eq!(b.screen.grabs, 0, "erster Bildschirm ist freigegeben");
    assert_eq!(screen2.grabs, 1, "zweiter Bildschirm ist grabbed");

    // Nochmal Key::Menu: zurück auf Bildschirm 0
    {
        let ms = millis(&b);
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 2] = [&mut b.screen, &mut screen2];
        b.cms.handle(
            Key::Menu,
            ms,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
        take_visible(&mut b, ask);
    }
    assert_eq!(b.cms.screen(), 0, "wieder auf Bildschirm 0");
    assert_eq!(b.screen.grabs, 1, "erster Bildschirm wieder grabbed");
    assert_eq!(screen2.grabs, 0, "zweiter Bildschirm wieder frei");
}

/// Zwanzig Zeilen, auf denen der Zeiger überall stehen kann.
static LONG_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[const { Entry::back() }; 20],
};
static REBOOT_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[Entry::new("GO", Kind::Exit(Exit::PopupExitReboot))],
};

/// Eine Taste (`None`: `open_at`) und danach Zeichnen auf zwei Bildschirmen.
fn on_two(b: &mut Bench, two: &mut [TestMenu; 2], menu: Option<&'static Menu>, key: Key) {
    let mut ask = Requests::default();
    let [x, y] = two;
    let mut screens: [&mut dyn MenuScreen; 2] = [x, y];
    let mut env = Env {
        screens: &mut screens,
        config: &mut b.config,
        info: &b.info,
        ask: &mut ask,
    };
    match menu {
        Some(m) => b.cms.open_at(m, &mut env),
        None => {
            b.cms.handle(key, 0, &mut env);
        }
    }
    b.cms.draw(0, 0, &mut env);
    b.ask = ask;
}

/// Zeilen mit dem Zeiger in Spalte 2 und die Pfeile in Spalte 1
fn marks(s: &TestMenu) -> (Vec<usize>, Vec<usize>) {
    let cols = usize::from(s.cols);
    let find = |x: usize, any: bool| {
        (0..usize::from(s.rows))
            .filter(|y| {
                let c = s.cells[y * cols + x].0;
                c == b'>' || any && c != b' '
            })
            .collect()
    };
    (find(2, false), find(1, true))
}

/// Bildschirme mit 8 und 14 Zeilen je Seite: Beim Wechsel bleibt die Zeile, die Seite ändert sich. Nach dem
/// Schliessen öffnet das Menü wieder dort, wo es zuletzt war. C: `cmsMenuOpen`, `cmsDisplayPortSelectCurrent`
#[test]
fn switch_keeps_row_and_screen() {
    let mut b = Bench::new(30, 16, |_| {});
    b.cms = Cms::new();
    let mut two = [TestMenu::new(30, 10), TestMenu::new(30, 16)];
    on_two(&mut b, &mut two, Some(&LONG_MENU), Key::None);
    assert_eq!(marks(&two[0]), (vec![1], vec![8]), "Seite 1 von 3");
    for _ in 0..10 {
        on_two(&mut b, &mut two, None, Key::Down);
    }
    assert_eq!(marks(&two[0]), (vec![3], vec![1, 8]), "Seite 2 von 3");
    on_two(&mut b, &mut two, None, Key::Menu);
    assert_eq!(b.cms.screen(), 1);
    assert_eq!(marks(&two[1]), (vec![11], vec![14]), "Seite 1 von 2");
    on_two(&mut b, &mut two, None, Key::Menu);
    assert_eq!(
        marks(&two[0]),
        (vec![3], vec![1, 8]),
        "wieder Seite 2 von 3"
    );
    on_two(&mut b, &mut two, None, Key::Menu);

    // Verlassen und wieder öffnen
    on_two(&mut b, &mut two, Some(&REBOOT_MENU), Key::None);
    on_two(&mut b, &mut two, None, Key::Right);
    assert!(!b.cms.in_menu() && b.ask.reboot);
    let text: Vec<u8> = two[1].cells[3 * 30..4 * 30].iter().map(|c| c.0).collect();
    assert_eq!(text, b"     REBOOTING...             ");
    on_two(&mut b, &mut two, Some(&LONG_MENU), Key::None);
    assert_eq!(b.cms.screen(), 1, "zuletzt benutzter Bildschirm");
    assert_eq!(two[0].grabs, 0, "der erste Bildschirm bleibt frei");
}

/// Hintergrund beim Öffnen, Wechseln und Verlassen. C: `cmsMenuOpen`, `cmsMenuExit`
#[test]
fn background_follows_screen() {
    let mut b = Bench::new(30, 16, |c| c.get_mut::<OsdConfig>().cms_background_type = 2);
    b.cms = Cms::new();
    let mut two = [TestMenu::new(30, 16), TestMenu::new(30, 16)];
    let shown = |two: &[TestMenu; 2]| (two[0].background, two[1].background);
    on_two(&mut b, &mut two, Some(&REBOOT_MENU), Key::None);
    assert_eq!(shown(&two), (2, 0), "geöffnet");
    on_two(&mut b, &mut two, None, Key::Menu);
    assert_eq!(shown(&two), (0, 2), "gewechselt");
    on_two(&mut b, &mut two, None, Key::Right);
    assert_eq!(shown(&two), (0, 0), "verlassen");
}

/// Der Prüfstand der einzelnen Menüs mit allen Vergleichen, auch Armen, Benutzer und Hintergrund.
#[test]
fn common_bench_opens() {
    let mut b = Bench::new(30, 16, |_| {});
    b.open(&PID_MENU, "cms_menu_imu.c:cmsx_menuPid");
    b.paint();
    for key in [Key::Down, Key::Down, Key::Up, Key::Esc] {
        b.key(key);
    }
}

fn do_nothing(_: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    Flow::Stay
}
static PLAIN_CALL: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[Entry::new("GO", Kind::Call(do_nothing, None))],
};
static REBOOT_CALL: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[Entry {
        flags: flag::REBOOT_REQUIRED,
        ..Entry::new("GO", Kind::Call(do_nothing, None))
    }],
};

/// Nur Funktionen mit der Merke verlangen einen Neustart. C: `REBOOT_REQUIRED` in `cmsHandleKey`
#[test]
fn call_requires_reboot() {
    for (menu, expected) in [(&PLAIN_CALL, false), (&REBOOT_CALL, true)] {
        let mut b = Bench::new(30, 16, |_| {});
        b.cms = Cms::new();
        let mut two = [TestMenu::new(30, 16), TestMenu::new(30, 16)];
        on_two(&mut b, &mut two, Some(menu), Key::None);
        on_two(&mut b, &mut two, None, Key::Right);
        assert_eq!(b.ask.reboot_required, expected);
    }
}

/// Genau 30 freie Bytes reichen zum Zeichnen, 29 nicht. C: `if (room < 30) return;`
#[test]
fn room_limit() {
    for (room, drawn) in [(29, false), (30, false), (31, true)] {
        let mut b = Bench::new(30, 16, |_| {});
        b.cms = Cms::new();
        let mut two = [TestMenu::new(30, 16), TestMenu::new(30, 16)];
        two[0].room = room;
        on_two(&mut b, &mut two, Some(&LONG_MENU), Key::None);
        let row = &two[0].cells[30..60];
        assert_eq!(row[2].0 == b'>', room >= 30, "Zeiger bei {room}");
        assert_eq!(row[3].0 == b'B', drawn, "Text bei {room}");
    }
}

// ---------------------------------------------------------------------------
// Verträge des Kerns mit eigenen Tabellen: Aufträge, Bearbeitungsmodus,
// gemeldetes Löschen, laufende Werte, Grenzfälle
// ---------------------------------------------------------------------------

/// Bildschirm, der die Schreibzugriffe zählt. Ein Durchlauf ohne Änderung muss nichts schreiben;
/// ein als gelöscht gemeldeter Bildschirm muss alles neu schreiben. C: `displayTxBytesFree` und
/// die Marken in `cmsDrawMenu` zeigen dasselbe Verhalten.
struct CountScreen {
    inner: TestMenu,
    writes: u32,
}

impl CountScreen {
    fn new(cols: u8, rows: u8) -> Self {
        Self {
            inner: TestMenu::new(cols, rows),
            writes: 0,
        }
    }
}

impl Screen for CountScreen {
    fn write(&mut self, x: u8, y: u8, attr: u8, text: &[u8]) {
        self.writes += 1;
        self.inner.write(x, y, attr, text);
    }
    fn system(&mut self, x: u8, y: u8, system: u8) {
        self.inner.system(x, y, system);
    }
    fn device_blink(&self) -> bool {
        self.inner.device_blink()
    }
}

impl Display for CountScreen {
    fn size(&self) -> (u8, u8) {
        self.inner.size()
    }
    fn clear(&mut self, wait: bool) {
        self.inner.clear(wait);
    }
    fn begin(&mut self) {
        self.inner.begin();
    }
    fn commit(&mut self) {
        self.inner.commit();
    }
    fn redraw(&mut self) {
        self.inner.redraw();
    }
    fn draw(&mut self) -> bool {
        self.inner.draw()
    }
    fn busy(&self) -> bool {
        self.inner.busy()
    }
    fn ready(&mut self) -> bool {
        self.inner.ready()
    }
    fn heartbeat(&mut self) -> bool {
        self.inner.heartbeat()
    }
    fn grabbed(&self) -> bool {
        self.inner.grabbed()
    }
}

impl MenuScreen for CountScreen {
    fn grab(&mut self) {
        self.inner.grab();
    }
    fn release(&mut self) {
        self.inner.release();
    }
    fn room(&self) -> u32 {
        self.inner.room()
    }
    fn put(&mut self, x: u8, y: u8, c: u8) {
        self.inner.put(x, y, c);
    }
    fn full_screen(&self) -> bool {
        self.inner.full_screen()
    }
    fn symbols(&self) -> bool {
        self.inner.symbols()
    }
    fn background(&mut self, kind: u8) {
        self.inner.background(kind);
    }
    fn foreground(&mut self) {
        self.inner.foreground();
    }
}

/// Öffnet ein Menü auf genau einem Bildschirm.
fn open_counted(b: &mut Bench, scr: &mut CountScreen, menu: &'static Menu) {
    let mut ask = Requests::default();
    {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut *scr];
        b.cms.open_at(
            menu,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
    }
    take_visible(b, ask);
}

/// Eine Taste auf genau einem Bildschirm, liefert die Pause.
fn key_counted(b: &mut Bench, scr: &mut CountScreen, key: Key) -> u16 {
    let ms = millis(b);
    let mut ask = Requests::default();
    let r = {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut *scr];
        b.cms.handle(
            key,
            ms,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        )
    };
    take_visible(b, ask);
    r
}

/// Zeichnet zu einer festen Zeit in Mikrosekunden, ohne die Uhr danach weiterzustellen.
fn draw_at(b: &mut Bench, scr: &mut CountScreen, us: u32) {
    b.fc.set_time(u64::from(us));
    let mut ask = Requests::default();
    {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut *scr];
        b.cms.draw(
            us,
            us / 1000,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
    }
    take_visible(b, ask);
}

/// Wert direkt aus der Konfiguration. C: `OSD_UINT8_t` auf `pid_0_P`
fn at_pid_p<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut active_pid_mut(ctx.config).pid_0_P
}

/// C: `OME_Funcall`, das den Bildschirm nicht löscht und eine Ebene hält (`return NULL`).
fn call_stay(_: &mut Ctx, _: &mut dyn MenuScreen) -> Flow {
    Flow::Stay
}

static CALL_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[Entry::call("DO IT", call_stay), Entry::back()],
};

/// Ein Aufruf, der den Bildschirm nicht löscht, darf den nächsten Durchlauf nicht zum Neuerstellen
/// des ganzen Bildes machen. C: `cmsHandleKey` bei `OME_Funcall` setzt keine Marken, `cmsDrawMenu`
/// zeichnet ohne `cleared` und ohne abgelaufene Poll-Zeit nichts.
#[test]
fn call_without_clear_draws_nothing() {
    let mut b = Bench::new(30, 16, |_| {});
    b.cms = Cms::new();
    let mut scr = CountScreen::new(30, 16);
    open_counted(&mut b, &mut scr, &CALL_MENU);
    draw_at(&mut b, &mut scr, 2_000_000);
    assert!(
        scr.inner.text().contains("DO IT"),
        "Menü steht nach dem Öffnen\n{}",
        scr.inner.text()
    );
    // Rechts auf dem Aufruf: Flow::Stay, kein ctx.cleared.
    key_counted(&mut b, &mut scr, Key::Right);
    scr.writes = 0;
    draw_at(&mut b, &mut scr, 2_000_000);
    assert_eq!(
        scr.writes,
        0,
        "Aufruf ohne Löschen darf nichts neu zeichnen\n{}",
        scr.inner.text()
    );
}

/// Meldet `on_update` den Bildschirm als gelöscht, muss der nächste Durchlauf alles neu zeichnen.
/// C: `onDisplayUpdate` mit `displayClearScreen` setzt `pDisplay->cleared`.
fn report_cleared(ctx: &mut Ctx) -> Flow {
    ctx.cleared = true;
    Flow::Stay
}

static UPDATE_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: Some(report_cleared),
    entries: &[
        Entry::title("UPDATE"),
        Entry::u8("P", at_pid_p, 0, 200, 1),
        Entry::back(),
    ],
};

/// `on_update` meldet `ctx.cleared`; der folgende Durchlauf muss die Zeilen neu schreiben, nicht
/// nur den Zeiger. C: `displayWasCleared` in `cmsDrawMenu` setzt alle Marken.
#[test]
fn on_update_clear_redraws_everything() {
    let mut b = Bench::new(30, 16, |_| {});
    b.cms = Cms::new();
    let mut scr = CountScreen::new(30, 16);
    open_counted(&mut b, &mut scr, &UPDATE_MENU);
    draw_at(&mut b, &mut scr, 2_000_000);
    scr.writes = 0;
    draw_at(&mut b, &mut scr, 2_000_000);
    assert!(
        scr.writes > 1,
        "gemeldetes Löschen muss alles neu zeichnen, nicht nur den Zeiger ({} Schreibzugriffe)\n{}",
        scr.writes,
        scr.inner.text()
    );
}

static DYN_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("DYN"),
        Entry::u8("P", at_pid_p, 0, 200, 1).with(flag::DYNAMIC),
        Entry::back(),
    ],
};

/// Laufende Werte (`DYNAMIC`) werden erst neu gezeichnet, wenn mehr als 100 ms vergangen sind.
/// C: `currentTimeUs > lastPolledUs + CMS_POLL_INTERVAL_US` in `cmsDrawMenu` (C-FIX(F-099)).
#[test]
fn polled_value_refresh() {
    let mut b = Bench::new(30, 16, |_| {});
    b.cms = Cms::new();
    active_pid_mut(&mut b.config).pid_0_P = 40;
    let mut scr = CountScreen::new(30, 16);
    open_counted(&mut b, &mut scr, &DYN_MENU);
    draw_at(&mut b, &mut scr, 2_000_000);
    assert!(
        scr.inner.text().contains("40"),
        "Startwert steht\n{}",
        scr.inner.text()
    );

    active_pid_mut(&mut b.config).pid_0_P = 41;
    // Genau 100 ms: noch nicht über dem Intervall, der alte Wert bleibt stehen.
    draw_at(&mut b, &mut scr, 2_100_000);
    let text = scr.inner.text();
    assert!(text.contains("40"), "vor dem Intervall alter Wert\n{text}");
    assert!(
        !text.contains("41"),
        "vor dem Intervall kein neuer Wert\n{text}"
    );
    // Ein Mikrosekunde drüber: der laufende Wert wird neu gezeichnet.
    draw_at(&mut b, &mut scr, 2_100_001);
    assert!(
        scr.inner.text().contains("41"),
        "laufender Wert nach dem Intervall\n{}",
        scr.inner.text()
    );
}

/// Sichtbarkeit eines OSD-Elements. C: `OME_VISIBLE` auf einem `uint16_t`
fn at_vis<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u16 {
    &mut active_pid_mut(ctx.config).pid_0_F
}

static EDIT_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("EDIT"),
        Entry::new("VIS", Kind::Visible(at_vis)),
        Entry::back(),
    ],
};

/// Esc beendet die Bearbeitung einer Zeile (`osdElementEditing`), ohne eine Ebene zurückzugehen;
/// danach bewegen Auf und Ab wieder den Zeiger statt den Wert. C: `cmsHandleKey` bei `CMS_KEY_ESC`.
#[test]
fn edit_mode_esc() {
    let mut b = Bench::new(30, 16, |_| {});
    b.cms = Cms::new();
    // Profil-1-Bit gesetzt (C: `OSD_PROFILE_FLAG(1)` = 1 << 11), damit eine Änderung sichtbar wird.
    active_pid_mut(&mut b.config).pid_0_F = 1 << 11;
    let mut scr = CountScreen::new(30, 16);
    open_counted(&mut b, &mut scr, &EDIT_MENU);
    draw_at(&mut b, &mut scr, 2_000_000);
    // Rechts auf VIS beginnt die Bearbeitung.
    key_counted(&mut b, &mut scr, Key::Right);
    // Esc beendet sie, das Menü bleibt offen.
    key_counted(&mut b, &mut scr, Key::Esc);
    assert!(
        b.cms.in_menu(),
        "Esc in der Bearbeitung lässt das Menü offen"
    );
    // Jetzt bewegt Ab den Zeiger auf BACK, statt das Profil-Bit zu löschen.
    key_counted(&mut b, &mut scr, Key::Down);
    draw_at(&mut b, &mut scr, 2_000_000);
    assert_eq!(
        active_pid(&b.config).pid_0_F,
        1 << 11,
        "Ab nach Esc darf den Wert nicht ändern"
    );
    // Zeiger auf Zeile 2 (BACK): oben = (16 - 2) / 2 = 7, also y = 9, Spalte links = 2.
    assert_eq!(
        scr.inner.cells[9 * 30 + 2].0,
        b'>',
        "Zeiger steht nach Esc und Ab auf BACK\n{}",
        scr.inner.text()
    );
}

/// Grenzfall 0 Zeilen je Seite: ein Bildschirm mit 2 Zeilen hat `maxMenuItems` = 0. Beim Wechsel
/// des Bildschirms im selben Menü muss der Zeiger auf Zeile 0 bleiben. C würde in
/// `cmsMenuCountPage` durch 0 teilen; Rust fängt den Fall in `cmsMenuChange` ab.
static ZERO_MENU: Menu = Menu {
    on_enter: None,
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::u8("VAL", at_pid_p, 0, 200, 1),
        Entry::title("TEXT"),
        Entry::back(),
    ],
};

#[test]
fn switch_with_zero_items() {
    let mut b = Bench::new(30, 2, |_| {});
    b.cms = Cms::new();
    let mut scr2 = TestMenu::new(30, 2);

    {
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 2] = [&mut b.screen, &mut scr2];
        b.cms.open_at(
            &ZERO_MENU,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
        take_visible(&mut b, ask);
    }
    // Key::Menu wechselt im offenen Menü den Bildschirm, das Menü bleibt dasselbe.
    {
        let ms = millis(&b);
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 2] = [&mut b.screen, &mut scr2];
        b.cms.handle(
            Key::Menu,
            ms,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
        take_visible(&mut b, ask);
    }
    assert_eq!(b.cms.screen(), 1, "Menü steht auf dem zweiten Bildschirm");
    {
        let (us, ms) = (now_us(&b), millis(&b));
        let mut ask = Requests::default();
        let mut screens: [&mut dyn MenuScreen; 2] = [&mut b.screen, &mut scr2];
        b.cms.draw(
            us,
            ms,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
        take_visible(&mut b, ask);
    }
    // Der Zeiger steht auf Zeile 0 (VAL): oben = (2 - 0) / 2 = 1, also y = 1, Spalte 2.
    assert_eq!(
        scr2.cells[30 + 2].0,
        b'>',
        "Zeiger bei 0 Zeilen je Seite auf Zeile 0\n{}",
        scr2.text()
    );
}

/// Merkt sich das `back`-Argument von `on_exit`. C: `onExit(pDisplay, pageTop + cursorRow)` beim
/// Zurückgehen, `onExit(pDisplay, NULL)` beim Verlassen mit Speichern.
static BACK_TOP: AtomicBool = AtomicBool::new(false);
static BACK_BOTTOM: AtomicBool = AtomicBool::new(false);

fn exit_top(_: &mut Ctx, back: bool) -> Flow {
    BACK_TOP.store(back, Ordering::Relaxed);
    Flow::Stay
}

fn exit_bottom(_: &mut Ctx, back: bool) -> Flow {
    BACK_BOTTOM.store(back, Ordering::Relaxed);
    Flow::Stay
}

static SAVE_TOP: Menu = Menu {
    on_enter: None,
    on_exit: Some(exit_top),
    on_update: None,
    entries: &[
        Entry::new("SAVE", Kind::Exit(Exit::PopupSave)),
        Entry::back(),
    ],
};

static SAVE_BOTTOM: Menu = Menu {
    on_enter: None,
    on_exit: Some(exit_bottom),
    on_update: None,
    entries: &[
        Entry::title("BOTTOM"),
        Entry::submenu("TOP", &SAVE_TOP),
        Entry::back(),
    ],
};

/// `on_exit` bekommt `back` = wahr nur an der BACK-Zeile; beim Verlassen mit Speichern ist es
/// falsch, und zwar für das offene Menü wie für den Stapel von oben nach unten. Danach steht
/// `save` an und die Armen-Sperre ist aufgehoben. C: `cmsMenuBack`, `cmsMenuExit`.
#[test]
fn exit_back_flag_and_requests() {
    // Zurück an der BACK-Zeile: back ist wahr, ohne Stapel bleibt das Menü offen.
    BACK_BOTTOM.store(false, Ordering::Relaxed);
    let mut b = Bench::new(30, 16, |_| {});
    b.cms = Cms::new();
    let mut scr = CountScreen::new(30, 16);
    open_counted(&mut b, &mut scr, &SAVE_BOTTOM);
    draw_at(&mut b, &mut scr, 2_000_000);
    key_counted(&mut b, &mut scr, Key::Down); // Zeiger auf BACK
    key_counted(&mut b, &mut scr, Key::Left); // BACK geht bei jeder Taste zurück
    assert!(
        BACK_BOTTOM.load(Ordering::Relaxed),
        "on_exit an der BACK-Zeile mit back=true"
    );
    assert!(b.cms.in_menu(), "ohne Stapel bleibt das Menü offen");

    // Verlassen mit Speichern aus dem Untermenü: back ist für alle aufgerufenen on_exit falsch.
    BACK_TOP.store(false, Ordering::Relaxed);
    BACK_BOTTOM.store(false, Ordering::Relaxed);
    b.cms = Cms::new();
    let mut scr = CountScreen::new(30, 16);
    open_counted(&mut b, &mut scr, &SAVE_BOTTOM);
    draw_at(&mut b, &mut scr, 2_000_000);
    key_counted(&mut b, &mut scr, Key::Right); // in TOP
    draw_at(&mut b, &mut scr, 2_000_000);
    key_counted(&mut b, &mut scr, Key::Right); // SAVE verlässt mit Speichern
    assert!(!b.cms.in_menu(), "Speichern verlässt das Menü");
    assert!(
        !BACK_TOP.load(Ordering::Relaxed),
        "on_exit des offenen Menüs mit back=false"
    );
    assert!(
        !BACK_BOTTOM.load(Ordering::Relaxed),
        "on_exit des Stapels mit back=false"
    );
    assert!(b.ask.save, "Speichern wird angefordert");
    assert_eq!(
        b.ask.block_arming,
        Some(false),
        "Verlassen gibt das Armen frei (C: unsetArmingDisabled)"
    );
}
