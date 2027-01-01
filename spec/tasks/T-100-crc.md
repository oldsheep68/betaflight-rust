+++
id = "T-100"
title = "Prüfsummen"
status = "done"
layer = "core"
depends = ["T-020"]
requirements = ["REQ-NUM-001"]
targets = []
paths = ["crates/bf-common/src/crc.rs", "crates/bf-common/tests/crc.rs"]
context = [
  "ref/betaflight/src/main/common/crc.c:22-131",
  "ref/betaflight/src/main/common/crc.h:22-45",
]

[[test]]
id = "T-100-T1"
level = "host"
command = 'cargo test -p bf-common --test crc'
measure = 'Vergleich mit bf-oracle, 10000 Puffer mit 0 bis 300 Byte, je Funktion'
expect = '0 Abweichungen'
verifies = ["REQ-NUM-001"]
+++

# Prüfsummen

## Ziel
Alle Prüfsummen des Originals stehen in Rust bereit. MSP, EEPROM und Empfängerprotokolle bauen darauf.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn crc16_ccitt(crc: u16, a: u8) -> u16;
pub fn crc16_ccitt_update(crc: u16, data: &[u8]) -> u16;
pub fn crc8_calc(crc: u8, a: u8, poly: u8) -> u8;
pub fn crc8_update(crc: u8, data: &[u8], poly: u8) -> u8;
pub fn crc8_dvb_s2(crc: u8, a: u8) -> u8;
pub fn crc8_dvb_s2_update(crc: u8, data: &[u8]) -> u8;
pub fn crc8_xor_update(crc: u8, data: &[u8]) -> u8;
pub fn fnv_update(hash: u32, data: &[u8]) -> u32;
pub const FNV_OFFSET_BASIS: u32; pub const FNV_PRIME: u32;
// dazu jede weitere öffentliche Funktion aus crc.h, Namen in snake_case
```

## Vorgaben
- Funktionen, die in C mit `sbuf_t` arbeiten, kommen in T-110 dazu, nicht hier.
- `wrapping_mul` bei FNV.
- Fester Zusatztest: CRC-16 von "123456789" mit Startwert 0 ist 0x31C3.

## Nicht im Umfang
- Tabellen zur Beschleunigung

## Fertig wenn
- Test bestanden
- Jede Funktion aus crc.h ausser den sbuf-Varianten vorhanden
