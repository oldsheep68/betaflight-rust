+++
id = "T-1240"
title = "GPS: Protokoll NMEA"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-GPS-001"]
targets = []
paths = ["crates/bf-io/src/gps/nmea.rs", "crates/bf-io/tests/gps_nmea.rs"]
context = [
  "ref/betaflight/src/main/common/gps_conversion.c:32-71",
  "ref/betaflight/src/main/io/gps.c:1812-1839",
  "ref/betaflight/src/main/io/gps.c:1846-1867",
  "ref/betaflight/src/main/io/gps.c:1834-1840",
  "ref/betaflight/src/main/io/gps.c:1869-1987",
  "ref/betaflight/src/main/io/gps.c:1989-2052",
  "ref/betaflight/src/main/io/gps.c:387-401",
  "crates/bf-io/src/gps/mod.rs",
  "crates/bf-io/src/data.rs:62-104",
  "crates/bf-io/tests/common/mod.rs:348-357",
  "crates/bf-io/tests/common/mod.rs:360-363",
  "crates/bf-io/tests/common/mod.rs:366-430",
  "crates/bf-io/tests/common/mod.rs:433-436",
  "crates/bf-io/tests/c_side.rs:212-230",
]

[[test]]
id = "T-1240-1"
level = "host"
command = 'cargo test -p bf-io --test gps_nmea'
measure = 'Zustand nach jedem Byte gegen C'
expect = 'gleich'
verifies = ["REQ-GPS-001"]
+++

# GPS: Protokoll NMEA

## Ziel
Liest Position, Höhe, Geschwindigkeit, Genauigkeit und Satelliten aus NMEA-Sätzen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// 1e-7 Grad. C: GPS_coord_to_degrees; `text` endet am ersten Nullbyte oder am Ende
pub fn coord_to_degrees(text: &[u8]) -> u32;
pub struct Nmea { … }          // gps_msg, string[16], param, offset, parity, checksum_param, gps_frame, svMessageNum, nmeaFixMode, nmeaFixModeTimeMs
impl Nmea {
    pub fn new() -> Self;
    /// Ein Byte vom Empfänger. `true`: neue Lösung. C: gpsNewFrameNMEA
    pub fn push(&mut self, byte: u8, now_ms: u32, gps: &mut GpsState) -> bool;
    /// Uhrzeit aus dem letzten gültigen RMC-Satz mit Datum und Zeit ungleich 0; danach `None`. C: rtcSetDateTime
    pub fn take_time(&mut self) -> Option<DateTime>;
}
```

## Vorgaben
- Der Textpuffer hat 16 Bytes und behält alte Zeichen: `parseFieldNmea` liest bei kurzen Feldern Reste des vorigen Feldes (`str[5]`, `str[7]`). Genau so nachbilden.
- `C-FIX(F-064)`: Satellitennummer 0 (Meldungsnummer 0 im Satz GSV) übergehen. C schreibt dort vor das Feld.
- `C-FIX(F-066)`: `src[i + mult] = 0` nur innerhalb der 16 Bytes; ausserhalb entfällt das Schreiben, das Ende des Puffers gilt als Textende.
- `C-FIX(F-067)`: Hundertstel der Uhrzeit sind `time % 100`, in C steht `time & 100`.
- Jeder Zugriff auf `string` und `sats` mit `get`/`get_mut`, nie Panic, auch bei beliebigen Bytes.
- Alle Rechnungen in `u32`/`u8` mit `wrapping_…`, Zuweisungen kürzen mit `as`. `* 5144L / 1000L` ebenfalls in `u32`.
- `latitude *= -1`: Der Wert ist `i32`, `wrapping_neg`.
- Satelliten werden schon beim Lesen eingetragen, vor der Prüfsumme (`C-COMPAT`).
- Ob die Uhr schon gestellt ist, weiss der Aufrufer; `take_time` liefert jede gültige Zeit.

## Tests
Testdatei beginnt mit `mod common;`. Start mit `boot_gps(0, |_| {})`, Bytes mit `gps_byte`, Vergleich mit `gps_state`. Die Zeit in C stellt `fc.set_time`.
- 300 Abläufe mit je 200 zufälligen Sätzen GGA, RMC, GSV (Meldung 1 bis 4), GSA und unbekannten; Kennung GP, GN, GL
- Felder zufällig: leer, kurz, mit und ohne Dezimalpunkt, 1 bis 15 Zeichen, negativ, `S`/`W`, Buchstaben statt Ziffern
- falsche Prüfsumme, Prüfsumme in Kleinbuchstaben, abgebrochene Sätze, `$` mitten im Satz, Zeilenende nur `\n`
- Zeit springt 0 bis 3000 ms je Satz, damit `NMEA_FIX_MODE_TIMEOUT_MS` greift
- nach jedem Byte Rückgabewert, nach jedem Satz `GpsState` vollständig gleich
- Dezimalpunkt in C-Vergleichen höchstens an Stelle 12 (F-066), Meldungsnummer nie 0 (F-064); beide Fälle, F-067 und beliebige Bytes ohne Panic in eigenen Tests

## Nicht im Umfang
- Öffnen der Schnittstelle, Einstellen des Empfängers, Uhr der Firmware

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
