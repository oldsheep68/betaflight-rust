+++
id = "T-1285"
title = "Telemetrie ImmersionRC Ghost"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/ghst.rs", "crates/bf-io/tests/telemetry_ghst.rs"]
context = [
  "ref/betaflight/src/main/telemetry/ghst.c:68-215",
  "ref/betaflight/src/main/telemetry/ghst.c:249-370",
  "ref/betaflight/src/main/rx/ghst_protocol.h:36-125",
  "crates/bf-io/src/telemetry/mod.rs:18-80",
  "crates/bf-common/src/sbuf.rs:82-150",
  "crates/bf-io/src/data.rs",
  "crates/bf-io/tests/common/mod.rs:45-130",
  "crates/bf-io/tests/common/mod.rs:246-270",
  "crates/bf-io/tests/c_side.rs:8-24",
  "crates/bf-io/tests/c_side.rs:93-140",
]

[[test]]
id = "T-1285-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_ghst'
measure = 'Folge, Zeitpunkt und Inhalt aller Rahmen gegen C'
expect = 'bytegleich, ausser bei den genannten Funden'
verifies = ["REQ-TLM-002"]
+++

# Telemetrie ImmersionRC Ghost

## Ziel
Sendet Messwerte an Ghost-Empfänger.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Ghst { … }
impl Ghst {
    /// C: initGhstTelemetry
    pub fn new(d: &FlightData, cfg: &TelemetryConfig) -> Self;
    /// C: handleGhstTelemetry
    pub fn process(&mut self, now_us: u32, d: &FlightData, cfg: &TelemetryConfig) -> Option<Frame>;
}
```

## Vorgaben
- `ltm.rs` und `telemetry_ltm.rs` sind das Muster für Aufbau, Stil und Test.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `#ifdef`-Zweige: Eingeschaltet sind GPS, MAG, BARO, ACC, VARIO, ESC_SENSOR_TELEMETRY, BATTERY_CONTINUE. `check…State`, `configure…Port`, `free…Port` und das Teilen der Schnittstelle entfallen, das macht der Aufrufer.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. Zeitdifferenzen mit `wrapping_sub`. `lrintf` ist `libm::rintf`.
- Rahmen mit `Frame::new(0x89, art, |w| …)`; Zahlen mit dem kleinsten Byte zuerst.
- MSP folgt später.
- `C-FIX(F-043)`: ohne Einträge im Sendeplan `None`. `C-COMPAT(F-044)`: Steigrate bleibt 0, der Eintrag dafür zählt nie.
- `currentTimeUs >= last + CYCLE / count` ohne Vorzeichen: `now >= last.wrapping_add(…)`.
- `ghstScheduleIndex` beginnt bei 0.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- Start wie `ghst` in `c_side.rs`; Rahmen mit `take_rx_telemetry(&fc, "ghst.c")`
- 150 Läufe mit je 300 Durchgängen, Abstand 0 bis 60 ms, einige über den Überlauf der µs-Uhr; `sensors`, `features`, `disabledSensors`, `voltage_configured`, `amperage_configured` je Lauf zufällig und fest, übriger Flugzustand alle 10 Durchgänge neu
- Läufe ohne Einträge im Sendeplan nicht in C ausführen (Teilung durch 0 bricht am PC ab): `fc.read::<u8>("ghstScheduleCount")` prüfen und dort nur Rust testen
- `report_cell_voltage` 0 und 1

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
