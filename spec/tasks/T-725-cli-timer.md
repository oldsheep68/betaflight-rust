+++
id = "T-725"
title = "CLI: timer (Timerzuordnung)"
status = "done"
layer = "app"
depends = ["T-720"]
requirements = ["REQ-CLI-010"]
targets = []
paths = ["crates/bf-cli/src/timer.rs", "crates/bf-cli/tests/timer.rs"]
context = [
  "crates/bf-cli/src/section.rs:20-159",
  "crates/bf-config/src/gen_tables.rs:5-16",
  "crates/bf-config/src/gen_tables.rs:365-438",
  "crates/bf-config/src/gen_pg.rs:130-134",
  "spec/contracts/golden/jhef405pro-4.5.1-pins.txt:96-115",
  "crates/bf-cli/src/resource.rs:1-30~",
  "ref/betaflight/src/main/cli/cli.c:7988-8093",
  "ref/betaflight/src/main/cli/cli.c:8150-8274",
]

[[test]]
id = "T-725-1"
level = "host"
command = 'cargo test -p bf-cli --test timer'
measure = 'Abschnitt gegen das Protokoll vom Board, alle Meldungen, Hin- und Rückweg'
expect = 'Text zeichengleich'
verifies = ["REQ-CLI-010"]
+++

# CLI: timer (Timerzuordnung)

## Ziel
Der Befehl `timer` legt fest, welcher Timer einen Pin bedient.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub fn print_timer(d: &mut Dump, cfg: &Config, h: Option<&'static str>);
pub fn cmd_timer(cfg: &mut Config, out: &mut dyn Out, name: &str, args: &str);
/// `index` ab 1 wie `timerGetByTagAndIndex`
pub fn timer_hw(tag: u8, index: u8) -> Option<&'static TimerHw>;
/// Zuordnung des Pins aus der Konfiguration
pub fn configured(cfg: &Config, tag: u8) -> Option<&'static TimerHw>;
```

## Vorgaben
- Grundgerüst: `section.rs` (Kontext). `printf_line`, `Dump::line`, `default_line`, `heading`, `default_of`, `atoi`, `next_arg` und die Fehlermeldungen von dort benutzen, keine eigenen Fassungen.
- Die `print_…`-Funktion wird von `dump`/`diff` benutzt (`d.with_defaults`) **und** vom Befehl ohne Argument (`Dump::command(out)`, Überschrift `None`).
- `isReadingConfigFromCopy()` ist `d.with_defaults`: Standardwerte vorhanden. Ohne sie ist `equal` falsch.
- `strncasecmp(a, b, len)` vergleicht nur die ersten `len` Zeichen: `li` gilt auch für `list`.
- Texte, Leerzeichen und Zeilenenden sind Teil der Prüfung.
- Diese Befehle fehlen im Orakel. Massstab ist `spec/contracts/golden/jhef405pro-4.5.1-pins.txt` (JHEF405PRO, Betaflight 4.5.1): Der Abschnitt aus dieser Datei, Zeile für Zeile, muss aus `Config::with_board(&JHEF405PRO)` entstehen. Pfad im Test: `concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/contracts/golden/jhef405pro-4.5.1-pins.txt")`. Weichen einzelne Zeilen ab, weil 2026.12.2 andere Anschlüsse oder Vorgaben hat, im Test als kurze Liste mit Grund aufführen, höchstens fünf; mehr Abweichungen gelten als Fehler.
- Jede Meldung aus dem C-Quelltext mit mindestens einem Beispiel prüfen, Text zeichengleich zum Format in C.
- Nach jeder Änderung `diff`-Abschnitt erzeugen, auf eine frische Konfiguration anwenden: Ergebnis gleich der geänderten Konfiguration.
- `timer_hw`: der `index`-te Eintrag in `TIMER_HW` mit diesem `tag`. Reihenfolge der Tabelle beibehalten.
- Kanalnummer `channel / 4 + 1`, N-Kanal ist Bit 1 von `output`.
- C greift bei ungültigem `index` auf einen Nullzeiger zu: hier keine Ausgabe für diese Zeile.
- `for (…; (timer = …); …)` endet mit `timer == NULL`, wenn nichts passt; `break` lässt `timer` stehen.
- `timer <pin> none` gibt den Platz frei. Jede Änderung setzt `dmaopt` auf -1.
- `timer show`: Kopfzeile, 23 `-` und je Timer `TIMn: FREE`, weil zur Laufzeit noch nichts belegt ist. `timer map` gibt es auf dem F405 nicht. Timer 1 bis 14 in der Reihenfolge von `usedTimers`: 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14.
- `cliPrintSectionHeading(DO_DIFF, true, …)` für weggefallene Pins: die Überschrift auch beim `dump`.

## Nicht im Umfang
- Belegung zur Laufzeit

## Fertig wenn
- Alle Tests bestanden
