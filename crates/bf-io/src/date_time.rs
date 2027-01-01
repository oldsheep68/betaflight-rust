// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/time.c
//! Datum und Uhrzeit: Kalenderrechnung, Textform und die Uhr der Firmware.

use bf_common::printf::{format as printf, Arg};

/// C: `REFERENCE_YEAR` (src/main/common/time.c:45)
const REFERENCE_YEAR: u32 = 2000;
/// C: `EPOCH_2000_OFFSET` (src/main/common/time.c:47)
const EPOCH_2000_OFFSET: u32 = 946_684_800;
/// C: `MILLIS_PER_SECOND` (src/main/common/time.c:49)
const MILLIS_PER_SECOND: i64 = 1000;

/// C: `days` (src/main/common/time.c:55)
const DAYS: [[u16; 12]; 4] = [
    [0, 31, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335],
    [366, 397, 425, 456, 486, 517, 547, 578, 609, 639, 670, 700],
    [
        731, 762, 790, 821, 851, 882, 912, 943, 974, 1004, 1035, 1065,
    ],
    [
        1096, 1127, 1155, 1186, 1216, 1247, 1277, 1308, 1339, 1369, 1400, 1430,
    ],
];

/// Kalendertag mit Uhrzeit. C: `dateTime_t` (src/main/common/time.h:69)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    /// volles Jahr
    pub year: u16,
    /// 1-12
    pub month: u8,
    /// 1-31
    pub day: u8,
    /// 0-23
    pub hours: u8,
    /// 0-59
    pub minutes: u8,
    /// 0-59
    pub seconds: u8,
    /// 0-999
    pub millis: u16,
}

/// Liefert `days[year][month]`. Die Indizes stammen aus den Schleifen in
/// [`DateTime::from_rtc`] und bleiben innerhalb der Tabelle.
/// C: `days` (src/main/common/time.c:55)
fn days(year: u32, month: u32) -> u16 {
    DAYS.get(year as usize)
        .and_then(|row| row.get(month as usize))
        .copied()
        .unwrap_or(0)
}

impl DateTime {
    /// 0000-01-01 00:00:00.000, die Ruhelage der Uhr.
    /// C: src/main/common/time.c:114 (`rtcGetDefaultDateTime`)
    pub const NONE: Self = Self {
        year: 0,
        month: 1,
        day: 1,
        hours: 0,
        minutes: 0,
        seconds: 0,
        millis: 0,
    };

    /// C: src/main/common/time.c:125 (`rtcIsDateTimeValid`)
    pub fn is_valid(&self) -> bool {
        u32::from(self.year) >= REFERENCE_YEAR
            && (1..=12).contains(&self.month)
            && (1..=31).contains(&self.day)
            && self.hours <= 23
            && self.minutes <= 59
            && self.seconds <= 59
            && self.millis <= 999
    }

    /// Millisekunden seit 1970. `None`, wenn der Monat nicht 1..=12 ist:
    /// Dort liest C mit `days[year % 4][month]` neben der Tabelle (F-079).
    /// C: src/main/common/time.c:69 (`dateTimeToRtcTime`)
    pub fn to_rtc(&self) -> Option<i64> {
        let second = u32::from(self.seconds);
        let minute = u32::from(self.minutes);
        let hour = u32::from(self.hours);
        let day = u32::from(self.day).wrapping_sub(1);
        let month = u32::from(self.month).wrapping_sub(1);
        let year = u32::from(self.year).wrapping_sub(REFERENCE_YEAR);
        // Ein Monat ausserhalb 1..=12 liegt neben der Tabelle; C liest dort ungeprüft.
        let row = DAYS.get((year % 4) as usize)?;
        let month_start = u32::from(*row.get(month as usize)?);
        // Alle Schritte laufen in C als `unsigned int` über, die Summe wird
        // zu `int32_t` gekürzt; beides bildet `wrapping_*` mit `as` nach.
        let unix_time = (year / 4)
            .wrapping_mul(365 * 4 + 1)
            .wrapping_add(month_start)
            .wrapping_add(day)
            .wrapping_mul(24)
            .wrapping_add(hour)
            .wrapping_mul(60)
            .wrapping_add(minute)
            .wrapping_mul(60)
            .wrapping_add(second)
            .wrapping_add(EPOCH_2000_OFFSET);
        // C: rtcTimeMake(unixTime, millis) (src/main/common/time.c:182)
        Some(i64::from(unix_time as i32) * MILLIS_PER_SECOND + i64::from(self.millis))
    }

    /// Kalenderzeit aus Millisekunden seit 1970.
    /// C: src/main/common/time.c:81 (`rtcTimeToDateTime`)
    pub fn from_rtc(t: i64) -> Self {
        // C kürzt `t / 1000 - EPOCH_2000_OFFSET` auf `int32_t`.
        let mut unix_time = (t / MILLIS_PER_SECOND - i64::from(EPOCH_2000_OFFSET)) as i32;
        let seconds = (unix_time % 60) as u8;
        unix_time /= 60;
        let minutes = (unix_time % 60) as u8;
        unix_time /= 60;
        let hours = (unix_time % 24) as u8;
        unix_time /= 24;

        let years = (unix_time / (365 * 4 + 1)).wrapping_mul(4) as u32;
        unix_time %= 365 * 4 + 1;

        // Jahr im Vierjahresblock von hinten suchen wie in C
        let mut year = 3u32;
        while year > 0 && unix_time < i32::from(days(year, 0)) {
            year -= 1;
        }
        // Monat von hinten suchen wie in C
        let mut month = 11u32;
        while month > 0 && unix_time < i32::from(days(year, month)) {
            month -= 1;
        }

        Self {
            year: years.wrapping_add(year).wrapping_add(REFERENCE_YEAR) as u16,
            month: month.wrapping_add(1) as u8,
            day: (unix_time - i32::from(days(year, month)) + 1) as u8,
            hours,
            minutes,
            seconds,
            millis: (t % MILLIS_PER_SECOND) as u16,
        }
    }

    /// Datum um `minutes` Minuten verschoben. Ohne gültigen Monat `NONE`,
    /// denn dort liest C neben der Tabelle `days` (F-079).
    /// C: src/main/common/time.c:136 (`dateTimeWithOffset`)
    pub fn with_offset(&self, minutes: i16) -> Self {
        let Some(initial) = self.to_rtc() else {
            return Self::NONE;
        };
        // C: rtcTimeGetSeconds und rtcTimeGetMillis (src/main/common/time.c:187,192)
        let seconds = (initial / MILLIS_PER_SECOND) as i32;
        let millis = (initial % MILLIS_PER_SECOND) as u16;
        let offset = seconds.wrapping_add(i32::from(minutes) * 60);
        // C: rtcTimeMake (src/main/common/time.c:182)
        Self::from_rtc(i64::from(offset) * MILLIS_PER_SECOND + i64::from(millis))
    }
}

/// Formatierter Text nach [`format`]. Die längste Form mit Zeitzone hat
/// 29 Zeichen; mit fünfstelligem Jahr und dreistelliger Zonenstundenzahl
/// sind es 31, darum fasst der Puffer 31 Bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Text {
    buf: [u8; 31],
    len: usize,
}

impl Text {
    /// Der formatierte Text.
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(self.buf.get(..self.len).unwrap_or(&[])).unwrap_or("")
    }

    /// Hängt ein Byte an; über den Puffer hinaus wird verworfen statt zu panic.
    fn push(&mut self, byte: u8) {
        if let Some(slot) = self.buf.get_mut(self.len) {
            *slot = byte;
            self.len += 1;
        }
    }
}

/// Textform von Datum und Uhrzeit wie in C. Das Ergebnis `false` bedeutet:
/// ungültig, der Text zeigt 0000-01-01.
/// C: src/main/common/time.c:143 (`dateTimeFormat`)
pub fn format(dt: &DateTime, offset_minutes: i16, short: bool) -> (Text, bool) {
    let mut tz_hours = 0i32;
    let mut tz_minutes = 0i32;
    let mut valid = true;

    // Zeitzone anwenden, wenn nötig. Die Zonenangabe bleibt auch dann
    // erhalten, wenn das Datum danach ungültig ist, wie in C.
    let mut local = if offset_minutes != 0 {
        tz_hours = i32::from(offset_minutes) / 60;
        tz_minutes = (i32::from(offset_minutes) % 60).abs();
        dt.with_offset(offset_minutes)
    } else {
        *dt
    };

    if !local.is_valid() {
        local = DateTime::NONE;
        valid = false;
    }

    // C-FIX(F-086): Das Vorzeichen der Zeitzone kommt aus den Minuten,
    // nicht aus den ganzen Stunden.
    let sign = if offset_minutes < 0 { b'-' } else { b'+' };

    let mut text = Text {
        buf: [0; 31],
        len: 0,
    };
    let mut put = |byte: u8| text.push(byte);
    if short {
        printf(
            &mut put,
            "%04u-%02u-%02u %02u:%02u:%02u",
            &[
                Arg::U(u32::from(local.year)),
                Arg::U(u32::from(local.month)),
                Arg::U(u32::from(local.day)),
                Arg::U(u32::from(local.hours)),
                Arg::U(u32::from(local.minutes)),
                Arg::U(u32::from(local.seconds)),
            ],
        );
    } else {
        // Datetime is in ISO_8601 format, https://en.wikipedia.org/wiki/ISO_8601
        printf(
            &mut put,
            "%04u-%02u-%02uT%02u:%02u:%02u.%03u%c%02d:%02d",
            &[
                Arg::U(u32::from(local.year)),
                Arg::U(u32::from(local.month)),
                Arg::U(u32::from(local.day)),
                Arg::U(u32::from(local.hours)),
                Arg::U(u32::from(local.minutes)),
                Arg::U(u32::from(local.seconds)),
                Arg::U(u32::from(local.millis)),
                Arg::C(sign),
                Arg::I(tz_hours.abs()),
                Arg::I(tz_minutes),
            ],
        );
    }
    (text, valid)
}

/// Ortszeit in langer Form. Bei ungültigem Datum gilt die Zone 0, wie in C.
/// C: src/main/common/time.c:202 (`dateTimeFormatLocal`)
pub fn format_local(dt: &DateTime, zone_minutes: i16) -> (Text, bool) {
    let offset = if dt.is_valid() { zone_minutes } else { 0 };
    format(dt, offset, false)
}

/// Ortszeit in kurzer Form; die Zone gilt auch bei ungültigem Datum, wie in C.
/// C: src/main/common/time.c:208 (`dateTimeFormatLocalShort`)
pub fn format_local_short(dt: &DateTime, zone_minutes: i16) -> (Text, bool) {
    format(dt, zone_minutes, true)
}

/// Uhr der Firmware: die Zeit, zu der das System gestartet wurde.
/// C: `started` (src/main/common/time.c:53)
#[derive(Default)]
pub struct Rtc {
    started: i64,
}

impl Rtc {
    /// C: src/main/common/time.c:233 (`rtcHasTime`)
    pub fn has_time(&self) -> bool {
        self.started != 0
    }

    /// Millisekunden seit 1970 jetzt; `None`, wenn die Uhr nicht gestellt ist.
    /// C: src/main/common/time.c:238 (`rtcGet`)
    pub fn get(&self, now_ms: u32) -> Option<i64> {
        self.has_time()
            .then(|| self.started.wrapping_add(i64::from(now_ms)))
    }

    /// Stellt die Uhr auf `t` (Millisekunden seit 1970) zur Zeit `now_ms`.
    /// C: src/main/common/time.c:247 (`rtcSet`)
    pub fn set(&mut self, t: i64, now_ms: u32) {
        self.started = t.wrapping_sub(i64::from(now_ms));
    }

    /// Datum und Uhrzeit jetzt; `None`, wenn die Uhr nicht gestellt ist.
    /// C: src/main/common/time.c:253 (`rtcGetDateTime`)
    pub fn date_time(&self, now_ms: u32) -> Option<DateTime> {
        self.get(now_ms).map(DateTime::from_rtc)
    }

    /// Die zwei Worte (high, low) für den Neustart als Massenspeicher;
    /// (0, 0), wenn die Uhr nicht gestellt ist.
    /// C: src/main/common/time.c:272 (`rtcPersistWrite`)
    pub fn persist(&self, now_ms: u32, offset_minutes: i16) -> (u32, u32) {
        match self.get(now_ms) {
            Some(t) => {
                let work = t.wrapping_add(i64::from(offset_minutes) * 60 * MILLIS_PER_SECOND);
                ((work >> 32) as u32, (work & 0xffff_ffff) as u32)
            }
            None => (0, 0),
        }
    }
}

/// Uhr aus den zwei Worten des Massenspeichers; `None`, wenn beide 0 sind.
/// C: src/main/common/time.c:286 (`rtcPersistRead`)
pub fn from_persistent(high: u32, low: u32) -> Option<i64> {
    if high != 0 || low != 0 {
        Some(((u64::from(high) << 32) + u64::from(low)) as i64)
    } else {
        None
    }
}
