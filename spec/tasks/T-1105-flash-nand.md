+++
id = "T-1105"
title = "NAND-Flash (W25N01, W25N02, MX35LF2)"
status = "done"
layer = "driver"
depends = ["T-1100"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = ["crates/bf-drivers/src/flash/w25n.rs", "crates/bf-drivers/tests/flash_w25n.rs"]
context = [
  "ref/betaflight/src/main/drivers/flash/flash_w25n.c:37-168",
  "ref/betaflight/src/main/drivers/flash/flash_w25n.c:203-231",
  "ref/betaflight/src/main/drivers/flash/flash_w25n.c:272-432",
  "ref/betaflight/src/main/drivers/flash/flash_w25n.c:616-789",
  "ref/betaflight/src/main/drivers/flash/flash_w25n.c:818-957",
  "crates/bf-hal-api/src/spi.rs",
  "crates/bf-drivers/src/flash/mod.rs",
  "crates/bf-drivers/src/flash/m25p16.rs",
  "crates/bf-drivers/tests/flash_m25p16.rs",
  "crates/bf-drivers/tests/common_flash/mod.rs",
  "crates/bf-oracle-fc/src/spi.rs:258-376",
]

[[test]]
id = "T-1105-1"
level = "host"
command = 'cargo test -p bf-drivers --test flash_w25n'
measure = 'CS-Phasen, Takt, Rückgaben und Speicherinhalt gegen den C-Treiber am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-FLASH-001"]
+++

# NAND-Flash (W25N01, W25N02, MX35LF2)

## Ziel
NAND-Speicher mit Seitenpuffer wie im C-Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct W25n { … }
impl W25n {
    /// `jedec_id`: Bytes 1 bis 3 der Antwort auf 0x9F (Byte 0 ist leer)
    pub fn identify(jedec_id: u32) -> Option<Self>;
}
impl FlashChip for W25n { … }  // auch usable_sectors und flush
```

## Vorgaben
- Bus nur über `SpiDevice`: Eine C-Segmentliste mit `negateCS` nur am Ende ist ein `transfer`. Lesen: Befehl und bedeutungslose Bytes in `tx`, Daten in `rx`; gesendet wird dabei 0.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Kein `unwrap`, kein Panic bei beliebigen Adressen und Längen, kein `Vec`, kein `unsafe`.
- QSPI-Zweige (`USE_QUADSPI`) und `UNUSED` entfallen.
- Es gilt der Zweig ohne `USE_QUADSPI` (`w25n_pageProgramContinue` ab Zeile 673). Befehle für das Statusregister stehen je Baustein in der Tabelle (0x05/0x01 oder 0x0F/0x1F).
- `usable_sectors` = `sectors - (bbReplacementBlocks + 1)`, siehe `W25N_BB_MANAGEMENT_START_BLOCK`.
- `program` nimmt nur das erste Stück an und liefert dessen Länge; bei Länge 0 nichts tun und 0 liefern. Ablauf: `bus.wait()`; falls `could_be_busy`, Status abfragen bis bereit (höchstens 5 s, sonst 0); WRITE ENABLE; Laden mit `start_write` (0x02 mit leerem Puffer, 0x84 bei angefangener Seite).
- Ist mit dem Laden das Seitenende erreicht, muss danach die Seite geschrieben werden (Status abfragen, WRITE ENABLE, 0x10 mit Seitenadresse aus drei Bytes). In C hängt das als `segmentsFlash` an derselben Liste. Hier: ein Feld merkt es, und eine private Funktion `finish(bus)` erledigt es, sobald der Bus frei ist. `written`, `wait_ready`, `flush`, `read`, `program`, `erase_sector` rufen zuerst `finish`; `written` meldet erst danach die Bytes. `is_ready` liefert `false`, solange `bus.busy()`; danach zuerst `finish`.
- `could_be_busy` wie in C führen: `true` nach WRITE ENABLE, nach dem Abfragen der letzte Zustand. `is_ready` fragt immer ab.
- `timeoutAt` wie in C: `wait_ready` liefert `false`, wenn der Baustein arbeitet und die Frist vorbei ist; nach Erfolg wird die Frist 0. Eine Frist 0 heisst damit „sofort aufgeben"; dieses Verhalten bleibt, die Rückgabe wird wie in C an denselben Stellen nicht beachtet.
- `current_page` (`u32::MAX` = keine) und die Regeln, wann eine Seite neu geladen wird, genau wie in `w25n_readBytes`.
- ECC-Code 2 oder 3 nach dem Lesen: `w25n_deviceReset`, die Daten werden trotzdem geliefert.
- Bad-Block-Tabelle benutzt C nicht (`w25n_deviceInit` ist leer); `w25n_readExtensionBytes` entfällt.


## Tests
Datei beginnt mit `mod common_flash;`, Bausteine als `NandChip::new(&[0, 0xEF, 0xAA, 0x21])` (W25N01), `[0, 0xEF, 0xAA, 0x22]`, `[0, 0xC2, 0x26, 0x03]`; `identify` bekommt vier Bytes und reicht 1 bis 3 weiter:
- alle drei Bausteine und mindestens 200 unbekannte Kennungen (nicht 0xEFAB21, das ist der W25M02G) mit `pair`
- fortlaufend 3 Seiten in Stücken von 1 bis 127 Bytes schreiben, mit und ohne DMA, `complete` nach jedem Stück; nach `flush` alles zurücklesen und mit den Daten vergleichen
- `Pair::random` mit mindestens 40 Startwerten zu 200 Schritten, Bereich über eine Seiten- und eine Blockgrenze, danach `chip.mem` beider Seiten vergleichen
- Schreiben an einer anderen Adresse, während eine Seite angefangen ist; Lesen derselben und einer anderen Seite danach
- `ecc` 0 bis 3 beim Lesen, danach nochmals schreiben und lesen
- `stuck = true` nach dem Einrichten, ohne C-Vergleich: `wait_ready` und `read` enden, `read` liefert 0, `program` liefert 0
- `usable_sectors`: 1003, 2027 und 2007


## Nicht im Umfang
- Erkennung in `detect.rs`, W25M, MT29F
- Änderungen an `tests/common_flash`, `mod.rs` und `bf-oracle-fc`

## Fertig wenn
- Alle Tests bestanden
