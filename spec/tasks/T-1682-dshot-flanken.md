+++
id = "T-1682"
title = "DShot: Antwort aus Flankenzeiten, Zeichen für Proshot"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-DSHOT-001"]
targets = []
paths = ["crates/bf-drivers/src/dshot_edges.rs", "crates/bf-drivers/tests/dshot_edges.rs"]
context = [
  "ref/betaflight/src/platform/common/stm32/pwm_output_dshot_shared.c:198-257",
  "ref/betaflight/src/platform/common/stm32/dshot_dpwm.c:70-81",
  "crates/bf-oracle-hw/src/lib.rs:pub",
  "crates/bf-drivers/src/dshot.rs:50-95",
]

[[test]]
id = "T-1682-1"
level = "host"
command = 'cargo test -p bf-drivers --test dshot_edges'
measure = 'Jedes Ergebnis gegen decodeTelemetryPacket und loadDmaBufferProshot in C, 100000 Eingaben'
expect = 'gleich'
verifies = ["REQ-DSHOT-001"]
+++

# DShot: Antwort aus Flankenzeiten, Zeichen für Proshot

## Ziel
Zwei Rechnungen für die DShot-Treiber, ohne Hardware.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Meldung aus den Zeitpunkten der Flanken (16 Takte je Bit); 0xFFFF: ungültig. C: decodeTelemetryPacket
pub fn decode_edges(edges: &[u32]) -> u32;
/// Vier Zeichen und zwei Pausen. C: loadDmaBufferProshot, Schrittweite `stride` (1 oder 4), Versatz `offset`
pub fn load_proshot(packet: u16, stride: usize, offset: usize, out: &mut [u32]);
```

## Vorgaben
- `PROSHOT_BASE_SYMBOL` ist 24, `PROSHOT_BIT_WIDTH` 3: mit `grep -rn PROSHOT_ ref/betaflight/src/main/drivers` nachsehen und die Werte aus dem Original nehmen.
- Abstand der Flanken mit `wrapping_sub` und `as i32`, `(diff + 8) / 16` in `i32`. Verschiebungen dürfen nie überlaufen: `len` über 31 ergibt 0xFFFF; C ist dort undefiniert, solche Eingaben im Test nicht mit C vergleichen.
- Weniger als zwei Flanken: 0xFFFF. In `load_proshot` nur mit `get_mut` schreiben.
- no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`bf-oracle-hw` als dev-dependency ist eingetragen. `let mut hw = bf_oracle_hw::Hw::new(bf_oracle_hw::Chip::F405, 168_000_000);` dann `hw.decode_edges(&…)`, `hw.encode(true, packet)`.
- Alle 4096 Werte mit `bf_oracle_hw::edges(wert, start)`, Startzeiten bis kurz vor dem Überlauf von `u32`: Ergebnis gleich C und gleich dem Wert
- Dieselben mit zufälligem Zittern von ±7 Takten je Flanke; mit fehlender und mit zusätzlicher Flanke: gleich C
- 100000 zufällige Folgen aus 2 bis 22 Flanken mit Abständen 1 bis 80: gleich C
- `load_proshot` für alle 65536 Pakete mit Schrittweite 1 gegen `encode`; mit Schrittweite 4 und Versatz 0 bis 3 stehen dieselben Wörter an `offset + 4 * i`, der Rest bleibt unverändert

## Nicht im Umfang
- Registerzugriffe

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-drivers --all-targets -- -D warnings` ohne Meldung
