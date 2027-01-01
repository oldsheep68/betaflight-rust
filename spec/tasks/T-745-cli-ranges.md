+++
id = "T-745"
title = "CLI: adjrange, rxrange, rxfail"
status = "done"
layer = "app"
depends = ["T-740"]
requirements = ["REQ-CLI-010"]
targets = []
paths = ["crates/bf-cli/src/ranges.rs", "crates/bf-cli/tests/ranges.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-oracle-fc/src/lib.rs:175-235",
  "crates/bf-cli/src/section.rs:20-159",
  "crates/bf-config/src/gen_pg.rs:310-319",
  "crates/bf-config/src/gen_pg.rs:300-303",
  "crates/bf-config/src/gen_pg.rs:362-365",
  "crates/bf-cli/src/beeper.rs:1-30~",
  "ref/betaflight/src/main/rx/rx.h:41-62",
  "ref/betaflight/src/main/cli/cli.c:1209-1326",
  "ref/betaflight/src/main/cli/cli.c:1899-2023",
  "ref/betaflight/src/main/cli/cli.c:2145-2215",
]

[[test]]
id = "T-745-1"
level = "host"
command = 'cargo test -p bf-cli --test ranges'
measure = 'alle Befehle, 500 Zufallszeilen, Abschnitte von dump und diff gegen C'
expect = 'Text zeichengleich'
verifies = ["REQ-CLI-010"]
+++

# CLI: adjrange, rxrange, rxfail

## Ziel
Verstellung über Schalter, Kanalbereiche und Ersatzwerte bei Signalverlust.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
type H = Option<&'static str>;
pub fn print_adjrange(d: &mut Dump, cfg: &Config, h: H);   pub fn cmd_adjrange(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_rxrange(d: &mut Dump, cfg: &Config, h: H);    pub fn cmd_rxrange(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_rxfail(d: &mut Dump, cfg: &Config, h: H);     pub fn cmd_rxfail(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
```

## Vorgaben
- Grundgerüst: `section.rs` (Kontext). `printf_line`, `Dump::line`, `default_line`, `heading`, `default_of`, `atoi`, `next_arg` und die Fehlermeldungen von dort benutzen, keine eigenen Fassungen.
- Die `print_…`-Funktion wird von `dump`/`diff` benutzt (`d.with_defaults`) **und** vom Befehl ohne Argument (`Dump::command(out)`, Überschrift `None`).
- `isReadingConfigFromCopy()` ist `d.with_defaults`: Standardwerte vorhanden. Ohne sie ist `equal` falsch.
- `strncasecmp(a, b, len)` vergleicht nur die ersten `len` Zeichen: `li` gilt auch für `list`.
- Texte, Leerzeichen und Zeilenenden sind Teil der Prüfung.
- `rxFailsafeModeCharacters` ist `"ahs"`; `rxFailsafeModesTable`: Flugkanäle (0..=3) erlauben `a`, `h` und `s`; Schalterkanäle nur `h` und `s`, `a` ist ungültig.
- `channel_range` aus `beeper.rs` benutzen.
- `ADJUSTMENT_FUNCTION_COUNT`, `MAX_AUX_CHANNEL_COUNT` 14: Zahl der Funktionen aus dem Vergleich mit C ableiten und als Konstante mit Herkunft eintragen.
- `adjrange` mit Mitte und Skala: die beiden letzten Argumente sind freiwillig.
- Vorsicht: Bei falscher Anzahl löscht C die Zeile.
- Test gegen C: Hilfsfunktion im Test, die eine Liste von Zeilen auf beiden Seiten ausführt. C: `fc.boot(&cfg)`, danach `fc.cli("zeile1\nzeile2")`; die Ausgabe enthält Begrüssung, Echo der Zeile und Eingabeaufforderung. Rust: `Shell` mit einer Tabelle, die nur die Befehle dieser Aufgabe enthält, Zeichen für Zeichen gespeist (Vorbild `crates/bf-cli/tests/shell.rs`). Ganze Texte vergleichen, danach die Bytes der geänderten Gruppen (`fc.pg`).
- Beide Seiten beginnen mit der von C geprüften Konfiguration (aus `fc.pg` zurückgelesen).
- Eingaben: jeder Befehl ohne Argument, gültig, mit fehlenden, überzähligen, zu grossen, negativen und unsinnigen Argumenten; dazu 500 zufällig zusammengesetzte Zeilen. Danach `print_…` mit `with_defaults` für `diff` und `diff … defaults`: Vergleich mit dem passenden Abschnitt aus `fc.cli("diff master defaults")` (Text zwischen dieser und der nächsten Überschrift).

## Nicht im Umfang
- Wirkung

## Fertig wenn
- Alle Tests bestanden
