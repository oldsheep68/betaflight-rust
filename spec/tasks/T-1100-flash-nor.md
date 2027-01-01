+++
id = "T-1100"
title = "NOR-Flash (M25P16, W25Q…)"
status = "done"
layer = "driver"
depends = ["T-580"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = ["crates/bf-drivers/src/flash/m25p16.rs", "crates/bf-drivers/tests/flash_m25p16.rs"]
context = [
  "ref/betaflight/src/main/drivers/flash/flash_m25p16.c:337-534",
  "ref/betaflight/src/main/drivers/flash/flash_m25p16.c:626-658",
  "crates/bf-hal-api/src/spi.rs",
  "crates/bf-drivers/src/flash/mod.rs",
]

[[test]]
id = "T-1100-1"
level = "host"
command = 'cargo test -p bf-drivers --test flash_m25p16'
measure = 'CS-Phasen, Takt, Rückgaben und Speicherinhalt gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-FLASH-001"]
+++

# NOR-Flash (M25P16, W25Q…)

## Ziel
NOR-Speicher wie im C-Original; Muster für die anderen Flash-Treiber.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct M25p16 { … }
impl M25p16 { pub fn identify(jedec_id: u32) -> Option<Self>; }
impl FlashChip for M25p16 { … }
```

## Vorgaben
- Bus nur über `SpiDevice`: Eine C-Segmentliste mit `negateCS` nur am Ende ist ein `transfer`. Lesen: Befehl und bedeutungslose Bytes in `tx`, Daten in `rx`; gesendet wird dabei 0.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Kein `unwrap`, kein Panic bei beliebigen Adressen und Längen, kein `Vec`, kein `unsafe`.
- QSPI-Zweige (`USE_QUADSPI`) und `UNUSED` entfallen.
- `// C-FIX(F-057)`: jedes Warten höchstens 5 s.
- `// C-FIX(F-058)`: Die Meldung bleibt erhalten, auch wenn gelesen oder gelöscht wird.


## Tests
Wie in `tests/flash_m25p16.rs`.


## Nicht im Umfang
- QSPI

## Fertig wenn
- Alle Tests bestanden
