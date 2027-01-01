+++
id = "T-205"
title = "CLI: Werte setzen"
status = "done"
layer = "core"
depends = ["T-200"]
requirements = ["REQ-CLI-002"]
targets = []
paths = ["crates/bf-cli/src/set.rs", "crates/bf-cli/tests/set.rs"]
context = [
  "ref/betaflight/src/main/cli/cli.c:1047-1122",
  "ref/betaflight/src/main/cli/cli.c:5380-5659",
]

[[test]]
id = "T-205-T1"
level = "host"
command = 'cargo test -p bf-cli --test set'
measure = 'je Art gültiger Wert, Grenzwerte, Grenze plus und minus 1, Text statt Zahl, unbekannter Name, zu viele Array-Werte'
expect = 'bei ungültiger Eingabe Konfiguration unverändert und Fehlertext aus C; bei gültiger Eingabe "name set to wert"'
verifies = ["REQ-CLI-002"]
+++

# CLI: Werte setzen

## Ziel
`set name = wert` prüft und ändert einen Parameter genau wie das Original.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn cmd_set(cfg: &mut Config, prof: &Profiles, out: &mut dyn Out, args: &str);
```

## Vorgaben
- `set` ohne `=` ruft `cmd_get` auf.
- Leerzeichen um `=` erlaubt, Name ohne Gross- und Kleinschreibung.
- Zahlen wie `atoi`, `strtol`, `strtoul` auf dem STM32: `long` hat 32 Bit. Vorzeichen, Ziffern, Rest ignorieren; Überlauf sättigt auf `i32` bzw. `u32`.
- Arrays: fehlende Elemente verhalten sich wie in C (am Quelltext ablesen).
- Parameter in `Unported`-Gruppen: Fehler `NOT AVAILABLE IN THIS BUILD`, nichts ändern.
- `Identifier`-Werte: nur Namen wie `UART1` oder `NONE`, ohne Gross- und Kleinschreibung; Zahlen ergeben `INVALID VALUE`.

## Nicht im Umfang
- Speichern

## Fertig wenn
- Test bestanden
