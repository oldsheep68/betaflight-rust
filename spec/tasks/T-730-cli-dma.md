+++
id = "T-730"
title = "CLI: dma (DMA-Zuordnung)"
status = "done"
layer = "app"
depends = ["T-720", "T-725"]
requirements = ["REQ-CLI-010"]
targets = []
paths = ["crates/bf-cli/src/dma.rs", "crates/bf-cli/tests/dma.rs"]
context = [
  "crates/bf-cli/src/section.rs:20-159",
  "crates/bf-config/src/gen_tables.rs:5-16",
  "crates/bf-config/src/gen_tables.rs:439-499",
  "spec/contracts/golden/jhef405pro-4.5.1-pins.txt:116-173",
  "crates/bf-cli/src/resource.rs:1-30~",
  "crates/bf-cli/src/timer.rs:1-30~",
  "ref/betaflight/src/main/cli/cli.c:7551-7600",
  "ref/betaflight/src/main/cli/cli.c:7625-7808",
]

[[test]]
id = "T-730-1"
level = "host"
command = 'cargo test -p bf-cli --test dma'
measure = 'Abschnitt gegen das Protokoll vom Board, alle Optionen aller Pins und Geräte'
expect = 'Text zeichengleich'
verifies = ["REQ-CLI-010"]
+++

# CLI: dma (DMA-Zuordnung)

## Ziel
Der Abschnitt `dma` und die Anzeige der DMA-Zuordnung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn print_dma(d: &mut Dump, cfg: &Config, h: Option<&'static str>);
/// Beschreibung einer Option; `None`: gibt es nicht
pub fn periph_code(device: u8, index: usize, opt: i8) -> Option<u16>;
pub fn timer_code(hw: &TimerHw, opt: i8) -> Option<u16>;
/// `DMA2 Stream 0 Channel 0`
pub struct Spec(pub u16);  // impl core::fmt::Display
/// Eine Zeile je Eintrag, auch für den Befehl (T-732)
pub fn print_periph(d: &mut Dump, entry: &DmaoptEntry, index: usize, opt: i8, equal: bool, defaults_line: bool);
pub fn print_pin(d: &mut Dump, tag: u8, hw: Option<&TimerHw>, opt: i8, equal: bool, defaults_line: bool);
```

## Vorgaben
- Grundgerüst: `section.rs` (Kontext). `printf_line`, `Dump::line`, `default_line`, `heading`, `default_of`, `atoi`, `next_arg` und die Fehlermeldungen von dort benutzen, keine eigenen Fassungen.
- Die `print_…`-Funktion wird von `dump`/`diff` benutzt (`d.with_defaults`) **und** vom Befehl ohne Argument (`Dump::command(out)`, Überschrift `None`).
- `isReadingConfigFromCopy()` ist `d.with_defaults`: Standardwerte vorhanden. Ohne sie ist `equal` falsch.
- `strncasecmp(a, b, len)` vergleicht nur die ersten `len` Zeichen: `li` gilt auch für `list`.
- Texte, Leerzeichen und Zeilenenden sind Teil der Prüfung.
- Diese Befehle fehlen im Orakel. Massstab ist `spec/contracts/golden/jhef405pro-4.5.1-pins.txt` (JHEF405PRO, Betaflight 4.5.1): Der Abschnitt aus dieser Datei, Zeile für Zeile, muss aus `Config::with_board(&JHEF405PRO)` entstehen. Pfad im Test: `concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/contracts/golden/jhef405pro-4.5.1-pins.txt")`. Weichen einzelne Zeilen ab, weil 2026.12.2 andere Anschlüsse oder Vorgaben hat, im Test als kurze Liste mit Grund aufführen, höchstens fünf; mehr Abweichungen gelten als Fehler.
- Jede Meldung aus dem C-Quelltext mit mindestens einem Beispiel prüfen, Text zeichengleich zum Format in C.
- Nach jeder Änderung `diff`-Abschnitt erzeugen, auf eine frische Konfiguration anwenden: Ergebnis gleich der geänderten Konfiguration.
- `DMA_OPT_UNUSED` ist -1. Die Werte sind `i8`.
- Format: `DMA%d Stream %d Channel %d` aus dem Code: Controller `code >> 12`, Strom `(code >> 8) & 15`, Kanal `code & 255`. Code 0: Option fehlt.
- `defaults_line` wählt `Dump::default_line` statt `line` (in C der Funktionszeiger).
- `d.hide_unused`: Zeilen mit `NONE` weglassen.
- `printPeripheralDmaoptDetails`: Die Erklärungszeile `# …` folgt eigenen Regeln: bei Geräten mit `equalsDefault`, bei Pins nur, wenn die erste Zeile gedruckt wurde, und dann immer.
- UART-Index: `PERIPH_DMA.index` zählt UART1 = 0. Die Zeilen `UART_TX 1..11` der Datei stammen aus 4.5.1; massgebend ist `max_index` aus `DMAOPT_ENTRIES`.
- Fund F-019: C merkt sich benutzte Vorgaben unter der falschen Nummer (`tagsInUse[index]` statt `[i]`). Hier richtig: `[i]`. `C-FIX(F-019)`, eigener Test: Pins B00 und B01 in vertauschter Reihenfolge neu anlegen; im `diff` darf kein `dma pin … NONE` für einen Pin mit Option stehen.

## Nicht im Umfang
- Der Befehl `dma` (T-732), Belegung zur Laufzeit

## Fertig wenn
- Alle Tests bestanden
