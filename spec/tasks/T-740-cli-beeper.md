+++
id = "T-740"
title = "CLI: beeper, beacon, aux"
status = "done"
layer = "app"
depends = []
requirements = ["REQ-CLI-010"]
targets = []
paths = ["crates/bf-cli/src/beeper.rs", "crates/bf-cli/tests/beeper.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-oracle-fc/src/lib.rs:175-235",
  "crates/bf-cli/src/section.rs:20-159",
  "crates/bf-config/src/gen_tables.rs:18-20",
  "crates/bf-config/src/gen_tables.rs:205-208",
  "crates/bf-config/src/gen_tables.rs:260-287",
  "crates/bf-config/src/gen_pg.rs:2029-2034",
  "crates/bf-config/src/gen_pg.rs:654-661",
  "crates/bf-flight/src/shared.rs:408-425",
  "ref/betaflight/src/main/cli/cli.c:1182-1201",
  "ref/betaflight/src/main/cli/cli.c:1328-1440",
  "ref/betaflight/src/main/cli/cli.c:4254-4344",
]

[[test]]
id = "T-740-1"
level = "host"
command = 'cargo test -p bf-cli --test beeper'
measure = 'alle Befehle, 500 Zufallszeilen, Abschnitte von dump und diff gegen C'
expect = 'Text zeichengleich'
verifies = ["REQ-CLI-010"]
+++

# CLI: beeper, beacon, aux

## Ziel
Pieptöne ein- und ausschalten und Schalter den Betriebsarten zuordnen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
type H = Option<&'static str>;
pub fn print_beeper(d: &mut Dump, cfg: &Config, h: H);     pub fn cmd_beeper(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_beacon(d: &mut Dump, cfg: &Config, h: H);     pub fn cmd_beacon(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_aux(d: &mut Dump, cfg: &Config, h: H);        pub fn cmd_aux(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
/// zwei Kanalwerte zu Schritten; auch für adjrange und vtx: (Rest, Anfang, Ende, Anzahl gültige)
pub fn channel_range(args: Option<&str>) -> (Option<&str>, Option<u8>, Option<u8>, u8);
```

## Vorgaben
- Grundgerüst: `section.rs` (Kontext). `printf_line`, `Dump::line`, `default_line`, `heading`, `default_of`, `atoi`, `next_arg` und die Fehlermeldungen von dort benutzen, keine eigenen Fassungen.
- Die `print_…`-Funktion wird von `dump`/`diff` benutzt (`d.with_defaults`) **und** vom Befehl ohne Argument (`Dump::command(out)`, Überschrift `None`).
- `isReadingConfigFromCopy()` ist `d.with_defaults`: Standardwerte vorhanden. Ohne sie ist `equal` falsch.
- `strncasecmp(a, b, len)` vergleicht nur die ersten `len` Zeichen: `li` gilt auch für `list`.
- Texte, Leerzeichen und Zeilenenden sind Teil der Prüfung.
- `aux` benutzt die **permanente Nummer** der Betriebsart (`BOXES[..].permanent_id`), die Konfiguration die interne (`id`).
- Bit eines Pieptons: `mode - 1`. Erlaubt bei `beacon`: nur RX_LOST und RX_SET.
- Schritt: `(constrain(wert, 900, 2100) - 900) / 25`, zurück `900 + 25 * schritt`.
- Nach `aux` ruft C die Auswertung der Schalter neu auf; das macht hier der Aufrufer.
- Ist ein `modeId` in der Konfiguration unbekannt, überspringt `printAux` die Zeile.
- Test gegen C: Hilfsfunktion im Test, die eine Liste von Zeilen auf beiden Seiten ausführt. C: `fc.boot(&cfg)`, danach `fc.cli("zeile1\nzeile2")`; die Ausgabe enthält Begrüssung, Echo der Zeile und Eingabeaufforderung. Rust: `Shell` mit einer Tabelle, die nur die Befehle dieser Aufgabe enthält, Zeichen für Zeichen gespeist (Vorbild `crates/bf-cli/tests/shell.rs`). Ganze Texte vergleichen, danach die Bytes der geänderten Gruppen (`fc.pg`).
- Beide Seiten beginnen mit der von C geprüften Konfiguration (aus `fc.pg` zurückgelesen).
- Eingaben: jeder Befehl ohne Argument, gültig, mit fehlenden, überzähligen, zu grossen, negativen und unsinnigen Argumenten; dazu 500 zufällig zusammengesetzte Zeilen. Danach `print_…` mit `with_defaults` für `diff` und `diff … defaults`: Vergleich mit dem passenden Abschnitt aus `fc.cli("diff master defaults")` (Text zwischen dieser und der nächsten Überschrift).

## Nicht im Umfang
- Wirkung

## Fertig wenn
- Alle Tests bestanden
