+++
id = "T-1275"
title = "Telemetrie CRSF: Rahmen"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/crsf.rs", "crates/bf-io/tests/telemetry_crsf.rs"]
context = [
  "ref/betaflight/src/main/telemetry/crsf.c:233-248",
  "ref/betaflight/src/main/telemetry/crsf.c:276-700",
  "ref/betaflight/src/main/rx/crsf_protocol.h:30-157",
  "ref/betaflight/src/main/common/explog_approx.c:76-99",
  "crates/bf-io/src/telemetry/mod.rs:46-80",
  "crates/bf-common/src/sbuf.rs:82-180",
  "crates/bf-io/src/data.rs",
  "crates/bf-io/tests/common/mod.rs:45-130",
  "crates/bf-io/tests/common/mod.rs:246-270",
  "crates/bf-io/tests/common/mod.rs:331-342",
  "crates/bf-io/tests/c_side.rs:184-209",
]

[[test]]
id = "T-1275-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_crsf'
measure = 'jeder Rahmen gegen C'
expect = 'bytegleich'
verifies = ["REQ-TLM-002"]
+++

# Telemetrie CRSF: Rahmen

## Ziel
Baut die Rahmen für TBS Crossfire, Tracer und ExpressLRS.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn gps(d: &FlightData) -> Frame;
pub fn gps_time(d: &FlightData) -> Frame;
pub fn gps_extended(d: &FlightData) -> Frame;
pub fn vario(d: &FlightData) -> Frame;
pub fn baro(d: &FlightData) -> Frame;
pub fn mag(d: &FlightData) -> Frame;
pub fn battery(d: &FlightData, cfg: &TelemetryConfig) -> Frame;
pub fn altitude(d: &FlightData) -> Frame;
pub fn heartbeat() -> Frame;
pub fn attitude(d: &FlightData) -> Frame;
/// `rescue_min_sats`: Mindestzahl Satelliten, wenn GPS Rescue eingerichtet ist
pub fn flight_mode(d: &FlightData, rescue_min_sats: Option<u8>) -> Frame;
/// `board`: `SystemConfig::boardIdentifier` ohne Nullen
pub fn device_info(board: &[u8]) -> Frame;
```

## Vorgaben
- `ltm.rs` und `telemetry_ltm.rs` sind das Muster für Aufbau, Stil und Test.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `#ifdef`-Zweige: Eingeschaltet sind GPS, MAG, BARO, ACC, VARIO, ESC_SENSOR_TELEMETRY, BATTERY_CONTINUE. `check…State`, `configure…Port`, `free…Port` und das Teilen der Schnittstelle entfallen, das macht der Aufrufer.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. Zeitdifferenzen mit `wrapping_sub`. `lrintf` ist `libm::rintf`.
- Alle Rahmen mit `Frame::new(0xC8, art, |w| …)`; Länge und Prüfsumme kommen von dort. Zahlen mit dem höchsten Byte zuerst: `w.u16_be`, `w.u32_be`.
- `log_approx` gibt es noch nicht: aus src/main/common/explog_approx.c als private Funktion übernehmen; bitgleich, denn das Ergebnis wird gerundet.
- `verticalSpeed * sign` rechnet in `int`; -32768 ist erlaubt.
- `decidegrees2Radians10000`: Schleifen wie in C, `f32`, `RAD` ist `core::f32::consts::PI / 180.0` in `f32`.
- `flightPlanNavIsRescuePlanActive()` ist `false`.
- Name der Firmware im Rahmen 0x29: `Betaflight: ` und Boardkennung, je mit einer 0 am Ende wie `sbufWriteStringWithZeroTerminator`.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- je Rahmen 5000 mal `random_data`, `apply`, `c_crsf_frame(&fc, "crsfFrame…")`; Vergleich mit `assert_bytes`
- `report_cell_voltage` 0 und 1
- Steigrate: alle 65536 Werte von `vario`
- Flugmodus: jede Betriebsart einzeln, scharf und nicht scharf, `boxes` mit Bit 8 und 10, `airmode`; dazu ein Start mit `FailsafeConfig::failsafe_procedure = 2`, dann ist `rescue_min_sats` der Wert aus `GpsRescueConfig::minSats`

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
