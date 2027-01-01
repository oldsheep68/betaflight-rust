+++
id = "T-1622"
title = "MAVLink-Rahmen packen und zerlegen"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-TLM-030"]
targets = []
paths = ["crates/bf-common/src/mavlink.rs", "crates/bf-common/tests/mavlink.rs"]
context = [
  "ref/betaflight/lib/modules/mavlink/mavlink_helpers.h:115-121",
  "ref/betaflight/lib/modules/mavlink/mavlink_helpers.h:147-168",
  "ref/betaflight/lib/modules/mavlink/mavlink_helpers.h:710-1021",
  "ref/betaflight/lib/modules/mavlink/mavlink_helpers.h:1185-1205",
  "ref/betaflight/lib/modules/mavlink/checksum.h:35-43",
  "crates/bf-common/src/sbuf.rs:83-106",
  "crates/bf-oracle-fc/src/mavlink.rs",
]

[[test]]
id = "T-1622-1"
level = "host"
command = 'cargo test -p bf-common --test mavlink'
measure = 'Bytes und Nachrichten gegen die C-Bibliothek über 20000 Rahmen und 2 Millionen Bytes Müll'
expect = 'gleich'
verifies = ["REQ-TLM-030"]
+++

# MAVLink-Rahmen packen und zerlegen

## Ziel
Rahmen der Version 2 packen, Rahmen der Versionen 1 und 2 byteweise zerlegen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Eine Nachrichtenart. C: MAVLINK_MSG_ID_…, …_LEN, …_CRC
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kind { pub id: u32, pub len: u8, pub crc_extra: u8 }

/// Längster Rahmen, den dieses Gerät sendet
pub const MAX_FRAME: usize = 232;

#[derive(Default)]
pub struct Encoder { … }        // Laufnummer
impl Encoder {
    /// Packt einen Rahmen und liefert seine Länge. `payload` schreibt genau `kind.len` Bytes, der Rest wird mit 0
    /// aufgefüllt. `target`: Zielsystem oder 0. Absender ist System 1, Gerät 1.
    /// C: mavlink_finalize_message_buffer_target, mavlink_msg_to_send_buffer
    pub fn encode(&mut self, kind: Kind, target: u32, payload: impl FnOnce(&mut Writer), out: &mut [u8; MAX_FRAME]) -> usize;
}

/// Arten, die der Zerleger annimmt
pub mod kind { pub const HEARTBEAT: Kind = …; … }

pub const MAX_PAYLOAD: usize = 64;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Message { pub id: u32, pub sysid: u32, pub compid: u8, pub len: u8, pub payload: [u8; MAX_PAYLOAD] }

#[derive(Default)]
pub struct Parser { … }
impl Parser {
    /// `Some`, sobald eine gültige Nachricht aus [`kind`] vollständig ist. C: mavlink_parse_char
    pub fn push(&mut self, byte: u8) -> Option<Message>;
}
```
`kind`: HEARTBEAT (0, 9, 50), PING (4, 14, 237), RC_CHANNELS_OVERRIDE (70, 38, 124), COMMAND_INT (75, 35, 158), COMMAND_LONG (76, 33, 152), RADIO_STATUS (109, 9, 185), TIMESYNC (111, 18, 34), jeweils Nummer, Länge, CRC-Zusatz.

## Vorgaben
- Kopf v2: 0xFD, Länge, incompat, compat 0, Laufnummer, 1, 1, Nummer in drei Bytes klein zuerst. `target` über 255 setzt incompat-Bit 0x04 und hängt das Ziel in vier Bytes klein zuerst an den Kopf. Nutzdaten verlieren Nullen am Ende, mindestens ein Byte bleibt. Die Laufnummer zählt je Rahmen mit `wrapping_add`.
- Prüfsumme: `crc_accumulate` aus dem Kontext (X.25, Start 0xFFFF) über alles nach dem ersten Byte, dann der CRC-Zusatz; niedriges Byte zuerst.
- Zerleger: derselbe Ablauf wie `mavlink_frame_char_buffer`, die Zustände als `enum`. Unterschiede:
  - Signaturen werden gelesen und nicht geprüft (C ohne `signing`).
  - Nutzdaten über `MAX_PAYLOAD` zählen für Länge und Prüfsumme, gespeichert werden sie nicht. Nicht empfangene Bytes sind 0.
  - Nummern ausserhalb von `kind` haben keinen CRC-Zusatz. Ihr Rahmen wird bis zum Ende gelesen und verworfen; danach beginnt der Zerleger von vorn, auch wenn das letzte Byte 0xFD ist.
- Falsche Prüfsumme einer bekannten Art: wie in C beginnt mit einem letzten Byte 0xFD sofort ein neuer Rahmen, die Kennung für Version 1 bleibt dabei stehen.
- Keine Tests in `src`, kein `unwrap`, kein `panic`, kein Heap.

## Tests
C mit `let fc = bf_oracle_fc::Fc::full()`, `bf_oracle_fc::mavlink::{pack, CParser}`; `pack` auf Kanal 0 und `CParser` auf Kanal 1, damit sich die Zustände nicht mischen.
- `encode` gegen `pack` für alle Arten aus `kind` und (148, 78, 178), (253, 54, 83): Nutzdaten zufällig, alles 0, nur letztes Byte 0; `target` 0, 7, 255, 256, 0x01020304; 300 Rahmen hintereinander (Laufnummer läuft über)
- 20000 Rahmen durch beide Zerleger: Version 1 (0xFE, Länge, Laufnummer, System, Gerät, Nummer, Nutzdaten, Prüfsumme) und 2, System 32 Bit (incompat 0x02), Ziel 32 Bit (0x04), Signatur (0x01, 13 Bytes am Ende), incompat 0x08; Länge 0, kürzer, gleich und länger als die Art, bis 255; richtige und falsche Prüfsumme; abgeschnitten; Rahmen, deren letztes Prüfbyte 0xFD ist, richtig und falsch. Nach jedem Byte vergleichen
- 2 Millionen Zufallsbytes, dabei jedes achte Byte aus {0xFD, 0xFE, 0, 9}; C-Nachrichten mit Nummern ausserhalb von `kind` im Vergleich überspringen
- Im Test zählen, dass je Art mindestens 200 gültige Nachrichten vorkamen

## Nicht im Umfang
- Bedeutung der Felder (T-1624, T-1628), Prüfen von Signaturen

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-common --all-targets -- -D warnings` ohne Meldung
