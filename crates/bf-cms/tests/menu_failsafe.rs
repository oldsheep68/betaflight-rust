// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_failsafe.c
//! FAILSAFE und RPM LIMIT gegen C: Bildschirm, Einstellungen und Aufträge nach jedem Schritt.

mod common;
use common::*;

use bf_cms::menus::{failsafe, rpm_limit};
use bf_cms::row::Key;
use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{FailsafeConfig, MixerConfig, MotorConfig};
use bf_oracle::Rng;

/// Wie [`Bench::walk`], nur ohne `Key::SaveMenu`: Das SAVE/EXIT-Menü ist erst in T-1600 an der
/// Reihe; bis dahin öffnet C dort das echte Menü, Rust noch den Platzhalter, und die Bildschirme
/// liefen auseinander (mit einer Sonde nachgewiesen). Ausserdem kein Rechts auf der Zeile
/// GPS RESCUE: Das Untermenü ist erst in T-1590 an der Reihe, C öffnet dort das echte Menü,
/// Rust noch den Platzhalter. Alle anderen Tasten und ihre Verteilung wie in `walk`.
fn walk_failsafe(b: &mut Bench, keys: usize, rng: &mut Rng) {
    b.open(&failsafe::MENU, "cmsx_menuFailsafe");
    b.paint();
    for _ in 0..keys {
        if !b.cms.in_menu() {
            b.open(&failsafe::MENU, "cmsx_menuFailsafe");
            b.paint();
        }
        match pick(rng, 0, 99) {
            0..=34 => b.key(Key::Down),
            35..=44 => b.key(Key::Up),
            45..=69 => {
                let n = if pick(rng, 0, 3) == 0 { 12 } else { 1 };
                for _ in 0..n {
                    if b.c_row().as_deref() == Some("GPS RESCUE") {
                        // Nicht in das Untermenü gehen; Links ändert auf dieser Zeile nichts.
                        b.key(Key::Left);
                    } else {
                        b.press(Key::Right);
                    }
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

/// Wie [`walk_failsafe`], nur ohne die Sperre für GPS RESCUE: Das Menü hat kein Untermenü.
/// Rechts auf SAVE&REBOOT ist erlaubt und verlässt das Menü auf beiden Seiten mit Speichern
/// und Neustart; danach öffnet die Schleife es neu.
fn walk_rpm_limit(b: &mut Bench, keys: usize, rng: &mut Rng) {
    b.open(&rpm_limit::MENU, "cmsx_menuRpmLimit");
    b.paint();
    for _ in 0..keys {
        if !b.cms.in_menu() {
            b.open(&rpm_limit::MENU, "cmsx_menuRpmLimit");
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

/// Die Namen des Verfahrens stehen in `LOOKUP` an der Stelle, die `rg -n "AUTO-LAND"`
/// in `crates/bf-config/src/gen_cli.rs` findet, von `LOOKUP` an gezählt: Tabelle 29.
/// C: `failsafeProcedureNames` (src/main/flight/failsafe.c:97).
#[test]
fn procedure_names_are_lookup_table_29() {
    assert_eq!(LOOKUP[29], &["AUTO-LAND", "DROP", "GPS-RESCUE"][..]);
}

/// FAILSAFE mit zufälligen Startwerten: 4000 Tasten auf 30 x 16. Startwerte in den gültigen
/// Bereichen (src/main/cli/settings.c:1036-1038), das Verfahren innerhalb der Namenstabelle,
/// denn C liest `names[val]` ohne Grenze (src/main/cms/cms.c:470).
#[test]
fn failsafe_walk_matches_c() {
    let mut rng = Rng::new(1578);
    let procedure = pick(&mut rng, 0, 2) as u8;
    let delay = pick(&mut rng, 1, 200) as u8;
    let landing = pick(&mut rng, 0, 250) as u8;
    let throttle = pick(&mut rng, 750, 2250) as u16;
    let mut b = Bench::new(30, 16, |c| {
        let cfg = c.get_mut::<FailsafeConfig>();
        cfg.failsafe_procedure = procedure;
        cfg.failsafe_delay = delay;
        cfg.failsafe_landing_time = landing;
        cfg.failsafe_throttle = throttle;
    });
    walk_failsafe(&mut b, 4000, &mut rng);
}

/// RPM LIMIT mit zufälligen Startwerten: 4000 Tasten auf 30 x 16. Startwerte in den gültigen
/// Bereichen (src/main/cli/settings.c:1119-1123 und :1009).
#[test]
fn rpm_limit_walk_matches_c() {
    let mut rng = Rng::new(1578);
    let active = pick(&mut rng, 0, 1) as u8;
    let value = pick(&mut rng, 1, 65535) as u16;
    let kv = pick(&mut rng, 1, 40000) as u16;
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<MixerConfig>().rpm_limit = active;
        c.get_mut::<MixerConfig>().rpm_limit_value = value;
        c.get_mut::<MotorConfig>().kv = kv;
    });
    walk_rpm_limit(&mut b, 4000, &mut rng);
}

/// MAX RPM ab 65400 zwölfmal Rechts: Der Wert bleibt an der Obergrenze 65535 stehen, statt
/// überzulaufen (C-FIX(F-098)). Nach zwei Schritten ist die Grenze erreicht, die anderen
/// zehn Tasten ändern nichts mehr.
#[test]
fn max_rpm_stops_at_upper_limit() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<MixerConfig>().rpm_limit_value = 65400;
    });
    b.open(&rpm_limit::MENU, "cmsx_menuRpmLimit");
    b.paint();
    // ACTIVE -> MAX RPM
    b.key(Key::Down);
    assert_eq!(b.c_row().as_deref(), Some("MAX RPM"));
    for _ in 0..12 {
        b.key(Key::Right);
    }
    // Nach jeder Taste sind beide Seiten verglichen; der Wert in C bleibt an der Grenze.
    assert_eq!(b.fc.read::<u16>("rpm_limit_value"), 65535);
    assert!(b.screen.text().contains("65535"));
}

/// GUARD TIME an der Untergrenze. C: Minimum `FAILSAFE_DELAY_MIN` = 1
/// (`PERIOD_RXDATA_RECOVERY / MILLIS_PER_TENTH_SECOND`, src/main/flight/failsafe.h:34), Maximum 200,
/// Schritt 1, Faktor 100 (src/main/cms/cms_menu_failsafe.c:81). Der zufällige Walk erreicht die
/// Grenze zu selten, darum fährt dieser Test sie gezielt an; jeder Tastendruck vergleicht beide
/// Seiten, und die Assertions an den C-Variablen zeigen, dass die Grenze wirklich erreicht wurde.
#[test]
fn guard_time_lower_bound_matches_c() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<FailsafeConfig>().failsafe_delay = 3;
    });
    b.open(&failsafe::MENU, "cmsx_menuFailsafe");
    b.paint();
    goto(&mut b, "GUARD TIME", 1);
    assert_eq!(b.fc.read::<u8>("failsafeConfig_failsafe_delay"), 3);
    // C: 3 -> 2 -> 1, danach bleibt der Wert an der Untergrenze stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u8>("failsafeConfig_failsafe_delay"), 1);
    assert!(b.screen.text().contains("0.1"));
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u8>("failsafeConfig_failsafe_delay"), 2);
    assert!(b.screen.text().contains("0.2"));
}

/// GUARD TIME an der Obergrenze. C: Maximum 200 (src/main/cms/cms_menu_failsafe.c:81).
#[test]
fn guard_time_upper_bound_matches_c() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<FailsafeConfig>().failsafe_delay = 199;
    });
    b.open(&failsafe::MENU, "cmsx_menuFailsafe");
    b.paint();
    goto(&mut b, "GUARD TIME", 1);
    // C: 199 -> 200, danach bleibt der Wert stehen.
    for _ in 0..3 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u8>("failsafeConfig_failsafe_delay"), 200);
    assert!(b.screen.text().contains("20.0"));
}

/// LANDING_TIME an der Untergrenze. C: Minimum 0, Schritt 1 (src/main/cms/cms_menu_failsafe.c:82).
#[test]
fn landing_time_lower_bound_matches_c() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<FailsafeConfig>().failsafe_landing_time = 1;
    });
    b.open(&failsafe::MENU, "cmsx_menuFailsafe");
    b.paint();
    goto(&mut b, "LANDING_TIME", 2);
    // C: 1 -> 0, danach bleibt der Wert stehen.
    for _ in 0..3 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u8>("failsafeConfig_failsafe_landing_time"), 0);
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u8>("failsafeConfig_failsafe_landing_time"), 1);
}

/// LANDING_TIME an der Obergrenze. C: Maximum `FAILSAFE_LANDING_TIME_MAX` = 250
/// (src/main/flight/failsafe.h:36, src/main/cms/cms_menu_failsafe.c:82).
#[test]
fn landing_time_upper_bound_matches_c() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<FailsafeConfig>().failsafe_landing_time = 249;
    });
    b.open(&failsafe::MENU, "cmsx_menuFailsafe");
    b.paint();
    goto(&mut b, "LANDING_TIME", 2);
    // C: 249 -> 250, danach bleibt der Wert stehen.
    for _ in 0..3 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u8>("failsafeConfig_failsafe_landing_time"), 250);
}

/// STAGE 2 THROTTLE an der Untergrenze. C: `PWM_PULSE_MIN` = 750, Schritt 1
/// (src/main/rx/rx.h:42, src/main/cms/cms_menu_failsafe.c:83).
#[test]
fn stage2_throttle_lower_bound_matches_c() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<FailsafeConfig>().failsafe_throttle = 752;
    });
    b.open(&failsafe::MENU, "cmsx_menuFailsafe");
    b.paint();
    goto(&mut b, "STAGE 2 THROTTLE", 3);
    // C: 752 -> 751 -> 750, danach bleibt der Wert stehen.
    for _ in 0..4 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u16>("failsafeConfig_failsafe_throttle"), 750);
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u16>("failsafeConfig_failsafe_throttle"), 751);
}

/// STAGE 2 THROTTLE an der Obergrenze. C: `PWM_PULSE_MAX` = 2250
/// (src/main/rx/rx.h:43, src/main/cms/cms_menu_failsafe.c:83).
#[test]
fn stage2_throttle_upper_bound_matches_c() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<FailsafeConfig>().failsafe_throttle = 2249;
    });
    b.open(&failsafe::MENU, "cmsx_menuFailsafe");
    b.paint();
    goto(&mut b, "STAGE 2 THROTTLE", 3);
    // C: 2249 -> 2250, danach bleibt der Wert stehen.
    for _ in 0..3 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u16>("failsafeConfig_failsafe_throttle"), 2250);
}

/// MAX RPM an der Untergrenze. C: Minimum 0 im Menü, Schritt 100
/// (src/main/cms/cms_menu_rpm_limit.c:71). Die CLI lässt nur Werte ab 1 zu
/// (src/main/cli/settings.c:1123), darum startet der Test bei 100 und fährt mit Links auf 0.
#[test]
fn max_rpm_lower_bound_matches_c() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<MixerConfig>().rpm_limit_value = 100;
    });
    b.open(&rpm_limit::MENU, "cmsx_menuRpmLimit");
    b.paint();
    goto(&mut b, "MAX RPM", 1);
    // C: 100 -> 0, danach bleibt der Wert stehen.
    for _ in 0..3 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u16>("rpm_limit_value"), 0);
    // Ein Schritt zurück: die Schrittweite ist 100.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u16>("rpm_limit_value"), 100);
}

/// KV an der Untergrenze. C: Minimum 0 im Menü, Schritt 1 (src/main/cms/cms_menu_rpm_limit.c:72).
/// Die CLI lässt `motor_kv` nur ab 1 zu (src/main/cli/settings.c:1009), darum startet der Test
/// bei 1 und fährt mit Links auf 0.
#[test]
fn kv_lower_bound_matches_c() {
    let mut b = Bench::new(30, 16, |c| {
        c.get_mut::<MotorConfig>().kv = 1;
    });
    b.open(&rpm_limit::MENU, "cmsx_menuRpmLimit");
    b.paint();
    goto(&mut b, "KV", 2);
    // C: 1 -> 0, danach bleibt der Wert stehen.
    for _ in 0..3 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u16>("kv"), 0);
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u16>("kv"), 1);
}
