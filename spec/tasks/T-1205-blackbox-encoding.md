+++
id = "T-1205"
title = "Blackbox: Zahlenkodierung"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-BBX-001"]
targets = []
paths = ["crates/bf-io/src/blackbox/encoding.rs", "crates/bf-io/tests/blackbox_encoding.rs"]
context = [
  "ref/betaflight/src/main/blackbox/blackbox_encoding.c:40-507",
  "crates/bf-io/tests/common/mod.rs:1-130",
  "crates/bf-io/tests/c_side.rs",
  "crates/bf-common/src/printf.rs:1-60~",
]

[[test]]
id = "T-1205-1"
level = "host"
command = 'cargo test -p bf-io --test blackbox_encoding'
measure = 'jede Kodierfunktion gegen C'
expect = 'bytegleich'
verifies = ["REQ-BBX-001"]
+++

# Blackbox: Zahlenkodierung

## Ziel
Schreibt Zahlen in den Formaten, die der Blackbox Explorer liest.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Nimmt Bytes des Flugschreibers an. C: blackboxWrite
pub trait Sink { fn write(&mut self, byte: u8); }
impl<F: FnMut(u8)> Sink for F { … }
pub fn unsigned_vb(out: &mut impl Sink, value: u32);
pub fn signed_vb(out: &mut impl Sink, value: i32);
pub fn signed_vb_array(out: &mut impl Sink, values: &[i32]);
pub fn signed_16vb_array(out: &mut impl Sink, values: &[i16]);
pub fn s16(out: &mut impl Sink, value: i16);
pub fn tag2_3s32(out: &mut impl Sink, values: &[i32; 3]);
/// liefert den Selektor
pub fn tag2_3s_variable(out: &mut impl Sink, values: &[i32; 3]) -> u8;
pub fn tag8_4s16(out: &mut impl Sink, values: &[i32; 4]);
pub fn tag8_8svb(out: &mut impl Sink, values: &[i32]);
pub fn u32_le(out: &mut impl Sink, value: u32);
pub fn float(out: &mut impl Sink, value: f32);
```

## Vorgaben
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `blackboxPrintf` und `blackboxPrintfHeaderLine` gehören nicht dazu.
- `tag8_8svb` mit höchstens 8 Werten; ein einzelner Wert hat keinen Kopf, kein Wert schreibt nichts.
- `tag8_4s16` nimmt nur die unteren 16 Bit grosser Werte.
- Name der C-Funktion in jeder `/// C:`-Zeile, denn die Rust-Namen sind kürzer.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- C wie in `blackbox_encoding` in `c_side.rs` starten; Ausgabe mit `fc.serial_tx(PORT)`. Höchstens 200 Aufrufe, dann abholen.
- jede Funktion mit 20000 zufälligen Werten; die Bitbreite zufällig wählen, damit kleine und grosse Werte gleich oft vorkommen
- alle Grenzen einzeln: -129 bis -127, 127 bis 129, ebenso um 2, 4, 8, 16, 32, 64, 256, 32768, 8388608, dazu `i32::MIN` und `i32::MAX`
- `tag8_4s16`: alle 256 Kombinationen der vier Feldarten

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
