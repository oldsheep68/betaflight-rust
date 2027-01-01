// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::TimeConfig;
use bf_io::date_time::{
    format, format_local, format_local_short, from_persistent, DateTime, Rtc, Text,
};
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

/// `dateTime_t` aus C: Jahr und Millisekunden little-endian, ein Füllbyte
/// vor den Millisekunden. C: src/main/common/time.h:69
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct CDateTime {
    year: u16,
    month: u8,
    day: u8,
    hours: u8,
    minutes: u8,
    seconds: u8,
    _fill: u8,
    millis: u16,
}

/// Dieselben Felder als Tupel, zum Vergleich mit C.
fn fields(c: &CDateTime) -> (u16, u8, u8, u8, u8, u8, u16) {
    (
        c.year, c.month, c.day, c.hours, c.minutes, c.seconds, c.millis,
    )
}

/// Die Felder eines Rust-`DateTime` als dasselbe Tupel.
fn rust_fields(dt: &DateTime) -> (u16, u8, u8, u8, u8, u8, u16) {
    (
        dt.year, dt.month, dt.day, dt.hours, dt.minutes, dt.seconds, dt.millis,
    )
}

/// Ein Rust-`DateTime` als C-Struktur.
fn c_dt(dt: &DateTime) -> CDateTime {
    CDateTime {
        year: dt.year,
        month: dt.month,
        day: dt.day,
        hours: dt.hours,
        minutes: dt.minutes,
        seconds: dt.seconds,
        _fill: 0,
        millis: dt.millis,
    }
}

/// Text, den C in `buf` geschrieben hat (bis zum NUL-Byte).
fn c_text(buf: &[u8]) -> &[u8] {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    &buf[..end]
}

/// Vergleicht den Rust-Text mit dem aus C. Bei F-086 (lange Form, Zone
/// -59..=-1) unterscheiden sie sich nur im Vorzeichen sechs Bytes vor dem
/// Ende: C leitet es aus den ganzen Stunden ab und zeigt '+', Rust nach
/// C-FIX(F-086) aus den Minuten und zeigt '-'.
fn assert_text(rust: &Text, c: &[u8], offset: i16, short: bool, what: &str) {
    let rust = rust.as_str().as_bytes();
    if !short && (-59..=-1).contains(&offset) {
        assert_eq!(rust.len(), c.len(), "{what}: Länge");
        let n = c.len();
        assert!(n >= 6, "{what}: C-Text zu kurz für die Zone");
        common::assert_bytes(&rust[..n - 6], &c[..n - 6], what);
        common::assert_bytes(&rust[n - 5..], &c[n - 5..], what);
        assert_eq!(c[n - 6], b'+', "{what}: C Vorzeichen (F-086)");
        assert_eq!(rust[n - 6], b'-', "{what}: Rust Vorzeichen (C-FIX(F-086))");
    } else {
        common::assert_bytes(rust, c, what);
    }
}

/// Zufälliges Datum: meist im gültigen Bereich, je Feld mit eigener
/// Chance daneben. `valid_month` erzwingt einen Monat 1..=12, denn C liest
/// sonst in `dateTimeToRtcTime` neben der Tabelle `days` (F-079).
fn random_datetime(rng: &mut Rng, valid_month: bool) -> DateTime {
    let year = if rng.next_u32().is_multiple_of(8) {
        rng.next_u32() as u16
    } else {
        1995 + (rng.next_u32() % 51) as u16
    };
    let month = if !valid_month && rng.next_u32().is_multiple_of(8) {
        if rng.next_u32().is_multiple_of(2) {
            0u8
        } else {
            13u8 + (rng.next_u32() % 243) as u8
        }
    } else {
        1 + (rng.next_u32() % 12) as u8
    };
    let day = if rng.next_u32().is_multiple_of(8) {
        if rng.next_u32().is_multiple_of(2) {
            0u8
        } else {
            32u8 + (rng.next_u32() % 224) as u8
        }
    } else {
        1 + (rng.next_u32() % 31) as u8
    };
    let hours = if rng.next_u32().is_multiple_of(8) {
        24u8 + (rng.next_u32() % 232) as u8
    } else {
        (rng.next_u32() % 24) as u8
    };
    let minutes = if rng.next_u32().is_multiple_of(8) {
        60u8 + (rng.next_u32() % 196) as u8
    } else {
        (rng.next_u32() % 60) as u8
    };
    let seconds = if rng.next_u32().is_multiple_of(8) {
        60u8 + (rng.next_u32() % 196) as u8
    } else {
        (rng.next_u32() % 60) as u8
    };
    let millis = if rng.next_u32().is_multiple_of(8) {
        1000u16 + (rng.next_u32() % 64536) as u16
    } else {
        (rng.next_u32() % 1000) as u16
    };
    DateTime {
        year,
        month,
        day,
        hours,
        minutes,
        seconds,
        millis,
    }
}

/// Alle Tage von 2000-01-01 bis 2037-12-31, unabhängig vom geprüften Code gezählt.
fn days_2000_bis_2037() -> Vec<(u16, u8, u8)> {
    fn leap(y: u16) -> bool {
        y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400))
    }
    fn dim(y: u16, m: u8) -> u8 {
        match m {
            2 if leap(y) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }
    let mut out = Vec::new();
    let (mut y, mut m, mut d) = (2000u16, 1u8, 1u8);
    while (y, m, d) <= (2037, 12, 31) {
        out.push((y, m, d));
        d += 1;
        if d > dim(y, m) {
            d = 1;
            m += 1;
            if m > 12 {
                m = 1;
                y += 1;
            }
        }
    }
    out
}

/// `to_rtc`, `from_rtc` und `with_offset` gegen `dateTimeToRtcTime`,
/// `rtcTimeToDateTime` und `dateTimeWithOffset`: jeder Tag von 2000-01-01
/// bis 2037-12-31, dazu 20000 zufällige Zeiten von 1970 bis 2038.
#[test]
fn umrechnung_gegen_c() {
    let fc = Fc::full();
    // SAFETY: Signaturen aus src/main/common/time.c:69,81,136.
    let c_to_rtc =
        unsafe { fc.func::<extern "C" fn(*const CDateTime) -> i64>("time.c:dateTimeToRtcTime") };
    let c_from_rtc =
        unsafe { fc.func::<extern "C" fn(*mut CDateTime, i64)>("time.c:rtcTimeToDateTime") };
    let c_with_offset = unsafe {
        fc.func::<extern "C" fn(*mut CDateTime, *const CDateTime, i16)>("time.c:dateTimeWithOffset")
    };
    assert_eq!(size_of::<CDateTime>(), 10, "Aufbau wie dateTime_t");

    // Jeder Tag, morgens und spät abends
    for &(y, m, d) in &days_2000_bis_2037() {
        for (hours, minutes, seconds, millis) in [(0, 0, 0, 0), (23, 59, 59, 999)] {
            let dt = DateTime {
                year: y,
                month: m,
                day: d,
                hours,
                minutes,
                seconds,
                millis,
            };
            let what = format!("{dt:?}");
            let rust_t = dt.to_rtc().expect("Monat ist gültig");
            assert_eq!(rust_t, c_to_rtc(&c_dt(&dt)), "{what}: to_rtc");
            let back = DateTime::from_rtc(rust_t);
            assert_eq!(back, dt, "{what}: Hin und zurück");
            let mut c = CDateTime::default();
            c_from_rtc(&mut c, rust_t);
            assert_eq!(fields(&c), rust_fields(&back), "{what}: from_rtc");
        }
    }

    // 20000 zufällige Zeiten von 1970 bis 2038, auch vor 2000
    let end_secs = 2_145_916_800u64; // 2038-01-01T00:00:00
    let mut rng = Rng::new(22);
    for round in 0..20_000 {
        let secs = ((u64::from(rng.next_u32()) * end_secs) >> 32) as i64;
        let t = secs * 1000 + i64::from(rng.next_u32() % 1000);
        let dt = DateTime::from_rtc(t);
        let mut c = CDateTime::default();
        c_from_rtc(&mut c, t);
        assert_eq!(fields(&c), rust_fields(&dt), "Runde {round}: from_rtc({t})");
        // from_rtc liefert immer einen Monat 1..=12, also ist to_rtc definiert
        let back = dt.to_rtc().expect("Monat aus from_rtc ist 1..=12");
        assert_eq!(
            back,
            c_to_rtc(&c_dt(&dt)),
            "Runde {round}: to_rtc zu {dt:?}"
        );
        // Zeitzone dazu
        let offset = (rng.next_u32() % 1561) as i16 - 780;
        let shifted = dt.with_offset(offset);
        let mut c_out = CDateTime::default();
        c_with_offset(&mut c_out, &c_dt(&dt), offset);
        assert_eq!(
            fields(&c_out),
            rust_fields(&shifted),
            "Runde {round}: with_offset({dt:?}, {offset})"
        );
    }
}

/// `is_valid` gegen `rtcIsDateTimeValid`: je Feld die Grenze und ihre
/// beiden Nachbarn.
#[test]
fn gueltigkeit_gegen_c() {
    let fc = Fc::full();
    // SAFETY: Signatur aus src/main/common/time.c:125.
    let c_valid =
        unsafe { fc.func::<extern "C" fn(*const CDateTime) -> bool>("time.c:rtcIsDateTimeValid") };
    let base = DateTime {
        year: 2026,
        month: 6,
        day: 15,
        hours: 12,
        minutes: 30,
        seconds: 45,
        millis: 678,
    };
    let check = |dt: &DateTime| {
        assert_eq!(dt.is_valid(), c_valid(&c_dt(dt)), "is_valid({dt:?})");
    };
    check(&base);
    for year in [0, 1999, 2000, 2001, 65535] {
        check(&DateTime { year, ..base });
    }
    for month in [0, 1, 2, 11, 12, 13, 255] {
        check(&DateTime { month, ..base });
    }
    for day in [0, 1, 2, 30, 31, 32, 255] {
        check(&DateTime { day, ..base });
    }
    for hours in [22, 23, 24, 255] {
        check(&DateTime { hours, ..base });
    }
    for minutes in [58, 59, 60, 255] {
        check(&DateTime { minutes, ..base });
    }
    for seconds in [58, 59, 60, 255] {
        check(&DateTime { seconds, ..base });
    }
    for millis in [998, 999, 1000, 65535] {
        check(&DateTime { millis, ..base });
    }
    // Alles ungültig gleichzeitig
    check(&DateTime {
        year: 0,
        month: 0,
        day: 0,
        hours: 255,
        minutes: 255,
        seconds: 255,
        millis: 65535,
    });
}

/// Ruhelage und ungültiger Monat: `to_rtc` ist `None`, weil C dort neben
/// der Tabelle `days` liest (F-079); `with_offset` liefert dann `NONE`.
#[test]
fn none_und_ungueltiger_monat() {
    assert_eq!(rust_fields(&DateTime::NONE), (0, 1, 1, 0, 0, 0, 0));
    assert!(!DateTime::NONE.is_valid());
    for month in [0u8, 13, 255] {
        let dt = DateTime {
            month,
            ..DateTime::NONE
        };
        assert!(dt.to_rtc().is_none(), "Monat {month}");
        assert_eq!(dt.with_offset(90), DateTime::NONE, "Monat {month}");
    }
    // Gültiger Monat bleibt definiert, auch mit anderen ungültigen Feldern
    let dt = DateTime {
        year: 1999,
        month: 2,
        day: 30,
        hours: 25,
        minutes: 60,
        seconds: 60,
        millis: 1000,
    };
    assert!(dt.to_rtc().is_some());
}

/// `format` gegen `dateTimeFormat`: 20000 zufällige Zeiten mit Zonen von
/// -780 bis 780, kurz und lang, auch ungültige Daten. Bei ungültigem Monat
/// und Zone ungleich 0 liest C neben der Tabelle `days` (F-079); dort gilt
/// nur die Rust-Seite: `false` und der Text 0000-01-01.
#[test]
fn text_gegen_c() {
    let fc = Fc::full();
    // SAFETY: Signatur aus src/main/common/time.c:143.
    let c_format = unsafe {
        fc.func::<extern "C" fn(*mut u8, *const CDateTime, i16, bool) -> bool>(
            "time.c:dateTimeFormat",
        )
    };
    // Liefert true, wenn mit C verglichen wurde
    let check = |dt: &DateTime, offset: i16, short: bool, what: &str| {
        let (text, valid) = format(dt, offset, short);
        if offset != 0 && !(1..=12).contains(&dt.month) {
            assert!(!valid, "{what}: ungültiger Monat mit Zone");
            assert!(
                text.as_str().starts_with("0000-01-01"),
                "{what}: {}",
                text.as_str()
            );
            return false;
        }
        let mut buf = [0u8; 64];
        let c_valid = c_format(buf.as_mut_ptr(), &c_dt(dt), offset, short);
        assert_eq!(valid, c_valid, "{what}: Gültigkeit");
        assert_text(&text, c_text(&buf), offset, short, what);
        true
    };

    // Feste Fälle an den Zonengrenzen und um F-086 herum, über einen Monatswechsel
    let dt = DateTime {
        year: 2026,
        month: 2,
        day: 28,
        hours: 23,
        minutes: 45,
        seconds: 30,
        millis: 500,
    };
    let mut compared = 0u32;
    for offset in [
        -780, -761, -120, -60, -59, -30, -1, 0, 1, 30, 59, 60, 120, 761, 780,
    ] {
        for short in [false, true] {
            compared += u32::from(check(
                &dt,
                offset,
                short,
                &format!("fest Zone {offset} kurz {short}"),
            ));
        }
    }

    let mut rng = Rng::new(21);
    let mut skipped = 0u32;
    for round in 0..20_000 {
        let dt = random_datetime(&mut rng, false);
        let offset = (rng.next_u32() % 1561) as i16 - 780;
        let short = rng.next_u32().is_multiple_of(2);
        let what = format!("Runde {round}: {dt:?} Zone {offset} kurz {short}");
        if check(&dt, offset, short, &what) {
            compared += 1;
        } else {
            skipped += 1;
        }
    }
    // Rund ein Achtel der Zufallsfälle hat einen ungültigen Monat und eine
    // Zone ungleich 0; dort ist C undefiniert (F-079) und nur Rust geprüft.
    assert!(compared > 15_000, "zu wenige Vergleiche: {compared}");
    assert!(
        skipped > 500,
        "zu wenige Fälle mit ungültigem Monat: {skipped}"
    );
}

/// F-086: Bei Zonen von -59 bis -1 Minuten zeigt C '+', Rust nach
/// C-FIX(F-086) '-'. Geprüft an einem festen Datum, dessen verschobene
/// Zeit in denselben Tag fällt, mit unabhängig gerechnetem Erwartungstext.
#[test]
fn zeitzone_vorzeichen() {
    let fc = Fc::full();
    // SAFETY: Signatur aus src/main/common/time.c:143.
    let c_format = unsafe {
        fc.func::<extern "C" fn(*mut u8, *const CDateTime, i16, bool) -> bool>(
            "time.c:dateTimeFormat",
        )
    };
    let dt = DateTime {
        year: 2026,
        month: 12,
        day: 30,
        hours: 12,
        minutes: 0,
        seconds: 0,
        millis: 0,
    };
    for offset in -59..=59i16 {
        let (text, valid) = format(&dt, offset, false);
        assert!(valid, "Zone {offset}");
        let m = i32::from(offset).unsigned_abs();
        let expected = if offset < 0 {
            format!("2026-12-30T11:{:02}:00.000-00:{:02}", 60 - m, m)
        } else {
            format!("2026-12-30T12:{:02}:00.000+00:{:02}", m, m)
        };
        assert_eq!(text.as_str(), expected, "Zone {offset}");
        // C zum Vergleich: bei -59..=-1 zeigt es '+' (F-086), sonst dasselbe
        let mut buf = [0u8; 64];
        let c_valid = c_format(buf.as_mut_ptr(), &c_dt(&dt), offset, false);
        assert!(c_valid, "Zone {offset}: C Gültigkeit");
        assert_text(
            &text,
            c_text(&buf),
            offset,
            false,
            &format!("Zone {offset}"),
        );
    }
}

/// `format_local` und `format_local_short` gegen `dateTimeFormatLocal` und
/// `dateTimeFormatLocalShort` mit eingestellter Zone -30 Minuten.
#[test]
fn ortszeit_gegen_c() {
    let mut cfg = test_config();
    cfg.get_mut::<TimeConfig>().tz_offsetMinutes = -30;
    let fc = Fc::full();
    fc.boot(&cfg);
    // SAFETY: Signaturen aus src/main/common/time.c:202,208.
    let c_local = unsafe {
        fc.func::<extern "C" fn(*mut u8, *const CDateTime) -> bool>("dateTimeFormatLocal")
    };
    let c_local_short = unsafe {
        fc.func::<extern "C" fn(*mut u8, *const CDateTime) -> bool>("dateTimeFormatLocalShort")
    };
    let mut rng = Rng::new(23);
    for round in 0..500 {
        // Monat gültig, damit C in dateTimeFormatLocalShort nicht neben der
        // Tabelle `days` liest (F-079); die übrigen Felder dürfen ungültig sein.
        let dt = random_datetime(&mut rng, true);
        let what = format!("Runde {round}: {dt:?}");
        // Lang: bei ungültigem Datum gilt in C die Zone 0
        let effective = if dt.is_valid() { -30 } else { 0 };
        let (text, valid) = format_local(&dt, -30);
        let mut buf = [0u8; 64];
        let c_valid = c_local(buf.as_mut_ptr(), &c_dt(&dt));
        assert_eq!(valid, c_valid, "{what}: Gültigkeit lang");
        assert_text(&text, c_text(&buf), effective, false, &what);
        // Kurz: die Zone gilt immer, gedruckt wird sie nicht
        let (text, valid) = format_local_short(&dt, -30);
        let mut buf = [0u8; 64];
        let c_valid = c_local_short(buf.as_mut_ptr(), &c_dt(&dt));
        assert_eq!(valid, c_valid, "{what}: Gültigkeit kurz");
        assert_text(&text, c_text(&buf), -30, true, &what);
    }
    // Ungültiger Monat: dateTimeFormatLocal bleibt in C definiert (Zone 0),
    // dateTimeFormatLocalShort liest neben der Tabelle und ist nicht vergleichbar.
    let dt = DateTime {
        month: 13,
        ..random_datetime(&mut rng, true)
    };
    let (text, valid) = format_local(&dt, -30);
    assert!(!valid);
    assert_eq!(text.as_str(), "0000-01-01T00:00:00.000+00:00");
    let mut buf = [0u8; 64];
    let c_valid = c_local(buf.as_mut_ptr(), &c_dt(&dt));
    assert!(!c_valid);
    common::assert_bytes(
        text.as_str().as_bytes(),
        c_text(&buf),
        "ungueltiger Monat lang",
    );
}

/// Die Uhr gegen `rtcHasTime`, `rtcGet`, `rtcSet`, `rtcGetDateTime` und
/// `rtcSetDateTime`: ein festes Datum, dazu 20000 zufällige Runden aus
/// Stellen und Abfragen zu verschiedenen `fc.set_time`.
#[test]
fn uhr_gegen_c() {
    let fc = Fc::full();
    // SAFETY: Signaturen aus src/main/common/time.c:233-265.
    let c_has_time = unsafe { fc.func::<extern "C" fn() -> bool>("rtcHasTime") };
    let c_get = unsafe { fc.func::<extern "C" fn(*mut i64) -> bool>("rtcGet") };
    let c_set = unsafe { fc.func::<extern "C" fn(*const i64) -> bool>("rtcSet") };
    let c_get_dt = unsafe { fc.func::<extern "C" fn(*mut CDateTime) -> bool>("rtcGetDateTime") };
    let c_set_dt = unsafe { fc.func::<extern "C" fn(*const CDateTime) -> bool>("rtcSetDateTime") };

    // C: `millis()` kürzt die Mikrosekunden auf 32 Bit.
    let now_ms = |us: u64| ((us / 1000) & 0xffff_ffff) as u32;

    // Frisch geladen: die Uhr steht nicht, C füllt 0000-01-01
    let rtc = Rtc::default();
    assert!(!c_has_time());
    assert!(!rtc.has_time());
    assert!(rtc.get(0).is_none());
    assert!(rtc.date_time(0).is_none());
    let mut t = 0i64;
    assert!(!c_get(&mut t));
    let mut c = CDateTime::default();
    assert!(!c_get_dt(&mut c));
    assert_eq!(fields(&c), rust_fields(&DateTime::NONE));

    // Ein festes Datum: 2026-12-30 12:00:00.000 zum Startzeitpunkt gestellt
    fc.set_time(0);
    let dt = DateTime {
        year: 2026,
        month: 12,
        day: 30,
        hours: 12,
        minutes: 0,
        seconds: 0,
        millis: 0,
    };
    assert!(c_set_dt(&c_dt(&dt)));
    let mut rtc = Rtc::default();
    rtc.set(dt.to_rtc().expect("gültiges Datum"), 0);
    assert!(c_has_time());
    assert!(rtc.has_time());
    // Eine Stunde, zwei Minuten, drei Sekunden später
    fc.set_time(3_723_000_000);
    let mut c = CDateTime::default();
    assert!(c_get_dt(&mut c));
    assert_eq!(fields(&c), (2026, 12, 30, 13, 2, 3, 0));
    assert_eq!(
        rtc.date_time(3_723_000),
        Some(DateTime {
            year: 2026,
            month: 12,
            day: 30,
            hours: 13,
            minutes: 2,
            seconds: 3,
            millis: 0,
        })
    );
    let mut t_c = 0i64;
    assert!(c_get(&mut t_c));
    assert_eq!(rtc.get(3_723_000), Some(t_c));

    // 20000 zufällige Runden: stellen, dann ein- bis dreimal abfragen
    let mut rng = Rng::new(24);
    let mut rtc = Rtc::default();
    for round in 0..20_000 {
        let us_set = (u64::from(rng.next_u32()) << 12) | u64::from(rng.next_u32() & 0xfff);
        fc.set_time(us_set);
        let now = now_ms(us_set);
        if round % 2 == 0 {
            // rtcSetDateTime braucht einen gültigen Monat (F-079)
            let dt = random_datetime(&mut rng, true);
            assert!(c_set_dt(&c_dt(&dt)), "Runde {round}: rtcSetDateTime");
            rtc.set(dt.to_rtc().expect("Monat gültig"), now);
        } else {
            let t = if rng.next_u32().is_multiple_of(8) {
                ((u64::from(rng.next_u32()) << 32) | u64::from(rng.next_u32())) as i64
            } else {
                let secs = ((u64::from(rng.next_u32()) * 2_145_916_800u64) >> 32) as i64;
                secs * 1000 + i64::from(rng.next_u32() % 1000)
            };
            assert!(c_set(&t), "Runde {round}: rtcSet");
            rtc.set(t, now);
        }
        for _ in 0..1 + rng.next_u32() % 3 {
            let us = (u64::from(rng.next_u32()) << 12) | u64::from(rng.next_u32() & 0xfff);
            fc.set_time(us);
            let now = now_ms(us);
            let what = format!("Runde {round} bei {us} us");
            assert_eq!(rtc.has_time(), c_has_time(), "{what}: rtcHasTime");
            let mut t_c = 0i64;
            let got_c = c_get(&mut t_c);
            assert_eq!(rtc.get(now).is_some(), got_c, "{what}: rtcGet");
            if got_c {
                assert_eq!(rtc.get(now), Some(t_c), "{what}: rtcGet Wert");
            }
            let mut c = CDateTime::default();
            let got_dt_c = c_get_dt(&mut c);
            match rtc.date_time(now) {
                Some(dt) => {
                    assert!(got_dt_c, "{what}: rtcGetDateTime");
                    assert_eq!(
                        fields(&c),
                        rust_fields(&dt),
                        "{what}: rtcGetDateTime Felder"
                    );
                }
                None => assert!(!got_dt_c, "{what}: rtcGetDateTime ohne Uhr"),
            }
        }
    }

    // Auf den Startzeitpunkt gestellt ist `started` 0, die Uhr gilt als nicht gestellt
    fc.set_time(5_000_000);
    assert!(c_set(&5000i64));
    rtc.set(5000, 5000);
    assert!(!c_has_time());
    assert!(!rtc.has_time());
    assert!(rtc.get(5000).is_none());
}

/// `persist` und `from_persistent` hin und zurück. C ist hier nicht
/// vergleichbar: `rtcPersistWrite` und `rtcPersistRead` stehen in C hinter
/// `USE_PERSISTENT_OBJECTS`, das der Vergleichsbau nicht definiert.
#[test]
fn persist_hin_und_zurueck() {
    // Uhr nicht gestellt ergibt (0, 0) und liest sich als None
    let rtc = Rtc::default();
    assert_eq!(rtc.persist(1234, 90), (0, 0));
    assert!(from_persistent(0, 0).is_none());

    // Hin und zurück mit Zeitzone
    let mut rtc = Rtc::default();
    let t = 1_800_000_000_000i64; // 2027-01-15
    rtc.set(t, 10_000);
    let (high, low) = rtc.persist(20_000, 90);
    let work = t - 10_000 + 20_000 + 90 * 60 * 1000;
    assert_eq!(
        (high, low),
        ((work >> 32) as u32, (work & 0xffff_ffff) as u32)
    );
    assert_eq!(from_persistent(high, low), Some(work));

    // Negative Zeiten (vor 1970) überleben den Weg durch die zwei Worte
    let mut rtc = Rtc::default();
    rtc.set(-1_000_000, 0);
    let (high, low) = rtc.persist(0, 0);
    assert_eq!(from_persistent(high, low), Some(-1_000_000));

    // Einzelne Worte
    assert_eq!(from_persistent(0, 5), Some(5));
    assert_eq!(from_persistent(1, 0), Some(1 << 32));
    assert_eq!(from_persistent(0xffff_ffff, 0xffff_ffff), Some(-1));

    // Auf den Startzeitpunkt gestellt gilt die Uhr als nicht gestellt
    let mut rtc = Rtc::default();
    rtc.set(5000, 5000);
    assert_eq!(rtc.persist(5000, 0), (0, 0));
}

/// Beliebige Eingaben: kein Panic, auch nicht bei Zeiten vor 2000 oder
/// Extremwerten, und der Text passt in seinen Puffer.
#[test]
fn beliebige_eingaben() {
    let mut rng = Rng::new(25);
    for _ in 0..20_000 {
        let dt = DateTime {
            year: rng.next_u32() as u16,
            month: rng.next_u32() as u8,
            day: rng.next_u32() as u8,
            hours: rng.next_u32() as u8,
            minutes: rng.next_u32() as u8,
            seconds: rng.next_u32() as u8,
            millis: rng.next_u32() as u16,
        };
        let _ = dt.is_valid();
        let _ = dt.to_rtc();
        let _ = dt.with_offset(rng.next_u32() as i16);
        let _ = DateTime::from_rtc(
            ((u64::from(rng.next_u32()) << 32) | u64::from(rng.next_u32())) as i64,
        );
        for short in [false, true] {
            let (text, _) = format(&dt, rng.next_u32() as i16, short);
            assert!(text.as_str().len() <= 31, "Text zu lang: {}", text.as_str());
        }
        let _ = format_local(&dt, rng.next_u32() as i16);
        let _ = format_local_short(&dt, rng.next_u32() as i16);
    }
    for t in [i64::MIN, i64::MIN + 1, -1, 0, 1, i64::MAX - 1, i64::MAX] {
        let _ = DateTime::from_rtc(t);
    }
    let mut rtc = Rtc::default();
    rtc.set(i64::MIN, u32::MAX);
    let _ = rtc.get(u32::MAX);
    let _ = rtc.date_time(0);
    let _ = rtc.persist(u32::MAX, i16::MIN);
    let _ = from_persistent(u32::MAX, u32::MAX);
}
