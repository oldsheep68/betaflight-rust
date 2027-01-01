+++
id = "T-720"
title = "CLI: resource (Pinbelegung)"
status = "done"
layer = "app"
depends = []
requirements = ["REQ-CLI-010"]
targets = []
paths = ["crates/bf-cli/src/resource.rs", "crates/bf-cli/tests/resource.rs"]
context = [
  "crates/bf-cli/src/section.rs:20-159",
  "crates/bf-config/src/gen_tables.rs:5-16",
  "crates/bf-config/src/gen_tables.rs:92-96",
  "crates/bf-config/src/gen_tables.rs:320-364",
  "spec/contracts/golden/jhef405pro-4.5.1-pins.txt:1-24",
  "ref/betaflight/src/main/cli/cli.c:7341-7385",
  "ref/betaflight/src/main/cli/cli.c:7387-7455",
  "ref/betaflight/src/main/cli/cli.c:8278-8393",
  "crates/bf-config/src/pg.rs:195-215",
  "crates/bf-config/src/pg.rs:285-312",
]

[[test]]
id = "T-720-1"
level = "host"
command = 'cargo test -p bf-cli --test resource'
measure = 'Abschnitt gegen das Protokoll vom Board, alle Meldungen, Hin- und Rückweg'
expect = 'Text zeichengleich'
verifies = ["REQ-CLI-010"]
+++

# CLI: resource (Pinbelegung)

## Ziel
Der Befehl `resource` zeigt und ändert, welcher Pin wofür benutzt wird.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Angaben über belegte Pins für `resource show`; bis zum Hardwareteil leer
pub struct PinOwner { pub tag: u8, pub owner: u8, pub index: u8 }
pub fn print_resource(d: &mut Dump, cfg: &Config, h: Option<&'static str>);
pub fn cmd_resource(cfg: &mut Config, owners: &[PinOwner], out: &mut dyn Out, name: &str, args: &str);
/// `B07`, `b7`, `NONE`; auch für timer und dma
pub fn parse_pin(text: &str) -> Option<u8>;
pub fn pin_exists(tag: u8) -> bool;                 // IOGetByTag
pub fn index_to_input(owner: u8, index: usize) -> i32;     pub fn input_to_index(owner: u8, input: i32) -> i32;
/// `B07`
pub struct Pin(pub u8);  // impl core::fmt::Display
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
- `Pin(tag)`: Port `(tag >> 4) - 1` als Buchstabe, Pin `tag & 15` zweistellig.
- Zugriff auf die Bytes: `cfg.bytes(find(pgn))` an Stelle `stride * i + offset`; Standard über `cfg.default_bytes(idx, &mut buf)` mit `[u8; 1024]` nur, wenn `d.with_defaults`. Je Tabellenzeile die Vorgabe nur einmal laden.
- Alle Besitzer zählen auf dem F405 ab 1 (`resourceIndexToInput(owner, i) = i + 1`, Umkehrung `- 1`).
- `RESOURCE_VALUE_MAX_INDEX(0)` ist 1.
- `pin_exists`: Ports A bis F mit je 16 Pins (`TARGET_IO_PORTA`..`F` = 0xffff), alles andere nicht. `NONE` ist Tag 0. `parse_pin` nimmt Buchstaben A..I wie C und prüft das Vorhandensein nicht.
- `resource show`: Kopfzeilen wie C; `owners` leer ergibt keine Zeilen. Der Zusatz `all` ruft hier nichts auf (kommt mit T-760). C greift ohne Zusatz auf einen Nullzeiger zu; hier kein zweites Wort nötig (F-020).
- `resourceCheck`: Meldungen über doppelte Belegung in Tabellenreihenfolge; nur dieselbe Art wird freigegeben.
- Die Anzeige eines einzelnen Pins beginnt mit `# resource `.

## Nicht im Umfang
- Belegung zur Laufzeit

## Fertig wenn
- Alle Tests bestanden
