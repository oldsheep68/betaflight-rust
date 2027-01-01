+++
id = "T-1382"
title = "Telemetrie der Regler (KISS)"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-ESC-001"]
targets = []
paths = ["crates/bf-io/src/esc_sensor.rs", "crates/bf-io/tests/esc_sensor.rs"]
context = [
  "ref/betaflight/src/main/sensors/esc_sensor.c:52-71",
  "ref/betaflight/src/main/sensors/esc_sensor.c:90-226",
  "ref/betaflight/src/main/sensors/esc_sensor.c:251-407",
  "ref/betaflight/src/main/sensors/esc_sensor.h:36-54",
  "crates/bf-io/src/data.rs:172-210",
  "crates/bf-common/src/crc.rs:33-43",
  "crates/bf-common/src/crc.rs:44-53",
  "crates/bf-io/tests/c_side.rs:659-680",
  "crates/bf-io/tests/c_side.rs:19-22",
  "crates/bf-io/tests/common/mod.rs:59-74",
]

[[test]]
id = "T-1382-1"
level = "host"
command = 'cargo test -p bf-io --test esc_sensor'
measure = 'Messwerte, Alter und Zustand gegen esc_sensor.c über 20000 Aufrufe mit gestörten Rahmen'
expect = 'gleich, ausser bei F-087'
verifies = ["REQ-ESC-001"]
+++

# Telemetrie der Regler (KISS)

## Ziel
Die Regler reihum abfragen und ihre 10-Byte-Rahmen auswerten wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub const BAUD: u32 = 115_200;
pub struct EscSensor { … }
impl EscSensor {
    /// Alle Regler ungültig. C: escSensorInit ohne das Öffnen der Schnittstelle
    pub fn new() -> Self;
    /// Ein empfangenes Byte; überzählige verwerfen. C: escSensorDataReceive
    pub fn receive(&mut self, byte: u8);
    /// Alle 10 ms. `Some(motor)`: diesen Regler um Telemetrie bitten. C: escSensorProcess, motorRequestTelemetry
    pub fn process(&mut self, now_us: u32, motors_enabled: bool, motor_count: u8) -> Option<u8>;
    /// C: getEscSensorData(motor)
    pub fn reading(&self, motor: u8) -> EscReading;
    /// C: getEscSensorData(ESC_SENSOR_COMBINED)
    pub fn combined(&self, motor_count: u8) -> EscReading;
    pub fn timeouts(&self) -> u16;
    pub fn crc_errors(&self) -> u16;
}
```
`EscReading` kommt aus `bf_io::data`.

## Vorgaben
- `combined` rechnet bei jedem Aufruf neu, `combinedDataNeedsUpdate` entfällt. Feldtypen wie in C: `voltage` läuft als `u16` über, `rpm` als `i16` (`wrapping_add`); die Division läuft in `i32`.
- `motor_count` 0: `combined` liefert lauter 0, `process` fragt niemanden ab; C teilt dort durch 0. Werte über 8 auf 8 begrenzen.
- `// C-FIX(F-087)`: Wartezeit nach der Anfrage mit `now_us.wrapping_sub(start)`; zu Ende ab 100 ms. C rechnet mit ganzen Millisekunden: `now_us / 1000 - start_us / 1000 >= 100`. Ohne Überlauf muss es auf die Millisekunde gleich bleiben.
- Die Wartezeit nach dem Start (5 s) gilt nur einmal und braucht keinen Schutz vor dem Überlauf.
- Die Zähler für Fehler zählen immer; in C nur bei `debug_mode = ESC_SENSOR`.
- Vor der ersten Anfrage sind Puffer und Länge 0: `receive` verwirft alles.
- Prüfsumme mit `bf_common::crc::crc8_update(0, …, 0x07)`; Gleichheit mit `calculateCrc8` im Test zeigen.

## Tests
`esc_sensor_hangs_when_the_clock_wraps` in `crates/bf-io/tests/c_side.rs` zeigt Start und Aufruf. C hört auf UART2, das ist `serial_rx(1, …)`.
- C-Werte: `"esc_sensor.c:escSensorData"` als Bytes lesen. `escSensorData_t` hat 16 Bytes: Alter, Temperatur, Spannung (2), Strom (4), Ladung (4), Drehzahl (2), zwei Füllbytes; die Grösse zuerst mit dem Abstand zweier Regler belegen, `size_of` einer gleichen `#[repr(C)]`-Struktur nehmen
- `getEscSensorData` liefert `NULL` ohne Funktion ESC_SENSOR (Bit 27 von `runtimeFeatureMask`)
- `mixerRuntime.motorCount` mit `fc.set_field` auf 1, 4 und 8
- 20000 Aufrufe alle 10 ms, dazwischen: ganzer Rahmen, falsche Prüfsumme, zu wenige und zu viele Bytes, keine Antwort; nach jedem Aufruf alle Regler, `combined` und der abgefragte Regler (`"esc_sensor.c:escSensorMotor"`) gleich
- Alter: 300 Fehler in Folge, bleibt bei 255
- Wartezeit genau 99, 100 und 101 ms
- F-087: Anfrage 20 ms vor dem Überlauf, danach fragt Rust nach spätestens 110 ms den nächsten Regler ab

## Nicht im Umfang
- `esc_sensor` über DroneCAN, Öffnen der Schnittstelle, Debug-Werte

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
