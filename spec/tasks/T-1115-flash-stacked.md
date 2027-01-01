+++
id = "T-1115"
title = "Gestapelter Flash W25M512 und W25M02G"
status = "done"
layer = "driver"
depends = ["T-1100", "T-1105"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = ["crates/bf-drivers/src/flash/w25m.rs", "crates/bf-drivers/tests/flash_w25m.rs"]
context = [
  "ref/betaflight/src/main/drivers/flash/flash_w25m.c:48-277",
  "crates/bf-hal-api/src/spi.rs",
  "crates/bf-drivers/src/flash/mod.rs",
  "crates/bf-drivers/src/flash/m25p16.rs",
  "crates/bf-drivers/tests/flash_m25p16.rs",
  "crates/bf-drivers/tests/common_flash/mod.rs",
  "crates/bf-drivers/src/flash/w25n.rs",
  "crates/bf-oracle-fc/tests/spi.rs:78-115",
  "crates/bf-oracle-fc/src/spi.rs:444-480",
]

[[test]]
id = "T-1115-1"
level = "host"
command = 'cargo test -p bf-drivers --test flash_w25m'
measure = 'CS-Phasen, Takt, Rückgaben und Speicherinhalt gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-FLASH-001"]
+++

# Gestapelter Flash W25M512 und W25M02G

## Ziel
Zwei Bausteine in einem Gehäuse, ohne die Fehler aus F-059.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct W25m<D: FlashChip> { … }          // zwei Bausteine D
impl W25m<M25p16> { pub fn w25m512() -> Option<Self>; }   // JEDEC 0xEF7119, zweimal 0xEF4019
impl W25m<W25n> { pub fn w25m02g() -> Option<Self>; }     // JEDEC 0xEFAB21, zweimal 0xEFAA21
impl<D: FlashChip> FlashChip for W25m<D> { … }
```

## Vorgaben
- Bus nur über `SpiDevice`: Eine C-Segmentliste mit `negateCS` nur am Ende ist ein `transfer`. Lesen: Befehl und bedeutungslose Bytes in `tx`, Daten in `rx`; gesendet wird dabei 0.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Kein `unwrap`, kein Panic bei beliebigen Adressen und Längen, kein `Vec`, kein `unsafe`.
- QSPI-Zweige (`USE_QUADSPI`) und `UNUSED` entfallen.
- Baustein wählen: Phase `[0xC2, n]`, nur wenn `n` nicht schon gewählt ist; anfangs ist keiner gewählt. Vorher `bus.wait()`.
- C wählt beim Erkennen beide Bausteine nacheinander. Die Konstruktoren haben keinen Bus, darum holt `configure` das nach: zuerst 0 und 1 wählen, dann wie `w25m_configure` 0 wählen, einrichten, 1 wählen, einrichten.
- Kenndaten wie `w25m_identify`: doppelte Sektoren und Grösse; `jedec_id` ist die des Gehäuses.
- `// C-FIX(F-059)`: Adresse, Zustand, Meldung und `flush` gelten je Baustein. `program` rechnet die Adresse in den Baustein um (C übergibt die ganze), `written` fragt den zuletzt beschriebenen Baustein, `flush` ebenfalls. `is_ready` und `wait_ready` prüfen beide Bausteine und wählen sie dazu.
- Solange noch gesendet wird, liefert `is_ready` `false`, ohne umzuschalten. Hat ein Baustein eine Meldung offen, bleibt sie beim Umschalten erhalten.
- `usable_sectors` bei NAND: C reserviert die Blöcke am Ende des ersten Bausteins und benutzt nur 1003 Sektoren. Genau so lassen (`dies[0].usable_sectors()`); bei NOR alle 1024.
- `read` teilt an der Bausteingrenze und liest weiter, bis alles gelesen ist oder ein Baustein 0 liefert.


## Tests
Datei beginnt mit `mod common_flash;`, Bausteine mit `DieChip::new`:
- Einrichtung, Kenndaten, Lesen (auch über die Bausteingrenze und bei NAND über Seitengrenzen) und Löschen je Sektor mit `pair` und `Pair` gegen C, `dma = false`; nach jedem Löschen 5 ms `idle`, weil C zu früh „bereit" meldet
- Schreiben ohne C-Vergleich, nur mit `SimSpi`, `dma` falsch und wahr: zufällige Stücke fortlaufend über Seiten- und Bausteingrenze (Bausteingrenze bei `total_size / 2`), jedes angenommene Byte wird genau einmal gemeldet, danach `flush` und alles zurücklesen; `ignored` bleibt in beiden Bausteinen 0
- Fall aus F-059: 100 Bytes ab 200 nach `limit_to_page` ergibt 56 angenommene und 56 gemeldete Bytes, Seitenanfang unverändert 0xFF
- Umschalten nur bei Wechsel: Zahl der 0xC2-Phasen für 20 Lesevorgänge im selben Baustein


## Nicht im Umfang
- Erkennung in `detect.rs`
- Änderungen an `tests/common_flash`, `mod.rs` und `bf-oracle-fc`

## Fertig wenn
- Alle Tests bestanden
