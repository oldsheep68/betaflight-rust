+++
id = "T-190"
title = "CLI: Eingabezeile und Befehlsauswahl"
status = "done"
layer = "core"
depends = ["T-130"]
requirements = ["REQ-CLI-001"]
targets = []
paths = ["crates/bf-cli/src/shell.rs", "crates/bf-cli/src/print.rs", "crates/bf-cli/tests/shell.rs"]
context = [
  "ref/betaflight/src/main/cli/cli.c:351-450",
  "ref/betaflight/src/main/cli/cli.c:1145-1160",
  "ref/betaflight/src/main/cli/cli.c:8925-9170",
]

[[test]]
id = "T-190-T1"
level = "host"
command = 'cargo test -p bf-cli --test shell'
measure = 'Eingaben mit Rücktaste, Kommentar, Tabulator, unbekanntem Befehl, 300 Zeichen langer Zeile'
expect = 'Ausgabe zeichengleich zu den im Test ausgeschriebenen Texten, kein Panic'
verifies = ["REQ-CLI-001"]
+++

# CLI: Eingabezeile und Befehlsauswahl

## Ziel
Die CLI nimmt Zeilen entgegen, zeigt Echo und Eingabeaufforderung wie das Original und ruft Befehle auf.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub trait Out { fn put(&mut self, b: u8); fn flush(&mut self); }
pub struct Cmd<C> { pub name: &'static str, pub description: &'static str, pub args: &'static str,
                    pub run: fn(&mut C, &mut dyn Out, name: &str, args: &str) }
#[derive(PartialEq, Debug)] pub enum Event { None, Exit { reboot: bool } }
pub struct Shell { /* Zeilenpuffer 256 Byte, interactive */ }
impl Shell {
    pub fn enter(&mut self, out: &mut dyn Out, interactive: bool); // Begrüssung wie cliEnter
    pub fn push<C>(&mut self, byte: u8, table: &[Cmd<C>], ctx: &mut C, out: &mut dyn Out) -> Event;
}
pub fn cmd_help<C>(table: &[Cmd<C>], out: &mut dyn Out, args: &str);
```

## Vorgaben
- `print.rs`: `print`, `print_line`, `print_linefeed`, `print_error(name, msg)`, `print_error_line` mit denselben Präfixen und Zeilenenden wie in C.
- Regeln aus `processCharacter`: führende Leerzeichen weg, ab `#` abschneiden, Leerzeichen am Ende weg, Gross- und Kleinschreibung egal, Bytes 32 bis 126.
- Tabulator-Ergänzung wie in `processCharacterInteractive`; die Tabelle ist alphabetisch sortiert, per Test absichern.
- Puffergrenze: höchstens 255 Zeichen, weitere ignorieren.
- Nicht interaktiver Betrieb (ETX) ebenfalls umsetzen; Zeitgrenze 2000 ms prüft der Aufrufer.

## Nicht im Umfang
- Inhalt der Befehle ausser help

## Fertig wenn
- Test bestanden
