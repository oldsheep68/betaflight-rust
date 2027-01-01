+++
id = "T-1255"
title = "Telemetrie FrSky Hub"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/frsky_hub.rs", "crates/bf-io/tests/telemetry_frsky_hub.rs"]
context = [
  "ref/betaflight/src/main/telemetry/frsky_hub.c:89-445",
  "ref/betaflight/src/main/telemetry/frsky_hub.c:510-627",
  "crates/bf-io/src/telemetry/mod.rs:18-50",
  "crates/bf-io/src/data.rs",
  "crates/bf-io/src/telemetry/ltm.rs:1-95",
  "crates/bf-io/tests/telemetry_ltm.rs",
  "crates/bf-io/tests/common/mod.rs:1-130",
]

[[test]]
id = "T-1255-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_frsky_hub'
measure = 'gesendete Bytes gegen C bei zufälligem Flugzustand'
expect = 'bytegleich, ausser bei den genannten Funden'
verifies = ["REQ-TLM-002"]
+++

# Telemetrie FrSky Hub

## Ziel
Sendet Messwerte an ältere FrSky-Empfänger der D-Reihe.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Default)]
pub struct FrskyHub { … }
impl FrskyHub {
    /// C: processFrSkyHubTelemetry
    pub fn process(&mut self, now_us: u32, now_ms: u32, d: &FlightData, cfg: &TelemetryConfig, port: &mut impl Serial);
}
```

## Vorgaben
- `ltm.rs` und `telemetry_ltm.rs` sind das Muster für Aufbau, Stil und Test.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `#ifdef`-Zweige: Eingeschaltet sind GPS, MAG, BARO, ACC, VARIO, ESC_SENSOR_TELEMETRY, BATTERY_CONTINUE. `check…State`, `configure…Port`, `free…Port` und das Teilen der Schnittstelle entfallen, das macht der Aufrufer.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. Zeitdifferenzen mit `wrapping_sub`. `lrintf` ist `libm::rintf`.
- `C-FIX(F-046)` Beschleunigung, `C-FIX(F-047)` Spannung; beide mit eigenem Test gegen gerechnete Werte.
- Die Kennungen in den Rahmen sind nicht maskiert, nur die zwei Datenbytes.
- `gpsFixOccurred` und `currentCell` sind Felder.
- `millis()` in `sendTime` ist `now_ms`. `% 100` negativer Höhen bleibt negativ.
- Rechnung der Drehzahl über `d.esc.rpm(&d.esc.combined)`; ohne `esc.enabled` 0.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- 20000 Aufrufe von `handleFrSkyHubTelemetry(us)` mit `random_data`, Zeitschritte 0 bis 200 ms, auch Zeiten unter 5 s
- Konfigurationen: `frsky_coordinate_format`, `frsky_unit`, `frsky_vfas_precision`, `report_cell_voltage` je 0 und 1, `gpsNoFixLatitude` und `…Longitude` zufällig, `disabledSensors` zufällig (je Konfiguration ein `boot_telemetry(1, …)`)
- Rahmen mit den Kennungen 0x24 bis 0x26, 0x3A und 0x3B in beiden Strömen vor dem Vergleich entfernen und einzeln prüfen; dazu den Strom an `0x5E` trennen
- Beispiele: 16,80 V ergibt 8 und 8 (`168 * 110 / 21 = 880`); 0,5 g ergibt 500

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
