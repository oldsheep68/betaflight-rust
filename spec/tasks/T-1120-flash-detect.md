+++
id = "T-1120"
title = "Flash-Speicher erkennen"
status = "done"
layer = "driver"
depends = ["T-1105", "T-1110", "T-1115"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = ["crates/bf-drivers/src/flash/detect.rs", "crates/bf-drivers/tests/flash_detect.rs"]
context = [
  "ref/betaflight/src/main/drivers/flash/flash.c:326-446",
  "ref/betaflight/src/main/drivers/flash/flash.c:466-512",
  "crates/bf-hal-api/src/spi.rs",
  "crates/bf-drivers/src/flash/mod.rs",
  "crates/bf-drivers/src/flash/m25p16.rs:80-112",
  "crates/bf-drivers/src/flash/w25m.rs",
  "crates/bf-drivers/tests/flash_m25p16.rs:1-60",
  "crates/bf-oracle-fc/tests/spi.rs",
]

[[test]]
id = "T-1120-1"
level = "host"
command = 'cargo test -p bf-drivers --test flash_detect'
measure = 'CS-Phasen, Takt, Rückgaben und Speicherinhalt gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-FLASH-001"]
+++

# Flash-Speicher erkennen

## Ziel
Ein Typ für jeden unterstützten Speicher und die Suche in der Reihenfolge des C-Originals.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub enum Flash { M25p16(M25p16), Fm25v02a(Fm25v02a), W25m512(W25m<M25p16>), W25n(W25n), W25m02g(W25m<W25n>) }
impl FlashChip for Flash { … }   // reicht jeden Aufruf weiter, auch usable_sectors und flush
/// Suche und Einrichtung; `None`: kein Baustein oder keine nutzbare Grösse
pub fn detect<B: SpiDevice>(bus: &mut B) -> Option<Flash>;
```

## Vorgaben
- Bus nur über `SpiDevice`: Eine C-Segmentliste mit `negateCS` nur am Ende ist ein `transfer`. Lesen: Befehl und bedeutungslose Bytes in `tx`, Daten in `rx`; gesendet wird dabei 0.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Kein `unwrap`, kein Panic bei beliebigen Adressen und Längen, kein `Vec`, kein `unsafe`.
- QSPI-Zweige (`USE_QUADSPI`) und `UNUSED` entfallen.
- Ablauf wie `flashSpiInit` und `flashDeviceInit`: 5 MHz, 50 ms warten, vier Bytes Kennung; nur bei viermal 0x7F neun Bytes; dann M25P16, W25M512 mit den Bytes 0 bis 2, danach W25N und W25M02G mit den Bytes 1 bis 3; danach `configure`. `total_size == 0` nach der Einrichtung: `None`.
- MT29F ist auf keinem Board eingeschaltet und entfällt.
- Die Kennung in `geometry().jedec_id` ist wie in C die der erfolgreichen Suche.
- W25M: C wählt die Bausteine schon beim Erkennen, die Reihenfolge der Phasen bleibt dieselbe.


## Tests
- jeder Baustein aus `NorChip`, `NandChip`, `FramChip`, `DieChip`: gleiches Protokoll wie `CSpi::flash_init`, gleiche Kenndaten wie `flash_geometry`, richtige Variante
- 3000 zufällige und 200 fast richtige Kennungen (ein Bit einer bekannten Kennung verändert), in den Bytes 0 bis 2 und 1 bis 3: gleiches Ergebnis wie C
- geschützter F-RAM (`status = 0x0C`, `locked`): `None`
- je Baustein einmal schreiben, `written`, `flush`, lesen, löschen, lesen über den Typ `Flash`


## Nicht im Umfang
- Partitionen für Firmware und Konfiguration im externen Flash (Boards ohne internen Speicher)
- QSPI und OctoSPI

## Fertig wenn
- Alle Tests bestanden
