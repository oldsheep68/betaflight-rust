+++
id = "T-545"
title = "Gleitende Fouriertransformation"
status = "done"
layer = "core"
depends = ["T-530"]
requirements = ["REQ-NUM-001"]
targets = []
paths = ["crates/bf-common/src/sdft.rs", "crates/bf-common/tests/sdft.rs"]
context = [
  "ref/betaflight/src/main/common/sdft.c:25-190",
  "ref/betaflight/src/main/common/sdft.h:22-45",
  "crates/bf-oracle/src/gyro.rs:39-51",
  "crates/bf-oracle/src/gyro.rs:137-146",
]

[[test]]
id = "T-545-T1"
level = "host"
command = 'cargo test -p bf-common --test sdft'
measure = 'je Einstellung 5000 Abtastwerte, nach jedem Schritt alle Felder und alle vier Ausgaben gegen bf-oracle'
expect = 'bitgleich'
verifies = ["REQ-NUM-001"]
+++

# Gleitende Fouriertransformation

## Ziel
Grundlage des dynamischen Notch-Filters: laufendes Spektrum aus 72 Abtastwerten.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub const SDFT_SAMPLE_SIZE: usize = 72;  pub const SDFT_BIN_COUNT: usize = 36;
#[derive(Clone, Copy, Debug)] pub struct Sdft { pub idx: usize, pub start_bin: usize, pub end_bin: usize, pub batch_size: usize, pub num_batches: usize, pub samples: [f32; 72], pub data: [[f32; 2]; 36] /* Real, Imaginär */ }
impl Sdft {
    pub fn new(start_bin: i32, end_bin: i32, num_batches: i32) -> Self;
    pub fn push(&mut self, sample: f32);
    pub fn push_batch(&mut self, sample: f32, batch_idx: usize);
    pub fn mag_sq(&self, out: &mut [f32; 36]);  pub fn magnitude(&self, out: &mut [f32; 36]);
    pub fn win_sq(&self, out: &mut [f32; 36]);  pub fn window(&self, out: &mut [f32; 36]);
}
```

## Vorgaben
- C rechnet mit `complex.h`. Die Multiplikation und Addition von Hand ausschreiben: (a+bi)(c+di) = (ac − bd) + (ad + bc)i, erst dann addieren. Ist ein Faktor reell, nur skalieren.
- Die Drehfaktoren berechnet C bei der ersten Einrichtung aus `cos_approx`, `sin_approx` und `powf`. In Rust in `new` berechnen und als weitere private Felder halten. Weicht `libm::powf` von C ab, gilt für `data` und die Ausgaben 1e-5 relativ, für `samples` und `idx` weiter Gleichheit; im Bericht nennen.
- `start_bin`, `end_bin`, `num_batches` auf gültige Bereiche begrenzen wie C; Werte ausserhalb dürfen keinen Zugriff ausserhalb der Felder erzeugen.
- Nicht berechnete Bins in `out` unverändert lassen, wenn C das tut.
- Einstellungen im Test: (1, 35, 1), (5, 32, 6), (3, 20, 2), (1, 35, 13), (10, 10, 1). Eingang: Rauschen ±100 plus Sinus mit 1/8 der Abtastrate. Batches in der Reihenfolge 0, 1, …, num_batches−1 mit demselben Wert.
- Test mit reinem Sinus: `window` hat das Maximum im richtigen Bin.

## Nicht im Umfang
- Spitzensuche (T-550)

## Fertig wenn
- Alle Tests bestanden
