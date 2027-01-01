+++
id = "T-1804"
title = "Befehlszeile: flash_info, flash_erase, flash_read, flash_scan und flash_write"
status = "done"
layer = "app"
depends = ["T-1125", "T-762"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = ["crates/bf-cli/src/flash.rs", "crates/bf-cli/src/lib.rs", "crates/bf-cli/tests/flash.rs"]
context = [
  "ref/betaflight/src/main/cli/cli.c:3327-3475",
  "ref/betaflight/src/main/cli/cli.c:8828-8840",
  "crates/bf-cli/src/lib.rs",
  "crates/bf-cli/src/print.rs:pub",
  "crates/bf-cli/src/timer.rs:1-60",
  "crates/bf-drivers/src/flash/flashfs.rs:pub",
]

[[test]]
id = "T-1804-1"
level = "host"
command = 'cargo test -p bf-cli --test flash'
measure = 'Ausgabe jedes Befehls gegen das laufende C-Original'
expect = 'Zeichen für Zeichen gleich'
verifies = ["REQ-FLASH-001"]

[[test]]
id = "T-1804-2"
level = "host"
command = 'cargo clippy -p bf-cli --all-targets -- -D warnings'
measure = 'Meldungen'
expect = 'keine'
+++

# Befehlszeile: flash_info, flash_erase, flash_read, flash_scan und flash_write

## Ziel
Die fünf Befehle für den Datenspeicher der Aufzeichnung antworten wie im Original.

## Kontext
`FlashFs` in `bf-drivers` (T-1125) kann alles Nötige. `bf-cli` hängt nicht von `bf-drivers` ab und soll es auch nicht; darum beschreibt eine Schnittstelle, was gebraucht wird. Wie ein Befehl hier aufgebaut ist und wie Text ausgegeben wird, zeigen `timer.rs` und `print.rs`.

## Schnittstelle
```rust
/// Was die Befehle vom Datenspeicher brauchen. C: flashGeometry_t, flashfs*
pub trait FlashStore {
    /// None: kein Chip erkannt (totalSize 0)
    fn geometry(&self) -> Option<Geometry>;
    /// Name, erster und letzter Sektor; None hinter der letzten Partition. C: flashPartitionFindByIndex
    fn partition(&self, index: usize) -> Option<(&'static str, u32, u32)>;
    fn supported(&self) -> bool;
    /// C: flashfsGetOffset
    fn used(&self) -> u32;
    /// Sektoren der Partition FLASHFS
    fn log_sectors(&self) -> u32;
    fn ready(&mut self) -> bool;
    fn erase_all(&mut self);
    fn erase_step(&mut self);
    /// C: flashfsReadAbs
    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize;
    /// C: flashfsSeekAbs, flashfsWrite(…, true), flashfsFlushSync
    fn write(&mut self, address: u32, data: &[u8]);
    /// C: flashfsVerifyEntireFlash
    fn verify(&mut self) -> bool;
}
```
`Geometry` mit den Feldern aus C (Typname, Sektoren, Sektorgrösse, Seiten je Sektor, Seitengrösse, Gesamtgrösse, JEDEC-Kennung). Je Befehl eine Funktion nach dem Muster der anderen Module.

## Vorgaben
- **Löschen blockiert nicht.** Das Original wartet in einer Schleife mit `delay(100)`. Hier ist es ein Zustand `EraseProgress` mit `step(&mut self, store, now_ms, w) -> bool` (true: fertig), der höchstens alle 100 ms einen Punkt ausgibt. Die gesamte Ausgabe ist gleich wie in C, auch der Umbruch nach den Punkten.
- `atoi` wie in C nachbilden: führende Leerzeichen, Vorzeichen, Abbruch am ersten anderen Zeichen; Überlauf ohne Absturz. Eine negative Adresse wird wie in C zu `u32`.
- `flash_read` mit falscher Länge, Adresse am Ende oder dahinter: gleiche Ausgabe wie C, kein Absturz, endet immer.
- `flash_read` gibt Rohbytes aus, auch Null und Werte über 127.
- no_std, kein Heap, kein `format!`, kein `unwrap`, kein `unsafe`; Puffer höchstens 32 Byte auf dem Stapel
- Fehler im Original in den Bericht schreiben, nicht stillschweigend ändern

## Tests
Die C-Funktionen sind `static`; über die Befehlszeile des laufenden Originals gehen, wie es die Tests der anderen Befehle tun (`crates/bf-cli/tests/timer.rs`). Ist dort kein Flash-Chip vorhanden, das Flash-Modell aus `crates/bf-oracle-fc/src/spi.rs` benutzen; `crates/bf-oracle-fc/tests/spi.rs` zeigt den Aufruf. Bietet das C-Programm einen Befehl nicht an, den erwarteten Text im Test aus der Quelle mit Fundstelle bilden und das im Bericht nennen.
- jeder Befehl: ohne Chip, leerer, teilweise und ganz beschriebener Speicher
- jede Fehlermeldung bei fehlenden Argumenten
- Löschen, das 1, 121, 122 und 300 Schritte dauert

## Nicht im Umfang
- Eintrag in die Befehlstabelle und Einbau in `bf-core`, Signalton nach dem Löschen (der Aufrufer sieht das Ende an `step`)

## Fertig wenn
- Beide Tests bestanden, `cargo fmt` gelaufen
