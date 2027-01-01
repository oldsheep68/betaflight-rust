+++
id = "T-1806"
title = "Datenspeicher in Befehlszeile und MSP einbauen"
status = "done"
layer = "app"
depends = ["T-1800", "T-1804"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = [
  "crates/bf-core/src/dataflash.rs", "crates/bf-core/src/lib.rs", "crates/bf-core/src/app.rs",
  "crates/bf-core/src/port.rs", "crates/bf-core/src/commands.rs", "crates/bf-core/Cargo.toml",
  "crates/bf-core/tests/dataflash.rs", "crates/bf-core/tests/port.rs", "crates/bf-core/tests/commands.rs",
]
context = [
  "ref/betaflight/src/main/msp/msp.c:4188-4196",
  "ref/betaflight/src/main/msp/msp.c:5080-5090",
  "ref/betaflight/src/main/msp/msp_serial.h:100-115",
  "crates/bf-core/src/port.rs",
  "crates/bf-core/src/app.rs:232-300",
  "crates/bf-core/src/commands.rs:40-120",
  "crates/bf-core/src/commands.rs:800-880",
  "crates/bf-io/src/blackbox/download.rs:pub",
  "crates/bf-cli/src/flash.rs:pub",
  "crates/bf-core/tests/uptime.rs",
]

[[test]]
id = "T-1806-1"
level = "host"
command = 'cargo test -p bf-core && cargo test -p bf-core --features pilot-diag'
measure = 'Befehle und MSP-Rahmen über Port::process gegen einen Speicher im RAM'
expect = 'bestanden'
verifies = ["REQ-FLASH-001"]

[[test]]
id = "T-1806-2"
level = "host"
command = 'cargo clippy -p bf-core --all-targets -- -D warnings && CARGO_TARGET_DIR=target/fw cargo clippy -p bf-fw-stm32 --features stm32f411 --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Meldungen'
expect = 'keine'
+++

# Datenspeicher in Befehlszeile und MSP einbauen

## Ziel
Betaflight App und Befehlszeile erreichen den Datenspeicher über den vorhandenen USB-Anschluss: Übersicht, Herunterladen, Löschen und die fünf `flash_…`-Befehle.

## Kontext
Die Antworten selbst sind fertig (`bf_io::blackbox::download` aus T-1800, `bf_cli::flash` aus T-1804). Es fehlt die Verdrahtung in `bf-core`. Den echten Speicher schliesst eine spätere Aufgabe in der Firmware an; hier genügt die Schnittstelle und ein Speicher im RAM für die Tests.

## Schnittstelle
`crates/bf-core/src/dataflash.rs`:
```rust
/// Datenspeicher der Aufzeichnung, wie ihn die Firmware bereitstellt
pub trait DataFlash { … }   // Methoden, die LogStore und FlashStore zusammen brauchen, jede einmal
```
In `App`: `pub data_flash: Option<&'static mut dyn DataFlash>`, zu Beginn `None`. Kleine Adapter erfüllen `LogStore` und `FlashStore` damit.

## Vorgaben
- `None` verhält sich wie im Original ein Board ohne Chip: Übersicht mit lauter Nullen, `flash_info` meldet «Flash not available (no flash chip detected)».
- `MSP_DATAFLASH_SUMMARY` beantwortet bisher `bf_msp::status` mit festen Nullen; `port.rs` fängt die Nummer vorher ab. `bf-msp` nicht ändern.
- `MSP_DATAFLASH_ERASE` startet das Löschen, antwortet sofort und wartet nicht. Weitergeführt wird es bei jedem Aufruf von `Port::process` in Schritten, auch wenn keine Daten kommen.
- `flash_erase` in der Befehlszeile läuft mit `EraseProgress` über mehrere Aufrufe von `Port::process`. Bis «Done.» nimmt die Befehlszeile keine weitere Eingabe an, verwirft aber auch keine; danach erscheint die Eingabeaufforderung wie im Original.
- Antwortpuffer wie in C 4112 Bytes (`MSP_PORT_OUTBUF_SIZE` mit `USE_FLASHFS`). Der Puffer liegt in einer Struktur, nicht auf dem Stapel. Eine Antwort, die nicht auf einmal in den Sendepuffer passt, geht vollständig und in Reihenfolge hinaus; wie bisher ohne Warten, solange die Gegenstelle nicht liest.
- Die Befehle stehen in der Tabelle an der alphabetischen Stelle mit den Texten aus C (`cli.c:8830-8838`).
- Bestehende Tests nicht abschwächen. Prüft einer ausdrücklich, dass es einen der Befehle noch nicht gibt, oder zählt er die Befehle, darf er angepasst werden; im Bericht nennen.
- no_std, kein Heap, kein `unwrap`, kein `unsafe`

## Tests
- jeder Befehl und jede MSP-Nummer einmal mit `None` und einmal mit Speicher
- Lesen von 4096 Bytes über USB mit einem Sendepuffer von nur 64 Bytes, der verzögert geleert wird: Rahmen vollständig, Prüfsumme richtig
- Löschen über MSP und über die Befehlszeile mit 1, 5 und 130 Schritten; dazwischen beantwortet MSP weiterhin andere Anfragen
- Eingabe während des Löschens geht nicht verloren
- Abbruch: Verbindung bricht während einer langen Antwort ab, danach funktioniert die nächste Anfrage

## Nicht im Umfang
- Anschluss des echten Chips in `bf-fw-stm32`, SD-Karte, Schreiben der Aufzeichnung

## Fertig wenn
- Beide Tests bestanden, `cargo fmt` gelaufen
