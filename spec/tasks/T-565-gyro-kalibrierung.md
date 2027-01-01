+++
id = "T-565"
title = "Gyro: Kalibrierung, Überlauf, Gierspin"
status = "done"
layer = "core"
depends = ["T-530", "T-560"]
requirements = ["REQ-GYRO-002"]
targets = []
paths = ["crates/bf-sensors/src/gyro_cal.rs", "crates/bf-sensors/src/gyro_guard.rs", "crates/bf-sensors/tests/gyro_parts.rs"]
context = [
  "ref/betaflight/src/main/sensors/gyro.c:146-388",
  "ref/betaflight/src/main/sensors/gyro.c:707-735",
  "ref/betaflight/src/main/sensors/gyro.h:40-75",
  "crates/bf-oracle/src/gyro.rs:75-103",
  "crates/bf-oracle/src/gyro.rs:164-195",
  "crates/bf-oracle/src/gyro.rs:225-242",
]

[[test]]
id = "T-565-T1"
level = "host"
command = 'cargo test -p bf-sensors --test gyro_parts'
measure = 'Fälle nach der Liste unter Vorgaben'
expect = 'alle bestanden'
verifies = ["REQ-GYRO-002"]
+++

# Gyro: Kalibrierung, Überlauf, Gierspin

## Ziel
Drei eigenständige Bausteine der Gyro-Verarbeitung: Nullpunktbestimmung in Ruhe, Schutz gegen übergelaufene Messwerte, Erkennen einer unkontrollierten Gierdrehung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// gyro_cal.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum CalEvent { Running, Restarted, Finished }
pub struct GyroCalibration { pub zero: [f32; 3], … }
impl GyroCalibration {
    pub const fn new() -> Self;                                         // abgeschlossen, Nullpunkt 0
    pub fn cycles_for(duration: u16, sample_looptime_us: u32) -> i32;    // gyroCalculateCalibratingCycles
    pub fn start(&mut self, first_arming: bool, cycles: i32);
    pub fn is_complete(&self) -> bool;  pub fn is_first_arming_running(&self) -> bool;
    pub fn push(&mut self, raw: [i16; 3], cycles: i32, threshold: u8, offset_yaw: i16) -> CalEvent;
}
// gyro_guard.rs
pub struct SlewLimiter { previous: [i16; 3] }     // pub fn apply(&mut self, axis: usize, raw: i16, active: bool) -> i32
pub struct SpinGuard { … }
impl SpinGuard {
    pub fn new(config: &GyroConfig, has_overflow_protection: bool, max_yaw_rate: i32, scale: f32) -> Self;
    pub fn update(&mut self, now_us: u32, filtered: &[f32; 3]);          // checkForOverflow und checkForYawSpin
    pub fn overflow_detected(&self) -> bool;  pub fn yaw_spin_detected(&self) -> bool;
}
```

## Vorgaben
- `sample_looptime_us` 0 → 0 Zyklen. Ein Start mit 0 Zyklen gilt als sofort abgeschlossen, ohne Division durch 0. `start` und `push` müssen dieselbe Zyklenzahl erhalten.
- Kalibrierung: Meldungen, Piepser und Statistik entfallen, dafür `CalEvent`. Die Achsenschleife prüft „erster Zyklus“ und „letzter Zyklus“ je Achse wie in C. Scheitert eine Achse, behält C die schon gesetzten Nullpunkte der anderen, bis der nächste erste Zyklus sie löscht: ebenso.
- `check_overflow` in `SpinGuard`: C prüft nur bei `checkOverflow != 0` **und** ohne eingebauten Schutz. Die Achsmaske folgt aus `checkOverflow` (1 = nur Gieren, 2 = alle Achsen); Quelle `gyroInit`: `GYRO_OVERFLOW_CHECK_YAW` → Z, `GYRO_OVERFLOW_CHECK_ALL_AXES` → X, Y, Z, sonst keine.
- `SlewLimiter::apply` mit `active = false` gibt den Rohwert zurück und ändert nichts. `active` = kein `checkOverflow` und kein eingebauter Schutz.
- Zeitvergleich mit `wrapping_sub` als `i32`.

**Testfälle**
1. Zyklen: (125, 125) → 10000, (125, 312) → 4006, (0, 125) → 0, (125, 0) → 0.
2. Kalibrierung gegen C (`bf_gyro_init`, `bf_gyro_sample`, `bf_gyro_zero`): 3 Rauschfolgen mit `calibration_duration` 2 und 125 µs Abtastung; Nullpunkte bitgleich; fertig nach derselben Probe; `offset_yaw` 0 und 250.
3. Bewegung: Standardabweichung über der Schwelle 48 → `Restarted`, danach ruhig → `Finished`, Anzahl Proben wie in C; Schwelle 0 → nie Neustart.
4. Erstes Scharfschalten: `start(true, …)` zweimal, der zweite Aufruf ändert nichts.
5. Slew: Sprung um 16384 wird durchgelassen, um 16385 nicht; danach zählt weiter der alte Wert.
6. Überlauf je Achse und Maske: knapp unter und über 31980 · Skalierung; Ende erst nach mehr als 50000 µs unter 30340 · Skalierung, bei 50000 noch nicht; ein Ausreisser startet die Frist neu.
7. Gierspin: Schwelle bei `ON` = `yaw_spin_threshold`; bei `AUTO` für Gierraten 500, 1000, 1998 → 700, 1250, 1950 (Grenzen aus `gyro.h` prüfen); `OFF` nie; Ende nach mehr als 20000 µs unter Schwelle − 100; Überlauf löscht den Gierspin.
8. Zeitumlauf: Beginn bei `u32::MAX − 10000`.

## Nicht im Umfang
- Abfrage des Sensors, Filter (T-570, T-575)

## Fertig wenn
- Alle Tests bestanden
