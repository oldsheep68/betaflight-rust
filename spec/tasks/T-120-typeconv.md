+++
id = "T-120"
title = "Zahlen in Text und zurück"
status = "done"
layer = "core"
depends = ["T-020"]
requirements = ["REQ-CLI-001"]
targets = []
paths = ["crates/bf-common/src/typeconv.rs", "crates/bf-common/tests/typeconv.rs"]
context = [
  "ref/betaflight/src/main/common/typeconversion.c:22-294",
]

[[test]]
id = "T-120-T1"
level = "host"
command = 'cargo test -p bf-common --test typeconv'
measure = '100000 zufällige Werte je Funktion gegen bf-oracle, dazu -0.0, 0.0005, 999.9995, i32::MIN'
expect = '0 Abweichungen; ftoa(1e30), ftoa(NaN) ohne Panic'
verifies = ["REQ-CLI-001"]
+++

# Zahlen in Text und zurück

## Ziel
Zahlen erscheinen in der CLI zeichengleich zum Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Schreibt ab Anfang von out, liefert die Länge. out muss 16 Byte haben, sonst Länge 0.
pub fn i2a(num: i32, out: &mut [u8]) -> usize;
pub fn ui2a(num: u32, base: u32, uppercase: bool, out: &mut [u8]) -> usize; // base 2..=16, out 33 Byte
pub fn ftoa(x: f32, out: &mut [u8]) -> usize;
pub fn fast_a2f(s: &[u8]) -> f32;
```

## Vorgaben
- `ftoa` genau nachbilden, einschliesslich führendem Leerzeichen oder Vorzeichen und fester Stellenzahl.
- F-008: `(x * 1000.0) as i32` sättigt; Betrag mit `unsigned_abs()`. Der Vergleich mit C läuft nur für `|x| < 2_000_000`.
- `fast_a2f`: gleiche Rechenreihenfolge, damit das Ergebnis bitgleich ist.

## Nicht im Umfang
- `atof` der Standardbibliothek

## Fertig wenn
- Test bestanden
