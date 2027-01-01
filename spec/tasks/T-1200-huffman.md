+++
id = "T-1200"
title = "Huffman-Verdichtung"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-BBX-001"]
targets = []
paths = ["crates/bf-io/src/huffman.rs", "crates/bf-io/tests/huffman.rs"]
context = [
  "ref/betaflight/src/main/common/huffman.h",
  "ref/betaflight/src/main/common/huffman.c:24-103",
  "crates/bf-io/src/huffman.rs",
  "crates/bf-io/src/huffman_table.rs:1-20",
  "crates/bf-oracle-fc/src/lib.rs:45-115",
]

[[test]]
id = "T-1200-1"
level = "host"
command = 'cargo test -p bf-io --test huffman'
measure = 'Rückgabe, Zustand und Ausgabe gegen C'
expect = 'bytegleich'
verifies = ["REQ-BBX-001"]
+++

# Huffman-Verdichtung

## Ziel
Verdichtet Aufzeichnungen beim Herunterladen über die App.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub use crate::huffman_table::TABLE;
/// Die Ausgabe ist voll; der letzte Aufruf zählt nicht.
pub struct Full;
pub struct Encoder<'a> { … }
impl<'a> Encoder<'a> {
    pub fn new(out: &'a mut [u8]) -> Self;
    /// C: huffmanEncodeBufStreaming
    pub fn encode(&mut self, data: &[u8]) -> Result<(), Full>;
    /// C: state.bytesWritten, das angefangene Byte zählt nicht
    pub fn bytes_written(&self) -> usize;
    /// C: state.outBit
    pub fn out_bit(&self) -> u8;
}
```

## Vorgaben
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Nur `huffmanEncodeBufStreaming` portieren. `huffmanEncodeBuf` ruft die Firmware nirgends auf.
- `TABLE` enthält je Byte die Länge und den Code bereits um 4 Bit nach links geschoben (`huffCode`).
- C setzt beim Weiterschalten das nächste Byte auf 0, auch das erste hinter dem Ende. In Rust nur innerhalb von `out`.
- Nach `Full` ist wie in C das Byte zurückgesetzt, in dem der Aufruf begann; `bytes_written` und `out_bit` bleiben, wo sie stehen.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- C-Zustand als `#[repr(C)] struct State { out_byte: *mut u8, bytes_written: u16, out_buf_len: u16, out_bit: u8 }`; Aufruf über `Fc::full()` und `func("huffmanEncodeBufStreaming")` mit der Adresse von `huffmanTable`. Der C-Puffer braucht 8 Byte Reserve hinter `out_buf_len`.
- 2000 zufällige Folgen von Stücken (0 bis 300 Byte), Ausgabe 1 bis 1024 Byte: Rückgabe, `bytes_written`, `out_bit` und alle Bytes gleich
- Daten aus lauter 0, lauter 255 und alle 256 Werte; Ausgabe, die mit dem letzten Bit genau voll wird

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
