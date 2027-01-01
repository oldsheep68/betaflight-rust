+++
id = "T-715"
title = "CLI: feature, mixer, map, Namen und Kennungen"
status = "done"
layer = "app"
depends = []
requirements = ["REQ-CLI-010"]
targets = []
paths = ["crates/bf-cli/src/sections.rs", "crates/bf-cli/tests/sections.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-oracle-fc/src/lib.rs:175-235",
  "crates/bf-cli/src/section.rs:20-159",
  "crates/bf-config/src/gen_pg.rs:2195-2199",
  "crates/bf-config/src/gen_pg.rs:2231-2237",
  "crates/bf-config/src/gen_tables.rs:28-30",
  "crates/bf-config/src/gen_tables.rs:61-64",
  "ref/betaflight/src/main/cli/cli.c:4000-4109",
  "ref/betaflight/src/main/cli/cli.c:4116-4122",
  "ref/betaflight/src/main/cli/cli.c:4164-4189",
  "ref/betaflight/src/main/cli/cli.c:4206-4251",
  "ref/betaflight/src/main/cli/cli.c:4359-4419",
  "ref/betaflight/src/main/cli/cli.c:4893-4925",
  "ref/betaflight/src/main/cli/cli.c:8549-8556",
]

[[test]]
id = "T-715-1"
level = "host"
command = 'cargo test -p bf-cli --test sections'
measure = 'alle Befehle, 500 Zufallszeilen, Abschnitte von dump und diff gegen C'
expect = 'Text zeichengleich'
verifies = ["REQ-CLI-010"]
+++

# CLI: feature, mixer, map, Namen und Kennungen

## Ziel
Die Befehle `feature`, `mixer`, `map`, `board_name`, `manufacturer_id`, `signature` und `mcu_id` und ihre Abschnitte.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
type H = Option<&'static str>;
pub fn print_feature(d: &mut Dump, cfg: &Config, h: H);     pub fn cmd_feature(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_mixer(d: &mut Dump, cfg: &Config, h: H);       pub fn cmd_mixer(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_map(d: &mut Dump, cfg: &Config, h: H);         pub fn cmd_map(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_craft_name(d: &mut Dump, cfg: &Config);
/// Angaben zum Board; `set` = boardInformationIsSet
pub struct Board<'a> { pub name: &'a str, pub manufacturer: &'a str, pub signature: Option<[u8; 32]>, pub uid: [u32; 3] }
pub fn print_board_name(d: &mut Dump, b: &Board);           pub fn cmd_board_name(b: &Board, out: &mut dyn Out, name: &str, args: &str);
pub fn print_manufacturer(d: &mut Dump, b: &Board);         pub fn cmd_manufacturer(b: &Board, out: &mut dyn Out, name: &str, args: &str);
pub fn cmd_signature(b: &Board, out: &mut dyn Out, name: &str, args: &str);
pub fn cmd_mcu_id(b: &Board, out: &mut dyn Out);            // auch im dump
```

## Vorgaben
- Grundgerüst: `section.rs` (Kontext). `printf_line`, `Dump::line`, `default_line`, `heading`, `default_of`, `atoi`, `next_arg` und die Fehlermeldungen von dort benutzen, keine eigenen Fassungen.
- Die `print_…`-Funktion wird von `dump`/`diff` benutzt (`d.with_defaults`) **und** vom Befehl ohne Argument (`Dump::command(out)`, Überschrift `None`).
- `isReadingConfigFromCopy()` ist `d.with_defaults`: Standardwerte vorhanden. Ohne sie ist `equal` falsch.
- `strncasecmp(a, b, len)` vergleicht nur die ersten `len` Zeichen: `li` gilt auch für `list`.
- Texte, Leerzeichen und Zeilenenden sind Teil der Prüfung.
- Das Board ist fest eingebaut (`BOARD_NAME` definiert): `setBoardName` und `setManufacturerId` liefern immer falsch; ein anderer Name ergibt die Fehlermeldung `ERROR_MESSAGE` = `"%s CANNOT BE CHANGED. CURRENT VALUE: '%s'"`. Ebenso `signature`, falls eine gesetzt ist; ohne gesetzte Signatur wird eine neue nur geprüft und die Zeile `signature ` gedruckt.
- Im Orakel sind Name und Hersteller leer. Für Boards mit Namen (JHEF405PRO, JHEF) eigene Beispiele prüfen.
- `mcu_id`: drei Wörter als `%08x` aneinander.
- `cmd_mixer`: `mixer list`, Name ohne Rücksicht auf Gross- und Kleinschreibung.
- `printMap` und `cliMap`: 4 bis 8 Buchstaben aus `AETR1234`; Prüfung auf doppelte wie C.
- Test gegen C: Hilfsfunktion im Test, die eine Liste von Zeilen auf beiden Seiten ausführt. C: `fc.boot(&cfg)`, danach `fc.cli("zeile1\nzeile2")`; die Ausgabe enthält Begrüssung, Echo der Zeile und Eingabeaufforderung. Rust: `Shell` mit einer Tabelle, die nur die Befehle dieser Aufgabe enthält, Zeichen für Zeichen gespeist (Vorbild `crates/bf-cli/tests/shell.rs`). Ganze Texte vergleichen, danach die Bytes der geänderten Gruppen (`fc.pg`).
- Beide Seiten beginnen mit der von C geprüften Konfiguration (aus `fc.pg` zurückgelesen).
- Eingaben: jeder Befehl ohne Argument, gültig, mit fehlenden, überzähligen, zu grossen, negativen und unsinnigen Argumenten; dazu 500 zufällig zusammengesetzte Zeilen. Danach `print_…` mit `with_defaults` für `diff` und `diff … defaults`: Vergleich mit dem passenden Abschnitt aus `fc.cli("diff master defaults")` (Text zwischen dieser und der nächsten Überschrift).

## Nicht im Umfang
- Einbau in die Befehlstabelle (T-760), servo, mmix

## Fertig wenn
- Alle Tests bestanden
