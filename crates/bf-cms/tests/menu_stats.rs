// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_persistent_stats.c
//! PERSISTENT STATS gegen C: Bildschirm, Einstellungen und Aufträge nach jedem Schritt.

mod common;
use common::*;

use bf_cms::menus::stats;
use bf_cms::row::Key;
use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::StatsConfig;
use bf_config::pg::Config;
use bf_oracle::Rng;

/// C: `STATS_OFF` (src/main/pg/stats.h:26)
const STATS_OFF: i8 = -1;

/// Wie [`Bench::walk`], nur ohne `Key::SaveMenu`: Das SAVE/EXIT-Menü ist erst in T-1600 an der
/// Reihe; bis dahin öffnet C dort das echte Menü, Rust noch den Platzhalter, und die Bildschirme
/// liefen auseinander (mit einer Sonde nachgewiesen). Alle anderen Tasten und ihre Verteilung
/// wie in `walk`.
fn walk_stats(b: &mut Bench, keys: usize, rng: &mut Rng) {
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    for _ in 0..keys {
        if !b.cms.in_menu() {
            b.open(&stats::MENU, "cmsx_menuPersistentStats");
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

/// Fährt `down`-mal mit dem Zeiger nach unten und prüft, dass er in C auf `row` steht.
/// Nach dem Öffnen steht der Zeiger auf FLIGHTS; die Überschriften werden beim Zeichnen übersprungen.
fn goto(b: &mut Bench, row: &str, down: usize) {
    for _ in 0..down {
        b.key(Key::Down);
    }
    assert_eq!(
        b.c_row().as_deref(),
        Some(row),
        "Zeiger steht nicht auf {row}"
    );
}

/// Stellt den Bildschirm so ein wie der C-Shim: MSP-Gerät, das OSD-Symbole unterstützt
/// (src/main/drivers/display.c:234). Sonst zeichnete C die Pfeile als 0x75/0x76 ('u'/'v'),
/// Rust als '^'/'v'.
fn bench(cols: u8, rows: u8, change: impl Fn(&mut Config)) -> Bench {
    let mut b = Bench::new(cols, rows, change);
    b.screen.symbols = true;
    b
}

/// Die Namen der Ein/Aus-Auswahl stehen in `LOOKUP` an der Stelle, die `rg -n '"OFF", "ON"'`
/// in `crates/bf-config/src/gen_cli.rs` findet, von `LOOKUP` an gezählt: Tabelle 0.
/// C: `lookupTableOffOn` (src/main/cli/settings.c:161).
#[test]
fn off_on_names_are_lookup_table_0() {
    assert_eq!(LOOKUP[0], &["OFF", "ON"][..]);
}

/// PERSISTENT STATS mit zufälligen Startwerten: 4000 Tasten auf 30 x 16.
/// Startwerte bis 2 000 000 000, damit die Anzeige im positiven `int`-Bereich bleibt;
/// `stats_min_armed_time_s` von −1 (`STATS_OFF`) bis 127 (`INT8_MAX`).
#[test]
fn stats_walk_matches_c() {
    let mut rng = Rng::new(1584);
    let (cols, rows, keys) = (30u8, 16u8, 4000usize);
    // Startwerte zufällig in den gültigen Bereichen:
    // stats_total_flights, stats_total_time_s, stats_total_dist_m bis 2 000 000 000
    // (unter 2^31, damit itoa in C und Rust dasselbe Bild ergibt),
    // stats_min_armed_time_s −1 (STATS_OFF, src/main/pg/stats.h:26) bis 127 (INT8_MAX).
    let flights = pick(&mut rng, 0, 2_000_000_000) as u32;
    let time_s = pick(&mut rng, 0, 2_000_000_000) as u32;
    let dist_m = pick(&mut rng, 0, 2_000_000_000) as u32;
    let min_armed = pick(&mut rng, -1, 127) as i8;
    let mut b = bench(cols, rows, |c| {
        let s = c.get_mut::<StatsConfig>();
        s.stats_total_flights = flights;
        s.stats_total_time_s = time_s;
        s.stats_total_dist_m = dist_m;
        s.stats_min_armed_time_s = min_armed;
    });
    walk_stats(&mut b, keys, &mut rng);
}

/// FLIGHTS an der Untergrenze. C: Minimum 0, Schritt 1
/// (src/main/cms/cms_menu_persistent_stats.c:89).
#[test]
fn flights_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<StatsConfig>().stats_total_flights = 2;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    goto(&mut b, "FLIGHTS", 0);
    assert_eq!(b.fc.read::<u32>("stats_total_flights"), 2);
    // C: 2 -> 1 -> 0, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u32>("stats_total_flights"), 0);
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u32>("stats_total_flights"), 1);
}

/// FLIGHTS an der Obergrenze. C: Maximum `UINT32_MAX`, Schritt 1
/// (src/main/cms/cms_menu_persistent_stats.c:89). Der Startwert bleibt unter 2^31,
/// damit die Anzeige mit `itoa` in C und Rust übereinstimmt.
#[test]
fn flights_upper_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<StatsConfig>().stats_total_flights = 2_000_000_000;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    goto(&mut b, "FLIGHTS", 0);
    // C: 2000000000 -> 2000000001, danach wächst der Wert mit Schritt 1 weiter.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u32>("stats_total_flights"), 2_000_000_001);
}

/// TIME(sec) an der Untergrenze. C: Minimum 0, Schritt 1
/// (src/main/cms/cms_menu_persistent_stats.c:90).
#[test]
fn time_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<StatsConfig>().stats_total_time_s = 2;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    goto(&mut b, "TIME(sec)", 1);
    assert_eq!(b.fc.read::<u32>("stats_total_time_s"), 2);
    // C: 2 -> 1 -> 0, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u32>("stats_total_time_s"), 0);
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u32>("stats_total_time_s"), 1);
}

/// DIST(m) an der Untergrenze. C: Minimum 0, Schritt 1
/// (src/main/cms/cms_menu_persistent_stats.c:91).
#[test]
fn dist_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<StatsConfig>().stats_total_dist_m = 2;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    goto(&mut b, "DIST(m)", 2);
    assert_eq!(b.fc.read::<u32>("stats_total_dist_m"), 2);
    // C: 2 -> 1 -> 0, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u32>("stats_total_dist_m"), 0);
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u32>("stats_total_dist_m"), 1);
}

/// ENABLED wechselt durch die Namen und bleibt an der Obergrenze stehen.
/// C: Maximum 1 (src/main/cms/cms_menu_persistent_stats.c:94).
#[test]
fn enabled_cycles_and_stops_at_upper_bound() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<StatsConfig>().stats_min_armed_time_s = 5;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    goto(&mut b, "ENABLED", 4);
    // Der Konfigurationswert ist nicht STATS_OFF, also steht die Kopie auf 1 (ON).
    assert_eq!(b.fc.read::<u8>("statsEnabled"), 1);
    // C: 1 bleibt 1 (oberhalb des Maximums), Links: 1 -> 0.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u8>("statsEnabled"), 1);
    b.key(Key::Left);
    assert_eq!(b.fc.read::<u8>("statsEnabled"), 0);
    // Links auf 0 bleibt 0.
    b.key(Key::Left);
    assert_eq!(b.fc.read::<u8>("statsEnabled"), 0);
    // Rechts: 0 -> 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u8>("statsEnabled"), 1);
}

/// MIN ARMED TIME(sec) an der Untergrenze. C: Minimum 0, Schritt 1
/// (src/main/cms/cms_menu_persistent_stats.c:95).
#[test]
fn min_armed_time_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<StatsConfig>().stats_min_armed_time_s = 2;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    goto(&mut b, "MIN ARMED TIME(sec)", 5);
    assert_eq!(b.fc.read::<i8>("stats_min_armed_time_s"), 2);
    // C: 2 -> 1 -> 0, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<i8>("stats_min_armed_time_s"), 0);
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<i8>("stats_min_armed_time_s"), 1);
}

/// MIN ARMED TIME(sec) an der Obergrenze. C: Maximum `INT8_MAX` = 127, Schritt 1
/// (src/main/cms/cms_menu_persistent_stats.c:95).
#[test]
fn min_armed_time_upper_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<StatsConfig>().stats_min_armed_time_s = 125;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    goto(&mut b, "MIN ARMED TIME(sec)", 5);
    // C: 125 -> 126 -> 127, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<i8>("stats_min_armed_time_s"), 127);
}

/// RESET STATS setzt die drei Gesamtzahlen auf 0 und löscht den Bildschirm.
/// C: `cmsx_ResetStats` (src/main/cms/cms_menu_persistent_stats.c:72).
#[test]
fn reset_stats_clears_totals() {
    let mut b = bench(30, 16, |c| {
        let s = c.get_mut::<StatsConfig>();
        s.stats_total_flights = 100;
        s.stats_total_time_s = 200;
        s.stats_total_dist_m = 300;
        s.stats_min_armed_time_s = 5;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    goto(&mut b, "RESET STATS", 3);
    assert_eq!(b.fc.read::<u32>("stats_total_flights"), 100);
    // Rechts ruft cmsx_ResetStats: die Kopien werden 0, der Bildschirm wird gelöscht.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u32>("stats_total_flights"), 0);
    assert_eq!(b.fc.read::<u32>("stats_total_time_s"), 0);
    assert_eq!(b.fc.read::<u32>("stats_total_dist_m"), 0);
    // Der Bildschirm wurde gelöscht ('w') und neu gezeichnet ('r').
    assert!(
        b.screen.calls.contains('w') && b.screen.calls.contains('r'),
        "Bildschirm nicht gelöscht und neu gezeichnet: {:?}",
        b.screen.calls
    );
    // Esc schreibt die Kopien in die Konfiguration.
    b.key(Key::Esc);
    let s = b.config.get::<StatsConfig>();
    assert_eq!(s.stats_total_flights, 0);
    assert_eq!(s.stats_total_time_s, 0);
    assert_eq!(s.stats_total_dist_m, 0);
    // MIN ARMED TIME bleibt unverändert, ENABLED war an.
    assert_eq!(s.stats_min_armed_time_s, 5);
}

/// Ist ENABLED aus, schreibt onExit `STATS_OFF` in die Konfiguration, egal was in
/// MIN ARMED TIME steht. C: `cmsx_PersistentStats_onExit`
/// (src/main/cms/cms_menu_persistent_stats.c:67).
#[test]
fn enabled_off_writes_stats_off_on_exit() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<StatsConfig>().stats_min_armed_time_s = 10;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    // ENABLED auf OFF stellen.
    goto(&mut b, "ENABLED", 4);
    b.key(Key::Left);
    assert_eq!(b.fc.read::<u8>("statsEnabled"), 0);
    // MIN ARMED TIME auf 60 stellen (10 + 50); das darf beim Verlassen nicht übernommen werden.
    goto(&mut b, "MIN ARMED TIME(sec)", 1);
    for _ in 0..50 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<i8>("stats_min_armed_time_s"), 60);
    // Esc schreibt STATS_OFF, weil ENABLED aus ist.
    b.key(Key::Esc);
    assert_eq!(
        b.config.get::<StatsConfig>().stats_min_armed_time_s,
        STATS_OFF
    );
}

/// Ist der Konfigurationswert `STATS_OFF`, steht die Kopie von MIN ARMED TIME beim
/// Öffnen auf 0 und ENABLED auf OFF. C: `cmsx_PersistentStats_onEnter`
/// (src/main/cms/cms_menu_persistent_stats.c:53-54).
#[test]
fn stats_off_reads_as_zero_and_disabled() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<StatsConfig>().stats_min_armed_time_s = STATS_OFF;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    assert_eq!(b.fc.read::<u8>("statsEnabled"), 0);
    assert_eq!(b.fc.read::<i8>("stats_min_armed_time_s"), 0);
    // Esc lässt die Konfiguration auf STATS_OFF stehen.
    b.key(Key::Esc);
    assert_eq!(
        b.config.get::<StatsConfig>().stats_min_armed_time_s,
        STATS_OFF
    );
}

/// ENABLED an und MIN ARMED TIME geändert: onExit schreibt den geänderten Wert.
/// C: `cmsx_PersistentStats_onExit` (src/main/cms/cms_menu_persistent_stats.c:67).
#[test]
fn enabled_on_writes_min_armed_time_on_exit() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<StatsConfig>().stats_min_armed_time_s = 3;
    });
    b.open(&stats::MENU, "cmsx_menuPersistentStats");
    b.paint();
    goto(&mut b, "MIN ARMED TIME(sec)", 5);
    // 3 -> 4.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<i8>("stats_min_armed_time_s"), 4);
    b.key(Key::Esc);
    assert_eq!(b.config.get::<StatsConfig>().stats_min_armed_time_s, 4);
}
