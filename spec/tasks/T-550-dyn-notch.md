+++
id = "T-550"
title = "Dynamischer Notch"
status = "done"
layer = "core"
depends = ["T-545"]
requirements = ["REQ-GYRO-002"]
targets = []
paths = ["crates/bf-flight/src/dyn_notch.rs", "crates/bf-flight/tests/dyn_notch.rs"]
context = [
  "ref/betaflight/src/main/flight/dyn_notch_filter.c:72-479",
  "crates/bf-common/src/filter.rs:366-420",
  "crates/bf-oracle/src/gyro.rs:53-61",
  "crates/bf-oracle/src/gyro.rs:147-157",
  "crates/bf-oracle/src/gyro.rs:225-242",
  "spec/contracts/pg/0554-dynNotchConfig.toml",
]

[[test]]
id = "T-550-T1"
level = "host"
command = 'cargo test -p bf-flight --test dyn_notch'
measure = 'je Einstellung 40000 Schritte mit wandernden Tönen und Rauschen auf drei Achsen gegen bf-oracle'
expect = 'Ausgang höchstens 0,01 °/s Abweichung, get_max_fft gleich, Zustand aktiv/inaktiv gleich'
verifies = ["REQ-GYRO-002"]
+++

# Dynamischer Notch

## Ziel
Der Filter sucht die Resonanzen des Rahmens und unterdrückt sie, während sie wandern.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq)] pub struct DynNotchConfig { pub min_hz: u16, pub max_hz: u16, pub q: u16, pub count: u8 }
impl DynNotchConfig { pub fn from_bytes(b: &[u8]) -> Option<Self> }   // Gruppe 554, zu kurz: None
pub fn update_rate_supported(looptime_us: u32) -> bool;
pub struct DynNotch { … }
impl DynNotch {
    pub fn new(config: &DynNotchConfig, looptime_us: u32) -> Self;
    pub fn is_active(&self) -> bool;
    pub fn push(&mut self, axis: usize, sample: f32);
    pub fn update(&mut self, throttle_percent: u8);   // C holt den Wert über calculateThrottlePercentAbs()
    pub fn filter(&mut self, axis: usize, value: f32) -> f32;
    pub fn max_fft(&self) -> i32;  pub fn reset_max_fft(&mut self);
}
```

## Vorgaben
- Aufbau, Schrittfolge (4 Schritte je Achse) und Reihenfolge der Rechnungen genau übernehmen. Alle `static` Variablen werden Felder.
- `lrintf` → `libm::rintf(x) as i32`.
- `count` aus dem Flash kann grösser als `DYN_NOTCH_COUNT_MAX` sein; C greift dann ausserhalb der Felder zu. In Rust auf das Maximum begrenzen, unter „C-Funde“ melden.
- `DEBUG_SET` weglassen.
- `STEP_…` als `enum` oder Konstanten; der Zustand `tick/step/axis` läuft über `update` weiter, auch wenn gerade nichts zu rechnen ist.
- Test, je Einstellung: `Lock` nehmen, `dynNotchInit`, dann je Schritt für alle Achsen `dynNotchPush`, `dynNotchFilter`, danach `dynNotchUpdate`; Rust genauso.
  - Einstellungen (min, max, q, count, Zykluszeit): (100, 600, 300, 3, 125), (100, 600, 300, 1, 250), (60, 250, 120, 5, 125), (150, 1000, 1000, 2, 312), (100, 600, 300, 3, 500), (250, 200, 300, 3, 125).
  - Eingang: zwei Sinustöne, deren Frequenz langsam zwischen 80 und 500 Hz wandert, Amplitude 50, plus Rauschen ±5; Achsen mit verschiedenen Tönen. Gas 0, 19, 20, 60 % im Wechsel.
- Einzeltests: Zykluszeit 499, 500, 501, 0 und `count` 0 → aktiv, aktiv, inaktiv, inaktiv, inaktiv; `count` 200 → kein Panic; inaktiv: `filter` gibt den Eingang zurück; `reset_max_fft`.

## Nicht im Umfang
- Einbau in die Gyro-Kette (T-575)

## Fertig wenn
- Alle Tests bestanden
