+++
id = "T-535"
title = "Vektoren und Drehmatrizen"
status = "done"
layer = "core"
depends = ["T-530"]
requirements = ["REQ-NUM-001"]
targets = []
paths = ["crates/bf-common/src/vector.rs", "crates/bf-common/tests/vector.rs"]
context = [
  "ref/betaflight/src/main/common/vector.c:28-265",
  "crates/bf-oracle/src/gyro.rs:1-37",
  "crates/bf-oracle/src/gyro.rs:105-126",
]

[[test]]
id = "T-535-T1"
level = "host"
command = 'cargo test -p bf-common --test vector'
measure = 'je Funktion 20000 Zufallswerte gegen bf-oracle, dazu die Sonderfälle'
expect = 'bitgleich'
verifies = ["REQ-NUM-001"]
+++

# Vektoren und Drehmatrizen

## Ziel
Vektorrechnung für Sensorausrichtung und Lageschätzung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, Default, PartialEq)] pub struct Vector2 { pub x: f32, pub y: f32 }
#[derive(Clone, Copy, Debug, Default, PartialEq)] pub struct Vector3 { pub x: f32, pub y: f32, pub z: f32 }
#[derive(Clone, Copy, Debug, Default, PartialEq)] pub struct Matrix33 { pub m: [[f32; 3]; 3] }
// Methoden, alle mit &self und Rückgabe statt Ergebniszeiger:
// Vector2: add sub scale dot cross norm_sq norm normalize rotate(angle) angle(&other)
// Vector3: add sub scale dot cross norm_sq norm normalize
// Matrix33: mul_vec(&Vector3)  trn_mul_vec(&Vector3)  from_angles(roll, pitch, yaw)  yaw_z(yaw)
```

## Vorgaben
- `from_angles` = `buildRotationMatrix`, Winkel in rad. `applyRotationMatrix(v, m)` ist `m.trn_mul_vec(v)`, also mit der **transponierten** Matrix.
- `normalize` mit Länge 0 ergibt den Nullvektor wie in C; Schwelle genau übernehmen.
- Keine Operatoren (`impl Add`), damit die Rechenreihenfolge sichtbar bleibt.
- Tests: Zufallsvektoren −1000 bis 1000, Winkel −2π bis 2π; Nullvektor; sehr kleine Länge (1e-20); parallele und entgegengesetzte Vektoren bei `angle`.
- Die Typen in `bf_oracle::gyro` haben dieselben Felder, im Test umwandeln.

## Nicht im Umfang
- Quaternionen

## Fertig wenn
- Alle Tests bestanden
