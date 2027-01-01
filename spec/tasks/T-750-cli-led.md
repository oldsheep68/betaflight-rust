+++
id = "T-750"
title = "CLI: led, color, mode_color"
status = "done"
layer = "app"
depends = []
requirements = ["REQ-CLI-010"]
targets = []
paths = ["crates/bf-cli/src/led.rs", "crates/bf-cli/tests/led.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-oracle-fc/src/lib.rs:175-235",
  "crates/bf-cli/src/section.rs:20-159",
  "crates/bf-config/src/gen_pg.rs:180-238",
  "ref/betaflight/src/main/cli/cli.c:2218-2379",
  "ref/betaflight/src/main/io/ledstrip.c:438-552",
  "ref/betaflight/src/main/io/ledstrip.c:1306-1350",
  "ref/betaflight/src/main/io/ledstrip.c:1355-1376",
  "ref/betaflight/src/main/io/ledstrip.c:396-437",
  "ref/betaflight/src/main/io/ledstrip.h:45-175",
]

[[test]]
id = "T-750-1"
level = "host"
command = 'cargo test -p bf-cli --test led'
measure = 'alle Befehle, 500 Zufallszeilen, Abschnitte von dump und diff gegen C'
expect = 'Text zeichengleich'
verifies = ["REQ-CLI-010"]
+++

# CLI: led, color, mode_color

## Ziel
Einstellung der LED-Leiste.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
type H = Option<&'static str>;
pub fn print_led(d: &mut Dump, cfg: &Config, h: H);        pub fn cmd_led(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_color(d: &mut Dump, cfg: &Config, h: H);      pub fn cmd_color(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
pub fn print_mode_color(d: &mut Dump, cfg: &Config, h: H); pub fn cmd_mode_color(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
/// auch für MSP
pub fn parse_led(text: &str) -> Option<u32>;               pub fn write_led(value: u32, out: &mut dyn Out);
```

## Vorgaben
- Grundgerüst: `section.rs` (Kontext). `printf_line`, `Dump::line`, `default_line`, `heading`, `default_of`, `atoi`, `next_arg` und die Fehlermeldungen von dort benutzen, keine eigenen Fassungen.
- Die `print_…`-Funktion wird von `dump`/`diff` benutzt (`d.with_defaults`) **und** vom Befehl ohne Argument (`Dump::command(out)`, Überschrift `None`).
- `isReadingConfigFromCopy()` ist `d.with_defaults`: Standardwerte vorhanden. Ohne sie ist `equal` falsch.
- `strncasecmp(a, b, len)` vergleicht nur die ersten `len` Zeichen: `li` gilt auch für `list`.
- Texte, Leerzeichen und Zeilenenden sind Teil der Prüfung.
- Eine LED ist ein `u32`; Bitlagen in `ledstrip.h` (`LED_POS_OFFSET` usw.).
- `parseLedStripConfig` schneidet jeden Teil auf 10 Zeichen ab und zerlegt an `,`, `:` und Textende.
- Unbekannte Buchstaben werden still übergangen.
- Nach einer Änderung ruft C `reevaluateLedConfig`; das macht hier später der LED-Treiber.
- `color`: Farbton bis 359, Sättigung und Helligkeit bis 255.
- Test gegen C: Hilfsfunktion im Test, die eine Liste von Zeilen auf beiden Seiten ausführt. C: `fc.boot(&cfg)`, danach `fc.cli("zeile1\nzeile2")`; die Ausgabe enthält Begrüssung, Echo der Zeile und Eingabeaufforderung. Rust: `Shell` mit einer Tabelle, die nur die Befehle dieser Aufgabe enthält, Zeichen für Zeichen gespeist (Vorbild `crates/bf-cli/tests/shell.rs`). Ganze Texte vergleichen, danach die Bytes der geänderten Gruppen (`fc.pg`).
- Beide Seiten beginnen mit der von C geprüften Konfiguration (aus `fc.pg` zurückgelesen).
- Eingaben: jeder Befehl ohne Argument, gültig, mit fehlenden, überzähligen, zu grossen, negativen und unsinnigen Argumenten; dazu 500 zufällig zusammengesetzte Zeilen. Danach `print_…` mit `with_defaults` für `diff` und `diff … defaults`: Vergleich mit dem passenden Abschnitt aus `fc.cli("diff master defaults")` (Text zwischen dieser und der nächsten Überschrift).

## Nicht im Umfang
- Ansteuerung der LEDs

## Fertig wenn
- Alle Tests bestanden
