+++
id = "T-575"
title = "Gyro: vollständige Verarbeitungskette"
status = "done"
layer = "core"
depends = ["T-540", "T-550", "T-555", "T-565", "T-570"]
requirements = ["REQ-GYRO-002"]
targets = []
paths = ["crates/bf-sensors/src/gyro.rs", "crates/bf-sensors/tests/gyro.rs"]
context = [
  "ref/betaflight/src/main/sensors/gyro.c:390-460",
  "ref/betaflight/src/main/sensors/gyro.c:492-555",
  "ref/betaflight/src/main/sensors/gyro_filter_impl.c:22-95",
  "crates/bf-oracle/src/gyro.rs:75-103",
  "crates/bf-oracle/src/gyro.rs:164-195",
  "crates/bf-oracle/src/gyro.rs:225-242",
  "crates/bf-sensors/src/alignment.rs",
  "crates/bf-sensors/src/gyro_cal.rs",
  "crates/bf-sensors/src/gyro_guard.rs",
  "crates/bf-sensors/src/gyro_filters.rs",
]

[[test]]
id = "T-575-T1"
level = "host"
command = 'cargo test -p bf-sensors --test gyro'
measure = 'vier vollständige Läufe von der Kalibrierung an, je mindestens 60000 Proben, nach jeder Filterung alle Ausgaben gegen bf-oracle'
expect = 'gyro_adc bitgleich; gefiltert und für die Lage höchstens 0,01 °/s Abweichung; Überlauf und Gierspin in jedem Schritt gleich'
verifies = ["REQ-GYRO-002"]
+++

# Gyro: vollständige Verarbeitungskette

## Ziel
Aus Rohwerten des Sensors entstehen dieselben gefilterten Drehraten wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct GyroSetup { pub config: GyroConfig, pub dyn_notch: DynNotchConfig, pub rpm: RpmFilterConfig, pub orientation: SensorOrientation,
    pub scale: f32, pub has_overflow_protection: bool, pub sample_looptime_us: u32, pub target_looptime_us: u32, pub max_yaw_rate: i32 }
pub struct Gyro { pub adc: [f32; 3], pub filtered: [f32; 3], pub imu: [f32; 3], … }   // gyroADC, gyroADCf, gyroGetFilteredDownsampled
impl Gyro {
    pub fn new(setup: &GyroSetup) -> Self;
    pub fn start_calibration(&mut self, first_arming: bool);
    pub fn is_calibrated(&self) -> bool;
    pub fn update(&mut self, raw: [i16; 3]) -> CalEvent;                                   // gyroUpdate; fertig kalibriert: Finished
    pub fn filter(&mut self, now_us: u32, motors: &MotorRpm, throttle_percent: u8);         // gyroFiltering
    pub fn update_dyn_lpf(&mut self, throttle: f32);
    pub fn overflow_detected(&self) -> bool;  pub fn yaw_spin_detected(&self) -> bool;  pub fn abs_rate_dps(&self, axis: usize) -> u16;
}
```

## Vorgaben
- Nur ein Sensor; die Mittelung über mehrere entfällt. `target_looptime_us` ist die Zykluszeit der Regelung (T-580 rechnet sie aus). Das Orakel setzt sie auf `sample_looptime * pid_denom`, der Test ebenso.
- `update` während der Kalibrierung: `adc` bleibt, trotzdem läuft wie in C das Sammeln für die Filterung mit dem alten `adc` weiter.
- Reihenfolge in `filter`: Mittelwert oder Tiefpass 2 → RPM-Filter für alle drei Achsen gemeinsam → je Achse Notch 1, Notch 2, Tiefpass 1, dann `DynNotch::push`, `DynNotch::filter` → `DynNotch::update` → Überlauf → Gierspin → PT1 mit 200 Hz für die Lage, ausser bei Überlauf.
- Ohne neue Proben seit der letzten Filterung (`sampleCount` 0, ohne Tiefpass 2) ist der Eingang 0, nicht 0/0.
- Test: Läufe mit
  1. Standardwerten, 125 µs, Teiler 2, Ausrichtung `Cw90`, Telemetrie mit 4 Motoren,
  2. Tiefpass 2 aus, Teiler 4, freie Ausrichtung (100, −200, 450) und Boardausrichtung (5, −3, 90) Grad,
  3. 312 µs, Teiler 1, ohne Überlaufschutz, `check_overflow` 2, Rohwerte bis zum Anschlag (löst Überlauf aus und beendet ihn),
  4. `yaw_spin_recovery` an mit Schwelle 1950 und kurzzeitig 2000 °/s um die Hochachse.
- Eingang: Ruhewert plus Rauschen ±20 während der Kalibrierung, danach Drehungen und Töne von 80 bis 400 Hz. Gleiche Zahlenfolge auf beiden Seiten.
- Je Lauf vor Rust und C dieselben Drehzahlen, dieselbe Zeit und dasselbe Gas setzen; alle 100 Filterungen `update_dyn_lpf`.

## Nicht im Umfang
- Lesen über SPI, Debug-Kanäle, mehrere Sensoren, Mittelwerte für CRSF-Telemetrie, Temperatur

## Fertig wenn
- Alle Tests bestanden
