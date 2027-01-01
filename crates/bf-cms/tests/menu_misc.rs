// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_misc.c
//! MISC und Kanalanzeige gegen C: Bildschirm, Einstellungen und Aufträge nach jedem Schritt.

mod common;
use common::*;

use bf_cms::menus::misc;
use bf_cms::row::Key;
use bf_config::gen_pg::{MixerConfig, MotorConfig, RxConfig};
use bf_oracle::Rng;

/// Wie [`Bench::walk`], nur ohne `Key::SaveMenu`: Das SAVE/EXIT-Menü ist erst in T-1600 an der
/// Reihe; bis dahin öffnet C dort das echte Menü, Rust noch den Platzhalter, und die Bildschirme
/// liefen auseinander (mit einer Sonde nachgewiesen). Alle anderen Tasten und ihre Verteilung
/// wie in `walk`.
fn walk_misc(b: &mut Bench, keys: usize, rng: &mut Rng) {
    b.open(&misc::MENU, "cmsx_menuMisc");
    b.paint();
    for _ in 0..keys {
        if !b.cms.in_menu() {
            b.open(&misc::MENU, "cmsx_menuMisc");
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

/// MISC mit zufälligen Startwerten: 4000 Tasten auf 30 x 16 und 1500 auf 53 x 20.
#[test]
fn misc_walk_matches_c() {
    let mut rng = Rng::new(1576);
    for (cols, rows, keys) in [(30u8, 16u8, 4000usize), (53, 20, 1500)] {
        // Startwerte zufällig in den gültigen Bereichen (src/main/cli/settings.c):
        // MOTOR_IDLE_MAX (src/main/pg/motor.h:26), RX_FPV_CAM_ANGLE_MAX (src/main/pg/rx.h:31).
        // crashflip_rate ist 0..250 gültig, das Menü begrenzt auf 100; darüber liegende
        // Startwerte üben das Verhalten ausserhalb der Menügrenzen.
        let idle = pick(&mut rng, 0, 2000) as u16;
        let angle = pick(&mut rng, 0, 90) as u8;
        let rate = pick(&mut rng, 0, 250) as u8;
        let mut b = Bench::new(cols, rows, |c| {
            c.get_mut::<MotorConfig>().motorIdle = idle;
            c.get_mut::<RxConfig>().fpvCamAngleDegrees = angle;
            c.get_mut::<MixerConfig>().crashflip_rate = rate;
        });
        walk_misc(&mut b, keys, &mut rng);
    }
}

/// Zeilen der Kanalanzeige unter dem Zeiger, von ROLL bis BACK.
const RC_ROWS: [&str; 9] = [
    "ROLL", "PITCH", "THR", "YAW", "AUX1", "AUX2", "AUX3", "AUX4", "BACK",
];

/// Öffnet MISC und geht über die Zeile RC PREV in die Kanalanzeige, damit BACK eine Ebene
/// zurückführt. Danach steht der Zeiger auf ROLL.
fn enter_rc(b: &mut Bench) {
    b.open(&misc::MENU, "cmsx_menuMisc");
    b.paint();
    for _ in 0..3 {
        // IDLE OFFSET -> FPV CAM ANGLE -> CRASHFLIP RATE -> RC PREV
        b.key(Key::Down);
    }
    assert_eq!(b.c_row().as_deref(), Some("RC PREV"));
    b.key(Key::Right);
    assert_eq!(b.c_row().as_deref(), Some("ROLL"));
}

/// Aus MISC mit dem Zeiger auf RC PREV zurück in die Kanalanzeige; danach steht der Zeiger auf ROLL.
fn reenter_rc(b: &mut Bench) {
    assert_eq!(b.c_row().as_deref(), Some("RC PREV"));
    b.key(Key::Right);
    assert_eq!(b.c_row().as_deref(), Some("ROLL"));
}

/// Kanalanzeige gegen C: 300 Schritte mit neuen Kanälen je Schritt (`sticks`, dann `paint`),
/// der Zeiger wandert bis BACK. `Key::Esc` und `Key::SaveMenu` wirken auf jeder Zeile, verlassen
/// wird die Anzeige nur auf BACK.
#[test]
fn rc_preview_matches_c() {
    let mut rng = Rng::new(1576);
    let mut b = Bench::new(30, 16, |_| {});
    enter_rc(&mut b);

    let mut row = 0usize;
    for _ in 0..300 {
        let rc: [f32; 8] = core::array::from_fn(|_| rng.f32_range(-1.0, 1.0));
        b.sticks(rc);
        b.paint();
        assert_eq!(
            b.c_row().as_deref(),
            Some(RC_ROWS[row]),
            "Zeile vor den Tasten"
        );

        if row < RC_ROWS.len() - 1 {
            // SaveMenu ist hier gesperrt (`inhibitSaveMenu`) und wirkt wie jede Taste ausser
            // Rechts; bei Schritt 0 ändert sich der Wert nicht. Esc geht eine Ebene zurück,
            // doch `onExit` liefert MENU_CHAIN_BACK, die Anzeige bleibt offen.
            b.key(Key::SaveMenu);
            assert_eq!(
                b.c_row().as_deref(),
                Some(RC_ROWS[row]),
                "SaveMenu verlässt nur auf BACK"
            );
            b.key(Key::Esc);
            assert_eq!(
                b.c_row().as_deref(),
                Some(RC_ROWS[row]),
                "Esc verlässt nur auf BACK"
            );
            b.key(Key::Down);
            row += 1;
        } else {
            // BACK: SaveMenu fällt zur BACK-Zeile durch und verlässt die Anzeige zu MISC.
            b.key(Key::SaveMenu);
            assert_eq!(
                b.c_row().as_deref(),
                Some("RC PREV"),
                "SaveMenu verlässt auf BACK"
            );
            // Esc auf BACK ebenso: noch einmal hinein, Zeiger bis BACK, dann Esc.
            reenter_rc(&mut b);
            for _ in 0..8 {
                b.key(Key::Down);
            }
            assert_eq!(b.c_row().as_deref(), Some("BACK"));
            b.key(Key::Esc);
            assert_eq!(
                b.c_row().as_deref(),
                Some("RC PREV"),
                "Esc verlässt auf BACK"
            );
            reenter_rc(&mut b);
            row = 0;
        }
    }
}
