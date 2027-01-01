+++
id = "T-170"
title = "MSP-Antworten"
status = "done"
layer = "core"
depends = ["T-160"]
requirements = ["REQ-MSP-001"]
targets = []
paths = ["crates/bf-msp/src/encoder.rs", "crates/bf-msp/tests/encoder.rs"]
context = [
  "ref/betaflight/src/main/msp/msp_serial.c:354-470",
  "ref/betaflight/src/main/msp/msp_serial.h:101-124",
  "ref/betaflight/src/test/unit/msp_serial_unittest.cc:1-120",
]

[[test]]
id = "T-170-T1"
level = "host"
command = 'cargo test -p bf-msp --test encoder'
measure = 'Rahmen für Längen 0, 1, 254, 255, 256, 4112 in allen Versionen, Soll-Bytes im Test ausgeschrieben'
expect = 'bytegleich; V1 ab 255 Byte mit Jumbo-Kopf; Fehlerantwort mit Richtung !'
verifies = ["REQ-MSP-001"]
+++

# MSP-Antworten

## Ziel
Antworten gehen in dem Format hinaus, in dem gefragt wurde.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, PartialEq, Debug)] pub enum MspResult { Ack, Error, NoReply, Unknown }
pub struct Frame { hdr: [u8; 12], hdr_len: u8, crc: [u8; 2], crc_len: u8 }
impl Frame { pub fn header(&self) -> &[u8]; pub fn trailer(&self) -> &[u8]; }
/// Daten werden nicht kopiert: Der Aufrufer sendet header, payload, trailer nacheinander.
pub fn encode(version: Version, cmd: u16, flags: u8, result: MspResult, request: bool, payload: &[u8]) -> Frame;
```

## Vorgaben
- Kopf und Prüfsummen genau nach `mspSerialEncode`; dort steht, welche Bytes in welche Prüfsumme eingehen.
- `Unknown` wird wie `Error` gesendet, falls C das tut; am Code prüfen.
- `Version` kommt aus `parser.rs`.

## Nicht im Umfang
- Senden, Pufferplatz prüfen

## Fertig wenn
- Test bestanden
