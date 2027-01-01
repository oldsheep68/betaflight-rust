+++
id = "T-570"
title = "Gyro: feste Filter und dynamischer Tiefpass"
status = "done"
layer = "core"
depends = ["T-560", "T-240"]
requirements = ["REQ-GYRO-002"]
targets = []
paths = ["crates/bf-sensors/src/gyro_filters.rs", "crates/bf-sensors/tests/gyro_filters.rs"]
context = [
  "ref/betaflight/src/main/sensors/gyro_init.c:89-272",
  "ref/betaflight/src/main/sensors/gyro.c:664-706",
  "ref/betaflight/src/main/flight/pid.c:1728-1733",
  "crates/bf-oracle/src/gyro.rs:75-103",
  "crates/bf-oracle/src/gyro.rs:164-195",
  "crates/bf-oracle/src/gyro.rs:225-242",
  "crates/bf-common/src/filter.rs:134-200",
]

[[test]]
id = "T-570-T1"
level = "host"
command = 'cargo test -p bf-sensors --test gyro_filters'
measure = 'je Einstellung 5000 Proben gegen bf-oracle; Notch und RPM-Filter im Orakel ausgeschaltet'
expect = 'höchstens 0,01 °/s Abweichung'
verifies = ["REQ-GYRO-002"]
+++

# Gyro: feste Filter und dynamischer Tiefpass

## Ziel
Tiefpässe 1 und 2, zwei feste Notch-Filter und die Anpassung von Tiefpass 1 an das Gas.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug)] pub enum Lowpass { None, Pt1(Pt1Filter), Svf(SvfLowpass), Pt2(Pt2Filter), Pt3(Pt3Filter) }
impl Lowpass {
    /// gyroInitLowpassFilterLpf für eine Achse. `kind`: 0 PT1, 1 SVF, 2 PT2, 3 PT3
    pub fn new(kind: u8, hz: u16, looptime_us: u32) -> Self;
    pub fn apply(&mut self, input: f32) -> f32;
}
pub struct GyroFilters { … }
impl GyroFilters {
    pub fn new(config: &GyroConfig, sample_looptime_us: u32, target_looptime_us: u32) -> Self;
    pub fn has_downsample_filter(&self) -> bool;
    pub fn downsample(&mut self, axis: usize, input: f32) -> f32;     // Tiefpass 2
    pub fn apply_static(&mut self, axis: usize, input: f32) -> f32;   // Notch 1, Notch 2, Tiefpass 1
    pub fn update_dyn_lpf(&mut self, throttle: f32);                  // dynLpfGyroUpdate
}
pub fn dyn_throttle(throttle: f32) -> f32;
pub fn dyn_lpf_cutoff_freq(throttle: f32, min: u16, max: u16, expo: u8) -> f32;
```

## Vorgaben
- Ganzzahlrechnung der Nyquistgrenze genau übernehmen: `(1000000 / 2 / looptime) as f32 * 0.95`, abgeschnitten auf `u32`. `looptime` 0 → keine Filter, kein Panic.
- Unbekannter Filtertyp: kein Filter, wie in C. SVF oberhalb der Nyquistgrenze: kein Filter.
- Ein ausgeschaltetes Tiefpass-1-Filter bleibt auch nach `update_dyn_lpf` aus; der Typ für die Anpassung kommt aus `lpf1_type` und `lpf1_dyn_min_hz > 0`.
- Test über `bf_gyro_init` mit `sample_looptime` = 125, `pid_denom` 1, `dn.count` 0, `rc.harmonics` 0, Überlaufschutz an: mit Nullproben kalibrieren, dann Zufallswerte ±32000. Das von `bf_gyro_filter` gelieferte `adc` ist der Eingang für Rust, `filtered` das Soll. Einmal zusätzlich mit `pid_denom` 2: dann liefert Rust für jede Probe `downsample`, der letzte Wert geht in `apply_static`.
- Einstellungen: Standard; alle vier Typen für beide Tiefpässe; dynamisches Minimum 0; Notch 1 bei 200/150 und Notch 2 bei 400/300; Notch über der Nyquistgrenze mit Eckfrequenz darunter und darüber; Tiefpass 1 und 2 aus.
- Dynamischer Tiefpass: alle 100 Proben Gas 0 bis 1 in Schritten, beide Seiten aufrufen; mit `expo` 5 und 0.

## Nicht im Umfang
- RPM-Filter und dynamischer Notch (eigene Aufgaben), Debug-Ausgaben

## Fertig wenn
- Alle Tests bestanden
