+++
id = "T-160"
title = "MSP-Empfang"
status = "done"
layer = "core"
depends = ["T-110"]
requirements = ["REQ-MSP-001", "REQ-MSP-003"]
targets = []
paths = ["crates/bf-msp/src/parser.rs", "crates/bf-msp/tests/parser.rs"]
context = [
  "ref/betaflight/src/main/msp/msp_serial.c:183-352",
  "ref/betaflight/src/main/msp/msp_serial.h:57-133",
]

[[test]]
id = "T-160-T1"
level = "host"
command = 'cargo test -p bf-msp --test parser formats'
measure = 'je 1000 zufällige Anfragen in V1, V2 über V1, V2 nativ mit 0 bis 192 Byte, erzeugt durch eine Hilfsfunktion im Test nach der Beschreibung unter Vorgaben'
expect = 'alle erkannt, Kennung, Flags und Inhalt gleich; jede mit gekipptem Prüfsummenbit verworfen'
verifies = ["REQ-MSP-001"]

[[test]]
id = "T-160-T2"
level = "host"
command = 'cargo test -p bf-msp --test parser fuzz'
measure = '1000000 Zufallsbytes, danach eine gültige V1-Anfrage nach 300 Füllbytes 0x00'
expect = 'kein Panic, letzte Anfrage erkannt'
verifies = ["REQ-MSP-003"]
+++

# MSP-Empfang

## Ziel
Bytes vom seriellen Port werden zu geprüften MSP-Paketen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Version { V1, V2OverV1, V2Native }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Kind { Command, Reply }
pub const INBUF: usize = 192;
pub struct Parser { /* Zustand wie mspPort_t: offset, dataSize, checksum1/2, … */ }
pub struct Packet<'a> { pub version: Version, pub kind: Kind, pub cmd: u16, pub flags: u8, pub payload: &'a [u8] }
impl Parser {
    pub const fn new() -> Self;
    /// true, sobald ein vollständiges Paket bereitliegt. Dann packet() lesen und reset() aufrufen.
    pub fn push(&mut self, byte: u8) -> bool;
    pub fn packet(&self) -> Option<Packet<'_>>;
    pub fn reset(&mut self);
    pub fn is_idle(&self) -> bool; // für die Erkennung von '#' und 'R'
}
```

## Vorgaben
- Zustände 1:1 aus `mspPacketState_e` als `enum`.
- V1: `$ M <|> size cmd daten xor`. V2 nativ: `$ X <|> flags cmd16 size16 daten crc8-dvb-s2`. V2 über V1: V1-Rahmen mit cmd 255, darin V2-Kopf, Daten und CRC, danach die XOR-Prüfsumme. Richtung `<` ist Anfrage, `>` Antwort.
- Grössenprüfungen genau wie in C, Grenze 192 Byte. V1-Jumbo wird beim Empfang nicht unterstützt, wie im Original.

## Nicht im Umfang
- Zuordnung zu Ports, CLI-Start (T-190)

## Fertig wenn
- Beide Tests bestanden
