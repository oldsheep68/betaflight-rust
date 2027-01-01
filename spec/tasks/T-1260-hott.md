+++
id = "T-1260"
title = "Telemetrie Graupner HoTT"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/hott.rs", "crates/bf-io/tests/telemetry_hott.rs"]
context = [
  "ref/betaflight/src/main/telemetry/hott.c:92-140",
  "ref/betaflight/src/main/telemetry/hott.c:145-345",
  "ref/betaflight/src/main/telemetry/hott.c:352-458",
  "ref/betaflight/src/main/telemetry/hott.c:560-709",
  "ref/betaflight/src/main/telemetry/hott.h:46-105",
  "ref/betaflight/src/main/telemetry/hott.h:261-450",
  "crates/bf-io/src/data.rs",
  "crates/bf-io/tests/common/mod.rs:1-130",
  "crates/bf-io/tests/c_side.rs:38-57",
]

[[test]]
id = "T-1260-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_hott'
measure = 'Antworten, Zeitverhalten und Richtung gegen C'
expect = 'bytegleich, ausser bei den genannten Funden'
verifies = ["REQ-TLM-002"]
+++

# Telemetrie Graupner HoTT

## Ziel
Antwortet Graupner-Empfängern auf die Anfragen nach Elektro- und GPS-Modul.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction { Receive, Send }
pub struct Hott { … }
impl Hott {
    /// C: initialiseMessages
    pub fn new() -> Self;
    /// Richtung der Einzelleitung; der Aufrufer stellt die Schnittstelle nach jedem `process` um.
    pub fn direction(&self) -> Direction;
    /// C: handleHoTTTelemetry
    pub fn process(&mut self, now_us: u32, now_ms: u32, d: &FlightData, cfg: &TelemetryConfig, port: &mut impl Serial);
}
```

## Vorgaben
- `ltm.rs` und `telemetry_ltm.rs` sind das Muster für Aufbau, Stil und Test.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `#ifdef`-Zweige: Eingeschaltet sind GPS, MAG, BARO, ACC, VARIO, ESC_SENSOR_TELEMETRY, BATTERY_CONTINUE. `check…State`, `configure…Port`, `free…Port` und das Teilen der Schnittstelle entfallen, das macht der Aufrufer.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. Zeitdifferenzen mit `wrapping_sub`. `lrintf` ist `libm::rintf`.
- Die Textanzeige (`USE_HOTT_TEXTMODE`) folgt später: Anfragen mit 0x7F verwerfen, Zeiten 4000 µs und 3000 µs fest.
- Rahmen als `[u8; 44]` mit benannten Positionen statt Strukturen. Die Positionen aus dem Header zählen ab 1 und sind an einigen Stellen falsch beschriftet: Reihenfolge der Felder zählt.
- `C-FIX(F-045)`: Breite und Länge mit Betrag; `pos_NS` und `pos_EW` wie bisher.
- `volt`, `amp`, `mAh` und Höhe: untere 16 Bit. `climbrate3s` ist ein Byte.
- Beim Wechsel auf Empfang den Eingang leeren (`flushHottRxBuffer`).
- `HOTT_DEBUG` entfällt.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- 200 Abläufe mit je 1000 Aufrufen im Abstand von 200 bis 3000 µs; dazwischen Anfragen 0x80 mit 0x8A, 0x8E, 0x89, dazu 0x00 0x8E, einzelne Bytes und drei Bytes auf einmal
- `random_data` mit Breite und Länge ab 0 alle 50 Aufrufe neu; negative Koordinaten einzeln gegen gerechnete Werte: 33,5° Süd ergibt 3330 und 0, Kennung 1
- Alarmabstand `hottAlarmSoundInterval` 0, 1, 5
- nach jedem Aufruf gleich: gesendete Bytes und Betriebsart (`fc.uart_settings`: 1 Empfang, 2 Senden)

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
