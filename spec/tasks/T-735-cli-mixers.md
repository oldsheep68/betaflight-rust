+++
id = "T-735"
title = "CLI: mmix, servo, smix"
status = "done"
layer = "app"
depends = []
requirements = ["REQ-CLI-010"]
targets = []
paths = ["crates/bf-cli/src/mixers.rs", "crates/bf-cli/tests/mixers.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-oracle-fc/src/lib.rs:175-235",
  "crates/bf-cli/src/section.rs:20-159",
  "crates/bf-config/src/gen_tables.rs:18-26",
  "crates/bf-config/src/gen_tables.rs:288-292",
  "crates/bf-config/src/gen_pg.rs:1231-1236",
  "crates/bf-config/src/gen_pg.rs:142-150",
  "crates/bf-config/src/gen_pg.rs:162-169",
  "ref/betaflight/src/main/cli/cli.c:2026-2063",
  "ref/betaflight/src/main/cli/cli.c:2070-2143",
  "ref/betaflight/src/main/cli/cli.c:2383-2675",
]

[[test]]
id = "T-735-1"
level = "host"
command = 'cargo test -p bf-cli --test mixers'
measure = 'alle Befehle, 500 Zufallszeilen, Abschnitte von dump und diff gegen C'
expect = 'Text zeichengleich'
verifies = ["REQ-CLI-010"]
+++

# CLI: mmix, servo, smix

## Ziel
Eigene Mischregeln für Motoren und Servos.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
type H = Option<&'static str>;
pub fn print_mmix(d: &mut Dump, cfg: &Config, h: H);       pub fn cmd_mmix(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_servo(d: &mut Dump, cfg: &Config, h: H);      pub fn cmd_servo(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_smix(d: &mut Dump, cfg: &Config, h: H);       pub fn cmd_smix(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
```

## Vorgaben
- Grundgerüst: `section.rs` (Kontext). `printf_line`, `Dump::line`, `default_line`, `heading`, `default_of`, `atoi`, `next_arg` und die Fehlermeldungen von dort benutzen, keine eigenen Fassungen.
- Die `print_…`-Funktion wird von `dump`/`diff` benutzt (`d.with_defaults`) **und** vom Befehl ohne Argument (`Dump::command(out)`, Überschrift `None`).
- `isReadingConfigFromCopy()` ist `d.with_defaults`: Standardwerte vorhanden. Ohne sie ist `equal` falsch.
- `strncasecmp(a, b, len)` vergleicht nur die ersten `len` Zeichen: `li` gilt auch für `list`.
- Texte, Leerzeichen und Zeilenenden sind Teil der Prüfung.
- Zahlen mit Komma: `ftoa` steht in `bf_common::typeconv` (Name im Quelltext prüfen); `fastA2F` liest Text. Fehlt eine davon, hier nachbilden und mit C vergleichen.
- `mmix load <name>`: Regeln aus `MIXERS`.
- `servo` liest bis zu 6 Zahlen mit eigenem Zerleger; Vorzeichen nur am Anfang einer Zahl.
- `smix reverse`: `reversedSources` von `ServoParams`.
- `smix load`: Die Servoregeln (`servoMixers`) gibt es im Port noch nicht. Namen prüfen wie C, danach ohne Änderung melden wie C; vom Vergleich der Gruppenbytes ausgenommen.
- Die Zeile `mmix reset` vor den Regeln druckt T-760.
- Test gegen C: Hilfsfunktion im Test, die eine Liste von Zeilen auf beiden Seiten ausführt. C: `fc.boot(&cfg)`, danach `fc.cli("zeile1\nzeile2")`; die Ausgabe enthält Begrüssung, Echo der Zeile und Eingabeaufforderung. Rust: `Shell` mit einer Tabelle, die nur die Befehle dieser Aufgabe enthält, Zeichen für Zeichen gespeist (Vorbild `crates/bf-cli/tests/shell.rs`). Ganze Texte vergleichen, danach die Bytes der geänderten Gruppen (`fc.pg`).
- Beide Seiten beginnen mit der von C geprüften Konfiguration (aus `fc.pg` zurückgelesen).
- Eingaben: jeder Befehl ohne Argument, gültig, mit fehlenden, überzähligen, zu grossen, negativen und unsinnigen Argumenten; dazu 500 zufällig zusammengesetzte Zeilen. Danach `print_…` mit `with_defaults` für `diff` und `diff … defaults`: Vergleich mit dem passenden Abschnitt aus `fc.cli("diff master defaults")` (Text zwischen dieser und der nächsten Überschrift).

## Nicht im Umfang
- Wirkung der Servos

## Fertig wenn
- Alle Tests bestanden
