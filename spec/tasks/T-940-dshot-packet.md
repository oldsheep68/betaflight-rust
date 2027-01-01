+++
id = "T-940"
title = "DShot: Datenpaket und Bitmuster"
status = "done"
layer = "driver"
depends = []
requirements = ["REQ-MOT-003"]
targets = []
paths = ["crates/bf-drivers/src/dshot.rs", "crates/bf-drivers/tests/dshot.rs", "crates/bf-drivers/Cargo.toml"]
context = [
  "spec/oracle-fc.md",
  "ref/betaflight/src/main/drivers/dshot.c:123-149",
  "ref/betaflight/src/main/drivers/dshot.c:443-476",
  "ref/betaflight/src/main/drivers/dshot.h:28-60",
  "ref/betaflight/src/main/drivers/motor_types.h:25-60",
]

[[test]]
id = "T-940-1"
level = "host"
command = 'cargo test -p bf-drivers --test dshot'
measure = 'alle 4096 Pakete gegen C, Bitmuster für beide Puffer, Reihenfolge der Motoren'
expect = 'bitgleich'
verifies = ["REQ-MOT-003"]
+++

# DShot: Datenpaket und Bitmuster

## Ziel
Aus einem Motorwert entsteht das 16-Bit-Paket und daraus der Inhalt der DMA-Puffer.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub const MOTOR_STOP: u16 = 0;  pub const MIN_THROTTLE: u16 = 48;  pub const MAX_THROTTLE: u16 = 2047;
/// `inverted` = bidirektionales DShot (Prüfsumme umgekehrt)
pub fn packet(value: u16, telemetry: bool, inverted: bool) -> u16;
/// Ein Kanal je Puffer: 16 Vergleichswerte und zwei Nullen
pub fn load_dma(packet: u16, bit0: u32, bit1: u32, out: &mut [u32; 18]);
/// Burst: vier Kanäle eines Timers verschachtelt, `channel` 0..=3
pub fn load_dmar(packet: u16, channel: usize, bit0: u32, bit1: u32, out: &mut [u32; 72]);
pub fn fix_reordering(order: &mut [u8; 8]);
```

## Vorgaben
- `value` über 2047 wird auf 2047 begrenzt. In C kann das nicht vorkommen; hier ist es die letzte Sicherung.
- Das höchste Bit geht zuerst hinaus.
- `loadDmaBufferDshot` und `loadDmaBufferDshotDMAR` liefern `DSHOT_DMA_BUFFER_SIZE` 18 Einträge; die letzten beiden sind 0 und beenden den letzten Puls. Fehlt eine Stelle im Kontext, gilt diese Beschreibung.
- `load_dmar` lässt die Plätze der anderen Kanäle unverändert.
- `Cargo.toml`: nur `bf-oracle-fc.workspace = true` unter `[dev-dependencies]` ergänzen, falls es fehlt.
- Tests gegen C: `prepareDshotPacket(*mut u8) -> u16` mit `dshotProtocolControl_t { u16 value; bool requestTelemetry }`; `useDshotTelemetry` (`bool`) 0 und 1. `validateAndfixMotorOutputReordering(*mut u8, u32)` mit allen 40320 Reihenfolgen und 10000 ungültigen.

## Nicht im Umfang
- Timer und DMA

## Fertig wenn
- Alle Tests bestanden
