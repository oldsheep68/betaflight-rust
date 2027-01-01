+++
id = "T-240"
title = "Filter"
status = "done"
layer = "core"
depends = ["T-020"]
requirements = ["REQ-NUM-001"]
targets = []
paths = ["crates/bf-common/src/filter.rs", "crates/bf-common/tests/filter.rs"]
context = [
  "ref/betaflight/src/main/common/filter.c:28-428",
  "ref/betaflight/src/main/common/filter.h:28-169",
]

[[test]]
id = "T-240-T1"
level = "host"
command = 'cargo test -p bf-common --test filter'
measure = 'je Filter 100000 Schritte mit Zufallswerten von -2000 bis 2000, Vergleich mit bf-oracle'
expect = 'Apply-Funktionen bitgleich bei gleichen Koeffizienten; Koeffizienten mit sin/cos/tan höchstens 1e-5 relative Abweichung'
verifies = ["REQ-NUM-001"]
+++

# Filter

## Ziel
Alle allgemeinen Filter stehen mit nachgewiesen gleichem Verhalten bereit.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Pt1Filter { pub state: f32, pub k: f32 }
impl Pt1Filter { pub fn new(k: f32) -> Self; pub fn set_k(&mut self, k: f32); pub fn apply(&mut self, input: f32) -> f32; }
pub fn pt1_filter_gain(f_cut: f32, dt: f32) -> f32;
pub fn pt1_filter_gain_from_delay(delay: f32, dt: f32) -> f32;
// genauso Pt2Filter, Pt3Filter, SvfLowpass, SvfNotch, RpmNotch, PhaseComp, SlewFilter,
// LaggedMovingAverage<'a> (Puffer als &'a mut [f32]), SimpleLowpass, MeanAccumulator
```

## Vorgaben
- Felder gleich benannt wie in filter.h, damit der Test Zustände vergleichen kann.
- Für bitgleiche Prüfung setzt der Test die Koeffizienten aus C in den Rust-Filter ein.
- Ruft C `sin_approx` oder `cos_approx` auf, dieselbe Näherungsformel als private Funktion aus `common/maths.c` übernehmen; Fundstelle mit `grep -n sin_approx ref/betaflight/src/main/common/maths.c`.
- `simpleLPFilterUpdate` mit `wrapping_*`.

## Nicht im Umfang
- dynamischer Notch, SDFT

## Fertig wenn
- Test bestanden, alle Funktionen aus filter.h vorhanden
