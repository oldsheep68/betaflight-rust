+++
id = "T-755"
title = "CLI: vtxtable und vtx"
status = "done"
layer = "app"
depends = ["T-740"]
requirements = ["REQ-CLI-010"]
targets = []
paths = ["crates/bf-cli/src/vtx.rs", "crates/bf-cli/tests/vtx.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-oracle-fc/src/lib.rs:175-235",
  "crates/bf-cli/src/section.rs:20-159",
  "crates/bf-config/src/gen_pg.rs:526-538",
  "crates/bf-config/src/gen_pg.rs:1465-1527",
  "crates/bf-cli/src/beeper.rs:1-30~",
  "ref/betaflight/src/main/drivers/vtx_table.h:28-70",
  "ref/betaflight/src/main/cli/cli.c:3471-3579",
  "ref/betaflight/src/main/cli/cli.c:3585-3948",
]

[[test]]
id = "T-755-1"
level = "host"
command = 'cargo test -p bf-cli --test vtx'
measure = 'alle Befehle, 500 Zufallszeilen, Abschnitte von dump und diff gegen C'
expect = 'Text zeichengleich'
verifies = ["REQ-CLI-010"]
+++

# CLI: vtxtable und vtx

## Ziel
Die Tabelle der Videosender-Kanäle und die Umschaltung über Schalter.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
type H = Option<&'static str>;
pub fn print_vtxtable(d: &mut Dump, cfg: &Config, h: H);   pub fn cmd_vtxtable(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_vtx(d: &mut Dump, cfg: &Config, h: H);        pub fn cmd_vtx(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
```

## Vorgaben
- Grundgerüst: `section.rs` (Kontext). `printf_line`, `Dump::line`, `default_line`, `heading`, `default_of`, `atoi`, `next_arg` und die Fehlermeldungen von dort benutzen, keine eigenen Fassungen.
- Die `print_…`-Funktion wird von `dump`/`diff` benutzt (`d.with_defaults`) **und** vom Befehl ohne Argument (`Dump::command(out)`, Überschrift `None`).
- `isReadingConfigFromCopy()` ist `d.with_defaults`: Standardwerte vorhanden. Ohne sie ist `equal` falsch.
- `strncasecmp(a, b, len)` vergleicht nur die ersten `len` Zeichen: `li` gilt auch für `list`.
- Texte, Leerzeichen und Zeilenenden sind Teil der Prüfung.
- Namen in der Tabelle: Bandname 8 Zeichen, Kennbuchstabe, Leistungsnamen 3 Zeichen; mit Leerzeichen aufgefüllt. Feste Felder, die in C mit Nullbyte enden, bis zum Nullbyte lesen.
- `vtxTableSetFactoryBands`, `vtxTableConfigClearBand` usw. stehen in `drivers/vtx_table.c`; ihr Verhalten steht nicht im Kontext und zeigt sich im Vergleich: Kanäle verkleinern setzt die überzähligen Frequenzen auf 0, Bänder verkleinern löscht die Bänder.
- `vtxTablePowerLevels` begrenzt Werte und Namen.
- Beim Einfügen eines Bandes mit weniger Frequenzen: Rest 0. Zu viele Frequenzen: Fehlermeldung wie C.
- `vtx` zählt Band, Kanal und Leistung ab 1, 0 heisst unverändert.
- Test gegen C: Hilfsfunktion im Test, die eine Liste von Zeilen auf beiden Seiten ausführt. C: `fc.boot(&cfg)`, danach `fc.cli("zeile1\nzeile2")`; die Ausgabe enthält Begrüssung, Echo der Zeile und Eingabeaufforderung. Rust: `Shell` mit einer Tabelle, die nur die Befehle dieser Aufgabe enthält, Zeichen für Zeichen gespeist (Vorbild `crates/bf-cli/tests/shell.rs`). Ganze Texte vergleichen, danach die Bytes der geänderten Gruppen (`fc.pg`).
- Beide Seiten beginnen mit der von C geprüften Konfiguration (aus `fc.pg` zurückgelesen).
- Eingaben: jeder Befehl ohne Argument, gültig, mit fehlenden, überzähligen, zu grossen, negativen und unsinnigen Argumenten; dazu 500 zufällig zusammengesetzte Zeilen. Danach `print_…` mit `with_defaults` für `diff` und `diff … defaults`: Vergleich mit dem passenden Abschnitt aus `fc.cli("diff master defaults")` (Text zwischen dieser und der nächsten Überschrift).

## Nicht im Umfang
- Ansteuerung des Senders

## Fertig wenn
- Alle Tests bestanden
