// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_ledstrip.c
//! LED STRIP gegen C: Bildschirm, Einstellungen und Aufträge nach jedem Schritt.

mod common;
use common::*;

use bf_cms::menus::ledstrip;
use bf_cms::row::Key;
use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{FeatureConfig, LedStripConfig};
use bf_oracle::Rng;

/// C: `FEATURE_LED_STRIP` = 1 << 16 (src/main/config/feature.h:63)
const FEATURE_LED_STRIP: u32 = 1 << 16;

/// Wie [`Bench::walk`], nur ohne `Key::SaveMenu`: Das SAVE/EXIT-Menü ist erst in T-1600 an der
/// Reihe; bis dahin öffnet C dort das echte Menü, Rust noch den Platzhalter, und die Bildschirme
/// liefen auseinander (mit einer Sonde nachgewiesen). Alle anderen Tasten und ihre Verteilung
/// wie in `walk`.
fn walk_ledstrip(b: &mut Bench, keys: usize, rng: &mut Rng) {
    b.open(&ledstrip::MENU, "cmsx_menuLedstrip");
    b.paint();
    for _ in 0..keys {
        if !b.cms.in_menu() {
            b.open(&ledstrip::MENU, "cmsx_menuLedstrip");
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
/// Nach dem Öffnen steht der Zeiger auf ENABLED; die Überschrift wird beim Zeichnen übersprungen.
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

/// Die Namen der Profile stehen in `LOOKUP` an der Stelle, die `rg -n '"RACE", "BEACON", "STATUS"'`
/// in `crates/bf-config/src/gen_cli.rs` findet (Zeile 6213), von `LOOKUP` (Zeile 5888) an
/// gezählt: Tabelle 52. C: `ledProfileNames` (src/main/cms/cms_menu_ledstrip.c:60), inhaltgleich
/// mit `lookupTableLEDProfile` (src/main/cli/settings.c:479).
#[test]
fn led_profile_names_are_lookup_table_52() {
    assert_eq!(LOOKUP[52], &["RACE", "BEACON", "STATUS"][..]);
}

/// Die Namen der Farben stehen in `LOOKUP` an der Stelle, die `rg -n '"BLACK",'` zuerst findet
/// (Zeile 6215), von `LOOKUP` an gezählt: Tabelle 53. C: `lookupTableLedstripColors`
/// (src/main/cli/settings.c:489).
#[test]
fn ledstrip_color_names_are_lookup_table_53() {
    assert_eq!(
        LOOKUP[53],
        &[
            "BLACK",
            "WHITE",
            "RED",
            "ORANGE",
            "YELLOW",
            "LIME_GREEN",
            "GREEN",
            "MINT_GREEN",
            "CYAN",
            "LIGHT_BLUE",
            "BLUE",
            "DARK_VIOLET",
            "MAGENTA",
            "DEEP_PINK",
        ][..]
    );
}

/// LED STRIP mit zufälligen Startwerten: 5000 Tasten auf 30 x 16. Startwerte zufällig
/// innerhalb der Tabellen und Grenzen (src/main/cms/cms_menu_ledstrip.c:114-121,
/// src/main/cli/settings.c:1613-1621), denn C liest `names[val]` ohne Grenze
/// (src/main/cms/cms.c:470). Das Feature-Bit steht vor dem Start in der Konfiguration, damit
/// C es beim Booten in die Laufzeitmaske übernimmt (`featureInit`,
/// src/main/config/config.c:784); `Bench::set` würde nur die Gruppe schreiben und die
/// Laufzeitmaske in C unverändert lassen.
#[test]
fn ledstrip_walk_matches_c() {
    let mut rng = Rng::new(1582);
    let on = pick(&mut rng, 0, 1) == 1;
    let profile = pick(&mut rng, 0, 2) as u8;
    let race = pick(&mut rng, 0, 13) as u8;
    let beacon = pick(&mut rng, 0, 13) as u8;
    let period = pick(&mut rng, 50, 10000) as u16;
    let percent = pick(&mut rng, 0, 100) as u8;
    let armed_only = pick(&mut rng, 0, 1) as u8;
    let beeper = pick(&mut rng, 0, 1) as u8;
    let visual = pick(&mut rng, 0, 13) as u8;
    let mut b = Bench::new(30, 16, |c| {
        let enabled = &mut c.get_mut::<FeatureConfig>().enabledFeatures;
        if on {
            *enabled |= FEATURE_LED_STRIP;
        } else {
            *enabled &= !FEATURE_LED_STRIP;
        }
        let l = c.get_mut::<LedStripConfig>();
        l.ledstrip_profile = profile;
        l.ledstrip_race_color = race;
        l.ledstrip_beacon_color = beacon;
        l.ledstrip_beacon_period_ms = period;
        l.ledstrip_beacon_percent = percent;
        l.ledstrip_beacon_armed_only = armed_only;
        l.ledstrip_visual_beeper = beeper;
        l.ledstrip_visual_beeper_color = visual;
    });
    walk_ledstrip(&mut b, 5000, &mut rng);
}

/// Verlassen mit Esc ruft `onExit`: Das Feature-Bit wird sofort in der Konfiguration
/// geschrieben (`featureEnableImmediate` bzw. `featureDisableImmediate`,
/// src/main/config/feature.c:139-151) und `ask.led_strip` fordert das Einschalten beziehungsweise
/// Ausschalten des Streifens an (`ledStripEnable` bzw. `ledStripDisable`). Bei leerem Stapel
/// bleibt das Menü offen (src/main/cms/cms.c:649). C: `cmsx_Ledstrip_OnExit`
/// (src/main/cms/cms_menu_ledstrip.c:85).
#[test]
fn exit_writes_feature_bit_and_requests_led_strip() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<FeatureConfig>().enabledFeatures &= !FEATURE_LED_STRIP;
    });
    b.open(&ledstrip::MENU, "cmsx_menuLedstrip");
    b.paint();
    goto(&mut b, "ENABLED", 0);
    assert_eq!(
        b.fc.read::<u32>("featureConfig_System") & FEATURE_LED_STRIP,
        0
    );
    // Einschalten: Rechts setzt nur die Kopie auf 1, die Konfiguration bleibt unverändert.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u8>("cmsx_FeatureLedstrip"), 1);
    assert_eq!(
        b.fc.read::<u32>("featureConfig_System") & FEATURE_LED_STRIP,
        0
    );
    // Esc ruft onExit und schreibt das Bit sofort in die Konfiguration, auf beiden Seiten.
    b.press(Key::Esc);
    assert_eq!(b.ask.led_strip, Some(true));
    assert_eq!(
        b.fc.read::<u32>("featureConfig_System") & FEATURE_LED_STRIP,
        FEATURE_LED_STRIP
    );
    assert_eq!(
        b.config.get::<FeatureConfig>().enabledFeatures & FEATURE_LED_STRIP,
        FEATURE_LED_STRIP
    );
    // Ausschalten: Links setzt die Kopie auf 0, Esc schreibt es durch.
    b.key(Key::Left);
    assert_eq!(b.fc.read::<u8>("cmsx_FeatureLedstrip"), 0);
    b.press(Key::Esc);
    assert_eq!(b.ask.led_strip, Some(false));
    assert_eq!(
        b.fc.read::<u32>("featureConfig_System") & FEATURE_LED_STRIP,
        0
    );
    assert_eq!(
        b.config.get::<FeatureConfig>().enabledFeatures & FEATURE_LED_STRIP,
        0
    );
}

/// `onExit` schreibt die Kopien in die Konfiguration. C: `cmsx_Ledstrip_OnExit`
/// (src/main/cms/cms_menu_ledstrip.c:99-106).
#[test]
fn exit_writes_copies_into_config() {
    let mut b = Bench::new(30, 16, |c| {
        let l = c.get_mut::<LedStripConfig>();
        l.ledstrip_beacon_percent = 40;
        l.ledstrip_race_color = 2;
    });
    b.open(&ledstrip::MENU, "cmsx_menuLedstrip");
    b.paint();
    // ENABLED, PROFILE, RACE COLOR, BEACON COLOR, BEACON PERIOD, BEACON ON %
    goto(&mut b, "BEACON ON %", 5);
    // 40 -> 41: nur die Kopie ändert sich, die Konfiguration steht noch auf 40.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u8>("cmsx_ledBeaconOnPercent"), 41);
    assert_eq!(
        b.fc.read::<LedStripConfig>("ledStripConfig_System")
            .ledstrip_beacon_percent,
        40
    );
    // Esc schreibt die Kopie durch, auf beiden Seiten.
    b.press(Key::Esc);
    assert_eq!(
        b.fc.read::<LedStripConfig>("ledStripConfig_System")
            .ledstrip_beacon_percent,
        41
    );
    assert_eq!(b.config.get::<LedStripConfig>().ledstrip_beacon_percent, 41);
}

/// BEACON PERIOD bleibt an den Grenzen stehen. C: 50 bis 10000, Schritt 10
/// (src/main/cms/cms_menu_ledstrip.c:117); C-FIX(F-098).
#[test]
fn beacon_period_stops_at_bounds() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<LedStripConfig>().ledstrip_beacon_period_ms = 9995;
    });
    b.open(&ledstrip::MENU, "cmsx_menuLedstrip");
    b.paint();
    goto(&mut b, "BEACON PERIOD", 4);
    // 9995 -> 10000 (MIN aus C-FIX(F-098)), danach bleibt der Wert stehen.
    for _ in 0..3 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u16>("cmsx_ledBeaconPeriod"), 10000);
    // Zurück bis zur Untergrenze: 10000 -> ... -> 50, danach bleibt der Wert stehen.
    for _ in 0..1000 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u16>("cmsx_ledBeaconPeriod"), 50);
}

/// PROFILE wechselt durch die Namen und bleibt an der Obergrenze stehen.
/// C: Maximum `LED_PROFILE_COUNT - 1` = 2 (src/main/io/ledstrip.h:159,
/// src/main/cms/cms_menu_ledstrip.c:114).
#[test]
fn profile_cycles_and_stops_at_upper_bound() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<LedStripConfig>().ledstrip_profile = 0;
    });
    b.open(&ledstrip::MENU, "cmsx_menuLedstrip");
    b.paint();
    goto(&mut b, "PROFILE", 1);
    assert_eq!(b.fc.read::<u8>("cmsx_ledProfile"), 0);
    // C: 0 -> 1 -> 2, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u8>("cmsx_ledProfile"), 2);
    // Zurück: 2 -> 1 -> 0, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u8>("cmsx_ledProfile"), 0);
}
