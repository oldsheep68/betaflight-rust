+++
id = "T-200"
title = "CLI: Werte ausgeben"
status = "done"
layer = "core"
depends = ["T-040", "T-140", "T-190"]
requirements = ["REQ-CLI-001"]
targets = []
paths = ["crates/bf-cli/src/value.rs", "crates/bf-cli/tests/get.rs"]
context = [
  "ref/betaflight/src/main/cli/cli.c:640-790",
  "ref/betaflight/src/main/cli/cli.c:984-1045",
  "ref/betaflight/src/main/cli/cli.c:5270-5350",
]

[[test]]
id = "T-200-T1"
level = "host"
command = 'cargo test -p bf-cli --test get'
measure = 'get für je zwei Parameter jeder Art (direct, lookup, array, bitset, string) aus Gruppen mit Vorlage; ungültiger Tabellenwert im Speicher'
expect = 'Ausgabe zeichengleich zu den im Test ausgeschriebenen Texten'
verifies = ["REQ-CLI-001"]
+++

# CLI: Werte ausgeben

## Ziel
`get` zeigt Wert, erlaubten Bereich und Standardwert wie im Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn write_value(out: &mut dyn Out, cmd: &str, v: &CliValue, bytes: &[u8], full: bool); // sprintValuePointer + Prüfung auf CORRUPTED CONFIG
pub fn write_range(out: &mut dyn Out, v: &CliValue);
pub fn equals_default(v: &CliValue, cur: &[u8], def: &[u8]) -> bool;
pub struct Profiles { pub pid: u8, pub rate: u8, pub battery: u8 }
pub fn cmd_get(cfg: &Config, prof: &Profiles, out: &mut dyn Out, cmd: &str, args: &str);
```

## Vorgaben
- Suche ist Teiltext ohne Gross- und Kleinschreibung; kein Treffer: Fehlertext aus C.
- Standardwerte über eine zweite, zurückgesetzte Kopie der **einen** betroffenen Gruppe (Stapel, höchstens 1 KiB), nicht über eine Kopie der ganzen Konfiguration.
- `cmd` ist der Befehlsname für Fehlermeldungen (`cmdName` in C), z. B. `"get"`; `set` ohne `=` übergibt `"set"`.
- Gruppen mit `ResetKind::Function`: Wert ausgeben, Zeile "Default value" weglassen, auch wenn die Gruppe geladen ist. Der Standardwert ist dort unbekannt.
- F-007 nachbilden und markieren; auf dem F405 gibt es keinen Parameter mit `I32`, der Test baut sich einen eigenen `CliValue`.
- `Identifier`-Werte: Name des Anschlusses (`serialPortNames`, F405: `NONE`, `VCP`, `UART1` bis `UART6`); unbekannte Zahl: `CORRUPTED CONFIG` wie C.

## Nicht im Umfang
- set, dump

## Fertig wenn
- Test bestanden
