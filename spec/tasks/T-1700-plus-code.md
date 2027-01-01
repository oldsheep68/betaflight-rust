+++
id = "T-1700"
title = "Position als Open Location Code (Plus Code)"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-OSD-001"]
targets = []
paths = ["crates/bf-io/src/gps/plus_code.rs", "crates/bf-io/tests/gps_plus_code.rs"]
context = [
  "ref/betaflight/lib/main/google/olc/olc_private.h:11-57",
  "ref/betaflight/lib/main/google/olc/olc.c:85-159",
  "ref/betaflight/lib/main/google/olc/olc.c:553-605",
  "ref/betaflight/lib/main/google/olc/olc.h:19-24",
  "ref/betaflight/src/main/osd/osd_elements.c:394-415",
]

[[test]]
id = "T-1700-1"
level = "host"
command = 'cargo test -p bf-io --test gps_plus_code'
measure = '11-stelliger Code gegen OLC_Encode für Rand- und Zufallspositionen'
expect = 'gleich'
verifies = ["REQ-OSD-001"]
+++

# Position als Open Location Code (Plus Code)

## Ziel
Die OSD-Anzeige kann die Position als kurzen Code zeigen, Zeichen für Zeichen wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Zeichen eines Codes mit 11 Stellen und dem `+`
pub const LEN: usize = 12;
/// `lat`, `lon` in 1e-7 Grad wie `gpsSol.llh`. C: OLC_Encode mit PLUS_CODE_DIGITS 11
pub fn encode(lat: i32, lon: i32) -> [u8; LEN];
```

## Vorgaben
- Nur die Länge 11 wird gebraucht; Zweige für andere Längen und das Auffüllen mit `0` entfallen.
- Eingang als `f64`: `f64::from(lat) / 10_000_000.0`. Reihenfolge der Rechnung wie in C: `lat_val += latitude * 2.5e7` rechnet in `f64` (Summe als `f64`, dann nach `i64` abschneiden).
- 90 Grad Nord: halbe Genauigkeit der Länge 11 abziehen wie `adjust_latitude`. Der Wert `compute_latitude_precision(11)` darf eine Konstante sein.
- Die Länge -180 bleibt, 180 wird zu -180. Eingaben ausserhalb (bis `i32::MIN` und `i32::MAX`) wie in C begrenzen und umlegen.
- no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`. Zugriff auf Felder mit `get`.

## Tests
C: `let fc = Fc::full();` und `unsafe { fc.func::<extern "C" fn(*const [f64; 2], usize, *mut u8) -> i32>("OLC_Encode") }` mit `[lat, lon]` in Grad, Puffer 32 Bytes; der Rückgabewert ist die Zahl der Zeichen und muss 12 sein.
- 200000 zufällige Positionen im gültigen Bereich
- Alle Kombinationen aus Breite {±90 Grad, ±90 Grad ∓ 1, 0, ±1, i32::MIN, i32::MAX} und Länge {±180 Grad, ±180 Grad ∓ 1, 0, ±1, i32::MIN, i32::MAX}
- 2000 aufeinanderfolgende Werte um eine Zellgrenze, für Breite und Länge
- Ein von Hand geprüfter Wert: 47.365590, 8.524997 beginnt mit `8FVC9G8F+`

## Nicht im Umfang
- OSD-Element (die beiden Satellitenzeichen davor, Anzeige ohne Position), Lesen von Codes

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
