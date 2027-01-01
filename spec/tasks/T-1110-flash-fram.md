+++
id = "T-1110"
title = "F-RAM FM25V02A"
status = "done"
layer = "driver"
depends = ["T-1100"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = ["crates/bf-drivers/src/flash/fm25v02a.rs", "crates/bf-drivers/tests/flash_fm25v02a.rs"]
context = [
  "ref/betaflight/src/main/drivers/flash/flash_fm25v02a.c:36-373",
  "ref/betaflight/src/main/drivers/flash/flash_fm25v02a.h:27-37",
  "crates/bf-hal-api/src/spi.rs",
  "crates/bf-drivers/src/flash/mod.rs",
  "crates/bf-drivers/src/flash/m25p16.rs",
  "crates/bf-drivers/tests/flash_m25p16.rs",
  "crates/bf-drivers/tests/common_flash/mod.rs",
  "crates/bf-oracle-fc/src/spi.rs:378-443",
]

[[test]]
id = "T-1110-1"
level = "host"
command = 'cargo test -p bf-drivers --test flash_fm25v02a'
measure = 'CS-Phasen, Takt, Rückgaben und Speicherinhalt gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-FLASH-001"]
+++

# F-RAM FM25V02A

## Ziel
F-RAM-Speicher wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Fm25v02a { … }
impl Fm25v02a { pub fn identify(device_id: &[u8; 9]) -> Option<Self>; }
impl FlashChip for Fm25v02a { … }
```

## Vorgaben
- Bus nur über `SpiDevice`: Eine C-Segmentliste mit `negateCS` nur am Ende ist ein `transfer`. Lesen: Befehl und bedeutungslose Bytes in `tx`, Daten in `rx`; gesendet wird dabei 0.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Kein `unwrap`, kein Panic bei beliebigen Adressen und Längen, kein `Vec`, kein `unsafe`.
- QSPI-Zweige (`USE_QUADSPI`) und `UNUSED` entfallen.
- Löschen schreibt 0xFF in einer einzigen CS-Phase über 2048 Bytes: `transfer` mit dem Befehl und 16 Verweisen auf dasselbe `[0xFF; 128]`. Davor WRITE ENABLE als eigene Phase.
- `configure` liest den Status, hebt den Schutz auf und setzt bei bleibendem Schutz `sectors` und `total_size` auf 0.
- `erase_all` löscht alle 16 Sektoren nacheinander.
- `written` wie in `m25p16.rs`. `program` ab dem Speicherende liefert 0; beginnt nichts.


## Tests
Datei beginnt mit `mod common_flash;`. `flash.c` liest hier zuerst 4, dann 9 Bytes Kennung: `pair` passt nicht. In der Testdatei darum eine eigene Einrichtung schreiben: auf der Rust-Seite `set_max_clock(5_000_000)`, `delay_ms(50)`, `transfer(&[&[0x9F]], 4 Bytes)`, `transfer(&[&[0x9F]], 9 Bytes)`, `identify`, `configure`; auf der C-Seite `CSpi::flash_init()`; danach `common_flash::same_log`. Verglichen werden:
- Kennungen mit letztem Byte 0x08, 0x48 und alle anderen Werte, je ein falsches Byte an jeder Stelle davor
- Status 0x00, 0x04, 0x08, 0x0C, 0x80, 0x8C, je mit `locked` falsch und wahr: Kenndaten und Ergebnis von `flash_init`
- 60 zufällige Folgen zu 200 Schritten aus Schreiben (ein und zwei Stücke, auch über das Speicherende), Lesen (auch über das Ende hinaus), `erase_sector`, `is_ready`; mit und ohne DMA; vor jedem Lesen, Löschen und Schreiben beide Seiten `complete()` (F-058)
- `erase_all`: alles 0xFF
- nach jeder Folge gleicher Speicher und gleiche Summe der gemeldeten Bytes (`flash_written`)


## Nicht im Umfang
- Erkennung in `detect.rs`
- Änderungen an `tests/common_flash`, `mod.rs` und `bf-oracle-fc`

## Fertig wenn
- Alle Tests bestanden
