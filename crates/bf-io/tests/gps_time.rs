// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_io::gps::time::{from_unix, from_week, to_epoch, to_unix_ms, with_nanos};
use bf_io::gps::DateTime;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{boot_gps, gps_byte, gps_state, ubx_message};

/// C: `gpsDateTime_t` (src/main/io/gps.h:258)
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct CGpsDateTime {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    min: u8,
    sec: u8,
    millis: u16,
    valid: bool,
}

/// Kalenderfelder als Tupel, zum Vergleich mit C.
fn fields(t: &DateTime) -> (u16, u8, u8, u8, u8, u8, u16) {
    (t.year, t.month, t.day, t.hour, t.min, t.sec, t.millis)
}

/// Dieselben Felder als C-Struktur; `valid` steht auf true, die Prüfung macht der Aufrufer.
fn c_dt(t: &DateTime) -> CGpsDateTime {
    CGpsDateTime {
        year: t.year,
        month: t.month,
        day: t.day,
        hour: t.hour,
        min: t.min,
        sec: t.sec,
        millis: t.millis,
        valid: true,
    }
}

/// Alle Tagesanfänge von 1970 bis einschliesslich 2100 als Unix-Sekunden mit Datum,
/// Tag für Tag gezählt und damit unabhängig vom geprüften Code.
fn day_starts() -> Vec<(i64, u16, u8, u8)> {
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
    let (mut y, mut m, mut d, mut sec) = (1970u16, 1u8, 1u8, 0i64);
    while y <= 2100 {
        out.push((sec, y, m, d));
        sec += 86400;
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

/// Nanosekunden im Bereich ±1,2 s, gehäuft an den Stellen, an denen die
/// Millisekunden-Korrektur eine Sekunde trägt (unter 0 und ab 1 s).
fn random_nano(rng: &mut Rng) -> i32 {
    match rng.next_u32() % 8 {
        0 => -1_200_000_000,
        1 => -1_000_000_000,
        2 => -1_000_000,
        3 => 0,
        4 => 999_999_999,
        5 => 1_000_000_000,
        6 => 1_200_000_000,
        _ => {
            let span = 2_400_000_001u64;
            (-1_200_000_000i64 + ((u64::from(rng.next_u32()) * span) >> 32) as i64) as i32
        }
    }
}

/// `from_unix` gegen `gpsUnixSecondsToDateTime`: 100000 zufällige Zeiten von 1970 bis
/// 2100, dazu jede Monats- und Jahresgrenze sowie der 28./29. Februar, jeweils eine
/// Sekunde davor und danach.
#[test]
fn from_unix_gegen_c() {
    let fc = Fc::full();
    // SAFETY: Signatur aus io/gps.h:432.
    let c_from_unix = unsafe {
        fc.func::<extern "C" fn(*mut CGpsDateTime, i64, u16)>("gpsUnixSecondsToDateTime")
    };
    assert_eq!(size_of::<CGpsDateTime>(), 12, "Aufbau wie gpsDateTime_t");

    let check = |seconds: i64, millis: u16| {
        let mut c = CGpsDateTime::default();
        c_from_unix(&mut c, seconds, millis);
        assert_eq!(
            fields(&from_unix(seconds, millis)),
            (c.year, c.month, c.day, c.hour, c.min, c.sec, c.millis),
            "Sekunden {seconds}, millis {millis}"
        );
    };

    let days = day_starts();
    let end = days.last().map(|d| d.0 + 86400).unwrap_or(0);
    let mut rng = Rng::new(11);
    for _ in 0..100_000 {
        let seconds = ((u64::from(rng.next_u32()) * end as u64) >> 32) as i64;
        check(seconds, rng.next_u32() as u16);
    }
    // Jede Monatsgrenze (d == 1, darunter jede Jahresgrenze) und der 28./29. Februar
    for &(sec, _, m, d) in &days {
        if d == 1 || (m == 2 && (d == 28 || d == 29)) {
            for delta in [-1, 0, 1] {
                check(sec + delta, 0);
                check(sec + delta, rng.next_u32() as u16);
                check(sec + delta, 65535);
            }
        }
    }
}

/// `to_epoch` gegen `gpsDateTimeToEpoch`, mit zufälligen Feldern über den ganzen
/// Wertebereich (meist ausserhalb der Grenzen) und gezielt an den Grenzen,
/// auch mit Sekunde 60.
#[test]
fn to_epoch_gegen_c() {
    let fc = Fc::full();
    // SAFETY: Signatur aus io/gps.h:431.
    let c_to_epoch =
        unsafe { fc.func::<extern "C" fn(*const CGpsDateTime) -> u32>("gpsDateTimeToEpoch") };
    let mut rng = Rng::new(12);
    let check = |t: &DateTime| {
        assert_eq!(to_epoch(t), c_to_epoch(&c_dt(t)), "Datum {t:?}");
    };
    for _ in 0..100_000 {
        check(&DateTime {
            year: rng.next_u32() as u16,
            month: rng.next_u32() as u8,
            day: rng.next_u32() as u8,
            hour: rng.next_u32() as u8,
            min: rng.next_u32() as u8,
            sec: rng.next_u32() as u8,
            millis: rng.next_u32() as u16,
        });
    }
    for year in [1979u16, 1980, 1981, 2000, 2100, 65535] {
        for month in [0u8, 1, 2, 12, 13, 255] {
            for day in [0u8, 1, 28, 29, 31, 32, 255] {
                for hour in [0u8, 23, 24, 255] {
                    for min in [0u8, 59, 60, 255] {
                        for sec in [0u8, 59, 60, 61, 255] {
                            check(&DateTime {
                                year,
                                month,
                                day,
                                hour,
                                min,
                                sec,
                                millis: 999,
                            });
                        }
                    }
                }
            }
        }
    }
}

/// NAV-PVT-Meldung (92 Bytes Payload) mit Kalenderfeldern und Nanosekunden.
fn nav_pvt(t: &DateTime, nano: i32) -> Vec<u8> {
    let mut p = [0u8; 92];
    p[0..4].copy_from_slice(&100_000u32.to_le_bytes()); // iTOW
    p[4..6].copy_from_slice(&t.year.to_le_bytes());
    p[6] = t.month;
    p[7] = t.day;
    p[8] = t.hour;
    p[9] = t.min;
    p[10] = t.sec;
    p[11] = 3; // NAV_VALID_DATE | NAV_VALID_TIME
    p[16..20].copy_from_slice(&nano.to_le_bytes());
    p[20] = 3; // fixType 3D
    p[21] = 1; // flags: NAV_STATUS_FIX_VALID
    p[23] = 14; // numSV
    ubx_message(1, 7, &p)
}

/// NAV-SOL-Meldung (52 Bytes Payload) mit Woche und Zeit seit Wochenbeginn.
fn nav_sol(week: i16, time_ms: u32, time_ns: i32) -> Vec<u8> {
    let mut p = [0u8; 52];
    p[0..4].copy_from_slice(&time_ms.to_le_bytes());
    p[4..8].copy_from_slice(&time_ns.to_le_bytes());
    p[8..10].copy_from_slice(&week.to_le_bytes());
    p[10] = 3; // fixType 3D
    p[11] = 12; // NAV_STATUS_TIME_WEEK_VALID | NAV_STATUS_TIME_SECOND_VALID
    p[47] = 10; // satellites
    ubx_message(1, 6, &p)
}

/// Gibt eine Meldung byteweise an C und vergleicht die Kalenderfelder mit dem Rust-Ergebnis.
fn check_message(fc: &Fc, message: &[u8], rust: &DateTime, what: &str) {
    for &b in message {
        gps_byte(fc, b);
    }
    let d = gps_state(fc).data;
    assert_eq!(d.date_valid, 1, "{what}: C hält das Datum nicht für gültig");
    assert_eq!(
        (d.year, d.month, d.day, d.hour, d.min, d.sec, d.millis),
        fields(rust),
        "{what}"
    );
}

/// `with_nanos` über NAV-PVT-Meldungen: jede Monatsgrenze in beiden Richtungen,
/// dazu zufällige Fälle bis 20000, Nanosekunden ±1,2 s, gehäuft an Tages-,
/// Monats- und Jahreswechseln.
#[test]
fn nav_pvt_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    let days = day_starts();
    let mut rng = Rng::new(13);
    let mut cases = 0u32;
    let mut carries = [0u32; 2];

    // Jede Monatsgrenze: eine Sekunde davor mit positivem Carry und die Grenze
    // selbst mit negativem Carry; der 28./29. Februar liegt als Vortag des 1. März dabei.
    for (i, &(sec, y, m, d)) in days.iter().enumerate() {
        if d != 1 {
            continue;
        }
        let prev = if i == 0 {
            (0, 1969, 12, 31)
        } else {
            days[i - 1]
        };
        // Vortag 23:59:59 + 1 s Nanosekunden → Monatsgrenze 00:00:00.000
        let t = DateTime {
            year: prev.1,
            month: prev.2,
            day: prev.3,
            hour: 23,
            min: 59,
            sec: 59,
            millis: 0,
        };
        let rust = with_nanos(t, 1_000_000_000);
        assert_eq!(
            fields(&rust),
            (y, m, 1, 0, 0, 0, 0),
            "Vorwärts über {y}-{m}"
        );
        check_message(
            &fc,
            &nav_pvt(&t, 1_000_000_000),
            &rust,
            "NAV-PVT vorwärts über Monatsgrenze",
        );
        carries[1] += 1;
        cases += 1;
        // Monatsgrenze 00:00:00 − 1 ms → Vortag 23:59:59.999
        let t = DateTime {
            year: y,
            month: m,
            day: 1,
            hour: 0,
            min: 0,
            sec: 0,
            millis: 0,
        };
        let rust = with_nanos(t, -1_000_000);
        assert_eq!(
            fields(&rust),
            (prev.1, prev.2, prev.3, 23, 59, 59, 999),
            "Rückwärts über {y}-{m} (Sekunde {sec})"
        );
        check_message(
            &fc,
            &nav_pvt(&t, -1_000_000),
            &rust,
            "NAV-PVT rückwärts über Monatsgrenze",
        );
        carries[0] += 1;
        cases += 1;
    }

    // Zufällige Fälle: die Hälfte an Tagesgrenzen (Mitternacht oder 23:59:59),
    // die andere Hälfte mit völlig zufälligen Feldern (Monat 1..=12, damit C kein
    // undefiniertes Lesen in gpsDateTimeDaysInMonth tut).
    while cases < 20_000 {
        let t = if rng.next_u32().is_multiple_of(2) {
            let &(_, y, m, d) = &days[(rng.next_u32() as usize) % days.len()];
            let (hour, min, sec) = match rng.next_u32() % 4 {
                0 => (0, 0, 0),
                1 => (23, 59, 59),
                _ => (
                    (rng.next_u32() % 24) as u8,
                    (rng.next_u32() % 60) as u8,
                    (rng.next_u32() % 60) as u8,
                ),
            };
            DateTime {
                year: y,
                month: m,
                day: d,
                hour,
                min,
                sec,
                millis: 0,
            }
        } else {
            DateTime {
                year: rng.next_u32() as u16,
                month: 1 + (rng.next_u32() % 12) as u8,
                day: rng.next_u32() as u8,
                hour: rng.next_u32() as u8,
                min: rng.next_u32() as u8,
                sec: rng.next_u32() as u8,
                millis: 0,
            }
        };
        let nano = random_nano(&mut rng);
        // Der millis-Eingabewert darf das Ergebnis nicht beeinflussen
        let rust = with_nanos(
            DateTime {
                millis: rng.next_u32() as u16,
                ..t
            },
            nano,
        );
        if nano / 1_000_000 < 0 {
            carries[0] += 1;
        } else if nano / 1_000_000 >= 1000 {
            carries[1] += 1;
        }
        check_message(
            &fc,
            &nav_pvt(&t, nano),
            &rust,
            &format!("NAV-PVT {t:?} nano {nano}"),
        );
        cases += 1;
    }
    assert!(
        carries[0] > 0 && carries[1] > 0,
        "nicht beide Carry-Richtungen: {carries:?}"
    );
}

/// `from_week` über NAV-SOL-Meldungen: jede Monatsgrenze in beiden Richtungen,
/// dazu zufällige Fälle bis 20000, Nanosekunden ±1,2 s.
#[test]
fn nav_sol_gegen_c() {
    let (fc, _) = boot_gps(1, |_| {});
    let days = day_starts();
    let mut rng = Rng::new(14);
    let mut cases = 0u32;
    let mut carries = [0u32; 2];

    // GPS-Woche und Millisekunden seit Wochenbeginn zu einer Unix-Sekunde;
    // C rechnet unixSeconds = gpsSeconds + 315964800 - 18.
    fn gps_week(sec: i64) -> (i16, i64) {
        let gps_seconds = sec - 315_964_800 + 18;
        (
            gps_seconds.div_euclid(604_800) as i16,
            gps_seconds.rem_euclid(604_800),
        )
    }

    for &(sec, y, m, d) in &days {
        if d != 1 {
            continue;
        }
        let (week, tow) = gps_week(sec);
        // Eine Millisekunde vor der Grenze + 1 ms Nanosekunden → Grenze 00:00:00.000
        let (week_b, time_ms) = if tow == 0 {
            (week.wrapping_sub(1), 604_799_999u32)
        } else {
            (week, (tow * 1000 - 1) as u32)
        };
        let rust = from_week(week_b, time_ms, 1_000_000);
        assert_eq!(
            fields(&rust),
            (y, m, 1, 0, 0, 0, 0),
            "Vorwärts über {y}-{m}"
        );
        check_message(
            &fc,
            &nav_sol(week_b, time_ms, 1_000_000),
            &rust,
            "NAV-SOL vorwärts über Monatsgrenze",
        );
        carries[1] += 1;
        cases += 1;
        // Grenze 00:00:00.000 − 1 ms Nanosekunden → Vortag 23:59:59.999
        let rust = from_week(week, (tow * 1000) as u32, -1_000_000);
        let prev_sec = sec - 1;
        let expected = from_unix(prev_sec, 999);
        assert_eq!(rust, expected, "Rückwärts über {y}-{m}");
        check_message(
            &fc,
            &nav_sol(week, (tow * 1000) as u32, -1_000_000),
            &rust,
            "NAV-SOL rückwärts über Monatsgrenze",
        );
        carries[0] += 1;
        cases += 1;
    }

    while cases < 20_000 {
        let (week, time_ms) = if rng.next_u32().is_multiple_of(2) {
            // Ziel an einem Tagesanfang (darunter Monats- und Jahresgrenzen),
            // mit zufälligem Millisekundenanteil
            let &(sec, _, _, _) = &days[(rng.next_u32() as usize) % days.len()];
            let (week, tow) = gps_week(sec);
            let ms = u64::from(rng.next_u32() % 1000);
            (week, (tow as u64 * 1000 + ms) as u32)
        } else {
            (rng.next_u32() as i16, rng.next_u32())
        };
        let nano = random_nano(&mut rng);
        let rust = from_week(week, time_ms, nano);
        // Carry-Wirkung: Vergleich mit demselben Zeitpunkt ohne Nanosekunden
        let baseline = from_week(week, time_ms, 0);
        if rust != baseline {
            if nano / 1_000_000 < 0 {
                carries[0] += 1;
            } else {
                carries[1] += 1;
            }
        }
        check_message(
            &fc,
            &nav_sol(week, time_ms, nano),
            &rust,
            &format!("NAV-SOL Woche {week} ms {time_ms} ns {nano}"),
        );
        cases += 1;
    }
    assert!(
        carries[0] > 0 && carries[1] > 0,
        "nicht beide Carry-Richtungen: {carries:?}"
    );
}

/// `to_unix_ms` und `from_unix` heben sich auf; für gültige Zeiten ab 1980 stimmt
/// `to_unix_ms` außerdem mit `to_epoch` überein.
#[test]
fn unix_ms_roundtrip() {
    let days = day_starts();
    let end = days.last().map(|d| d.0 + 86400).unwrap_or(0);
    let mut rng = Rng::new(15);
    for _ in 0..100_000 {
        let seconds = ((u64::from(rng.next_u32()) * end as u64) >> 32) as i64;
        let millis = (rng.next_u32() % 1000) as u16;
        let t = from_unix(seconds, millis);
        let ms = to_unix_ms(&t);
        assert_eq!(ms, seconds * 1000 + i64::from(millis), "Sekunden {seconds}");
        assert_eq!(
            from_unix(ms / 1000, (ms % 1000) as u16),
            t,
            "Sekunden {seconds}"
        );
        if t.year >= 1980 {
            assert_eq!(
                ms,
                i64::from(to_epoch(&t)) * 1000 + i64::from(t.millis),
                "to_epoch zu {t:?}"
            );
        }
    }
    // Umgekehrt: von einer Kalenderzeit aus
    for _ in 0..10_000 {
        let &(_, y, m, d) = &days[(rng.next_u32() as usize) % days.len()];
        let t = DateTime {
            year: y,
            month: m,
            day: d,
            hour: (rng.next_u32() % 24) as u8,
            min: (rng.next_u32() % 60) as u8,
            sec: (rng.next_u32() % 60) as u8,
            millis: (rng.next_u32() % 1000) as u16,
        };
        let ms = to_unix_ms(&t);
        assert_eq!(from_unix(ms / 1000, (ms % 1000) as u16), t, "Datum {t:?}");
    }
}

/// Beliebige Eingaben: kein Panic, keine Endlosschleife, auch bei Extremwerten.
#[test]
fn beliebige_eingaben() {
    let mut rng = Rng::new(16);
    for _ in 0..2000 {
        let t = DateTime {
            year: rng.next_u32() as u16,
            month: rng.next_u32() as u8,
            day: rng.next_u32() as u8,
            hour: rng.next_u32() as u8,
            min: rng.next_u32() as u8,
            sec: rng.next_u32() as u8,
            millis: rng.next_u32() as u16,
        };
        let _ = to_epoch(&t);
        let _ = with_nanos(t, rng.next_u32() as i32);
        let _ = to_unix_ms(&t);
        let _ = from_week(rng.next_u32() as i16, rng.next_u32(), rng.next_u32() as i32);
    }
    for seconds in [
        i64::MIN,
        i64::MIN + 1,
        -86_400,
        -1,
        0,
        1,
        i64::MAX - 1,
        i64::MAX,
    ] {
        for millis in [0u16, 999, 65535] {
            let _ = from_unix(seconds, millis);
        }
    }
    for week in [i16::MIN, -1, 0, 1, i16::MAX] {
        for ns in [
            i32::MIN,
            -1_200_000_000,
            -1_000_000,
            0,
            1_000_000_000,
            1_200_000_000,
            i32::MAX,
        ] {
            let _ = from_week(week, u32::MAX, ns);
            let _ = from_week(week, 0, ns);
        }
    }
}
