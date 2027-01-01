+++
id = "T-950"
title = "DShot: Drehzahl und Zusatzdaten der Regler"
status = "done"
layer = "driver"
depends = []
requirements = ["REQ-MOT-003"]
targets = []
paths = ["crates/bf-drivers/src/dshot_telemetry.rs", "crates/bf-drivers/tests/dshot_telemetry.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-common/src/filter.rs:120-172",
  "ref/betaflight/src/main/drivers/dshot.h:36-120",
  "ref/betaflight/src/main/drivers/dshot.c:178-455",
]

[[test]]
id = "T-950-1"
level = "host"
command = 'cargo test -p bf-drivers --test dshot_telemetry'
measure = 'alle 65536 Rohwerte mit und ohne Zusatzdaten, 5000 Zyklen mit vier Motoren, Güte über 30 s gegen C'
expect = 'bitgleich'
verifies = ["REQ-MOT-003"]
+++

# DShot: Drehzahl und Zusatzdaten der Regler

## Ziel
Aus den Rohwerten der Regler werden Drehzahl, Temperatur, Spannung und Strom.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub const INVALID: u32 = 0xffff;
#[derive(Clone, Copy, Default)] pub struct MotorTelemetry { pub raw: u16, pub data: [u16; 8], pub types: u8, pub max_temp: u8, pub rpm: f32, pub frequency_hz: f32 }
pub struct Telemetry { pub motors: [MotorTelemetry; 8], pub min_frequency_hz: f32, pub rpm_average: f32, pub pending: bool, … }
impl Telemetry {
    /// `edt` = useDshotEdt (2 = FORCE)
    pub fn new(motor_count: usize, pole_count: u8, edt: u8, lpf_hz: u16, looptime_us: u32) -> Self;
    pub fn update(&mut self);                       // updateDshotTelemetry; nur wenn `pending`
    pub fn all_active(&self) -> bool;
    pub fn clean(&mut self);                        // dshotCleanTelemetryData
    pub fn erpm(&self, motor: usize) -> u16;
}
/// Güte über 1 s in zehn Abschnitten
#[derive(Clone, Copy, Default)] pub struct Quality { … }
impl Quality { pub fn update(&mut self, valid: bool, now_ms: u32); pub fn invalid_percent(&self, active: bool) -> i16; }
```

## Vorgaben
- `value` startet je Motor ohne Wert; ein EDT-Rahmen ohne bekannten Typ behält in C den vorigen Typ. Weil der Index höchstens 7 ist, kommt das nicht vor.
- `telemetryData` ist `u16`: Drehzahlen über 65535 werden abgeschnitten, die Umdrehungen (`rpm`) nicht.
- `INVALID` (0xffff) aus `dshot_decode_eRPM_telemetry_value` steht für Mantisse 0.
- `pending` entspricht `rawValueState == NOT_PROCESSED`; nach `update` falsch. `clean` setzt alles auf 0.
- `maxTemp` ist `u8`. `DSHOT_EDT_FORCE` mit `motor_types.h` prüfen.
- `min_frequency_hz` ohne Motoren ist `f32::MAX`.
- `rpm`, `frequency_hz` und Mittelwert überleben `clean` wie in C (eigene Variablen).
- `pole_count` 0 ergibt unendlich; hier wie 2 behandeln.
- C-Seite: Konfiguration mit `dev_useDshotTelemetry = 1`, `dev_motorProtocol = 6`; nach `fc.boot` `dshotMotorCount` (`u8`) auf 4 setzen und `initDshotTelemetry(u32)` aufrufen. Rohwerte in `dshotTelemetryState` schreiben: 12 Byte Kopf, dann je Motor 20 Byte (`rawValue` u16, acht `u16`, `telemetryTypes`, `maxTemp`); `rawValueState` nach 8 Motoren und 22 `u32` (Offset 260), Wert für NOT_PROCESSED aus `dshot.h`. Ausgaben: `motorFrequencyHz`, `dshotRpm` (`[f32; 8]`), `minMotorFrequencyHz`, `dshotRpmAverage`.
- Güte: `updateDshotTelemetryQuality(*mut u8, bool, u32)`.

## Nicht im Umfang
- Empfang der Signale (T-955), ESC-Sensor über UART

## Fertig wenn
- Alle Tests bestanden
