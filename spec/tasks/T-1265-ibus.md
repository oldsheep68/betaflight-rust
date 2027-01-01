+++
id = "T-1265"
title = "Telemetrie FlySky IBUS"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/ibus.rs", "crates/bf-io/tests/telemetry_ibus.rs"]
context = [
  "ref/betaflight/src/main/telemetry/ibus_shared.c:64-505",
  "ref/betaflight/src/main/telemetry/ibus_shared.h:28-80",
  "ref/betaflight/src/main/telemetry/ibus.c:86-123",
  "crates/bf-io/src/data.rs",
  "crates/bf-io/tests/common/mod.rs:1-130",
  "crates/bf-io/tests/c_side.rs:76-92",
]

[[test]]
id = "T-1265-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_ibus'
measure = 'Antworten gegen C für jede Sensorart'
expect = 'bytegleich, ausser bei den genannten Funden'
verifies = ["REQ-TLM-002"]
+++

# Telemetrie FlySky IBUS

## Ziel
Antwortet FlySky-Empfängern auf Abfragen einzelner Sensoren.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Ibus { … }
impl Ibus {
    pub fn new() -> Self;
    /// C: handleIbusTelemetry
    pub fn process(&mut self, d: &FlightData, cfg: &TelemetryConfig, port: &mut impl Serial);
    /// Beantwortet eine geprüfte Anfrage von 4 Byte; liefert die Zahl der gesendeten Bytes.
    /// Auch der IBUS-Empfänger ruft sie auf. C: respondToIbusRequest
    pub fn respond(&mut self, request: &[u8; 4], d: &FlightData, cfg: &TelemetryConfig, port: &mut impl Serial) -> u8;
}
```

## Vorgaben
- `ltm.rs` und `telemetry_ltm.rs` sind das Muster für Aufbau, Stil und Test.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `#ifdef`-Zweige: Eingeschaltet sind GPS, MAG, BARO, ACC, VARIO, ESC_SENSOR_TELEMETRY, BATTERY_CONTINUE. `check…State`, `configure…Port`, `free…Port` und das Teilen der Schnittstelle entfallen, das macht der Aufrufer.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. Zeitdifferenzen mit `wrapping_sub`. `lrintf` ist `libm::rintf`.
- `USE_TELEMETRY_IBUS_EXTENDED` ist an: zusammengesetzte Sensoren 0xEF, 0xF0, 0xFD.
- Länge über alle Teile ausrechnen; ein Rahmen passt immer in die 33 Byte, trotzdem mit `get_mut` schreiben.
- `getSensorID`: Index hinter der Liste gibt es nicht, `theAddressIsWithinOurRange` prüft vorher.
- `rcThrottleToUs(x)` ist `1000.0 + x * 1000.0` in `f32`, danach abschneiden.
- Temperatur: `gyro_temperature * 10` oder mit Barometer `rintf(baro_temperature as f32 / 10.0)`, dann + 400, alles `u16`.
- `constrain(vario, SHRT_MIN, SHRT_MAX)` ändert nichts.
- Eigenes Echo überlesen wie `outboundBytesToIgnoreOnRxCount`.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- Für jede Sensorart 0 bis 255: `flysky_sensors[0]` damit belegen (je 15 Arten ein `boot_telemetry(6, …)`), alle drei Befehle, je 50 zufällige Flugzustände
- erste Adresse 1, 3 und 14: sie wird zur Basisadresse; Adressen davor und hinter der Liste bleiben ohne Antwort
- `report_cell_voltage` 0 und 1
- zufällige Bytes und halbe Rahmen dazwischen, falsche Prüfsumme; Echo mit und ohne Störung zurückgeben

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
