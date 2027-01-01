+++
id = "T-1242"
title = "GPS: Datum und Uhrzeit"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-GPS-001"]
targets = []
paths = ["crates/bf-io/src/gps/time.rs", "crates/bf-io/tests/gps_time.rs"]
context = [
  "ref/betaflight/src/main/io/gps.c:2133-2136",
  "ref/betaflight/src/main/io/gps.c:2139-2172",
  "ref/betaflight/src/main/io/gps.c:2402-2404",
  "ref/betaflight/src/main/io/gps.c:2407-2416",
  "ref/betaflight/src/main/io/gps.c:2419-2431",
  "ref/betaflight/src/main/io/gps.c:2435-2565",
  "ref/betaflight/src/main/io/gps.c:2227-2261",
  "ref/betaflight/src/main/io/gps.c:2207-2225",
  "ref/betaflight/src/main/io/gps.c:2327-2335",
  "crates/bf-io/src/gps/mod.rs:71-79",
  "crates/bf-io/src/data.rs:62-104",
  "crates/bf-io/tests/common/mod.rs:348-357",
  "crates/bf-io/tests/common/mod.rs:360-363",
  "crates/bf-io/tests/common/mod.rs:366-430",
  "crates/bf-io/tests/common/mod.rs:439-450",
  "crates/bf-io/tests/c_side.rs:233-249",
]

[[test]]
id = "T-1242-1"
level = "host"
command = 'cargo test -p bf-io --test gps_time'
measure = 'Datum und Uhrzeit gegen C'
expect = 'gleich'
verifies = ["REQ-GPS-001"]
+++

# GPS: Datum und Uhrzeit

## Ziel
Rechnet zwischen GPS-Zeit, Unix-Zeit und Kalender um.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn from_unix(seconds: i64, millis: u16) -> DateTime;                               // C: gpsUnixSecondsToDateTime
/// Sekunden seit 1970; 0 bei unbrauchbaren Angaben. C: gpsDateTimeToEpoch mit `valid`
pub fn to_epoch(t: &DateTime) -> u32;
/// Kalenderzeit plus Nanosekunden, die negativ sein können. C: gpsDateTimeFromNavPvt nach der Prüfung von `valid`
pub fn with_nanos(t: DateTime, nano: i32) -> DateTime;
pub fn from_week(week: i16, time_of_week_ms: u32, time_of_week_ns: i32) -> DateTime;    // C: gpsWeekTimeToDateTime
/// Unix-Zeit in ms für die Uhr der Firmware
pub fn to_unix_ms(t: &DateTime) -> i64;
```

## Vorgaben
- `millis` in `DateTime` ist bei `with_nanos` das Ergebnis; der Eingabewert zählt nicht.
- Kein Indexzugriff ohne Prüfung: Monat 0 oder über 12 darf nicht abbrechen (Tage im Monat: 31).
- Zeiten vor 1970 entstehen nur aus beschädigten Meldungen: keine Panic, keine Endlosschleife, Wert beliebig.
- Zählen der Jahre wie in C mit einer Schleife; Grenze bei 65535.
- `to_epoch` rechnet in `i64` und kürzt auf `u32`.

## Tests
Testdatei beginnt mit `mod common;`.
- `from_unix` gegen `gpsUnixSecondsToDateTime` (Ziel: 12 Bytes, Aufbau wie `gpsDateTime_t`): 100000 zufällige Zeiten von 1970 bis 2100, dazu jede Jahres- und Monatsgrenze sowie der 28./29. Februar, jeweils eine Sekunde davor und danach
- `to_epoch` gegen `gpsDateTimeToEpoch`, auch mit Werten ausserhalb der Grenzen und Sekunde 60
- `with_nanos` über eine Meldung NAV-PVT, `from_week` über NAV-SOL mit `boot_gps(1, |_| {})`, `gps_byte` und `gps_state`: 20000 Fälle, Nanosekunden −1 200 000 000 bis 1 200 000 000, gehäuft an Tages-, Monats- und Jahreswechseln
- `to_unix_ms` und `from_unix` heben sich auf
- beliebige Eingaben ohne Panic

## Nicht im Umfang
- Lesen der UBX-Meldungen (T-1245)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
