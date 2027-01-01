+++
id = "T-578"
title = "Beschleunigungssensor: Verarbeitung und Kalibrierung"
status = "done"
layer = "core"
depends = ["T-540", "T-560", "T-240"]
requirements = ["REQ-GYRO-002"]
targets = []
paths = ["crates/bf-sensors/src/acceleration.rs", "crates/bf-sensors/tests/acceleration.rs"]
context = [
  "ref/betaflight/src/main/sensors/acceleration.c:56-150",
  "ref/betaflight/src/main/sensors/acceleration_init.c:55-118",
  "ref/betaflight/src/main/sensors/acceleration_init.c:388-548",
  "crates/bf-oracle/src/gyro.rs:196-242",
  "crates/bf-sensors/src/alignment.rs",
]

[[test]]
id = "T-578-T1"
level = "host"
command = 'cargo test -p bf-sensors --test acceleration'
measure = 'Folgen nach der Liste unter Vorgaben gegen bf-oracle'
expect = 'Werte höchstens 1e-4 relativ abweichend, Nullpunkte und Speicheraufträge gleich'
verifies = ["REQ-GYRO-002"]
+++

# Beschleunigungssensor: Verarbeitung und Kalibrierung

## Ziel
Beschleunigungen für die Lageschätzung: ausgerichtet, kalibriert, gefiltert, dazu Betrag und Ruck.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum AccEvent { None, /** Konfiguration geändert, bitte speichern */ Save }
pub struct Acceleration { pub adc: Vector3, pub jerk: Vector3, pub magnitude: f32, pub jerk_magnitude: f32, pub updated_once: bool, … }
impl Acceleration {
    pub fn new(config: &AccelerometerConfig, orientation: SensorOrientation, acc_1g: u16, sample_rate_hz: u16) -> Self;
    pub fn update(&mut self, raw: [i16; 3], config: &mut AccelerometerConfig) -> AccEvent;
    pub fn start_calibration(&mut self);  pub fn is_calibrated_now(&self) -> bool;   // accIsCalibrationComplete
    pub fn inflight_start(&mut self);  pub fn inflight_save(&mut self);  pub fn inflight_done(&self) -> bool;
    pub fn set_inflight_enabled(&mut self, on: bool);                                 // FEATURE_INFLIGHT_ACC_CAL
}
```

## Vorgaben
- Die Nullpunkte gehören zur Konfiguration (`config.zero`); C hält einen Zeiger darauf. `calibration_completed`, `trims` ebenso in `config` ändern.
- Reihenfolge in `update`: ausrichten → Kalibrierung → Kalibrierung im Flug → Nullpunkt abziehen → Tiefpass PT2 (nur wenn Grenzfrequenz und Abtastrate ungleich 0) → Ruck → Beträge.
- Ganzzahl-Rundung bei negativen Summen wie C (`(a + 200) / 400` schneidet zur Null ab); Zuweisung an `i16` mit `as i16`. `a[axis] += adc` addiert `f32` auf `i32`: erst als `f32` addieren, dann abschneiden.
- `inflight_start` setzt 50 Zyklen (`InflightcalibratingA`), `inflight_save` den Übernahmeauftrag.
- `acc_1g` 0 → Kehrwert 0 statt Unendlich.
- `bf_acc_init` verbraucht am Ende eine Nullprobe, damit der Vorgängerwert für den Ruck 0 ist; Rust beginnt ohne diese Probe mit 0.
- Folgen: Grenzfrequenz 0 / 10 / 25 Hz bei 1000 Hz und 800 Hz; Ausrichtungen `Cw0`, `Cw180Flip`, frei; `acc_1g` 2048 und 4096; Werte bis ±32767; Kalibrierung mit positiven und negativen Mittelwerten (400 Proben, danach 100 weitere vergleichen); Kalibrierung im Flug mit und ohne Übernahme (`bf_acc_inflight`).

## Nicht im Umfang
- Erkennen des Sensors, Mittelwerte für CRSF-Telemetrie, `acc_trim`-Befehle

## Fertig wenn
- Alle Tests bestanden
