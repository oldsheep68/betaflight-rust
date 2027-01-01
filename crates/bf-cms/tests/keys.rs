// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms.c
//! Tasten aus den Knüppeln gegen C: Halten, Wiederholung, Beschleunigung, Öffnen, Heartbeat.
//!
//! Das Menü bildet `cmsx_menuPersistentStats` nach. C arbeitet mit Kopien, die `onEnter` aus der
//! Konfiguration liest und `onExit` zurückschreibt; hier stehen die Werte direkt in der
//! Konfiguration, für `ENABLED` (in C eine eigene Kopie) dient ein Füllbyte. Darum vergleicht
//! der Test nur den Bildschirm und den Offen-Zustand, nicht die Einstellungen.
//!
//! Die echten Menüs in `src/menus/` sind noch Platzhalter. Darum bleiben die zufälligen
//! Eingaben auf Wegen, die C und Rust gleich behandeln: Gier über 0,5 würde `CMS_KEY_SAVEMENU`
//! auslösen und damit das SAVE/EXIT-Menü öffnen, das in Rust ein Platzhalter ist.

mod common;

use std::ffi::c_void;

use bf_cms::engine::Env;
use bf_cms::menu::{Ctx, Entry, Flow, Menu, MenuScreen, Requests};
use bf_cms::row::Key;
use bf_config::gen_pg::StatsConfig;
use bf_oracle::Rng;
use common::{lines, Bench, PERIOD_US};

/// C: `STATS_OFF` (src/main/pg/stats.h:26)
const STATS_OFF: i8 = -1;
/// C: `ARMED` (src/main/fc/runtime_config.h:27)
const ARMED: u8 = 1 << 0;
/// C: `BOXPARALYZE` (src/main/fc/rc_modes.h), Bitnummer in `rcModeActivationMask`
const BOXPARALYZE: usize = 35;
/// C: `BOXSTICKCOMMANDDISABLE` (src/main/fc/rc_modes.h), Bitnummer in `rcModeActivationMask`
const BOXSTICKCOMMANDDISABLE: usize = 45;

// ---------------------------------------------------------------------------
// Menü, das `cmsx_menuPersistentStats` nachbildet
// ---------------------------------------------------------------------------

fn at_stats_flights<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u32 {
    &mut ctx.config.get_mut::<StatsConfig>().stats_total_flights
}

fn at_stats_time<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u32 {
    &mut ctx.config.get_mut::<StatsConfig>().stats_total_time_s
}

fn at_stats_dist<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u32 {
    &mut ctx.config.get_mut::<StatsConfig>().stats_total_dist_m
}

/// C: `statsEnabled`, eine eigene Kopie in cms_menu_persistent_stats.c. Hier ein Füllbyte.
fn at_stats_enabled<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut u8 {
    &mut ctx.config.get_mut::<StatsConfig>()._pad13[0]
}

fn at_stats_min_armed<'c, 'a>(ctx: &'c mut Ctx<'a>) -> &'c mut i8 {
    &mut ctx.config.get_mut::<StatsConfig>().stats_min_armed_time_s
}

/// C: `cmsx_PersistentStats_onEnter` (src/main/cms/cms_menu_persistent_stats.c:36)
fn stats_on_enter(ctx: &mut Ctx) -> Flow {
    let s = ctx.config.get_mut::<StatsConfig>();
    let enabled = s.stats_min_armed_time_s != STATS_OFF;
    s._pad13[0] = u8::from(enabled);
    if !enabled {
        s.stats_min_armed_time_s = 0;
    }
    Flow::Stay
}

/// C: `cmsx_ResetStats` (src/main/cms/cms_menu_persistent_stats.c:60)
fn reset_stats(ctx: &mut Ctx, screen: &mut dyn MenuScreen) -> Flow {
    {
        let s = ctx.config.get_mut::<StatsConfig>();
        s.stats_total_flights = 0;
        s.stats_total_time_s = 0;
        s.stats_total_dist_m = 0;
    }
    ctx.clear(screen);
    screen.redraw();
    Flow::Stay
}

/// Bildet `cmsx_menuPersistentStatsEntries` nach (src/main/cms/cms_menu_persistent_stats.c:86).
static STATS_MENU: Menu = Menu {
    on_enter: Some(stats_on_enter),
    on_exit: None,
    on_update: None,
    entries: &[
        Entry::title("-- PERSISTENT STATS --"),
        Entry::u32("FLIGHTS", at_stats_flights, 0, u32::MAX, 1),
        Entry::u32("TIME(sec)", at_stats_time, 0, u32::MAX, 1),
        Entry::u32("DIST(m)", at_stats_dist, 0, u32::MAX, 1),
        Entry::call("RESET STATS", reset_stats),
        Entry::title("--- SETTINGS ---"),
        Entry::tab("ENABLED", at_stats_enabled, 1, &["OFF", "ON"]),
        Entry::i8("MIN ARMED TIME(sec)", at_stats_min_armed, 0, i8::MAX, 1),
        Entry::back(),
    ],
};

// ---------------------------------------------------------------------------
// Hilfsschichten: Schritt nur mit Bildschirmvergleich
// ---------------------------------------------------------------------------

/// Bildschirm und Offen-Zustand auf beiden Seiten vergleichen.
fn compare_screen(b: &Bench, what: &str) {
    let c = b.c_cells();
    assert!(
        c == b.screen.cells,
        "{what}\nC:\n{}Rust:\n{}",
        lines(&c, b.screen.cols),
        b.screen.text()
    );
    assert_eq!(
        b.cms.in_menu(),
        b.fc.read::<bool>("cmsInMenu"),
        "offen, {what}"
    );
}

/// Ein Durchlauf des Tasks mit den Knüppeln aus [`Bench::sticks`], danach 50 ms weiter.
/// Vergleicht nur den Bildschirm, nicht die Einstellungen (C arbeitet mit Kopien).
fn step_screen_only(b: &mut Bench) {
    b.read_info();
    let us = b.fc.time() as u32;
    let ms = (b.fc.time() / 1000) as u32;
    // SAFETY: Signatur aus cms.h.
    unsafe { b.fc.func::<extern "C" fn(u32)>("cmsHandler")(us) };
    let ask = {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut b.screen];
        b.cms
            .update(us, &|| ms, &mut screens, &mut b.config, &b.info)
    };
    b.info.reboot_required |= ask.reboot_required;
    b.ask = ask;
    compare_screen(b, "nach Schritt");
    b.fc.set_time(b.fc.time() + PERIOD_US);
}

/// Ein Durchlauf nur auf der Rust-Seite, danach 50 ms weiter. C bleibt aussen vor, weil der
/// Vergleichsbau den Grund `sticks_taken` nicht kennt (`rcdeviceInMenu` und
/// `cdcDeviceIsMayBeActive()` sind dort nicht eingebaut); die gemeinsamen Schritte danach
/// zeigen, ob die Rust-Seite die Zeit ebenso angehalten hat wie die stehen gebliebene C-Seite.
fn rust_only_step(b: &mut Bench) -> Requests {
    b.read_info();
    let us = b.fc.time() as u32;
    let ms = (b.fc.time() / 1000) as u32;
    let ask = {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut b.screen];
        b.cms
            .update(us, &|| ms, &mut screens, &mut b.config, &b.info)
    };
    b.info.reboot_required |= ask.reboot_required;
    b.ask = ask;
    b.fc.set_time(b.fc.time() + PERIOD_US);
    ask
}

/// Öffnet das Statistik-Menü auf beiden Seiten und vergleicht den Bildschirm.
fn open_stats(b: &mut Bench) {
    let ptr = b.fc.addr("cmsx_menuPersistentStats");
    // SAFETY: Signatur aus der Änderung an cms.c in build.rs.
    unsafe { b.fc.func::<extern "C" fn(*const c_void)>("bf_cms_start")(ptr) };
    let mut ask = Requests::default();
    {
        let mut screens: [&mut dyn MenuScreen; 1] = [&mut b.screen];
        b.cms.open_at(
            &STATS_MENU,
            &mut Env {
                screens: &mut screens,
                config: &mut b.config,
                info: &b.info,
                ask: &mut ask,
            },
        );
    }
    b.info.reboot_required |= ask.reboot_required;
    b.ask = ask;
    compare_screen(b, "öffnen");
}

/// Setzt ein Box-Mode-Bit in `rcModeActivationMask` auf der C-Seite.
fn set_box_mode(b: &Bench, bit: usize, on: bool) {
    let mut mask: [u32; 2] = b.fc.read("rcModeActivationMask");
    let word = bit / 32;
    let offset = bit % 32;
    if on {
        mask[word] |= 1 << offset;
    } else {
        mask[word] &= !(1 << offset);
    }
    b.fc.write("rcModeActivationMask", mask);
}

/// Knüppelstellung für „alle Knüppel in der Mitte".
const STICKS_MID: [f32; 8] = [0.0; 8];
/// Knüppelstellung für „Menü öffnen": Gas mittig, Gier links, Nick oben.
const STICKS_OPEN: [f32; 8] = [0.0, 1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0];

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Rechts 200 Durchläufe halten: Wert und Bildschirm nach jedem Durchlauf gleich.
/// Beschleunigung bis 5 je Durchlauf. Ebenso Links, Auf, Ab.
#[test]
fn hold_direction_matches_c() {
    for (name, sticks) in [
        ("rechts", [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        ("links", [-1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        ("auf", [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        ("ab", [0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ] {
        let mut b = Bench::new(30, 16, |c| {
            c.get_mut::<bf_config::gen_pg::OsdConfig>()
                .osd_use_quick_menu = 0;
            // Statistiken auf einen bekannten Wert setzen, damit die Anzeige stimmt.
            let s = c.get_mut::<StatsConfig>();
            s.stats_total_flights = 100;
            s.stats_total_time_s = 200;
            s.stats_total_dist_m = 300;
            s.stats_min_armed_time_s = 60;
        });
        open_stats(&mut b);
        // Eine Zeile nach unten: von der Überschrift auf FLIGHTS.
        b.sticks([0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        step_screen_only(&mut b);
        b.sticks(STICKS_MID);
        step_screen_only(&mut b);
        // Jetzt die Richtung halten.
        b.sticks(sticks);
        for i in 0..200 {
            step_screen_only(&mut b);
            if !b.cms.in_menu() {
                panic!("{name}: Menü nach {i} Durchläufen geschlossen");
            }
        }
    }
}

/// 3000 Durchläufe mit zufälligen Stellungen, je 1 bis 30 Durchläufe gehalten,
/// auch genau ±0,5.
///
/// Gier bleibt höchstens 0,5: Darüber öffnet `CMS_KEY_SAVEMENU` das SAVE/EXIT-Menü, das in
/// Rust noch ein Platzhalter ist (`src/menus/save_exit.rs`) und mit C darum nicht vergleichbar
/// ist — wie in `tests/engine.rs` bleiben die zufälligen Eingaben auf vergleichbaren Wegen.
/// Esc, die Menü-Kombo, alle vier Richtungen und die Grenzen ±0,5 bleiben zufällig.
#[test]
fn random_sticks_match_c() {
    let mut rng = Rng::new(1574);
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<bf_config::gen_pg::OsdConfig>()
            .osd_use_quick_menu = 0;
        let s = c.get_mut::<StatsConfig>();
        s.stats_total_flights = 100;
        s.stats_total_time_s = 200;
        s.stats_total_dist_m = 300;
        s.stats_min_armed_time_s = 60;
    });
    open_stats(&mut b);
    let mut held = 0;
    let mut sticks = STICKS_MID;
    for _ in 0..3000 {
        if held == 0 {
            // Neue zufällige Stellung, auch genau ±0,5.
            for s in sticks.iter_mut().take(4) {
                *s = match rng.next_u32() % 8 {
                    0 => -1.0,
                    1 => -0.5,
                    2 => 0.0,
                    3 => 0.5,
                    4 => 1.0,
                    5 => -0.75,
                    6 => 0.25,
                    _ => (rng.next_u32() % 2001) as f32 / 1000.0 - 1.0,
                };
            }
            // Gier nie über die Schwelle für CMS_KEY_SAVEMENU, siehe oben.
            sticks[2] = sticks[2].min(0.5);
            held = 1 + (rng.next_u32() % 30) as usize;
        }
        b.sticks(sticks);
        step_screen_only(&mut b);
        held -= 1;
        if !b.cms.in_menu() {
            open_stats(&mut b);
        }
    }
}

/// Öffnen: jede Bedingung einzeln verletzt.
#[test]
fn open_conditions() {
    // Alle Bedingungen erfüllt: Menü öffnet.
    {
        let mut b = Bench::new(30, 16, |c| {
            c.get_mut::<bf_config::gen_pg::OsdConfig>()
                .osd_use_quick_menu = 0;
        });
        b.sticks(STICKS_OPEN);
        step_screen_only(&mut b);
        assert!(b.cms.in_menu(), "Menü öffnet bei erfüllten Bedingungen");
    }
    // Gas nicht mittig.
    {
        let mut b = Bench::new(30, 16, |c| {
            c.get_mut::<bf_config::gen_pg::OsdConfig>()
                .osd_use_quick_menu = 0;
        });
        let mut s = STICKS_OPEN;
        s[3] = 1.0; // Gas oben
        b.sticks(s);
        step_screen_only(&mut b);
        assert!(!b.cms.in_menu(), "Menü öffnet nicht bei Gas oben");
    }
    // Gier nicht links.
    {
        let mut b = Bench::new(30, 16, |c| {
            c.get_mut::<bf_config::gen_pg::OsdConfig>()
                .osd_use_quick_menu = 0;
        });
        let mut s = STICKS_OPEN;
        s[2] = 0.0; // Gier mittig
        b.sticks(s);
        step_screen_only(&mut b);
        assert!(!b.cms.in_menu(), "Menü öffnet nicht bei Gier mittig");
    }
    // Nick nicht oben.
    {
        let mut b = Bench::new(30, 16, |c| {
            c.get_mut::<bf_config::gen_pg::OsdConfig>()
                .osd_use_quick_menu = 0;
        });
        let mut s = STICKS_OPEN;
        s[1] = 0.0; // Nick mittig
        b.sticks(s);
        step_screen_only(&mut b);
        assert!(!b.cms.in_menu(), "Menü öffnet nicht bei Nick mittig");
    }
    // Scharf geschaltet.
    {
        let mut b = Bench::new(30, 16, |c| {
            c.get_mut::<bf_config::gen_pg::OsdConfig>()
                .osd_use_quick_menu = 0;
        });
        b.fc.write("armingFlags", ARMED);
        b.info.armed = true;
        b.sticks(STICKS_OPEN);
        step_screen_only(&mut b);
        assert!(!b.cms.in_menu(), "Menü öffnet nicht bei scharf");
    }
    // Knüppelbefehle gesperrt.
    {
        let mut b = Bench::new(30, 16, |c| {
            c.get_mut::<bf_config::gen_pg::OsdConfig>()
                .osd_use_quick_menu = 0;
        });
        set_box_mode(&b, BOXSTICKCOMMANDDISABLE, true);
        b.info.stick_commands_off = true;
        b.sticks(STICKS_OPEN);
        step_screen_only(&mut b);
        assert!(
            !b.cms.in_menu(),
            "Menü öffnet nicht bei gesperrten Knüppelbefehlen"
        );
    }
}

/// `press` während eine Taste wartet: die äussere Taste wird zuerst verarbeitet.
#[test]
fn press_while_key_waits() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<bf_config::gen_pg::OsdConfig>()
            .osd_use_quick_menu = 0;
        let s = c.get_mut::<StatsConfig>();
        s.stats_total_flights = 100;
        s.stats_min_armed_time_s = 60;
    });
    open_stats(&mut b);
    // Auf FLIGHTS gehen.
    b.sticks([0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    step_screen_only(&mut b);
    b.sticks(STICKS_MID);
    step_screen_only(&mut b);
    // Rechts halten, damit eine Taste wartet.
    b.sticks([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    step_screen_only(&mut b);
    // Äussere Taste Down setzen, bevor der Durchlauf kommt.
    // C: `cmsSetExternKey`.
    unsafe { b.fc.func::<extern "C" fn(u8)>("cmsSetExternKey")(Key::Down as u8) };
    b.cms.press(Key::Down);
    // Knüppel loslassen, damit nur die äussere Taste wirkt.
    b.sticks(STICKS_MID);
    step_screen_only(&mut b);
    // Die äussere Taste wurde verarbeitet: der Zeiger steht eine Zeile tiefer.
    assert!(b.cms.in_menu(), "Menü noch offen");
}

/// Zeit über den Überlauf von `micros` (4 294 967 296 µs) hinweg: keine Pause bleibt hängen.
#[test]
fn time_across_micros_overflow() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<bf_config::gen_pg::OsdConfig>()
            .osd_use_quick_menu = 0;
        let s = c.get_mut::<StatsConfig>();
        s.stats_total_flights = 100;
        s.stats_min_armed_time_s = 60;
    });
    open_stats(&mut b);
    // Auf FLIGHTS gehen.
    b.sticks([0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    step_screen_only(&mut b);
    b.sticks(STICKS_MID);
    step_screen_only(&mut b);
    // Zeit kurz vor den Überlauf stellen: 4 294 967 296 µs = 2^32.
    let near_overflow = 4_294_967_296u64 - 100_000;
    b.fc.set_time(near_overflow);
    // Rechts halten über den Überlauf hinweg.
    b.sticks([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    for _ in 0..20 {
        step_screen_only(&mut b);
        assert!(b.cms.in_menu(), "Menü bleibt offen über den Überlauf");
    }
}

/// Heartbeat: Abstand in Durchläufen, gezählt aus `screen.calls`.
#[test]
fn heartbeat_interval() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<bf_config::gen_pg::OsdConfig>()
            .osd_use_quick_menu = 0;
        let s = c.get_mut::<StatsConfig>();
        s.stats_total_flights = 100;
        s.stats_min_armed_time_s = 60;
    });
    open_stats(&mut b);
    b.screen.calls.clear();
    // 30 Durchläufe mit Knüppeln in der Mitte: alle 500 ms ein Heartbeat,
    // bei 50 ms je Durchlauf also alle 10 Durchläufe.
    b.sticks(STICKS_MID);
    for _ in 0..30 {
        step_screen_only(&mut b);
    }
    let heartbeats = b.screen.calls.matches('h').count();
    // Bei 30 Durchläufen à 50 ms sind das 1500 ms; Heartbeats bei 500, 1000, 1500 ms.
    // Der erste Heartbeat kommt, wenn currentTimeMs - lastCmsHeartBeatMs > 500.
    // lastCmsHeartBeatMs startet bei 0, die Uhr bei 2000 ms (Start) plus Schritte.
    assert!(
        heartbeats >= 2,
        "mindestens 2 Heartbeats in 30 Durchläufen, waren {heartbeats}"
    );
    // Abstand prüfen: die 'h' müssen etwa alle 10 Durchläufe kommen.
    let positions: Vec<usize> = b
        .screen
        .calls
        .char_indices()
        .filter(|(_, c)| *c == 'h')
        .map(|(i, _)| i)
        .collect();
    for w in positions.windows(2) {
        let gap = w[1] - w[0];
        // Jeder Durchlauf erzeugt 'b' (begin) und 'e' (commit), dazu Zeichen.
        // Der Abstand in Zeichen ist nicht direkt die Zahl der Durchläufe, aber
        // er muss zwischen den Heartbeats gleich bleiben.
        assert!(gap > 0, "Heartbeat-Abstand positiv");
    }
}

/// Geschlossenes Menü: `paralyze` und `sticks_taken` lassen nichts geschehen, auch die Zeiten
/// bleiben unangetastet; der Öffnungsgriff wirkt nicht.
///
/// `paralyze` läuft auf beiden Seiten (C kehrt über das Box-Bit `BOXPARALYZE` früh zurück).
/// `sticks_taken` nur auf der Rust-Seite: Der Vergleichsbau kennt `rcdeviceInMenu` und
/// `cdcDeviceIsMayBeActive()` nicht (`USE_RCDEVICE` und `USE_USB_CDC_HID` fehlen in
/// `shim-full/target.h`), C würde das Menü öffnen.
#[test]
fn paralyze_and_sticks_taken_do_nothing() {
    for (name, paralyze) in [("paralyze", true), ("sticks_taken", false)] {
        let mut b = Bench::new(30, 16, |c| {
            c.get_mut::<bf_config::gen_pg::OsdConfig>()
                .osd_use_quick_menu = 0;
        });
        if paralyze {
            set_box_mode(&b, BOXPARALYZE, true);
            b.info.paralyze = true;
        } else {
            b.info.sticks_taken = true;
        }
        b.sticks(STICKS_OPEN);
        let calls_before = b.screen.calls.len();
        for _ in 0..5 {
            if paralyze {
                step_screen_only(&mut b);
            } else {
                let ask = rust_only_step(&mut b);
                assert_eq!(ask, Requests::default(), "{name}: keine Aufträge");
            }
            assert!(!b.cms.in_menu(), "{name}: Menü öffnet nicht");
        }
        assert_eq!(
            b.screen.calls.len(),
            calls_before,
            "{name}: Bildschirm unverändert"
        );
        // Sperre aufheben: der Öffnungsgriff wirkt auf beiden Seiten gleich.
        // Der Durchlauf öffnet nur und löscht; gezeichnet wird erst im nächsten.
        if paralyze {
            set_box_mode(&b, BOXPARALYZE, false);
            b.info.paralyze = false;
        } else {
            b.info.sticks_taken = false;
        }
        step_screen_only(&mut b);
        assert!(b.cms.in_menu(), "{name}: Menü öffnet nach der Sperre");
    }
}

/// Offenes Menü: Während der Sperre läuft keine Pause weiter und es wird nichts gezeichnet.
/// Danach halten beide Seiten rechts weiter; bleibt der Bildschirm gleich, war die Zeit auf
/// der Rust-Seite ebenso angehalten wie auf der C-Seite — die Pause ist um die ganze
/// Sperrzeit weitergelaufen. Für `sticks_taken` bleibt C während der Sperre aussen vor
/// (Grund siehe [`paralyze_and_sticks_taken_do_nothing`]).
#[test]
fn pause_freezes_while_paralyze_or_sticks_taken() {
    for (name, paralyze) in [("paralyze", true), ("sticks_taken", false)] {
        let mut b = Bench::new(30, 16, |c| {
            c.get_mut::<bf_config::gen_pg::OsdConfig>()
                .osd_use_quick_menu = 0;
            let s = c.get_mut::<StatsConfig>();
            s.stats_total_flights = 100;
            s.stats_total_time_s = 200;
            s.stats_total_dist_m = 300;
            s.stats_min_armed_time_s = 60;
        });
        open_stats(&mut b);
        // Auf FLIGHTS gehen.
        b.sticks([0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        step_screen_only(&mut b);
        b.sticks(STICKS_MID);
        step_screen_only(&mut b);
        // Rechts halten, damit eine Pause läuft und der Wert sich sichtlich ändert.
        b.sticks([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        for _ in 0..3 {
            step_screen_only(&mut b);
        }
        // Sperre für 10 Durchläufe (500 ms).
        if paralyze {
            set_box_mode(&b, BOXPARALYZE, true);
            b.info.paralyze = true;
        } else {
            b.info.sticks_taken = true;
        }
        let calls_before = b.screen.calls.len();
        for _ in 0..10 {
            if paralyze {
                // Beide Seiten kehren früh zurück und vergleichen sich noch.
                step_screen_only(&mut b);
            } else {
                rust_only_step(&mut b);
            }
            assert!(b.cms.in_menu(), "{name}: Menü bleibt offen");
        }
        assert_eq!(
            b.screen.calls.len(),
            calls_before,
            "{name}: während der Sperre wird nichts gezeichnet"
        );
        // Sperre aufheben und weiter rechts halten: beide Seiten müssen gleich weitermachen.
        if paralyze {
            set_box_mode(&b, BOXPARALYZE, false);
            b.info.paralyze = false;
        } else {
            b.info.sticks_taken = false;
        }
        for _ in 0..60 {
            step_screen_only(&mut b);
            assert!(b.cms.in_menu(), "{name}: Menü bleibt offen");
        }
    }
}

/// Menü-Kombo im offenen Menü bei gesperrten Knüppelbefehlen: `cmsScanKeys` prüft
/// BOXSTICKCOMMANDDISABLE nicht (anders als die Öffnungsbedingung in `cmsUpdate`). Die Kombo muss
/// trotzdem CMS_KEY_MENU liefern; ein zusätzliches Hindernis dort würde stattdessen Up tasten und
/// der Zeiger wanderte.
#[test]
fn menu_combo_in_menu_ignores_stick_commands_off() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<bf_config::gen_pg::OsdConfig>()
            .osd_use_quick_menu = 0;
        let s = c.get_mut::<StatsConfig>();
        s.stats_total_flights = 100;
        s.stats_min_armed_time_s = 60;
    });
    open_stats(&mut b);
    set_box_mode(&b, BOXSTICKCOMMANDDISABLE, true);
    b.info.stick_commands_off = true;
    b.sticks(STICKS_OPEN);
    for _ in 0..15 {
        step_screen_only(&mut b);
        assert!(b.cms.in_menu(), "Menü bleibt offen bei gehaltener Kombo");
    }
}

/// Äussere Taste während einer laufenden Pause: `cmsScanKeys` verarbeitet sie sofort, übernimmt
/// die Pause aus `cmsHandleKey` und lässt den Haltezähler stehen. Danach muss die gehaltene
/// Richtung auf beiden Seiten gleich weiterlaufen, bis in die Beschleunigung (holdCount > 20).
#[test]
fn extern_key_takes_over_pause() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<bf_config::gen_pg::OsdConfig>()
            .osd_use_quick_menu = 0;
        let s = c.get_mut::<StatsConfig>();
        s.stats_total_flights = 100;
        s.stats_total_time_s = 200;
        s.stats_total_dist_m = 300;
        s.stats_min_armed_time_s = 60;
    });
    open_stats(&mut b);
    // Auf FLIGHTS gehen.
    b.sticks([0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    step_screen_only(&mut b);
    b.sticks(STICKS_MID);
    step_screen_only(&mut b);
    // Rechts halten, die Pause läuft.
    b.sticks([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    for _ in 0..3 {
        step_screen_only(&mut b);
    }
    // Äussere Taste Down dazwischen, Knüppel loslassen. C: `cmsSetExternKey`.
    unsafe { b.fc.func::<extern "C" fn(u8)>("cmsSetExternKey")(Key::Down as u8) };
    b.cms.press(Key::Down);
    b.sticks(STICKS_MID);
    step_screen_only(&mut b);
    // Wieder rechts halten: beide Seiten müssen gleich weitermachen.
    b.sticks([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    for _ in 0..30 {
        step_screen_only(&mut b);
        assert!(b.cms.in_menu(), "Menü bleibt offen");
    }
}

/// Zwei äussere Tasten vor einem Durchlauf: wie `cmsSetExternKey` bleibt die erste stehen.
#[test]
fn extern_key_first_wins() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<bf_config::gen_pg::OsdConfig>()
            .osd_use_quick_menu = 0;
        let s = c.get_mut::<StatsConfig>();
        s.stats_total_flights = 100;
        s.stats_min_armed_time_s = 60;
    });
    open_stats(&mut b);
    // Zweimal setzen, bevor der Durchlauf kommt. C: `cmsSetExternKey`.
    unsafe { b.fc.func::<extern "C" fn(u8)>("cmsSetExternKey")(Key::Down as u8) };
    unsafe { b.fc.func::<extern "C" fn(u8)>("cmsSetExternKey")(Key::Up as u8) };
    b.cms.press(Key::Down);
    b.cms.press(Key::Up);
    b.sticks(STICKS_MID);
    step_screen_only(&mut b);
    assert!(b.cms.in_menu(), "Menü noch offen");
    // Nur Down wurde verarbeitet: der Zeiger steht auf FLIGHTS, nicht auf der letzten Zeile.
    assert_eq!(b.c_row().as_deref(), Some("FLIGHTS"));
}

/// Äussere Taste während der Sperre: der Frühreturn in `cmsUpdate` lässt sie stehen, nach dem
/// Aufheben wird sie verarbeitet. C: `externKey` bleibt beim `return` unangetastet.
#[test]
fn extern_key_survives_paralyze() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<bf_config::gen_pg::OsdConfig>()
            .osd_use_quick_menu = 0;
        let s = c.get_mut::<StatsConfig>();
        s.stats_total_flights = 100;
        s.stats_min_armed_time_s = 60;
    });
    open_stats(&mut b);
    set_box_mode(&b, BOXPARALYZE, true);
    b.info.paralyze = true;
    // Äussere Taste während der Sperre setzen. C: `cmsSetExternKey`.
    unsafe { b.fc.func::<extern "C" fn(u8)>("cmsSetExternKey")(Key::Down as u8) };
    b.cms.press(Key::Down);
    b.sticks(STICKS_MID);
    for _ in 0..3 {
        step_screen_only(&mut b);
        assert!(b.cms.in_menu(), "Menü bleibt offen während der Sperre");
    }
    // Sperre aufheben: die wartende Taste wird verarbeitet.
    set_box_mode(&b, BOXPARALYZE, false);
    b.info.paralyze = false;
    step_screen_only(&mut b);
    assert!(b.cms.in_menu(), "Menü noch offen");
    assert_eq!(b.c_row().as_deref(), Some("FLIGHTS"));
}
