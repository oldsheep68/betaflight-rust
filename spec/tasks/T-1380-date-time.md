+++
id = "T-1380"
title = "Datum und Uhrzeit"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-TIME-001"]
targets = []
paths = ["crates/bf-io/src/date_time.rs", "crates/bf-io/tests/date_time.rs"]
context = [
  "ref/betaflight/src/main/common/time.c:36-299",
  "ref/betaflight/src/main/common/time.h:62-93",
  "crates/bf-common/src/printf.rs:9-14",
  "crates/bf-common/src/printf.rs:92-102",
  "crates/bf-io/tests/c_side.rs:639-655",
  "crates/bf-io/tests/common/mod.rs:59-74",
]

[[test]]
id = "T-1380-1"
level = "host"
command = 'cargo test -p bf-io --test date_time'
measure = 'Umrechnung, Textformen und Uhr gegen common/time.c, je 20000 Werte'
expect = 'gleich, ausser bei F-086'
verifies = ["REQ-TIME-001"]
+++

# Datum und Uhrzeit

## Ziel
Uhr, Kalenderrechnung und Textform von Datum und Uhrzeit wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime { pub year: u16, pub month: u8, pub day: u8, pub hours: u8, pub minutes: u8, pub seconds: u8, pub millis: u16 }
impl DateTime {
    pub const NONE: Self;                                // C: rtcGetDefaultDateTime, 0000-01-01
    pub fn is_valid(&self) -> bool;                      // C: rtcIsDateTimeValid
    /// Millisekunden seit 1970. `None`: Monat nicht 1..=12, dort liest C neben der Tabelle.
    pub fn to_rtc(&self) -> Option<i64>;                 // C: dateTimeToRtcTime
    pub fn from_rtc(t: i64) -> Self;                     // C: rtcTimeToDateTime
    pub fn with_offset(&self, minutes: i16) -> Self;     // C: dateTimeWithOffset; ohne gültigen Monat NONE
}
/// Längste Form mit Zeitzone: 29 Zeichen
pub struct Text { … }
impl Text { pub fn as_str(&self) -> &str; }
/// `false`: ungültig, der Text zeigt 0000-01-01. C: dateTimeFormat
pub fn format(dt: &DateTime, offset_minutes: i16, short: bool) -> (Text, bool);
pub fn format_local(dt: &DateTime, zone_minutes: i16) -> (Text, bool);        // C: dateTimeFormatLocal
pub fn format_local_short(dt: &DateTime, zone_minutes: i16) -> (Text, bool);  // C: dateTimeFormatLocalShort
/// Uhr der Firmware. C: `started`
#[derive(Default)]
pub struct Rtc { … }
impl Rtc {
    pub fn has_time(&self) -> bool;
    pub fn get(&self, now_ms: u32) -> Option<i64>;
    pub fn set(&mut self, t: i64, now_ms: u32);
    /// `None`: Uhr nicht gestellt. C: rtcGetDateTime
    pub fn date_time(&self, now_ms: u32) -> Option<DateTime>;
    /// Die zwei Worte (high, low) für den Neustart als Massenspeicher. C: rtcPersistWrite
    pub fn persist(&self, now_ms: u32, offset_minutes: i16) -> (u32, u32);
}
pub fn from_persistent(high: u32, low: u32) -> Option<i64>;                  // C: rtcPersistRead
```

## Vorgaben
- Rechnen wie C: `year - 2000` läuft als `u32` über, die Sekunden sind `i32`; Zuweisungen an kleinere Typen mit `as`. Keine Panic, auch nicht bei Zeiten vor 2000 oder beliebigen Eingaben (`wrapping_*`).
- Die Tabelle `days` mit `get` lesen.
- Text mit `bf_common::printf::format` und denselben Formatangaben wie C; die Regeln für `%02u` stehen dort.
- `// C-FIX(F-086)`: Das Vorzeichen der Zeitzone kommt aus den Minuten, nicht aus den ganzen Stunden.
- `dateTimeSplitFormatted` entfällt, niemand ruft es auf.

## Tests
`time_zone_sign` in `crates/bf-io/tests/c_side.rs` zeigt den Aufruf von C. `dateTime_t` hat 10 Bytes: Jahr, Monat, Tag, Stunde, Minute, Sekunde, ein Füllbyte, Millisekunden. Statische Funktionen heissen `"time.c:dateTimeToRtcTime"` usw.
- `to_rtc`/`from_rtc`: jeder Tag von 2000-01-01 bis 2037-12-31, dazu 20000 zufällige Zeiten von 1970 bis 2038 (auch vor 2000)
- `is_valid`: je Feld die Grenze und ihre beiden Nachbarn
- Textformen: 20000 zufällige Zeiten mit Zeitzonen von -780 bis 780, kurz und lang, auch ungültige Daten; Zeitzonen -59 bis -1 getrennt mit dem richtigen Vorzeichen prüfen
- Uhr: `rtcSetDateTime`, `rtcGetDateTime`, `rtcHasTime` bei verschiedenen `fc.set_time`
- `persist`: Hin- und Rückweg, Uhr nicht gestellt ergibt (0, 0)

## Nicht im Umfang
- CLI-Befehl `rtc`, Backup-Register, FAT-Zeitstempel

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
