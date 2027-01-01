+++
id = "T-110"
title = "Lese- und Schreibpuffer"
status = "done"
layer = "core"
depends = ["T-100"]
requirements = ["REQ-MSP-003"]
targets = []
paths = ["crates/bf-common/src/sbuf.rs", "crates/bf-common/tests/sbuf.rs"]
context = [
  "ref/betaflight/src/main/common/streambuf.c:22-172",
  "ref/betaflight/src/main/common/streambuf.h:22-57",
]

[[test]]
id = "T-110-T1"
level = "host"
command = 'cargo test -p bf-common --test sbuf'
measure = '10000 zufällige Folgen aus Schreib- und Leseaufrufen, Vergleich mit bf-oracle; dazu Aufrufe über das Ende hinaus'
expect = 'Schreiben im gültigen Bereich und Lesen, auch über das Ende hinaus: 0 Abweichungen; Schreiben über das Ende hinaus nur in Rust testen: kein Panic, Puffer unverändert, overflow() ist true'
verifies = ["REQ-MSP-003"]
+++

# Lese- und Schreibpuffer

## Ziel
Nachrichten werden sicher gelesen und geschrieben. Das C-Original begrenzt nur das Lesen (hinter dem Ende kommt 0); beim Schreiben prüft es nichts. Rust prüft beides.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Reader<'a> { /* buf, pos */ }
impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self;
    pub fn remaining(&self) -> usize;
    pub fn u8(&mut self) -> u8;   // hinter dem Ende: 0, und overrun() wird true
    pub fn u16(&mut self) -> u16; pub fn u32(&mut self) -> u32; // little endian
    pub fn data(&mut self, out: &mut [u8]); // fehlende Bytes = 0
    pub fn overrun(&self) -> bool;
}
pub struct Writer<'a> { /* buf, pos */ }
impl<'a> Writer<'a> {
    pub fn new(buf: &'a mut [u8]) -> Self;
    pub fn len(&self) -> usize; pub fn free(&self) -> usize;
    pub fn u8(&mut self, v: u8); // voll: verwerfen, overflow() wird true
    pub fn u16(&mut self, v: u16); pub fn u32(&mut self, v: u32);
    pub fn u16_be(&mut self, v: u16); pub fn u32_be(&mut self, v: u32);
    pub fn data(&mut self, d: &[u8]);
    pub fn pstring(&mut self, s: &[u8]); // Längenbyte + Text, höchstens 255
    pub fn overflow(&self) -> bool;
    pub fn as_slice(&self) -> &[u8];
}
```

## Vorgaben
- Ein Schreibaufruf mit mehreren Byte schreibt ganz oder gar nicht.
- F-009 entfällt durch `from_le_bytes`.
- `crc8_*_sbuf_append` aus crc.h als Methoden `append_crc8_dvb_s2(start: usize)` und `append_crc8_xor(start: usize)` am `Writer`.

## Nicht im Umfang
- Ringpuffer

## Fertig wenn
- Test bestanden
