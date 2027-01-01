+++
id = "T-1327"
title = "Telemetrie Jeti EX Bus"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/jeti.rs", "crates/bf-io/tests/telemetry_jeti.rs"]
context = [
  "ref/betaflight/src/main/telemetry/jetiexbus.c:62-92",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:98-123",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:127-193",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:212-220",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:222-243",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:250-316",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:318-332",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:335-351",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:351-478",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:209-493",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:493-536",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:538-549",
  "ref/betaflight/src/main/telemetry/jetiexbus.c:208-220",
  "ref/betaflight/src/main/rx/jetiexbus.c:96-108",
  "ref/betaflight/src/main/rx/jetiexbus.h:32-44",
  "crates/bf-io/src/data.rs:83-175",
  "crates/bf-io/src/data.rs:175-205",
  "crates/bf-io/src/data.rs:212-217",
  "crates/bf-io/src/data.rs:221-279",
  "crates/bf-io/tests/c_side.rs:374-379",
  "crates/bf-io/tests/c_side.rs:382-409",
  "crates/bf-io/tests/c_side.rs:95-98",
]

[[test]]
id = "T-1327-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_jeti'
measure = 'gesendete Rahmen gegen C über 200 Flugzustände zu je 600 Anfragen'
expect = 'gleich'
verifies = ["REQ-TLM-002"]
+++

# Telemetrie Jeti EX Bus

## Ziel
Beantwortet die Anfragen eines Jeti-Empfängers: zuerst die Namen und Einheiten der Messwerte, danach die Werte.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Muster für Aufbau und Stil: `ltm.rs`.

## Schnittstelle
```rust
/// Ein Rahmen, höchstens 34 Bytes
pub struct JetiFrame { … }
impl JetiFrame { pub fn as_slice(&self) -> &[u8]; }

pub struct JetiTelemetry { … }   // exSensorEnabled, firstActiveSensor, item, sensorDescriptionCounter, requestLoop, allSensorsActive
impl JetiTelemetry {
    /// C: initJetiExBusTelemetry. `debug_on`: debugMode ist nicht DEBUG_NONE
    pub fn new(d: &FlightData, debug_on: bool) -> Self;
    /// Antwort auf Anfrage Nummer `packet`. C: sendJetiExBusTelemetry
    pub fn answer(&mut self, packet: u8, d: &FlightData, debug: &[i16; 8]) -> JetiFrame;
}
```

## Vorgaben
- `#ifdef`-Zweige GPS, VARIO, ACC, DSHOT und ESC_SENSOR sind eingeschaltet.
- `FEATURE_GPS` und die anderen Namen stehen in `bf_config::validate_rx`; `FEATURE_ESC_SENSOR` ist `1 << 27`. Sensoren: `d.has(sensors::BARO)` usw. Spannungs- und Strommessung: `d.battery.voltage_configured`, `amperage_configured`.
- Werte: `getLegacyBatteryVoltage()` ist `d.battery.legacy_voltage()`; die Leistung ist `voltage as i32 * amperage / 1000` mit `wrapping_mul`; `accADC / acc_1G` ist in C eine Division durch `acc.dev.acc_1G`, das in `FlightData` nur als Kehrwert steht. `acc_1G` ist im Test 2048 (`u16`): im Modul als Konstante festhalten geht nicht, deshalb `1.0 / d.acc_1g_rec` runden (`libm::roundf`) und damit teilen.
- Drehzahl: Summe der `rpm` aller gültigen Regler, dann `lrintf(erpmToRpm(sum) / 10.0 / anzahl)`; `EscData::rpm` zeigt die Rechnung. Ohne eingeschaltete Reglerdaten (`d.esc.enabled` 0) liefert C 0.
- Texte sind Bytes, das Gradzeichen ist 0xB0: `b"\xB0"`.
- Ist kein Messwert aktiv, folgen auf die Bezeichnungen weitere Bezeichnungen, `C-FIX(F-075)`: `requestLoop` geht dann nicht unter 1.
- `calcCRC8` rechnet mit `u8` und dem Schieben von `0x0e090700`; `crc << 1` und `crc << 2` laufen über.
- Die Prüfsumme `jetiExBusCalcCRC16` hier als private Funktion. `bf-rx` nicht einbinden.
- Alle Zugriffe auf den Puffer mit `get_mut`, nie Panic. Zuviel fällt weg.

## Tests
Testdatei beginnt mit `mod common;`. Start wie `jeti()` in `c_side.rs`; die Hilfsfunktionen `init_rx_telemetry` und `jeti_answer` in die Testdatei übernehmen.
- 200 Zustände aus `random_data`, je mit neu gestartetem C (`Fc::full()`, sonst stimmen die statischen Variablen nicht) und 600 Anfragen. Der Flugzustand wechselt alle 20 Anfragen, die Einschaltung der Sensoren bleibt. Mindestens ein Messwert ist immer aktiv.
- Bei der Hälfte der Zustände `debugMode` auf 1 und `debug` (`[i16; 8]`) mit Zufallswerten beschreiben
- GPS eingeschaltet, Empfänger noch nicht erkannt (`sensors::GPS` fehlt), später erkannt
- F-075 nur in Rust: 1000 Anfragen ohne Messwerte, alle Rahmen sind Bezeichnungen und höchstens 34 Bytes lang

## Nicht im Umfang
- Zeitpunkt der Antwort und Erkennen der Anfrage (T-1325)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
