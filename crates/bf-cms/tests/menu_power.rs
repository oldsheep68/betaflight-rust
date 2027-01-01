// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/cms/cms_menu_power.c
//! POWER gegen C: Bildschirm, Einstellungen und Aufträge nach jedem Schritt.

mod common;
use common::*;

use bf_cms::menus::power;
use bf_cms::row::Key;
use bf_config::gen_cli::LOOKUP;
use bf_config::gen_pg::{
    BatteryConfig, BatteryProfiles, CurrentSensorADCConfig, CurrentSensorVirtualConfig,
    SystemConfig, VoltageSensorADCConfig,
};
use bf_config::pg::Config;
use bf_oracle::Rng;

/// Wie [`Bench::walk`], nur ohne `Key::SaveMenu`: Das SAVE/EXIT-Menü ist erst in T-1600 an der
/// Reihe; bis dahin öffnet C dort das echte Menü, Rust noch den Platzhalter, und die Bildschirme
/// liefen auseinander (mit einer Sonde nachgewiesen). Alle anderen Tasten und ihre Verteilung
/// wie in `walk`.
fn walk_power(b: &mut Bench, keys: usize, rng: &mut Rng) {
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    for _ in 0..keys {
        if !b.cms.in_menu() {
            b.open(&power::MENU, "cmsx_menuPower");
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
/// Nach dem Öffnen steht der Zeiger auf V METER; die Überschrift wird beim Zeichnen übersprungen.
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

/// Die Namen der Spannungsquelle stehen in `LOOKUP` an der Stelle, die `rg -n '"NONE", "ADC", "ESC"'`
/// in `crates/bf-config/src/gen_cli.rs` findet, von `LOOKUP` an gezählt: Tabelle 16.
/// C: `voltageMeterSourceNames` (src/main/sensors/voltage.c:51).
#[test]
fn voltage_meter_names_are_lookup_table_16() {
    assert_eq!(LOOKUP[16], &["NONE", "ADC", "ESC"][..]);
}

/// Die Namen der Stromquelle stehen in `LOOKUP` an der Stelle, die `rg -n '"NONE", "ADC", "VIRTUAL"'`
/// in `crates/bf-config/src/gen_cli.rs` findet, von `LOOKUP` an gezählt: Tabelle 15.
/// C: `currentMeterSourceNames` (src/main/sensors/current.c:45).
#[test]
fn current_meter_names_are_lookup_table_15() {
    assert_eq!(LOOKUP[15], &["NONE", "ADC", "VIRTUAL", "ESC", "MSP"][..]);
}

/// POWER mit zufälligen Startwerten: 5000 Tasten auf 30 x 16 und 1500 auf 21 x 8,
/// alle drei Akkuprofile. Startwerte in den gültigen Bereichen (src/main/cli/settings.c),
/// die Quellen innerhalb der Namenstabellen, denn C liest `names[val]` ohne Grenze
/// (src/main/cms/cms.c:470).
#[test]
fn power_walk_matches_c() {
    let mut rng = Rng::new(1580);
    for (cols, rows, keys) in [(30u8, 16u8, 5000usize), (21, 8, 1500)] {
        for profile in 0..3u8 {
            // Startwerte zufällig in den gültigen Bereichen:
            // voltageMeterSource 0..2 (src/main/sensors/voltage.h:43),
            // currentMeterSource 0..4 (src/main/sensors/current.h:32),
            // Zellspannungen 100..500 (src/main/sensors/battery.h:33-34),
            // vbatscale 0..255 (src/main/sensors/voltage.h:75-76),
            // Strom-Scale -16000..16000, Offset -32000..32000 (src/main/sensors/current.h:35-36),
            // virt. Offset 0..16000 (src/main/sensors/current.h:37).
            let v_meter = pick(&mut rng, 0, 2) as u8;
            let i_meter = pick(&mut rng, 0, 4) as u8;
            let vmin = pick(&mut rng, 100, 500) as u16;
            let vmax = pick(&mut rng, 100, 500) as u16;
            let vwarn = pick(&mut rng, 100, 500) as u16;
            let vbatscale = pick(&mut rng, 0, 255) as u8;
            let adc_scale = pick(&mut rng, -16000, 16000) as i16;
            let adc_offset = pick(&mut rng, -32000, 32000) as i16;
            let virt_scale = pick(&mut rng, -16000, 16000) as i16;
            let virt_offset = pick(&mut rng, 0, 16000) as u16;
            let mut b = bench(cols, rows, |c| {
                c.get_mut::<SystemConfig>().activeBatteryProfile = profile;
                let bat = c.get_mut::<BatteryConfig>();
                bat.voltageMeterSource = v_meter;
                bat.currentMeterSource = i_meter;
                let bp = c.get_at_mut::<BatteryProfiles>(profile.into());
                bp.vbatmincellvoltage = vmin;
                bp.vbatmaxcellvoltage = vmax;
                bp.vbatwarningcellvoltage = vwarn;
                c.get_at_mut::<VoltageSensorADCConfig>(0).vbatscale = vbatscale;
                let adc = c.get_mut::<CurrentSensorADCConfig>();
                adc.scale = adc_scale;
                adc.offset = adc_offset;
                let virt = c.get_mut::<CurrentSensorVirtualConfig>();
                virt.scale = virt_scale;
                virt.offset = virt_offset;
            });
            walk_power(&mut b, keys, &mut rng);
        }
    }
}

/// VBAT CLMIN an der Untergrenze. C: Minimum `VBAT_CELL_VOTAGE_RANGE_MIN` = 100
/// (src/main/sensors/battery.h:33), Schritt 1 (src/main/cms/cms_menu_power.c:117).
#[test]
fn vbat_clmin_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_at_mut::<BatteryProfiles>(0).vbatmincellvoltage = 102;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "VBAT CLMIN", 2);
    assert_eq!(b.fc.read::<u16>("batteryConfig_vbatmincellvoltage"), 102);
    // C: 102 -> 101 -> 100, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u16>("batteryConfig_vbatmincellvoltage"), 100);
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u16>("batteryConfig_vbatmincellvoltage"), 101);
}

/// VBAT CLMIN an der Obergrenze. C: Maximum `VBAT_CELL_VOTAGE_RANGE_MAX` = 500
/// (src/main/sensors/battery.h:34, src/main/cms/cms_menu_power.c:117).
/// Die übrigen Spannungen des Profils stehen so, dass die Prüfung beim Start
/// (src/main/config/config.c:588) sie nicht auf Standardwerte zurücksetzt.
#[test]
fn vbat_clmin_upper_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        let bp = c.get_at_mut::<BatteryProfiles>(0);
        bp.vbatmincellvoltage = 498;
        bp.vbatwarningcellvoltage = 499;
        bp.vbatfullcellvoltage = 499;
        bp.vbatmaxcellvoltage = 500;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "VBAT CLMIN", 2);
    // C: 498 -> 499 -> 500, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u16>("batteryConfig_vbatmincellvoltage"), 500);
}

/// VBAT CLMAX an der Untergrenze. C: Minimum `VBAT_CELL_VOTAGE_RANGE_MIN` = 100
/// (src/main/sensors/battery.h:33, src/main/cms/cms_menu_power.c:118), Schritt 1.
/// Die übrigen Spannungen des Profils stehen so, dass die Prüfung beim Start
/// (src/main/config/config.c:588) sie nicht auf Standardwerte zurücksetzt.
#[test]
fn vbat_clmax_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        let bp = c.get_at_mut::<BatteryProfiles>(0);
        bp.vbatmincellvoltage = 100;
        bp.vbatmaxcellvoltage = 102;
        bp.vbatwarningcellvoltage = 100;
        bp.vbatfullcellvoltage = 102;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "VBAT CLMAX", 3);
    assert_eq!(b.fc.read::<u16>("batteryConfig_vbatmaxcellvoltage"), 102);
    // C: 102 -> 101 -> 100, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u16>("batteryConfig_vbatmaxcellvoltage"), 100);
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u16>("batteryConfig_vbatmaxcellvoltage"), 101);
}

/// VBAT CLMAX an der Obergrenze. C: Maximum `VBAT_CELL_VOTAGE_RANGE_MAX` = 500
/// (src/main/sensors/battery.h:34, src/main/cms/cms_menu_power.c:118).
/// Die übrigen Spannungen des Profils stehen so, dass die Prüfung beim Start
/// (src/main/config/config.c:588) sie nicht auf Standardwerte zurücksetzt.
#[test]
fn vbat_clmax_upper_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        let bp = c.get_at_mut::<BatteryProfiles>(0);
        bp.vbatmincellvoltage = 496;
        bp.vbatmaxcellvoltage = 498;
        bp.vbatwarningcellvoltage = 497;
        bp.vbatfullcellvoltage = 498;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "VBAT CLMAX", 3);
    // C: 498 -> 499 -> 500, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u16>("batteryConfig_vbatmaxcellvoltage"), 500);
}

/// VBAT CLWARN an der Untergrenze. C: Minimum `VBAT_CELL_VOTAGE_RANGE_MIN` = 100
/// (src/main/sensors/battery.h:33, src/main/cms/cms_menu_power.c:119), Schritt 1.
/// Die übrigen Spannungen des Profils stehen so, dass die Prüfung beim Start
/// (src/main/config/config.c:588) sie nicht auf Standardwerte zurücksetzt.
#[test]
fn vbat_clwarn_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        let bp = c.get_at_mut::<BatteryProfiles>(0);
        bp.vbatmincellvoltage = 100;
        bp.vbatmaxcellvoltage = 500;
        bp.vbatwarningcellvoltage = 102;
        bp.vbatfullcellvoltage = 410;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "VBAT CLWARN", 4);
    assert_eq!(
        b.fc.read::<u16>("batteryConfig_vbatwarningcellvoltage"),
        102
    );
    // C: 102 -> 101 -> 100, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(
        b.fc.read::<u16>("batteryConfig_vbatwarningcellvoltage"),
        100
    );
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(
        b.fc.read::<u16>("batteryConfig_vbatwarningcellvoltage"),
        101
    );
}

/// VBAT CLWARN an der Obergrenze. C: Maximum `VBAT_CELL_VOTAGE_RANGE_MAX` = 500
/// (src/main/sensors/battery.h:34, src/main/cms/cms_menu_power.c:119).
/// Die übrigen Spannungen des Profils stehen so, dass die Prüfung beim Start
/// (src/main/config/config.c:588) sie nicht auf Standardwerte zurücksetzt.
#[test]
fn vbat_clwarn_upper_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        let bp = c.get_at_mut::<BatteryProfiles>(0);
        bp.vbatmincellvoltage = 100;
        bp.vbatmaxcellvoltage = 500;
        bp.vbatwarningcellvoltage = 499;
        bp.vbatfullcellvoltage = 500;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "VBAT CLWARN", 4);
    // C: 499 -> 500, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(
        b.fc.read::<u16>("batteryConfig_vbatwarningcellvoltage"),
        500
    );
}

/// VBAT SCALE an der Untergrenze. C: Minimum `VBAT_SCALE_MIN` = 0
/// (src/main/sensors/voltage.h:75), Schritt 1 (src/main/cms/cms_menu_power.c:121).
#[test]
fn vbat_scale_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_at_mut::<VoltageSensorADCConfig>(0).vbatscale = 2;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "VBAT SCALE", 5);
    assert_eq!(b.fc.read::<u8>("voltageSensorADCConfig_vbatscale"), 2);
    // C: 2 -> 1 -> 0, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u8>("voltageSensorADCConfig_vbatscale"), 0);
    // Ein Schritt zurück: die Schrittweite ist 1.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u8>("voltageSensorADCConfig_vbatscale"), 1);
}

/// VBAT SCALE an der Obergrenze. C: Maximum `VBAT_SCALE_MAX` = 255
/// (src/main/sensors/voltage.h:76, src/main/cms/cms_menu_power.c:121).
#[test]
fn vbat_scale_upper_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_at_mut::<VoltageSensorADCConfig>(0).vbatscale = 253;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "VBAT SCALE", 5);
    // C: 253 -> 254 -> 255, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u8>("voltageSensorADCConfig_vbatscale"), 255);
}

/// IBAT SCALE an der Untergrenze. C: Minimum -16000, Schritt 5
/// (src/main/cms/cms_menu_power.c:123).
#[test]
fn ibat_scale_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<CurrentSensorADCConfig>().scale = -15990;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "IBAT SCALE", 6);
    assert_eq!(b.fc.read::<i16>("currentSensorADCConfig_scale"), -15990);
    // C: -15990 -> -15995 -> -16000, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<i16>("currentSensorADCConfig_scale"), -16000);
    // "-16000" sind sechs Zeichen, das Feld ist fünf breit (CMS_NUM_FIELD_LEN,
    // src/main/cms/cms.c:404): der Bildschirm zeigt "-1600", die Einerstelle ist
    // unsichtbar. Esc ruft onExit, das die Kopie in die Konfiguration schreibt
    // (src/main/cms/cms_menu_power.c:99), ohne das Menü bei leerem Stapel zu
    // verlassen (src/main/cms/cms.c:649); der Vergleich dort deckt den Wert auf.
    b.key(Key::Esc);
    assert_eq!(b.config.get::<CurrentSensorADCConfig>().scale, -16000);
    // Ein Schritt zurück: die Schrittweite ist 5. Der Zeiger bleibt auf der Zeile.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<i16>("currentSensorADCConfig_scale"), -15995);
    b.key(Key::Esc);
    assert_eq!(b.config.get::<CurrentSensorADCConfig>().scale, -15995);
}

/// IBAT SCALE an der Obergrenze. C: Maximum 16000, Schritt 5
/// (src/main/cms/cms_menu_power.c:123).
#[test]
fn ibat_scale_upper_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<CurrentSensorADCConfig>().scale = 15990;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "IBAT SCALE", 6);
    // C: 15990 -> 15995 -> 16000, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<i16>("currentSensorADCConfig_scale"), 16000);
}

/// IBAT OFFSET an der Untergrenze. C: Minimum -32000, Schritt 5
/// (src/main/cms/cms_menu_power.c:124).
#[test]
fn ibat_offset_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<CurrentSensorADCConfig>().offset = -31990;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "IBAT OFFSET", 7);
    assert_eq!(b.fc.read::<i16>("currentSensorADCConfig_offset"), -31990);
    // C: -31990 -> -31995 -> -32000, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<i16>("currentSensorADCConfig_offset"), -32000);
    // Sechs Zeichen im fünf Zeichen breiten Feld: die Einerstelle ist auf dem
    // Bildschirm unsichtbar (CMS_NUM_FIELD_LEN, src/main/cms/cms.c:404). Esc ruft
    // onExit, das die Kopie in die Konfiguration schreibt
    // (src/main/cms/cms_menu_power.c:100), ohne das Menü bei leerem Stapel zu
    // verlassen (src/main/cms/cms.c:649); der Vergleich dort deckt den Wert auf.
    b.key(Key::Esc);
    assert_eq!(b.config.get::<CurrentSensorADCConfig>().offset, -32000);
    // Ein Schritt zurück: die Schrittweite ist 5. Der Zeiger bleibt auf der Zeile.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<i16>("currentSensorADCConfig_offset"), -31995);
    b.key(Key::Esc);
    assert_eq!(b.config.get::<CurrentSensorADCConfig>().offset, -31995);
}

/// IBAT OFFSET an der Obergrenze. C: Maximum 32000, Schritt 5
/// (src/main/cms/cms_menu_power.c:124).
#[test]
fn ibat_offset_upper_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<CurrentSensorADCConfig>().offset = 31990;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "IBAT OFFSET", 7);
    // C: 31990 -> 31995 -> 32000, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<i16>("currentSensorADCConfig_offset"), 32000);
}

/// IBAT VIRT SCALE an der Untergrenze. C: Minimum -16000, Schritt 5
/// (src/main/cms/cms_menu_power.c:127).
#[test]
fn ibat_virt_scale_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<CurrentSensorVirtualConfig>().scale = -15990;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "IBAT VIRT SCALE", 8);
    assert_eq!(b.fc.read::<i16>("currentSensorVirtualConfig_scale"), -15990);
    // C: -15990 -> -15995 -> -16000, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<i16>("currentSensorVirtualConfig_scale"), -16000);
    // Sechs Zeichen im fünf Zeichen breiten Feld: die Einerstelle ist auf dem
    // Bildschirm unsichtbar (CMS_NUM_FIELD_LEN, src/main/cms/cms.c:404). Esc ruft
    // onExit, das die Kopie in die Konfiguration schreibt
    // (src/main/cms/cms_menu_power.c:103), ohne das Menü bei leerem Stapel zu
    // verlassen (src/main/cms/cms.c:649); der Vergleich dort deckt den Wert auf.
    b.key(Key::Esc);
    assert_eq!(b.config.get::<CurrentSensorVirtualConfig>().scale, -16000);
    // Ein Schritt zurück: die Schrittweite ist 5. Der Zeiger bleibt auf der Zeile.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<i16>("currentSensorVirtualConfig_scale"), -15995);
    b.key(Key::Esc);
    assert_eq!(b.config.get::<CurrentSensorVirtualConfig>().scale, -15995);
}

/// IBAT VIRT SCALE an der Obergrenze. C: Maximum 16000, Schritt 5
/// (src/main/cms/cms_menu_power.c:127).
#[test]
fn ibat_virt_scale_upper_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<CurrentSensorVirtualConfig>().scale = 15990;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "IBAT VIRT SCALE", 8);
    // C: 15990 -> 15995 -> 16000, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<i16>("currentSensorVirtualConfig_scale"), 16000);
    // Ein Schritt zurück: die Schrittweite ist 5.
    b.key(Key::Left);
    assert_eq!(b.fc.read::<i16>("currentSensorVirtualConfig_scale"), 15995);
}

/// IBAT VIRT OFFSET an der Obergrenze. C: Maximum 16000, Schritt 5
/// (src/main/cms/cms_menu_power.c:128).
#[test]
fn ibat_virt_offset_upper_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<CurrentSensorVirtualConfig>().offset = 15990;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "IBAT VIRT OFFSET", 9);
    // C: 15990 -> 15995 -> 16000, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u16>("currentSensorVirtualConfig_offset"), 16000);
}

/// IBAT VIRT OFFSET an der Untergrenze. C: Minimum 0, Schritt 5
/// (src/main/cms/cms_menu_power.c:128).
#[test]
fn ibat_virt_offset_lower_bound_matches_c() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<CurrentSensorVirtualConfig>().offset = 10;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "IBAT VIRT OFFSET", 9);
    assert_eq!(b.fc.read::<u16>("currentSensorVirtualConfig_offset"), 10);
    // C: 10 -> 5 -> 0, danach bleibt der Wert stehen (C-FIX(F-098)).
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u16>("currentSensorVirtualConfig_offset"), 0);
    // Ein Schritt zurück: die Schrittweite ist 5.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u16>("currentSensorVirtualConfig_offset"), 5);
}

/// V METER wechselt durch die Namen und bleibt an der Obergrenze stehen.
/// C: Maximum `VOLTAGE_METER_COUNT - 1` = 2 (src/main/sensors/voltage.h:43,
/// src/main/cms/cms_menu_power.c:114).
#[test]
fn v_meter_cycles_and_stops_at_upper_bound() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<BatteryConfig>().voltageMeterSource = 0;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    // Der Zeiger steht nach dem Öffnen auf V METER.
    goto(&mut b, "V METER", 0);
    assert_eq!(b.fc.read::<u8>("batteryConfig_voltageMeterSource"), 0);
    // C: 0 -> 1 -> 2, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u8>("batteryConfig_voltageMeterSource"), 2);
    // Zurück: 2 -> 1 -> 0, danach bleibt der Wert stehen.
    for _ in 0..5 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u8>("batteryConfig_voltageMeterSource"), 0);
}

/// I METER wechselt durch die Namen und bleibt an der Obergrenze stehen.
/// C: Maximum `CURRENT_METER_COUNT - 1` = 4 (src/main/sensors/current.h:32,
/// src/main/cms/cms_menu_power.c:115).
#[test]
fn i_meter_cycles_and_stops_at_upper_bound() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<BatteryConfig>().currentMeterSource = 0;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    goto(&mut b, "I METER", 1);
    assert_eq!(b.fc.read::<u8>("batteryConfig_currentMeterSource"), 0);
    // C: 0 -> 1 -> 2 -> 3 -> 4, danach bleibt der Wert stehen.
    for _ in 0..8 {
        b.key(Key::Right);
    }
    assert_eq!(b.fc.read::<u8>("batteryConfig_currentMeterSource"), 4);
    // Zurück bis 0.
    for _ in 0..8 {
        b.key(Key::Left);
    }
    assert_eq!(b.fc.read::<u8>("batteryConfig_currentMeterSource"), 0);
}

/// Das Akkuprofil wird beim Betreten gemerkt und beim Verlassen in dasselbe
/// geschrieben, auch wenn sich die Nummer inzwischen geändert hat.
/// C: `cmsBatteryProfileIndex` (src/main/cms/cms_menu_power.c:45,67,93-95).
#[test]
fn battery_profile_index_is_remembered() {
    let mut b = bench(30, 16, |c| {
        c.get_mut::<SystemConfig>().activeBatteryProfile = 1;
        c.get_at_mut::<BatteryProfiles>(1).vbatmincellvoltage = 200;
        c.get_at_mut::<BatteryProfiles>(2).vbatmincellvoltage = 300;
    });
    b.open(&power::MENU, "cmsx_menuPower");
    b.paint();
    // Der Zeiger steht auf V METER; zwei Mal runter ist VBAT CLMIN.
    goto(&mut b, "VBAT CLMIN", 2);
    assert_eq!(b.fc.read::<u16>("batteryConfig_vbatmincellvoltage"), 200);
    // Wert ändern: 200 -> 201.
    b.key(Key::Right);
    assert_eq!(b.fc.read::<u16>("batteryConfig_vbatmincellvoltage"), 201);
    // Menü mit Esc verlassen; onExit schreibt in Profil 1, nicht in das aktive.
    b.key(Key::Esc);
    // Das aktive Profil ist noch 1, also steht der Wert dort.
    assert_eq!(
        b.config.get_at::<BatteryProfiles>(1).vbatmincellvoltage,
        201
    );
    assert_eq!(
        b.config.get_at::<BatteryProfiles>(2).vbatmincellvoltage,
        300
    );
}
