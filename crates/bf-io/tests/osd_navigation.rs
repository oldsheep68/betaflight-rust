// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die OSD-Elemente für GPS, Höhe und Richtung (`bf_io::osd::navigation`) mit dem C-Original.
mod common;
use common::osd::*;

use bf_config::pg::Config;
use bf_io::data::{sensors, state_flag, FlightData};
use bf_io::osd::{item, navigation, severity, symbol, Element, Input, LapTimer, Values};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{apply, random_data};

/// Die Elemente der Gruppe ohne die Rundenzeiten, die der C-Vergleichsbau nicht hat.
const GROUP: [u8; 13] = [
    item::ALTITUDE,
    item::FLIGHT_DIST,
    item::HOME_DIR,
    item::HOME_DIST,
    item::GPS_LON,
    item::GPS_LAT,
    item::GPS_SATS,
    item::GPS_SPEED,
    item::NUMERICAL_HEADING,
    item::NUMERICAL_VARIO,
    item::COMPASS_BAR,
    item::ITEM_TIMER_1,
    item::ITEM_TIMER_2,
];

/// Zeichnet `it` mit `kind` in C und in Rust und vergleicht beide Ergebnisse.
/// `blink` füllt `c_element` nicht; der Vergleich steht separat in `matches_c`.
fn compare(fc: &Fc, input: &Input, it: u8, kind: u8, what: &str) {
    let c = c_element(fc, it, false, kind, 20, 10).expect("C hat das Element");
    let mut e = Element::new(it, kind, 20, 10);
    navigation::draw(&mut e, input);
    assert_eq!(e.text, c.text, "{what}: Text Element {it} Kind {kind}");
    assert_eq!(e.attr, c.attr, "{what}: attr Element {it} Kind {kind}");
    assert_eq!(e.draw, c.draw, "{what}: draw Element {it} Kind {kind}");
    assert_eq!(
        e.rendered, c.rendered,
        "{what}: rendered Element {it} Kind {kind}"
    );
    assert_eq!(e.dx, c.dx, "{what}: dx Element {it} Kind {kind}");
    assert_eq!(e.dy, c.dy, "{what}: dy Element {it} Kind {kind}");
    assert_eq!(e.cells, c.cells, "{what}: cells Element {it} Kind {kind}");
}

/// Setzt den Flugzustand in C, würfelt die übrigen Werte und liest sie so zurück, wie C sie sieht.
fn scene(fc: &Fc, rng: &mut Rng, d: &FlightData) -> Values {
    apply(fc, d);
    random_values(fc, rng)
}

/// Vergleicht die ganze Gruppe für einen Zustand.
fn check_group(fc: &Fc, cfg: &Config, d: &FlightData, v: &Values, what: &str) {
    let input = osd_input(cfg, d, v);
    for it in GROUP {
        // GPS_LON und GPS_LAT ohne Kind 3 (Open Location Code folgt später)
        let max_kind = if it == item::GPS_LON || it == item::GPS_LAT {
            3
        } else {
            4
        };
        for kind in 0..max_kind {
            compare(fc, &input, it, kind, what);
        }
    }
}

/// 3000 zufällige Zustände, jedes Element der Gruppe mit jeder Darstellung 0 bis 3.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1334);
    let (fc, mut cfg) = boot_osd(|_| {});
    for round in 0..3000u32 {
        set_osd(&fc, &mut cfg, |c| {
            random_osd_config(&mut Rng::new(round), c)
        });
        let (d, v) = random_scene(&fc, &mut rng);
        let what = format!("Runde {round}");
        check_group(&fc, &cfg, &d, &v, &what);
        // Blinken bei den Koordinaten: C setzt die Bits beim Zeichnen, Rust meldet sie im Element.
        let input = osd_input(&cfg, &d, &v);
        for it in [item::GPS_LON, item::GPS_LAT] {
            for kind in 0..3u8 {
                c_element(&fc, it, false, kind, 20, 10);
                let mut e = Element::new(it, kind, 20, 10);
                navigation::draw(&mut e, &input);
                assert_eq!(
                    e.blink,
                    Some(c_blinks(&fc, it)),
                    "{what}: blink Element {it} Kind {kind}"
                );
            }
        }
    }
}

/// Gezielte Grenzfälle, jeweils gegen C.
#[test]
fn edge_cases() {
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(1335);
    let mut d = random_data(&mut rng);
    d.sensors |= sensors::GPS | sensors::BARO;

    // Entfernung 0 mit Fix und Startpunkt: HOME_DIR zeigt SYM_OVER_HOME, HOME_DIST den Abstand 0.
    d.state_flags = state_flag::GPS_FIX | state_flag::GPS_FIX_HOME;
    d.gps.distance_to_home = 0;
    let v = scene(&fc, &mut rng, &d);
    check_group(&fc, &cfg, &d, &v, "Entfernung 0 mit Fix");

    // Satelliten 3, 4 und um den von C gemeldeten min_sats-Wert.
    // min_sats und rescue_configured kommen aus C; num_sat setzen wir über den Flugzustand.
    d.state_flags = state_flag::GPS_FIX | state_flag::GPS_FIX_HOME;
    let v = scene(&fc, &mut rng, &d);
    let min_sats = v.min_sats;
    let rescue = v.rescue_configured;
    for num_sat in [
        3u8,
        4,
        min_sats.saturating_sub(1),
        min_sats,
        min_sats.saturating_add(1),
    ] {
        d.gps.num_sat = num_sat;
        let v = scene(&fc, &mut rng, &d);
        let input = osd_input(&cfg, &d, &v);
        for kind in 0..4u8 {
            compare(
                &fc,
                &input,
                item::GPS_SATS,
                kind,
                &format!("Sats {num_sat} min_sats {min_sats} rescue {rescue}"),
            );
        }
    }

    // Höhe genau am Alarm, bewaffnet und nicht bewaffnet.
    set_osd(&fc, &mut cfg, |c| c.alt_alarm = 100);
    for (altitude_cm, armed) in [
        (10_000i32, false),
        (10_000, true),
        (9_999, true),
        (10_001, true),
    ] {
        d.altitude_cm = altitude_cm;
        d.arming_flags = if armed { 1 } else { 0 };
        let v = scene(&fc, &mut rng, &d);
        check_group(
            &fc,
            &cfg,
            &d,
            &v,
            &format!("Höhe {altitude_cm} cm, armed {armed}"),
        );
    }

    // Zeitalarm nach 1 und 71 Minuten: eine Mikrosekunde davor und genau dann.
    for minutes in [1u16, 71] {
        set_osd(&fc, &mut cfg, |c| c.timers = [minutes << 8, 0]);
        for (us, expect_critical) in [
            (u64::from(minutes) * 60_000_000 - 1, false),
            (u64::from(minutes) * 60_000_000, true),
        ] {
            fc.set_time(us);
            let v = values(&fc);
            let input = osd_input(&cfg, &d, &v);
            for it in [item::ITEM_TIMER_1, item::ITEM_TIMER_2] {
                let c = c_element(&fc, it, false, 0, 20, 10).expect("C hat das Element");
                let mut e = Element::new(it, 0, 20, 10);
                navigation::draw(&mut e, &input);
                assert_eq!(
                    e.attr, c.attr,
                    "Alarm {minutes} min bei {us} us, Element {it}: Rust {} vs C {}",
                    e.attr, c.attr
                );
                assert_eq!(
                    e.attr == severity::CRITICAL,
                    expect_critical,
                    "Alarm {minutes} min bei {us} us, Element {it}"
                );
            }
        }
    }
}

/// F-077: Alarm nach 72 und 255 Minuten löst nie aus; C läuft hier über, Rust rechnet in 64 Bit.
/// Kein Vergleich mit C, das dort einen anderen Wert sieht.
#[test]
fn timer_alarm_over_71_minutes_never_fires() {
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(1336);
    let d = random_data(&mut rng);
    for minutes in [72u16, 255] {
        set_osd(&fc, &mut cfg, |c| c.timers = [minutes << 8, minutes << 8]);
        // Die Zeit läuft nach 71,6 Minuten über; selbst kurz davor darf nichts auslösen.
        for now_us in [0u32, 4_260_000_000, u32::MAX] {
            fc.set_time(u64::from(now_us));
            let v = values(&fc);
            let input = osd_input(&cfg, &d, &v);
            for it in [item::ITEM_TIMER_1, item::ITEM_TIMER_2] {
                let mut e = Element::new(it, 0, 0, 0);
                navigation::draw(&mut e, &input);
                assert_eq!(
                    e.attr,
                    severity::NORMAL,
                    "Alarm {minutes} min bei {now_us} us, Element {it}"
                );
            }
        }
    }
}

/// Rundenzeiten mit festen Texten; der C-Vergleichsbau hat den Rundentimer nicht.
#[test]
fn lap_times_fixed_texts() {
    let cfg = bf_oracle_fc::flight::test_config();
    let mut rng = Rng::new(1337);
    let mut d = random_data(&mut rng);
    let v = Values::default();

    // 0 ms: SYM_TOTAL_DISTANCE und "  0.00"
    let input = osd_input(&cfg, &d, &v);
    let mut e = Element::new(item::GPS_LAP_TIME_CURRENT, 0, 0, 0);
    navigation::draw(&mut e, &input);
    assert_eq!(
        e.text.as_bytes(),
        &[symbol::TOTAL_DISTANCE, b' ', b' ', b'0', b'.', b'0', b'0'],
        "0 ms"
    );

    // 12345 ms: auf 12350 gerundet, " 12.35"
    d.gps.time = 12_345;
    let mut input = osd_input(&cfg, &d, &v);
    input.lap = LapTimer {
        running: true,
        time_of_last_lap: 0,
        ..LapTimer::default()
    };
    let mut e = Element::new(item::GPS_LAP_TIME_CURRENT, 0, 0, 0);
    navigation::draw(&mut e, &input);
    assert_eq!(
        e.text.as_bytes(),
        &[symbol::TOTAL_DISTANCE, b' ', b'1', b'2', b'.', b'3', b'5'],
        "12345 ms"
    );

    // 12344 ms: auf 12349 gerundet, " 12.34"
    d.gps.time = 12_344;
    let mut input = osd_input(&cfg, &d, &v);
    input.lap = LapTimer {
        running: true,
        time_of_last_lap: 0,
        ..LapTimer::default()
    };
    let mut e = Element::new(item::GPS_LAP_TIME_CURRENT, 0, 0, 0);
    navigation::draw(&mut e, &input);
    assert_eq!(
        e.text.as_bytes(),
        &[symbol::TOTAL_DISTANCE, b' ', b'1', b'2', b'.', b'3', b'4'],
        "12344 ms"
    );

    // Vorherige Runde und beste drei Runden.
    let mut input = osd_input(&cfg, &d, &v);
    input.lap = LapTimer {
        previous_lap: 12_345,
        best3: 60_000,
        ..LapTimer::default()
    };
    let mut e = Element::new(item::GPS_LAP_TIME_PREVIOUS, 0, 0, 0);
    navigation::draw(&mut e, &input);
    assert_eq!(
        e.text.as_bytes(),
        &[symbol::PREV_LAP_TIME, b' ', b'1', b'2', b'.', b'3', b'5'],
        "previous 12345 ms"
    );
    let mut e = Element::new(item::GPS_LAP_TIME_BEST3, 0, 0, 0);
    navigation::draw(&mut e, &input);
    assert_eq!(
        e.text.as_bytes(),
        &[symbol::CHECKERED_FLAG, b' ', b'6', b'0', b'.', b'0', b'0'],
        "best3 60000 ms"
    );

    // Laufende Runde: gps.time - time_of_last_lap
    d.gps.time = 100_000;
    let mut input = osd_input(&cfg, &d, &v);
    input.lap = LapTimer {
        running: true,
        time_of_last_lap: 90_000,
        ..LapTimer::default()
    };
    let mut e = Element::new(item::GPS_LAP_TIME_CURRENT, 0, 0, 0);
    navigation::draw(&mut e, &input);
    assert_eq!(
        e.text.as_bytes(),
        &[symbol::TOTAL_DISTANCE, b' ', b'1', b'0', b'.', b'0', b'0'],
        "laufende Runde 10000 ms"
    );
}

/// Richtung und Entfernung zum Ziel bei laufender Uhr statt zum Startpunkt.
/// Der C-Vergleichsbau hat den Rundentimer nicht, daher ohne C.
#[test]
fn lap_timer_overrides_home() {
    let cfg = bf_oracle_fc::flight::test_config();
    let mut rng = Rng::new(1338);
    let mut d = random_data(&mut rng);
    d.state_flags = state_flag::GPS_FIX | state_flag::GPS_FIX_HOME;
    d.gps.distance_to_home = 100; // m
    d.gps.direction_to_home = 900; // 90 Grad in 0,1 Grad
    d.attitude[2] = 0; // Yaw 0
    let v = Values::default();

    let mut input = osd_input(&cfg, &d, &v);
    input.lap = LapTimer {
        running: true,
        dir_to_point: 18_000,    // 180 Grad in 0,01 Grad
        dist_to_point_cm: 5_000, // 50 m
        ..LapTimer::default()
    };

    // Richtung: lrintf(18000 * 0.1) = 1800 (0,1 Grad), (1800 - 0) / 10 = 180 Grad
    let mut e = Element::new(item::HOME_DIR, 0, 0, 0);
    navigation::draw(&mut e, &input);
    let expected_symbol = bf_io::osd::format::direction_symbol(180);
    assert_eq!(
        e.text.as_bytes(),
        &[expected_symbol],
        "Richtung zum Ziel statt Startpunkt"
    );

    // Entfernung: lrintf(5000 * 0.01) = 50 m statt 100 m
    let mut e = Element::new(item::HOME_DIST, 0, 0, 0);
    navigation::draw(&mut e, &input);
    assert_eq!(e.text.as_bytes()[0], symbol::HOMEFLAG, "Homflag voran");
    assert!(
        e.text.as_bytes().contains(&symbol::M),
        "Meter-Symbol dabei: {:?}",
        e.text.as_bytes()
    );
}

/// Höhe über 2^24 cm: C geht über `lrintf((float)altitude_cm)` (`getEstimatedAltitudeCm`),
/// die Float-Korrektur kann die Anzeige um 0,1 m verändern.
#[test]
fn altitude_above_2_pow_24() {
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(1340);
    let mut d = random_data(&mut rng);
    d.sensors |= sensors::BARO;
    d.state_flags = state_flag::GPS_FIX | state_flag::GPS_FIX_HOME;
    set_osd(&fc, &mut cfg, |c| c.units = 1); // metrisch
                                             // Die 1 cm Float-Rundung kippt nur an genauen .5-Grenzen des skalierten Werts
                                             // (16777235 / 10 = 1677723.5, X ungerade, C rundet auf das gerade Nachbarwert).
    for altitude_cm in [16_777_235i32, -16_777_235] {
        d.altitude_cm = altitude_cm;
        let v = scene(&fc, &mut rng, &d);
        let input = osd_input(&cfg, &d, &v);
        for kind in [0u8, 1] {
            compare(
                &fc,
                &input,
                item::ALTITUDE,
                kind,
                &format!("Höhe {altitude_cm} cm"),
            );
        }
    }
}

/// Timer-Quellen und Präzisionen außerhalb der Zufallsbereiche: Default-Zweige gegen C.
#[test]
fn timer_unknown_sources_and_precisions() {
    let (fc, mut cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(1341);
    let d = random_data(&mut rng);
    fc.set_time(90_000_000);
    let _ = scene(&fc, &mut rng, &d);
    let v = values(&fc);
    for src in [5u16, 6, 15] {
        for prec in [3u16, 4, 15] {
            set_osd(&fc, &mut cfg, |c| {
                c.timers = [src | (prec << 4), src | (prec << 4)]
            });
            let input = osd_input(&cfg, &d, &v);
            for it in [item::ITEM_TIMER_1, item::ITEM_TIMER_2] {
                compare(
                    &fc,
                    &input,
                    it,
                    0,
                    &format!("Quelle {src} Präzision {prec}"),
                );
            }
        }
    }
}

/// Negative Heimrichtung und negativer Yaw: DECIDEGREES_TO_DEGREES und die
/// Richtungs-Symbole gegen C (Zufall erzeugt nur Werte 0..3599).
#[test]
fn negative_direction_and_yaw() {
    let (fc, cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(1342);
    let mut d = random_data(&mut rng);
    d.state_flags = state_flag::GPS_FIX | state_flag::GPS_FIX_HOME;
    d.gps.distance_to_home = 100;
    for (direction, yaw) in [
        (-900i16, 0i16),
        (0, -900),
        (-3599, 3599),
        (3599, -3599),
        (-1, -1),
    ] {
        d.gps.direction_to_home = direction;
        d.attitude[2] = yaw;
        let v = scene(&fc, &mut rng, &d);
        let input = osd_input(&cfg, &d, &v);
        compare(
            &fc,
            &input,
            item::HOME_DIR,
            0,
            &format!("Richtung {direction} Yaw {yaw}"),
        );
        compare(
            &fc,
            &input,
            item::NUMERICAL_HEADING,
            0,
            &format!("Yaw {yaw}"),
        );
        compare(&fc, &input, item::COMPASS_BAR, 0, &format!("Yaw {yaw}"));
    }
}
