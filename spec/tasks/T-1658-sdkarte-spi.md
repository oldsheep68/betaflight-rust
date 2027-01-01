+++
id = "T-1658"
title = "Treiber für Speicherkarten am SPI"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-SD-003"]
targets = []
paths = ["crates/bf-drivers/src/sdcard.rs", "crates/bf-drivers/tests/sdcard.rs"]
context = [
  "crates/bf-hal-api/src/sdcard.rs",
  "ref/betaflight/src/main/drivers/sdcard_spi.c:86-125",
  "ref/betaflight/src/main/drivers/sdcard_spi.c:204-330",
  "ref/betaflight/src/main/drivers/sdcard_spi.c:331-545",
  "ref/betaflight/src/main/drivers/sdcard_spi.c:560-603",
  "ref/betaflight/src/main/drivers/sdcard_spi.c:606-655",
  "ref/betaflight/src/main/drivers/sdcard_spi.c:660-880",
  "ref/betaflight/src/main/drivers/sdcard_spi.c:931-981",
  "ref/betaflight/src/main/drivers/sdcard_spi.c:996-1028",
  "ref/betaflight/src/main/drivers/sdcard_spi.c:1042-1079",
  "ref/betaflight/src/main/drivers/sdcard_impl.h:42-54",
  "crates/bf-oracle-fc/src/sd.rs:445-495",
]

[[test]]
id = "T-1658-1"
level = "host"
command = 'cargo test -p bf-drivers --test sdcard'
measure = 'Alle Bytes, Takte und Wartezeiten am SPI gegen das C-Original in 200 zufälligen Abläufen'
expect = 'gleich, F-113 behoben'
verifies = ["REQ-SD-003"]
+++

# Treiber für Speicherkarten am SPI

## Ziel
Eine Speicherkarte am SPI einrichten und Blöcke lesen und schreiben, einzeln und fortlaufend, ohne im Betrieb zu warten.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// C: sdcardState_e, gleiche Reihenfolge
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CardState { NotPresent, Reset, InitInProgress, ReceiveCid, Ready, Reading, SendingWrite, WaitingForWrite, WritingMultiple, StoppingMultiple }
/// C: sdcardMetadata_t ohne die Grösse
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardInfo { pub manufacturer: u8, pub oem: u16, pub product: [u8; 5], pub revision: (u8, u8), pub serial: u32, pub year: u16, pub month: u8 }
pub struct SpiCard<B: CardBus> {
    pub bus: B,
    pub state: CardState,
    pub failures: u8,
    pub version: u8,
    pub high_capacity: bool,
    pub multi_remain: u32,
    pub info: CardInfo,
    …
}
impl<B: CardBus> SpiCard<B> {
    /// C: sdcardSpi_init
    pub fn new(bus: B) -> Self;
}
impl<B: CardBus> Card for SpiCard<B> { … }
```

## Vorgaben
- `CardBus::write` und `read` ziehen CS tief, `release` wartet 10 µs und lässt los (`sdcard_deselect`). Ein `busSegment_t` mit Rückruf ist eine Schleife, die je ein Byte liest: `sdcard_callbackIdle` höchstens 8-mal bis 0xFF, `sdcard_callbackNotIdle` und `…DataBlock` wegen `idleCount-- <= 0` einmal öfter als der Anfangswert. Bricht der Rückruf ab, folgen die übrigen Segmente nicht. Am Ende eines Vorgangs geht CS in allen Fällen erst mit `release` hoch.
- `C-FIX(F-113)`: Wird die Karte vor einem Kommando nicht bereit, sendet C es nicht und benutzt bei CMD0 einen zufälligen Wert als Antwort. Rust: Antwort 0xFF, bei allen Kommandos.
- `sdcard_sendCommand` hebt den Zähler nach dem Warten auf 8: `sdcard_callbackNotIdle` darf danach 9 Bytes lesen.
- Blöcke senden: `bus.start_block(token, data)` sendet 0xFF, Token und 512 Bytes; fertig, wenn `bus.busy()` `false` ist. Der Zweig ohne DMA (`!spiUseDMA`) entfällt.
- Rückrufe werden zu `completion()`: `poll` legt höchstens ein Ergebnis ab, `completion` nimmt es weg. Gelesene Daten liegen in einem eigenen Feld (`block()`).
- `goto doMore` in `sdcardSpi_poll` ist eine Schleife. Die Prüfung der Startzeit am Schluss gilt nur für `Reset`, `InitInProgress`, `ReceiveCid`.
- CSD: Bits von oben gezählt. Aufbau 0..2, Version 1: Blocklänge 44..48, `CSIZE` 54..66, Faktor 78..81; Version 2: `CSIZE` 58..80; letztes Bit (127) muss 1 sein.
- Zeiten 100, 250 und 1000 ms, 8 Fehlschläge in Folge. Adressen ohne hohe Kapazität `* 512` (überlaufend).
- `is_working`: Karte steckt und `state != NotPresent`; `blocks` erst nach der Einrichtung. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`use bf_oracle_fc::sd::{CSd, SdCard, Wire};` C: `CSd::new(card.clone())`, Rust: `SpiCard::new(card.clone())`, die Karte liegt dann in `r.bus`. Verglichen werden nach jedem Schritt `c.card().log == r.bus.log` (danach beide leeren), der Rückgabewert, `completion()`, `block()` nach einem Lesen und `c.state()` mit allen Feldern (`state` als Zahl), nach der Einrichtung auch `c.info()`. Das Senden eines Blocks endet erst mit `complete()`: `c.complete()` und `r.bus.complete()`. Zeit vergehen lassen: `now_us` auf beiden Seiten gleich erhöhen (`c.card_mut()`, `r.bus`).
- Einrichtung für Version 1, Version 2 ohne und mit hoher Kapazität, `gap` 0, 1, 7; `init_ms` 50 und 1500 (Zeitüberschreitung)
- `mute`, `stuck`, `inserted = false` vor und während des Betriebs; nach 8 Fehlschlägen `NotPresent`
- 200 Abläufe mit je 300 zufälligen Schritten: `poll`, `read`, `write`, `begin_write` mit 1 bis 10 Blöcken und passenden oder fremden Folgeblöcken, Zeit 0 bis 2000 µs, `complete`, selten `reject_writes = 1`, `fail_reads = 1`, `write_us` 0, 800 und 300000
- Danach sind die Blöcke auf beiden Karten gleich (`blocks`)
- CSD der Version 1: `csd` von Hand setzen (2 GB: Blocklänge 1024, `CSIZE` 4095, Faktor 7 ergibt 4194304 Blöcke)

## Nicht im Umfang
- SDIO, Pins und DMA des SPI

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-drivers --all-targets -- -D warnings` ohne Meldung
