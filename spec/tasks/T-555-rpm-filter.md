+++
id = "T-555"
title = "RPM-Filter"
status = "done"
layer = "core"
depends = ["T-240"]
requirements = ["REQ-GYRO-002"]
targets = []
paths = ["crates/bf-flight/src/rpm_filter.rs", "crates/bf-flight/tests/rpm_filter.rs"]
context = [
  "ref/betaflight/src/main/flight/rpm_filter.c:36-167",
  "crates/bf-common/src/filter.rs:421-496",
  "crates/bf-oracle/src/gyro.rs:63-73",
  "crates/bf-oracle/src/gyro.rs:158-163",
  "crates/bf-oracle/src/gyro.rs:225-242",
  "spec/contracts/pg/0544-rpmFilterConfig.toml",
]

[[test]]
id = "T-555-T1"
level = "host"
command = 'cargo test -p bf-flight --test rpm_filter'
measure = 'je Einstellung 20000 Schritte mit wechselnden Drehzahlen gegen bf-oracle'
expect = 'höchstens 0,01 °/s Abweichung je Achse'
verifies = ["REQ-GYRO-002"]
+++

# RPM-Filter

## Ziel
Notch-Filter folgen den gemeldeten Motordrehzahlen und ihren Oberwellen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq)] pub struct RpmFilterConfig { pub harmonics: u8, pub weights: [u8; 3], pub min_hz: u8, pub fade_range_hz: u16, pub q: u16, pub lpf_hz: u16 }
impl RpmFilterConfig { pub fn from_bytes(b: &[u8]) -> Option<Self> }   // Gruppe 544; Offsets im Vertrag
/// Was C über Funktionen abfragt
pub struct MotorRpm<'a> { pub telemetry: bool, pub hz: &'a [f32], pub cycle_time_multiplier: f32 }
pub struct RpmFilter { … }
impl RpmFilter {
    pub fn new(config: &RpmFilterConfig, looptime_us: u32) -> Self;
    pub fn run(&mut self, input: &mut [f32; 3], motors: &MotorRpm);
}
```

## Vorgaben
- `getMotorCount()` = `hz.len()`, höchstens 8 benutzen. `getMotorFrequencyHz(m)` = `hz[m]`. `useDshotTelemetry` = `telemetry`. `schedulerGetCycleTimeMultiplier()` = `cycle_time_multiplier`.
- `harmonics` auf 3 begrenzen; `lpf_hz` und andere Teiler 0 dürfen nicht zu Panic führen.
- Die schrittweise Aktualisierung (wenige Notches je Aufruf) und die Reihenfolge Motor/Oberwelle genau übernehmen: sie bestimmt das Ergebnis.
- Fragt C beim Einrichten Bedingungen ab, die hier erst bei `run` bekannt sind (Telemetrie, Motorzahl), im Test vor `rpmFilterInit` und vor `rpmFilterRun` dieselben Werte setzen und die Entscheidung in `run` treffen.
- Einstellungen: Standard (harmonics 3, Gewichte 100/100/100, min 100, fade 50, q 500, lpf 150) mit 125 und 250 µs; harmonics 1; harmonics 3 mit Gewichten 100/0/80; harmonics 0; 8 Motoren; Telemetrie aus.
- Drehzahlen: 0 bis 600 Hz, langsam ändernd, dazu Sprünge; auch genau `min_hz`, `min_hz + fade` und oberhalb der halben Abtastrate. `cycle_time_multiplier` 1,0 und 1,05.

## Nicht im Umfang
- Drehzahlen aus DShot-Telemetrie

## Fertig wenn
- Alle Tests bestanden
