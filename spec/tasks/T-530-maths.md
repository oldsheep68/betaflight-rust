+++
id = "T-530"
title = "Mathematik"
status = "done"
layer = "core"
depends = ["T-240"]
requirements = ["REQ-NUM-001"]
targets = []
paths = ["crates/bf-common/src/maths.rs", "crates/bf-common/src/filter.rs", "crates/bf-common/tests/maths.rs"]
context = [
  "ref/betaflight/src/main/common/maths.c:28-275",
  "ref/betaflight/src/main/common/maths.c:395-417",
  "crates/bf-common/src/filter.rs:1-136",
  "crates/bf-oracle/src/lib.rs:393-462",
]

[[test]]
id = "T-530-T1"
level = "host"
command = 'cargo test -p bf-common --test maths'
measure = 'je Funktion 100000 Zufallswerte und die genannten Grenzwerte, Vergleich mit bf-oracle'
expect = 'bitgleich (f32::to_bits), bei NaN beide NaN'
verifies = ["REQ-NUM-001"]

[[test]]
id = "T-530-T2"
level = "host"
command = 'cargo test -p bf-common --test filter'
measure = 'Filter nach dem Umzug der Winkelfunktionen'
expect = 'unverändert bestanden'
verifies = ["REQ-NUM-001"]
+++

# Mathematik

## Ziel
Winkelfunktionen, Statistik und Umrechnungen stehen allen Crates zur Verfügung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub const RAD: f32;                                   // M_PIf / 180.0
pub fn sin_approx(x: f32) -> f32;  pub fn cos_approx(x: f32) -> f32;  pub fn sincosf_approx(x: f32) -> (f32, f32);
pub fn atan2_approx(y: f32, x: f32) -> f32;  pub fn acos_approx(x: f32) -> f32;  pub fn asin_approx(x: f32) -> f32;
pub fn degrees_to_radians(degrees: i16) -> f32;
pub fn apply_deadband(value: i32, deadband: i32) -> i32;  pub fn fapply_deadband(value: f32, deadband: f32) -> f32;
pub fn scale_range(x: i32, src_from: i32, src_to: i32, dest_from: i32, dest_to: i32) -> i32;
pub fn scale_rangef(x: f32, src_from: f32, src_to: f32, dest_from: f32, dest_to: f32) -> f32;
pub fn smooth_step_up_transition(x: f32, center: f32, width: f32) -> f32;
#[derive(Clone, Copy, Default)] pub struct Stdev { … }  // devClear = default(), push(x), variance(), standard_deviation()
```

## Vorgaben
- Die Winkelfunktionen stehen schon privat in `filter.rs` und sind dort geprüft. Unverändert nach `maths.rs` verschieben, `filter.rs` importiert sie. Keine zweite Kopie.
- `sqrtf` → `libm::sqrtf`, `fabsf` → `libm::fabsf`. Reihenfolge und Klammern der Rechnungen beibehalten.
- `scale_range`: bei `src_to == src_from` teilt C durch 0. Rust gibt dann `dest_from` zurück; Rechnung sonst mit `wrapping_*`.
- Grenzwerte: 0, −0, ±π, ±π/2, ±1e6, NaN, ±∞ für die Winkelfunktionen (bei ±∞ und NaN nur: kein Panic); `atan2(0, 0)`; `acos`/`asin` bei −1, 0, 1 und ausserhalb; Totband genau auf der Grenze und darunter; Übergang bei `width` 0.
- `Stdev`: Folgen der Länge 0, 1, 2 und 5000 mit Vergleich nach jedem Schritt.

## Nicht im Umfang
- Medianfilter, `gcd`, Festkomma

## Fertig wenn
- Alle Tests bestanden
