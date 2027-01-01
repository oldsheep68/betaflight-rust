// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/gps.c
//! Datum und Uhrzeit: Umrechnung zwischen GPS-Zeit, Unix-Zeit und Kalender.

use super::DateTime;

/// C: `gpsMonthDays` (src/main/io/gps.c:2133)
const GPS_MONTH_DAYS: [[u16; 12]; 2] = [
    [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334], // Non-leap year
    [0, 31, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335], // Leap year
];

/// C: `GPS_EPOCH_OFFSET_SECONDS` (src/main/io/gps.c:2402)
const GPS_EPOCH_OFFSET_SECONDS: i64 = 315_964_800;
/// C: `GPS_LEAP_SECONDS` (src/main/io/gps.c:2404)
const GPS_LEAP_SECONDS: i64 = 18;

/// C: src/main/io/gps.c:2435 (`gpsDateTimeIsLeapYear`)
fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Tage seit Jahresanfang bis zum Monatsanfang; `month` kommt von aussen und ist ungeprüft.
/// C: `gpsMonthDays[isLeap][month - 1]` (src/main/io/gps.c:2133); in C liest Monat 0
/// oder über 12 ausserhalb des Feldes, hier gilt dann 0.
fn month_start(leap: bool, month: u8) -> i64 {
    i64::from(
        GPS_MONTH_DAYS[usize::from(leap)]
            .get(usize::from(month.wrapping_sub(1)))
            .copied()
            .unwrap_or(0),
    )
}

/// Sekunden seit 1970 als Kalenderzeit.
/// C: src/main/io/gps.c:2139 (`gpsUnixSecondsToDateTime`)
///
/// Zeiten vor 1970 entstehen nur aus beschädigten Meldungen. C schneidet dort gegen
/// Null und liefert Unsinn (etwa Sekunde 255 statt 59); das wird nachgebildet.
/// C kürzt die Tageszahl auf `int32_t`; in `i64` gerechnet ist das Ergebnis für alle
/// sinnvollen Zeiten gleich, darüber hinaus ist der Wert beliebig.
pub fn from_unix(seconds: i64, millis: u16) -> DateTime {
    let mut rest = seconds;
    let sec = (rest % 60) as u8;
    rest /= 60;
    let min = (rest % 60) as u8;
    rest /= 60;
    let hour = (rest % 24) as u8;
    let mut days = rest / 24;

    // Jahre zählen wie in C mit einer Schleife, spätestens bei 65535 aufhören
    // (`year` ist in C uint16_t); darüber hinaus ist der Wert beliebig.
    let mut year = 1970i32;
    loop {
        if year >= 65535 {
            break;
        }
        let days_in_year: i64 = if is_leap_year(year) { 366 } else { 365 };
        if days < days_in_year {
            break;
        }
        days -= days_in_year;
        year += 1;
    }

    let leap = usize::from(is_leap_year(year));
    // Monat von hinten suchen wie in C; bleibt `days` unter allem, endet der Index bei 0
    let mut m = 11usize;
    while m > 0 && days < i64::from(GPS_MONTH_DAYS[leap][m]) {
        m -= 1;
    }
    DateTime {
        year: year as u16,
        month: (m + 1) as u8,
        day: (days - i64::from(GPS_MONTH_DAYS[leap][m]) + 1) as u8,
        hour,
        min,
        sec,
        millis,
    }
}

/// Sekunden seit 1970; 0 bei unbrauchbaren Angaben. Die Prüfung von `valid` macht der
/// Aufrufer, [`DateTime`] kennt das Flag nicht.
/// C: src/main/io/gps.c:2419 (`gpsDateTimeToEpoch`)
pub fn to_epoch(t: &DateTime) -> u32 {
    if t.year < 1980
        || !(1..=12).contains(&t.month)
        || !(1..=31).contains(&t.day)
        || t.hour > 23
        || t.min > 59
        || t.sec > 60
    {
        return 0;
    }
    // C kürzt das i64-Ergebnis auf uint32_t
    date_time_to_unix_seconds(t) as u32
}

/// C: src/main/io/gps.c:2407 (`dateTimeToUnixSeconds`)
fn date_time_to_unix_seconds(t: &DateTime) -> i64 {
    let mut days = 0i64;
    let mut y = 1970i32;
    while y < i32::from(t.year) {
        days += if is_leap_year(y) { 366 } else { 365 };
        y += 1;
    }
    days += month_start(is_leap_year(i32::from(t.year)), t.month) + i64::from(t.day) - 1;
    days * 86400 + i64::from(t.hour) * 3600 + i64::from(t.min) * 60 + i64::from(t.sec)
}

/// Kalenderzeit plus Nanosekunden, die negativ sein können; `millis` im Ergebnis ist
/// gerechnet, der Eingabewert zählt nicht. Die Prüfung von `valid` macht der Aufrufer.
/// C: src/main/io/gps.c:2518 (`gpsDateTimeFromNavPvt`) nach der Prüfung von `valid`
pub fn with_nanos(mut t: DateTime, nano: i32) -> DateTime {
    let nano_ms = nano / 1_000_000;
    if nano_ms < 0 {
        t.millis = (nano_ms + 1000) as u16;
        subtract_one_second(&mut t);
    } else if nano_ms >= 1000 {
        t.millis = (nano_ms - 1000) as u16;
        add_one_second(&mut t);
    } else {
        t.millis = nano_ms as u16;
    }
    t
}

/// GPS-Woche und Zeit seit Wochenbeginn als Kalenderzeit.
/// C: src/main/io/gps.c:2545 (`gpsWeekTimeToDateTime`)
pub fn from_week(week: i16, time_of_week_ms: u32, time_of_week_ns: i32) -> DateTime {
    let mut gps_seconds = i64::from(week) * 7 * 24 * 3600 + i64::from(time_of_week_ms / 1000);
    let mut millis = (time_of_week_ms % 1000) as i32 + time_of_week_ns / 1_000_000;
    // Übertrag aus der Nanosekunden-Korrektur, in C genau einmal
    if millis < 0 {
        millis += 1000;
        gps_seconds -= 1;
    } else if millis >= 1000 {
        millis -= 1000;
        gps_seconds += 1;
    }
    let unix_seconds = gps_seconds + GPS_EPOCH_OFFSET_SECONDS - GPS_LEAP_SECONDS;
    from_unix(unix_seconds, millis as u16)
}

/// Unix-Zeit in Millisekunden für die Uhr der Firmware.
/// C: `dateTimeToUnixSeconds` (src/main/io/gps.c:2407) mal 1000 plus die Millisekunden
pub fn to_unix_ms(t: &DateTime) -> i64 {
    date_time_to_unix_seconds(t) * 1000 + i64::from(t.millis)
}

/// Tage im Monat; `month` kommt von aussen und ist ungeprüft.
/// C: src/main/io/gps.c:2440 (`gpsDateTimeDaysInMonth`); in C liest Monat 0 oder über 12
/// ausserhalb des Feldes (C-Fund), hier gelten dann 31 Tage.
fn days_in_month(year: u16, month: u8) -> u8 {
    /// C: `daysInMonth` (src/main/io/gps.c:2443)
    const DAYS_IN_MONTH: [u8; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if month == 2 && is_leap_year(i32::from(year)) {
        return 29;
    }
    DAYS_IN_MONTH
        .get(usize::from(month.wrapping_sub(1)))
        .copied()
        .unwrap_or(31)
}

/// C: src/main/io/gps.c:2454 (`gpsDateTimeAddOneSecond`)
fn add_one_second(t: &mut DateTime) {
    t.sec = t.sec.wrapping_add(1);
    if t.sec <= 59 {
        return;
    }
    t.sec = 0;
    t.min = t.min.wrapping_add(1);
    if t.min <= 59 {
        return;
    }
    t.min = 0;
    t.hour = t.hour.wrapping_add(1);
    if t.hour <= 23 {
        return;
    }
    t.hour = 0;
    t.day = t.day.wrapping_add(1);
    if t.day <= days_in_month(t.year, t.month) {
        return;
    }
    t.day = 1;
    t.month = t.month.wrapping_add(1);
    if t.month <= 12 {
        return;
    }
    t.month = 1;
    t.year = t.year.wrapping_add(1);
}

/// C: src/main/io/gps.c:2484 (`gpsDateTimeSubtractOneSecond`)
fn subtract_one_second(t: &mut DateTime) {
    if t.sec > 0 {
        t.sec -= 1;
        return;
    }
    t.sec = 59;
    if t.min > 0 {
        t.min -= 1;
        return;
    }
    t.min = 59;
    if t.hour > 0 {
        t.hour -= 1;
        return;
    }
    t.hour = 23;
    if t.day > 1 {
        t.day -= 1;
        return;
    }
    if t.month > 1 {
        t.month -= 1;
    } else {
        t.month = 12;
        t.year = t.year.wrapping_sub(1);
    }
    t.day = days_in_month(t.year, t.month);
}
