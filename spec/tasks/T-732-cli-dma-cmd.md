+++
id = "T-732"
title = "CLI: dma ändern"
status = "done"
layer = "app"
depends = ["T-730"]
requirements = ["REQ-CLI-010"]
targets = []
paths = ["crates/bf-cli/src/dma_cmd.rs", "crates/bf-cli/tests/dma_cmd.rs"]
context = [
  "crates/bf-cli/src/section.rs:20-125",
  "crates/bf-config/src/gen_tables.rs:5-16",
  "crates/bf-config/src/gen_tables.rs:491-499",
  "crates/bf-cli/src/resource.rs:1-30~",
  "crates/bf-cli/src/timer.rs:1-30~",
  "crates/bf-cli/src/dma.rs:1-40~",
  "ref/betaflight/src/main/cli/cli.c:7809-7985",
]

[[test]]
id = "T-732-1"
level = "host"
command = 'cargo test -p bf-cli --test dma_cmd'
measure = 'alle Meldungen, alle gültigen und ungültigen Optionen je Gerät und Pin, Hin- und Rückweg über diff'
expect = 'Text zeichengleich zum C-Format'
verifies = ["REQ-CLI-010"]
+++

# CLI: dma ändern

## Ziel
Der Befehl `dma` zeigt, listet und ändert Zuordnungen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn cmd_dma(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
```

## Vorgaben
- Grundgerüst: `section.rs`; `print_periph`, `print_pin`, `periph_code`, `timer_code` aus `dma.rs` benutzen.
- Ablauf wie C: Gerät oder `pin`, Nummer oder Pin, dann nichts (anzeigen), `list`, `none` oder Zahl.
- Bei gleichnamigen Einträgen gewinnt der letzte Treffer; alle vergleichen ohne Rücksicht auf Gross- und Kleinschreibung. `dma list` ergibt `NOT IMPLEMENTED YET`.
- Ein Pin ohne eingerichteten Timer: C greift auf einen Nullzeiger zu (Fund F-020). Hier `INVALID PIN: '…'`, `C-FIX(F-020)`.
- Option als Zahl: `atoi`, Bereich `i8` beachten; 300 darf nicht als 44 gelten.
- Die Meldung ohne Änderung bei Pins lautet `# dma B00: no change: …`, ohne das Wort `pin`; so übernehmen.
- `dma show`: Kopfzeile `Currently active DMA:`, zwanzig `-` (`cliRepeat` hängt ein Zeilenende an) und keine Einträge.
- Hin- und Rückweg: Zeilen aus `print_dma` mit `diff` als Befehle auf eine frische Konfiguration anwenden; Bytes gleich.

## Nicht im Umfang
- Belegung zur Laufzeit

## Fertig wenn
- Alle Tests bestanden
