// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die OSD-Elemente für Akku, Strom und Regler (`bf_io::osd::power`) mit dem C-Original.
mod common;
use common::osd::*;

use bf_config::gen_pg::OsdConfig;
use bf_config::pg::Config;
use bf_io::data::FlightData;
use bf_io::osd::{item, power::Power, Element, Input, Values};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, random_data};

/// Die Elemente der Gruppe ohne die Drehzahlen, die in C einen gemeinsamen Zähler haben.
const GROUP: [u8; 11] = [
    item::AVG_CELL_VOLTAGE,
    item::CURRENT_DRAW,
    item::MAH_DRAWN,
    item::WATT_HOURS_DRAWN,
    item::MAIN_BATT_USAGE,
    item::MAIN_BATT_VOLTAGE,
    item::POWER,
    item::REMAINING_TIME_ESTIMATE,
    item::ESC_TMP,
    item::EFFICIENCY,
    item::MOTOR_DIAG,
];

/// Zeichnet `it` mit `kind` in C und in Rust und vergleicht beide Ergebnisse.
fn compare(fc: &Fc, power: &mut Power, input: &Input, it: u8, kind: u8, what: &str) {
    let c = c_element(fc, it, false, kind, 20, 10).expect("C hat das Element");
    let mut e = Element::new(it, kind, 20, 10);
    power.draw(&mut e, input);
    assert_eq!(e, c, "{what}: Element {it} Kind {kind}");
}

/// Setzt den Flugzustand in C, würfelt die übrigen Werte und liest sie so zurück, wie C sie sieht.
fn scene(fc: &Fc, rng: &mut Rng, d: &FlightData) -> Values {
    apply(fc, d);
    random_values(fc, rng)
}

/// Vergleicht die ganze Gruppe für einen Zustand.
fn check_group(fc: &Fc, cfg: &Config, d: &FlightData, v: &Values, power: &mut Power, what: &str) {
    let input = osd_input(cfg, d, v);
    for it in GROUP {
        for kind in 0..4u8 {
            compare(fc, power, &input, it, kind, what);
        }
    }
}

/// 3000 zufällige Zustände, jedes Element der Gruppe mit jeder Darstellung 0 bis 3.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1332);
    let (fc, mut cfg) = boot_osd(|_| {});
    // Der Motorzähler in C ist eine statische Variable in `renderOsdEscRpmOrFreq`.
    // Beide Seiten auf 0 bringen: ein Aufruf zeigt mit `dy` den benutzten Motor,
    // die fehlenden Aufrufe bis zum Überlauf holen nach.
    let count = i32::from(fc.read::<u8>("mixerRuntime")); // motorCount, erstes Feld
    assert!(count > 0, "C hat keine Motoren");
    let first = c_element(&fc, item::ESC_RPM, false, 0, 0, 0).expect("ESC_RPM");
    for _ in 0..(count - 1 - i32::from(first.dy)).rem_euclid(count) {
        c_element(&fc, item::ESC_RPM, false, 0, 0, 0);
    }

    let mut power: Option<Power> = None;
    for round in 0..3000u32 {
        set_osd(&fc, &mut cfg, |c| {
            random_osd_config(&mut Rng::new(round), c)
        });
        if round % 100 == 0 {
            // Wie `osdElementsInit`: den Filter in C auf die Bildrate der laufenden
            // Einstellung setzen, wenn Rust `Power::new` aufruft.
            unsafe { fc.func::<extern "C" fn(bool)>("osdElementsInit")(false) };
            power = Some(Power::new(cfg.get::<OsdConfig>().framerate_hz));
        }
        let power = power.as_mut().expect("Runde 0 setzt den Filter");
        let (d, v) = random_scene(&fc, &mut rng);
        let input = osd_input(&cfg, &d, &v);
        let what = format!("Runde {round}");
        for kind in 0..4u8 {
            for it in GROUP {
                compare(&fc, power, &input, it, kind, &what);
            }
        }
        // ESC_RPM und ESC_RPM_FREQ je viermal hintereinander; in C teilen sie den Zähler.
        for kind in 0..4u8 {
            compare(&fc, power, &input, item::ESC_RPM, kind, &what);
        }
        for kind in 0..4u8 {
            compare(&fc, power, &input, item::ESC_RPM_FREQ, kind, &what);
        }
    }
}

/// Gezielte Grenzfälle, jeweils gegen C.
#[test]
fn edge_cases() {
    let (fc, mut cfg) = boot_osd(|_| {});
    // Filter auf beiden Seiten mit der Bildrate der Startkonfiguration setzen
    unsafe { fc.func::<extern "C" fn(bool)>("osdElementsInit")(false) };
    let mut power = Power::new(cfg.get::<OsdConfig>().framerate_hz);
    let mut rng = Rng::new(1333);
    let mut d = random_data(&mut rng);
    d.battery.vbat_min_cell = 330;
    d.battery.vbat_max_cell = 430;
    d.battery.cell_count = 4;

    // Verbrauch: 0, 10 Prozent vom Alarm, genau am Alarm, darüber.
    // Kapazität 0, damit der Alarm aus den Einstellungen kommt.
    d.battery.capacity = 0;
    set_osd(&fc, &mut cfg, |c| c.cap_alarm = 1000);
    for mah in [0, 100, 1000, 1001] {
        d.battery.mah_drawn = mah;
        let v = scene(&fc, &mut rng, &d);
        check_group(
            &fc,
            &cfg,
            &d,
            &v,
            &mut power,
            &format!("mah {mah}, Alarm 1000"),
        );
    }

    // Kapazität gesetzt: sie ist der Alarm, Prozent- und Balkenzweig rechnen mit ihr.
    d.battery.capacity = 5000;
    for mah in [0, 2500, 5000, 6000] {
        d.battery.mah_drawn = mah;
        let v = scene(&fc, &mut rng, &d);
        check_group(
            &fc,
            &cfg,
            &d,
            &v,
            &mut power,
            &format!("mah {mah}, Kapazität 5000"),
        );
    }

    // Strom an den Formatgrenzen, auch negativ.
    d.battery.capacity = 0;
    for amperage in [-1, -999, -1000, 0, 1, 999, 1000] {
        d.battery.amperage = amperage;
        let v = scene(&fc, &mut rng, &d);
        check_group(&fc, &cfg, &d, &v, &mut power, &format!("Strom {amperage}"));
    }

    // Spannung um 10 V: ab 10 V nur eine Nachkommastelle, die Zellspannung dazu.
    d.battery.amperage = 123;
    for (voltage, cells) in [(999u16, 1u8), (1000, 1), (3996, 4), (4000, 4)] {
        d.battery.voltage = voltage;
        d.battery.cell_count = cells;
        let v = scene(&fc, &mut rng, &d);
        check_group(
            &fc,
            &cfg,
            &d,
            &v,
            &mut power,
            &format!("Spannung {voltage}, {cells} Zellen"),
        );
    }

    // Alle Akkuzustände, ohne Kapazitätsalarm: die Warnstufe kommt vom Akkuzustand.
    set_osd(&fc, &mut cfg, |c| c.cap_alarm = 0);
    for state in 0..5u8 {
        d.battery.state = state;
        let v = scene(&fc, &mut rng, &d);
        check_group(
            &fc,
            &cfg,
            &d,
            &v,
            &mut power,
            &format!("Akkuzustand {state}"),
        );
    }

    // Wattstunden knapp um 1 und an der Dezimalgrenze.
    for wh in [0.0f32, 0.999, 1.0, 1.001, 1.09, 1.1, 9.99, 10.0, 99.999] {
        scene(&fc, &mut rng, &d);
        fc.write("battery.c:wattHoursDrawn", wh);
        let v = values(&fc);
        check_group(&fc, &cfg, &d, &v, &mut power, &format!("Wh {wh:?}"));
    }
}

/// Motorindex 8: Die Arrays haben 8 Einträge, `motor_count` 9 ist ein
/// inkonsistenter Flugzustand. Der Fallback muss 0 sein, nicht 1. Kein
/// C-Vergleich, weil C mit Index 8 ausserhalb des Arrays liest.
#[test]
fn esc_rpm_index_out_of_range() {
    let cfg = test_config();
    let mut rng = Rng::new(1340);
    let mut d = random_data(&mut rng);
    d.motor_count = 9;
    // DShot-Zweig: 8 Einträge, der neunte Aufruf muss "0" zeigen.
    let mut v = Values {
        dshot_enabled: 1,
        ..Default::default()
    };
    for slot in v.dshot.iter_mut() {
        slot.rpm = 6000.0;
    }
    let input = osd_input(&cfg, &d, &v);
    let mut power = Power::new(30);
    for motor in 0..8u8 {
        let mut e = Element::new(item::ESC_RPM, 0, 0, 0);
        power.draw(&mut e, &input);
        assert_eq!(e.text.as_bytes(), b"6000", "Motor {motor}");
        assert_eq!(e.dy, motor, "Motor {motor}");
    }
    let mut e = Element::new(item::ESC_RPM, 0, 0, 0);
    power.draw(&mut e, &input);
    assert_eq!(e.text.as_bytes(), b"0", "Index 8 (DShot)");
    assert_eq!(e.dy, 8, "Index 8 (DShot)");
    // ESC-Sensor-Zweig: 100 erpm bei 2 Polen sind 10000 rpm.
    d.features |= 1 << 27;
    d.esc.motor_poles = 2;
    for slot in d.esc.motors.iter_mut() {
        slot.rpm = 100;
    }
    v.dshot_enabled = 0;
    let input = osd_input(&cfg, &d, &v);
    let mut power = Power::new(30);
    for motor in 0..8u8 {
        let mut e = Element::new(item::ESC_RPM, 0, 0, 0);
        power.draw(&mut e, &input);
        assert_eq!(e.text.as_bytes(), b"10000", "Motor {motor}");
        assert_eq!(e.dy, motor, "Motor {motor}");
    }
    let mut e = Element::new(item::ESC_RPM, 0, 0, 0);
    power.draw(&mut e, &input);
    assert_eq!(e.text.as_bytes(), b"0", "Index 8 (ESC-Sensor)");
    assert_eq!(e.dy, 8, "Index 8 (ESC-Sensor)");
}

/// F-076: Acht Motoren mit Temperatur ergeben in C 34 Zeichen; der Text endet hier nach 31.
/// Kein Vergleich mit C, das dort über den Puffer schreibt.
#[test]
fn esc_temperature_eight_motors() {
    let cfg = test_config();
    let mut rng = Rng::new(1334);
    let mut d = random_data(&mut rng);
    d.motor_count = 8;
    d.features &= !(1 << 27); // kein ESC-Sensor, also der DShot-Zweig
    let mut v = Values::default();
    for (i, dshot) in v.dshot.iter_mut().enumerate() {
        dshot.has_temperature = 1;
        dshot.temperature = 40 + i as u8;
    }
    let input = osd_input(&cfg, &d, &v);
    let mut power = Power::new(30);
    let mut e = Element::new(item::ESC_TMP, 0, 0, 0);
    power.draw(&mut e, &input);
    assert_eq!(&e.text.as_bytes()[..2], b"E\x7a", "Vorspann");
    assert_eq!(e.text.len(), 31, "Text: {:?}", e.text.as_bytes());
}

/// Ausserhalb von i32 begrenzt der Chip (`vcvt.s32.f32`), wie `as i32`; die Anzeige endet bei 99999. Der PC-Vergleichsbau liefert dort
/// etwas anderes und taugt nicht als Vorlage (in C undefiniert).
#[test]
fn overflow_saturates_like_the_chip() {
    let (fc, cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(1336);
    let mut d = random_data(&mut rng);
    d.features &= !(1 << 27); // kein ESC-Sensor, also der DShot-Zweig
    let mut v = scene(&fc, &mut rng, &d);
    v.dshot_enabled = 1;
    for (rpm, want) in [(3.0e9f32, "99999"), (1.0e19, "99999"), (f32::NAN, "0")] {
        for m in &mut v.dshot {
            m.rpm = rpm;
        }
        let input = osd_input(&cfg, &d, &v);
        let mut e = Element::new(item::ESC_RPM, 0, 20, 10);
        Power::new(30).draw(&mut e, &input);
        let text = String::from_utf8_lossy(e.text.as_bytes()).into_owned();
        assert_eq!(text.trim(), want, "{rpm:?}");
    }
}
