// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die OSD-Elemente für Namen, Betriebsart und einfache Texte
//! (`bf_io::osd::labels`) mit dem C-Original.
mod common;
use common::osd::*;

use bf_config::gen_pg::OsdConfig;
use bf_config::pg::Config;
use bf_io::data::{flight_mode, FlightData};
use bf_io::osd::labels::{background, clock, draw};
use bf_io::osd::{item, Clock, Element, Input, Text, Values};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};
use common::{apply, random_data};

/// Die Elemente der Gruppe, die der C-Vergleichsbau hat. `CORE_TEMPERATURE` fehlt dort
/// (`USE_ADC_INTERNAL` ist aus) und ist im Test `core_temperature_fixed` ohne C geprüft.
const GROUP: [u8; 24] = [
    item::CUSTOM_MSG0,
    item::CUSTOM_MSG1,
    item::CUSTOM_MSG2,
    item::CUSTOM_MSG3,
    item::ADJUSTMENT_RANGE,
    item::BATTERY_PROFILE_NAME,
    item::TOTAL_FLIGHTS,
    item::RATE_PROFILE_NAME,
    item::PID_PROFILE_NAME,
    item::PROFILE_NAME,
    item::DEBUG,
    item::DEBUG2,
    item::DISARMED,
    item::FLYMODE,
    item::READY_MODE,
    item::POS_HOLD_READY,
    item::LOG_STATUS,
    item::PIDRATE_PROFILE,
    item::ROLL_PIDS,
    item::PITCH_PIDS,
    item::YAW_PIDS,
    item::THROTTLE_POS,
    item::AUX_VALUE,
    item::RTC_DATETIME,
];

/// Elemente mit Hintergrundfunktion. C: `osdElementBackgroundFunction`
const BACKGROUND: [u8; 2] = [item::CRAFT_NAME, item::PILOT_NAME];

/// C: `dateTime_t` (src/main/common/time.h) für den direkten Aufruf von `rtcGetDateTime`.
#[repr(C)]
#[derive(Default)]
struct DateTime {
    year: u16,
    month: u8,
    day: u8,
    hours: u8,
    minutes: u8,
    seconds: u8,
    _pad: u8,
    millis: u16,
}

/// Die UTC-Zeit, wie C sie sieht; `None`, wenn die Uhr nicht steht.
fn utc_now(fc: &Fc) -> Option<DateTime> {
    let mut dt = DateTime::default();
    // SAFETY: Signatur aus common/time.h; `DateTime` entspricht `dateTime_t`.
    let ok = unsafe { fc.func::<extern "C" fn(*mut DateTime) -> bool>("rtcGetDateTime")(&mut dt) };
    ok.then_some(dt)
}

/// C: `rtcIsDateTimeValid` (src/main/common/time.c:125)
fn valid_date(t: &DateTime) -> bool {
    t.year >= 2000
        && (1..=12).contains(&t.month)
        && (1..=31).contains(&t.day)
        && t.hours <= 23
        && t.minutes <= 59
        && t.seconds <= 59
        && t.millis <= 999
}

/// `true`, wenn C für die Uhr mit `kind` 0 und 3 genau die Felder formatiert, die in
/// `Values.clock` stehen. C formatiert dort über `dateTimeFormatLocalShort` die UTC-Zeit,
/// in `Values.clock` steht die Ortszeit nach `dateTimeUTCToLocal`. Beide Wege gehen in C
/// durch 32-Bit-Rechnung, die ab 2038 überläuft und im Roundtrip das Vorzeichen verliert
/// (C-Fund, siehe `clock_fixed_times`). Außerhalb dieser Zone ist die C-Ausgabe aus
/// `Values.clock` nicht ableitbar; verglichen werden dort nur `kind` 1 und 2, die immer
/// die Ortszeit zeigen und deshalb überall übereinstimmen.
fn clock_zone(fc: &Fc, clock: &Clock) -> bool {
    let Some(utc) = utc_now(fc) else {
        // Uhr nicht gestellt: beide Seiten bleiben leer
        return true;
    };
    valid_date(&utc)
        && utc.year == clock.year
        && utc.month == clock.month
        && utc.day == clock.day
        && utc.hours == clock.hours
        && utc.minutes == clock.minutes
        && utc.seconds == clock.seconds
}

/// Zeichnet `it` mit `kind` in C und in Rust und vergleicht beide Ergebnisse.
/// `zone`: siehe [`clock_zone`]; außerhalb der Zone wird die Uhr mit `kind` 0 und 3
/// nicht gegen C verglichen.
fn compare(fc: &Fc, input: &Input, it: u8, kind: u8, zone: bool, what: &str) {
    if it == item::RTC_DATETIME && !matches!(kind, 1 | 2) && !zone {
        return;
    }
    let c = c_element(fc, it, false, kind, 20, 10).expect("C hat das Element");
    let mut e = Element::new(it, kind, 20, 10);
    draw(&mut e, input);
    assert_eq!(e, c, "{what}: Element {it} Kind {kind}");
}

/// Zeichnet den Hintergrund `it` in C und in Rust und vergleicht beide Ergebnisse.
fn compare_background(fc: &Fc, input: &Input, it: u8, kind: u8, what: &str) {
    let c = c_element(fc, it, true, kind, 20, 10).expect("C hat den Hintergrund");
    let mut e = Element::new(it, kind, 20, 10);
    background(&mut e, input);
    assert_eq!(e, c, "{what}: Hintergrund {it} Kind {kind}");
}

/// Setzt den Flugzustand in C, würfelt die übrigen Werte und liest sie so zurück, wie C sie sieht.
fn scene(fc: &Fc, rng: &mut Rng, d: &FlightData) -> Values {
    apply(fc, d);
    random_values(fc, rng)
}

/// 2000 zufällige Zustände, jedes Element der Gruppe mit jeder Darstellung 0 bis 3;
/// vor je 20 Runden neue Namen, Meldungen und OSD-Profilnamen.
#[test]
fn matches_c() {
    let mut rng = Rng::new(1340);
    let (fc, mut cfg) = boot_osd(|_| {});
    for round in 0..2000u32 {
        if round % 20 == 0 {
            let craft = random_name::<17>(&mut rng);
            let pilot = random_name::<17>(&mut rng);
            let mut message = [0u8; 68];
            let mut profile = [0u8; 51];
            for piece in message.chunks_mut(17) {
                piece.copy_from_slice(&random_name::<17>(&mut rng));
            }
            for piece in profile.chunks_mut(17) {
                piece.copy_from_slice(&random_name::<17>(&mut rng));
            }
            set_pilot(&fc, &mut cfg, |p| {
                p.craftName = craft;
                p.pilotName = pilot;
                p.message = message;
            });
            set_osd(&fc, &mut cfg, |c| c.profile = profile);
        }
        set_osd(&fc, &mut cfg, |c| {
            random_osd_config(&mut Rng::new(round), c)
        });
        let mut d = random_data(&mut rng);
        // Der C-Vergleichsbau hat den Chirp-Zweig von FLYMODE nicht (kein USE_CHIRP),
        // Rust behält ihn. Damit beide Seiten denselben Zweig nehmen, ist das Flag hier
        // aus; die Chirp-Texte sind im Test `chirp_fixed` ohne C geprüft.
        d.flight_mode_flags &= !flight_mode::CHIRP;
        apply(&fc, &d);
        let v = random_values(&fc, &mut rng);
        let input = osd_input(&cfg, &d, &v);
        let zone = clock_zone(&fc, &v.clock);
        let what = format!("Runde {round}");
        for it in GROUP {
            for kind in 0..4u8 {
                compare(&fc, &input, it, kind, zone, &what);
            }
        }
        for it in BACKGROUND {
            for kind in 0..4u8 {
                compare_background(&fc, &input, it, kind, &what);
            }
        }
    }
}

/// FLYMODE: jede Betriebsart einzeln, mehrere zugleich, keine; mit und ohne Airmode;
/// Acro-Trainer. Chirp ist hier nicht dabei (siehe `matches_c` und `chirp_fixed`).
#[test]
fn flymode_modes() {
    let (fc, cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(1341);
    let mut d = random_data(&mut rng);
    d.boxes = 0;
    d.airmode = 0;

    // Zeichnet FLYMODE in C und Rust für den aktuellen Zustand und vergleicht.
    let mut check = |data: &FlightData, what: &str| {
        let v = scene(&fc, &mut rng, data);
        let input = osd_input(&cfg, data, &v);
        for kind in 0..4u8 {
            compare(&fc, &input, item::FLYMODE, kind, true, what);
        }
    };

    // Jede Betriebsart, die FLYMODE auswertet, einzeln.
    for (mode, name) in [
        (flight_mode::FAILSAFE, "Failsafe"),
        (flight_mode::GPS_RESCUE, "Rescue"),
        (flight_mode::HEADFREE, "Headfree"),
        (flight_mode::PASSTHRU, "Passthru"),
        (flight_mode::POS_HOLD, "PosHold"),
        (flight_mode::ALT_HOLD, "AltHold"),
        (flight_mode::ANGLE, "Angle"),
        (flight_mode::HORIZON, "Horizon"),
    ] {
        d.flight_mode_flags = mode;
        check(&d, name);
    }

    // Mehrere zugleich: die Reihenfolge in C gibt den Vorrang vor.
    d.flight_mode_flags = flight_mode::FAILSAFE
        | flight_mode::GPS_RESCUE
        | flight_mode::HEADFREE
        | flight_mode::PASSTHRU
        | flight_mode::POS_HOLD
        | flight_mode::ALT_HOLD
        | flight_mode::ANGLE
        | flight_mode::HORIZON;
    check(&d, "alle zugleich");
    d.flight_mode_flags &= !flight_mode::FAILSAFE;
    check(&d, "alle ohne Failsafe");
    d.flight_mode_flags &= !flight_mode::GPS_RESCUE;
    check(&d, "alle ohne Failsafe und Rescue");

    // Keine Betriebsart: ACRO, mit Airmode AIR.
    d.flight_mode_flags = 0;
    d.airmode = 0;
    check(&d, "keine, ohne Airmode");
    d.airmode = 1;
    check(&d, "keine, mit Airmode");

    // Acro-Trainer schlägt Airmode, eine Betriebsart schlägt beides.
    d.boxes = 1 << 41; // BOXACROTRAINER
    d.airmode = 0;
    check(&d, "Acro-Trainer");
    d.airmode = 1;
    check(&d, "Acro-Trainer mit Airmode");
    d.flight_mode_flags = flight_mode::ANGLE;
    check(&d, "Angle mit Acro-Trainer und Airmode");
    d.boxes = 0;
    check(&d, "Angle mit Airmode");
}

/// Chirp-Texte ohne C: Der C-Vergleichsbau hat den Chirp-Zweig nicht (kein USE_CHIRP).
/// C: src/main/osd/osd_elements.c:1194
#[test]
fn chirp_fixed() {
    let cfg = test_config();
    let mut rng = Rng::new(1342);
    let mut d = random_data(&mut rng);
    d.flight_mode_flags = flight_mode::CHIRP;
    d.boxes = 0;
    d.airmode = 0;
    let mut v = Values::default();

    let check = |v: &Values, expected: &[u8], what: &str| {
        let input = osd_input(&cfg, &d, v);
        let mut e = Element::new(item::FLYMODE, 0, 20, 10);
        draw(&mut e, &input);
        assert_eq!(e.text.as_bytes(), expected, "{what}");
    };

    // Eine Wiederholung (auch null): laufend zeigt CHIR, fertig den Achsenbuchstaben mit FIN.
    v.chirp_repeat = 1;
    v.chirp_finished = 0;
    check(&v, b"CHIR", "eine Wiederholung, laufend");
    v.chirp_repeat = 0;
    check(&v, b"CHIR", "keine Wiederholung, laufend");
    v.chirp_repeat = 1;
    v.chirp_finished = 1;
    v.chirp_axis = 0;
    check(&v, b"RFIN", "eine Wiederholung, fertig, Achse R");

    // Drei Wiederholungen: laufend Achse mit Stand, fertig mit FIN.
    v.chirp_repeat = 3;
    v.chirp_finished = 0;
    v.chirp_series_finished = 0;
    v.chirp_current = 1;
    v.chirp_axis = 1;
    check(&v, b"P1/3", "drei Wiederholungen, laufend, Achse P");
    v.chirp_series_finished = 1;
    v.chirp_axis = 2;
    check(&v, b"YFIN", "drei Wiederholungen, Serie fertig, Achse Y");
}

/// Kerntemperatur ohne C: Der C-Vergleichsbau hat das Element nicht (kein USE_ADC_INTERNAL).
/// C: src/main/osd/osd_elements.c:937
#[test]
fn core_temperature_fixed() {
    let mut cfg = test_config();
    let mut rng = Rng::new(1343);
    let d = random_data(&mut rng);
    let v = Values {
        core_temperature: 45,
        ..Values::default()
    };

    let check = |cfg: &Config, expected: &[u8], what: &str| {
        let input = osd_input(cfg, &d, &v);
        let mut e = Element::new(item::CORE_TEMPERATURE, 0, 20, 10);
        draw(&mut e, &input);
        assert_eq!(e.text.as_bytes(), expected, "{what}");
    };

    cfg.get_mut::<OsdConfig>().units = 1; // metrisch
    check(&cfg, b"C\x7a 45\x0e", "45 Grad Celsius");
    cfg.get_mut::<OsdConfig>().units = 0; // britisch-amerikanisch
    check(&cfg, b"C\x7a113\x0d", "45 Grad Celsius in Fahrenheit");
}

/// Zweige ohne C, die der C-Vergleichsbau in diesem Aufbau nicht erreicht:
/// `posHoldReady()` ist dort immer falsch und die Blackbox nicht bereit.
#[test]
fn fixed_branches_without_c() {
    let cfg = test_config();
    let mut rng = Rng::new(1344);
    let mut d = random_data(&mut rng);
    let mut v = Values::default();

    let check = |d: &FlightData, v: &Values, it: u8, expected: &[u8], what: &str| {
        let input = osd_input(&cfg, d, v);
        let mut e = Element::new(it, 0, 20, 10);
        draw(&mut e, &input);
        assert_eq!(e.text.as_bytes(), expected, "{what}");
    };

    // POS_HOLD_READY: bereit zeigt den Text, sonst nichts.
    v.pos_hold_ready = 1;
    check(&d, &v, item::POS_HOLD_READY, b"POSH RDY", "PosHold bereit");
    v.pos_hold_ready = 0;
    check(&d, &v, item::POS_HOLD_READY, b"", "PosHold nicht bereit");

    // LOG_STATUS: Schalter aus bleibt leer; an zeigt Symbol mit Zustand.
    d.boxes = 0;
    check(&d, &v, item::LOG_STATUS, b"", "Log-Schalter aus");
    d.boxes = 1 << 23; // BOXBLACKBOX
    v.log_working = 0;
    check(&d, &v, item::LOG_STATUS, b"\x10!", "Blackbox nicht bereit");
    v.log_working = 1;
    v.log_full = 1;
    check(&d, &v, item::LOG_STATUS, b"\x10>", "Blackbox voll");
    v.log_full = 0;
    v.log_number = 7;
    check(&d, &v, item::LOG_STATUS, b"\x107", "Blackbox mit Lognummer");
    v.log_number = -1;
    check(&d, &v, item::LOG_STATUS, b"\x10", "Blackbox ohne Lognummer");
}

/// Uhr mit festen Zeiten gegen C. Mit `us` 0 ist der Roundtrip in C die Identität, solange
/// die 32-Bit-Rechnung nicht überläuft; mit laufender Uhr (`us` über 0) rechnet C ab 2038
/// abweichend (C-Fund, siehe `clock_zone`). Verglichen wird, was vergleichbar ist: `kind` 1
/// und 2 immer, `kind` 0 und 3 in der Zone aus [`clock_zone`].
#[test]
fn clock_fixed_times() {
    let (fc, cfg) = boot_osd(|_| {});
    let mut rng = Rng::new(1345);
    let d = random_data(&mut rng); // die Uhr liest den Flugzustand nicht
                                   // (Sekunden seit 1970, µs seit Start)
    for (secs, us) in [
        (946_598_400i64, 0u64), // 1999-12-31: vor dem Referenzjahr, C zeigt Standarddatum
        (946_684_800, 0),       // 2000-01-01: Referenzjahr der C-Rechnung
        (1_460_000_000, 0),     // 2016
        (1_582_934_400, 0),     // 2020-02-29: Schalttag
        (2_147_483_647, 0),     // 2038-01-19 03:14:07: letzte Sekunde vor dem i32-Überlauf
        (2_147_483_648, 0),     // darüber; mit us 0 bleibt der Roundtrip in C identisch
        (3_094_168_447, 0),     // 2068-01-19 03:14:07: letzte sichere Sekunde
        (3_094_168_448, 0),     // darüber läuft die 32-Bit-Rechnung in C über
        (4_070_000_000, 0),     // 2099
        (1_600_000_000, 123_456_789), // 2020 mit laufender Uhr
        (2_200_000_000, 123_456_789), // 2039 mit laufender Uhr: C rechnet hier abweichend
    ] {
        fc.set_time(us);
        fc.write("time.c:started", secs * 1000);
        let v = values(&fc);
        let input = osd_input(&cfg, &d, &v);
        let zone = clock_zone(&fc, &v.clock);
        let what = format!("Uhr {secs}s + {us}µs");
        for kind in 0..4u8 {
            compare(&fc, &input, item::RTC_DATETIME, kind, zone, &what);
        }
    }

    // Uhr nicht gestellt: `clock` meldet false und schreibt nichts, C bleibt leer.
    fc.set_time(0);
    fc.write("time.c:started", 0i64);
    let v = values(&fc);
    assert_eq!(v.clock.valid, 0, "Uhr sollte nicht gestellt sein");
    let mut t = Text::new();
    assert!(!clock(&mut t, &v.clock, 0), "clock meldet false");
    assert!(t.is_empty(), "clock schreibt nichts");
    let input = osd_input(&cfg, &d, &v);
    for kind in 0..4u8 {
        compare(
            &fc,
            &input,
            item::RTC_DATETIME,
            kind,
            true,
            "Uhr nicht gestellt",
        );
    }

    // Gestellte Uhr: `clock` meldet true.
    fc.write("time.c:started", 1_460_000_000i64 * 1000);
    let v = values(&fc);
    let mut t = Text::new();
    assert!(clock(&mut t, &v.clock, 2), "clock meldet true");
    assert!(!t.is_empty(), "clock schreibt die Zeit");
}
