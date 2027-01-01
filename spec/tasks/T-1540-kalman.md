+++
id = "T-1540"
title = "Position: Kalman-Filter je Achse"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-NAV-001"]
targets = []
paths = ["crates/bf-nav/src/kalman.rs", "crates/bf-nav/tests/kalman.rs"]
context = [
  "ref/betaflight/src/main/flight/position_filter.c:27-104",
  "ref/betaflight/src/main/flight/position_filter.c:151-154",
  "ref/betaflight/src/main/flight/position_filter.c:156-177",
  "ref/betaflight/src/main/flight/position_filter.c:184-215",
  "ref/betaflight/src/main/flight/position_filter.c:217-251",
  "ref/betaflight/src/main/flight/position_filter.c:253-283",
  "ref/betaflight/src/main/flight/position_filter.c:285-308",
  "ref/betaflight/src/main/flight/position_filter.h:29-33",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:16-18",
]

[[test]]
id = "T-1540-1"
level = "host"
command = 'cargo test -p bf-nav --test kalman'
measure = 'Zustand und Kovarianz gegen position_filter.c nach jedem von 200 000 zufälligen Schritten'
expect = 'bitgleich'
verifies = ["REQ-NAV-001"]
+++

# Position: Kalman-Filter je Achse

## Ziel
Der Filter mit den Zuständen Position, Geschwindigkeit und Beschleunigung, wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

## Schnittstelle
```rust
/// C: positionKalman_t. Aufbau wie in C, damit der Test ihn direkt übergeben kann.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Kalman { pub x: [f32; 3], pub p: [[f32; 3]; 3], pub q_jerk: f32 }
impl Kalman {
    /// `x`: Position, Geschwindigkeit, Beschleunigung; `var`: ihre Anfangsvarianzen. C: kalmanInit
    pub fn new(x: [f32; 3], var: [f32; 3], q_jerk: f32) -> Self;
    pub fn predict(&mut self, dt: f32);
    pub fn shift_position(&mut self, delta: f32);
    pub fn update_position(&mut self, measured: f32, r: f32);
    pub fn update_velocity_to_position(&mut self, measured: f32, r: f32);
    pub fn update_position_to_velocity(&mut self, measured: f32, r: f32);
    pub fn update_acceleration(&mut self, measured: f32, r: f32);
    pub fn position(&self) -> f32;
    pub fn velocity(&self) -> f32;
    pub fn acceleration(&self) -> f32;
    pub fn position_variance(&self) -> f32;
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- Die Matrizen wie in C mit drei verschachtelten Schleifen ausmultiplizieren, auch die Nullen und Einsen. Eine von Hand vereinfachte Rechnung rundet anders.
- `S < 1e-9` lässt den Filter unverändert.

## Tests
C über `fc.func::<extern "C" fn(*mut Kalman, f32, f32)>("kalmanUpdatePosition")`; `kalmanInit` nimmt neun Parameter. `Fc::full()` ohne `boot` genügt.
- 200 Folgen zu 1000 Schritten: zufällige Wahl aus allen sechs Funktionen, Messwerte bis ±10 000, R von 0,1 bis 5000, dt 0,0025 bis 0,04; nach jedem Schritt alle 13 Zahlen
- `S < 1e-9` für jede der vier Messungen: P = 0 und R = 0, dazu R knapp darunter und darüber
- `predict` mit dt = 0

## Nicht im Umfang
- Wahl der Rauschwerte

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
