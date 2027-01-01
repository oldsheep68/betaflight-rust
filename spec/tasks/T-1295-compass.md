+++
id = "T-1295"
title = "Kompass: Ausrichtung und Abgleich"
status = "done"
layer = "core"
depends = ["T-520"]
requirements = ["REQ-MAG-002"]
targets = []
paths = ["crates/bf-sensors/src/compass.rs", "crates/bf-sensors/tests/compass.rs"]
context = [
  "ref/betaflight/src/main/sensors/compass.c:79-94",
  "ref/betaflight/src/main/sensors/compass.c:104-108",
  "ref/betaflight/src/main/sensors/compass.c:504-510",
  "ref/betaflight/src/main/sensors/compass.c:532-562",
  "ref/betaflight/src/main/sensors/compass.c:565-591",
  "ref/betaflight/src/main/sensors/compass.c:619-687",
  "ref/betaflight/src/main/sensors/compass.c:726-821",
  "ref/betaflight/src/main/sensors/compass.h:82-88",
  "crates/bf-sensors/src/alignment.rs:62-125",
  "crates/bf-common/src/vector.rs:88-92",
  "crates/bf-config/src/gen_pg.rs:771-787",
  "crates/bf-oracle-fc/tests/modules.rs:8-20",
  "crates/bf-oracle-fc/tests/modules.rs:82-111",
]

[[test]]
id = "T-1295-1"
level = "host"
command = 'cargo test -p bf-sensors --test compass'
measure = 'Messwerte, Schätzer und Abgleich gegen C'
expect = 'Bits gleich'
verifies = ["REQ-MAG-002"]
+++

# Kompass: Ausrichtung und Abgleich

## Ziel
Richtet die Messwerte des Kompasses aus, zieht den Abgleich ab und bestimmt ihn auf Wunsch neu.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// C: compassBiasEstimator_t, gleiche Reihenfolge
#[repr(C)] #[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BiasEstimator { pub lambda_min: f32, pub lambda: f32, pub b: [f32; 3], pub theta: [f32; 4], pub u: [[f32; 4]; 4], pub d: [f32; 4] }
impl BiasEstimator {
    pub fn new(lambda_min: f32, p0: f32) -> Self;            // C: compassBiasEstimatorInit
    pub fn update(&mut self, lambda_min: f32, p0: f32);      // C: compassBiasEstimatorUpdate
    pub fn apply(&mut self, mag: &Vector3);                  // C: compassBiasEstimatorApply
}
/// Was der Abgleich nach aussen meldet
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CompassEvent { Started, Finished, Failed }          // Töne READY_BEEP, GYRO_CALIBRATED + Speichern, ACC_CALIBRATION_FAIL
pub struct Compass { … }
impl Compass {
    /// `driver_align`: Vorgabe des Treibers, gilt bei `mag_alignment == 0`. `odr_hz`: 0 = unbekannt. C: compassInit ab `magDev.magAlignment = alignment`
    pub fn new(cfg: &CompassConfig, driver_align: SensorAlign, board: BoardAlignment, odr_hz: u16) -> Self;
    pub fn read_interval_us(&self) -> u32;                   // C: compassReadIntervalUs
    pub fn start_calibration(&mut self, now_us: u32);        // der Ton ACC_CALIBRATION ist Sache des Aufrufers
    pub fn is_calibrating(&self) -> bool;                    // C: magCalProcessActive
    /// Neuer Messwert in Achsen des Bausteins, `gyro_dps` aus gyroGetFilteredDownsampled
    pub fn sample(&mut self, raw: [i16; 3], gyro_dps: [f32; 3], cfg: &mut CompassConfig, now_us: u32) -> Option<CompassEvent>;
    pub fn field(&self) -> Vector3;                          // C: mag.magADC
    pub fn is_calibrated(&self) -> bool;                     // C: compassHasBeenCalibrated && compassIsHealthy()
    pub fn calibration_led(&self) -> bool;                   // LED0_ON lief im letzten `sample`
}
```

## Vorgaben
- `f32` bitgleich: Reihenfolge und Klammern wie in C, kein `mul_add`, `sq(x)` ist `x * x`.
- `DEGREES_TO_RADIANS(x)` ist `x * 0.0174532925f32`; die Schwelle `GYRO_NORM_SQUARED_MIN` daraus rechnen, nicht runden.
- Eigene Ausrichtung (`mag_alignment == 9`): Winkel aus `mag_customAlignment_…` mit umgekehrtem Vorzeichen (`wrapping_neg`) durch `matrix_from_decidegrees`. Drehen übernimmt `SensorOrientation::apply`.
- `odrInterval` ist `u16`; `(1000 * 1000) / odr` wird mit `as u16` abgeschnitten, danach mit `i32` weiterrechnen und als `u32` zurückgeben.
- `lrintf` rundet zur geraden Zahl (`libm::rintf`), dann `as i32 as i16`.
- Der Abzug von `magZero` geschieht nach dem Abgleich, also im letzten Schritt schon mit den neuen Werten.
- `magZero_values_calibrationCompleted` ändert C hier nicht.
- Teilen durch 0 im Schätzer ergibt NaN oder unendlich wie in C, keine Sonderbehandlung.

## Tests
`crates/bf-oracle-fc/tests/modules.rs` zeigt, wie der C-Code läuft.
- Schätzer allein: C-Funktionen `compassBiasEstimatorInit`, `…Update`, `…Apply` mit einem Zeiger auf `BiasEstimator`; 200 Läufe mit je 500 Messwerten auf einer verschobenen Kugel mit Rauschen, alle Felder bitgleich
- `Compass` gegen `compassUpdate`: Ausrichtungen 0 bis 9, eigene Winkel zufällig, mit und ohne Boardausrichtung (`BoardAlignment`-PG), 60 Konfigurationen; Drehraten um die Schwelle von 350 °/s verteilt auf alle Achsen
- je Konfiguration ein Abgleich mit Bewegung (30 s ab Beginn der Bewegung), einer ohne (15 s, dann `Failed`), einer, der mitten im vorigen neu beginnt
- nach jedem Messwert gleich: `mag` (drei `f32` ab Byte 4), `compass.c:magCalProcessActive`, `compass.c:didMovementStart`, die Werte `magZero` in PG 40
- C startet nur mit `virtualMag`, dessen Ausrichtung 0 ist; `driver_align` und `read_interval_us` prüfen eigene Tests mit den Raten 0, 50, 75, 80, 100 und 200 Hz gegen von Hand gerechnete Werte
- `is_calibrated` bei Messwert 0/0/0 falsch

## Nicht im Umfang
- Suche und Treiber (T-1050 bis T-1095), Takt der Aufgabe, Speichern der Konfiguration, `DEBUG_SET`

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-sensors --all-targets -- -D warnings` ohne Meldung
