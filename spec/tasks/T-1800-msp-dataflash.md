+++
id = "T-1800"
title = "Aufzeichnung über MSP auslesen: Übersicht, Lesen mit und ohne Kompression, Löschen"
status = "done"
layer = "app"
depends = ["T-1125", "T-1368"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = ["crates/bf-io/src/blackbox/download.rs", "crates/bf-io/src/blackbox/mod.rs", "crates/bf-io/tests/blackbox_download.rs"]
context = [
  "ref/betaflight/src/main/msp/msp.c:550-700",
  "ref/betaflight/src/main/msp/msp.c:3034-3055",
  "ref/betaflight/src/main/msp/msp_serial.h:100-115",
  "crates/bf-io/src/huffman.rs",
  "crates/bf-common/src/sbuf.rs:pub",
  "crates/bf-drivers/src/flash/flashfs.rs:pub",
]

[[test]]
id = "T-1800-1"
level = "host"
command = 'cargo test -p bf-io --test blackbox_download'
measure = 'Antworten auf MSP_DATAFLASH_SUMMARY und MSP_DATAFLASH_READ gegen das laufende C-Original, bei Übersicht, altem und neuem Format, mit und ohne Kompression'
expect = 'Byte für Byte gleich'
verifies = ["REQ-FLASH-001"]

[[test]]
id = "T-1800-2"
level = "host"
command = 'cargo clippy -p bf-io --all-targets -- -D warnings'
measure = 'Meldungen'
expect = 'keine'
+++

# Aufzeichnung über MSP auslesen: Übersicht, Lesen mit und ohne Kompression, Löschen

## Ziel
Die Betaflight App kann die Blackbox-Aufzeichnung aus dem Datenspeicher laden und ihn löschen, mit denselben Antworten wie beim Original.

## Kontext
`FlashFs` in `bf-drivers` (T-1125) kann lesen und löschen, `huffman::Encoder` ist fertig. Es fehlt die Schicht, die daraus MSP-Antworten macht. `crates/bf-io/src/blackbox/device.rs` zeigt, wie eine Schnittstelle zum Speicher beschrieben ist, ohne von `bf-drivers` abzuhängen.

## Schnittstelle
```rust
/// Was diese Schicht vom Flash-Dateisystem braucht
pub trait LogStore {
    fn supported(&self) -> bool;
    fn ready(&mut self) -> bool;
    /// C: FLASH_PARTITION_SECTOR_COUNT
    fn sectors(&self) -> u32;
    fn size(&self) -> u32;
    /// C: flashfsGetOffset
    fn offset(&self) -> u32;
    /// C: flashfsReadAbs; gelesene Bytes
    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize;
}
/// C: serializeDataflashSummaryReply
pub fn summary(store: &mut impl LogStore, w: &mut Writer);
/// Nutzdaten der Anfrage in `r`. C: mspFcDataFlashReadCommand
pub fn read(store: &mut impl LogStore, r: &mut Reader, w: &mut Writer);
```
Dazu die Konstanten `MSP_DATAFLASH_READ` und `MSP_DATAFLASH_ERASE` mit Fundstelle.

## Vorgaben
- Gleiche Bytes wie C, auch am Ende des Speichers, bei kurzer Antwort des Speichers, bei Anfragen länger als der Platz und bei Adressen dahinter.
- Eine Anfrage mit weniger als vier Bytes und jede beliebige Adresse bis `u32::MAX` darf weder abstürzen noch ausserhalb des Speichers lesen. Wo C dabei überläuft oder fremden Speicher liest, im Bericht beschreiben.
- Reicht der Platz in `w` nicht einmal für den Kopf, bleibt die Antwort leer.
- Lesen läuft über einen Puffer von höchstens 256 Byte auf dem Stapel.
- no_std, kein `unwrap`, kein Heap, kein `unsafe` ausser im Test.

## Tests
C-Seite über `bf_oracle_fc` mit dem Flash-Modell; `crates/bf-oracle-fc/tests/spi.rs` zeigt den Aufruf, `crates/bf-io/tests/` weitere Beispiele für MSP. Sind die beiden C-Funktionen (`static`) nicht erreichbar, über den MSP-Verteiler des Originals (`mspFcProcessCommand`) gehen; `bf-oracle-fc` nicht ändern.
- Übersicht: ohne Speicher, leer, teilweise beschrieben, voll, beschäftigt
- Lesen: altes Format (nur Adresse), neues Format mit Längen 0, 1, 128, 4096 und grösser als der Platz, mit und ohne Kompression; Adressen 0, ungerade, kurz vor dem Ende, am Ende, dahinter, `u32::MAX`
- Inhalte: 0xFF, 0x00, Zufall (schlecht komprimierbar) und eine echte Aufzeichnung aus den vorhandenen Testdaten, falls es eine gibt
- komprimierte Antwort im Test wieder entpacken und mit dem Speicher vergleichen

## Nicht im Umfang
- Einbau in `bf-core`, Befehle der Befehlszeile (`flash_info`, `flash_erase`), SD-Karte

## Fertig wenn
- Beide Tests bestanden, `cargo fmt` gelaufen
