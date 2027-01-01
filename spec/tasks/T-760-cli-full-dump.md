+++
id = "T-760"
title = "CLI: vollständiges dump und diff, batch, defaults"
status = "done"
layer = "app"
depends = ["T-710", "T-715", "T-720", "T-725", "T-730", "T-732", "T-735", "T-740", "T-745", "T-750", "T-755"]
requirements = ["REQ-CLI-010", "REQ-CLI-002"]
targets = []
paths = ["crates/bf-cli/src/dump.rs", "crates/bf-cli/src/lib.rs", "crates/bf-cli/tests/dump.rs", "crates/bf-cli/tests/full_dump.rs", "crates/bf-cli/tests/board_defaults.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-cli/src/dump.rs:1-135",
  "crates/bf-cli/src/dump.rs:200-300",
  "crates/bf-cli/src/section.rs:97-159",
  "crates/bf-cli/src/sections.rs:1-24~",
  "crates/bf-cli/src/resource.rs:1-24~",
  "crates/bf-cli/src/timer.rs:1-24~",
  "crates/bf-cli/src/dma.rs:1-24~",
  "crates/bf-cli/src/mixers.rs:1-24~",
  "crates/bf-cli/src/beeper.rs:1-24~",
  "crates/bf-cli/src/ranges.rs:1-24~",
  "crates/bf-cli/src/led.rs:1-24~",
  "crates/bf-cli/src/vtx.rs:1-24~",
  "ref/betaflight/src/main/cli/cli.c:8500-8632",
  "spec/evidence/T-525/4-c-nach-wechsel.txt:1-60~",
]

[[test]]
id = "T-760-1"
level = "host"
command = 'cargo test -p bf-cli --test full_dump'
measure = 'dump und diff (master, profile, rates, hardware, all; auch defaults und bare) für 40 Konfigurationen gegen C; Hin- und Rückweg'
expect = 'Text zeichengleich bis auf die Liste erlaubter Zeilen'
verifies = ["REQ-CLI-010"]

[[test]]
id = "T-760-2"
level = "host"
command = 'cargo test -p bf-cli'
measure = 'alle Tests von bf-cli'
expect = 'bestanden'
verifies = ["REQ-CLI-002"]
+++

# CLI: vollständiges dump und diff, batch, defaults

## Ziel
`diff all` und `dump all` enthalten alle Abschnitte in der Reihenfolge des Originals. Eine Sicherung aus dem Port lässt sich vollständig zurückspielen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// wie bisher, zusätzlich die Angaben zum Board
pub fn cmd_dump(cfg: &Config, prof: &Profiles, version: &VersionInfo, board: &Board, out: &mut dyn Out, args: &str);
pub fn cmd_diff(cfg: &Config, prof: &Profiles, version: &VersionInfo, board: &Board, out: &mut dyn Out, args: &str);
```

## Vorgaben
- `spec/evidence/T-760/entwurf.patch` ist ein ungeprüfter Entwurf (mit `git apply` einspielbar): `dump.rs` ist brauchbar, aber umständlich (ein `Dump` genügt für den ganzen Block). Sein `full_dump.rs` vergleicht nichts und zählt nicht; `tests/board_defaults.rs` muss an die neuen Parameter angepasst werden.
- `full_dump.rs` muss beide Texte Zeile für Zeile vergleichen und bei jeder nicht erlaubten Abweichung scheitern. Ein Test, der nur ausgibt oder in Dateien schreibt, erfüllt die Aufgabe nicht. Die Zahl der übersprungenen Zeilen wird mit geprüft, damit die Liste der Ausnahmen nicht alles verdeckt.
- Reihenfolge und Bedingungen wie `printConfig` im Kontext. `batch start` und `defaults nosave` stehen am Anfang, `save` am Ende von `all`, alles nur ohne `bare`. `save` ohne Zeilenende.
- Die Zeile `# rust port: … groups available` entfällt.
- Fehlende Gruppen (`PgState::Unported`) bleiben ausgelassen; sie stehen danach in der Liste der erlaubten Abweichungen.
- `mmix reset` und `smix reset` mit ihren Leerzeilen genau wie C: `cliDumpPrintLinef(dumpMask, …, "\r\nmmix reset\r\n")`.
- Vor den Profilen steht die Überschrift `profile n`, wie im Original; Überschriften und `restore original …` mit dem Orakel vergleichen, vorhandene Abweichungen berichtigen.
- `dump.rs` darf kleiner werden: eigene `hash_line` durch die aus `section.rs` ersetzen.
- In `bf-core` ändern sich die Aufrufe erst mit T-762; damit der Arbeitsbereich übersetzt, die alten Funktionsnamen als dünne Hüllen `cmd_dump_m1`… **nicht** anlegen. `cargo test -p bf-cli` genügt für diese Aufgabe.
- Erlaubte Abweichungen gegen C (Liste im Test): Versionszeile, `board_name`, `manufacturer_id`, `mcu_id`, die Abschnitte resource, timer und dma (fehlen im Orakel), Einstellungen, die es nur im Orakel oder nur auf dem F405 gibt (Namensvergleich über `CLI_VALUES`).
- Hin- und Rückweg: Jede Zeile von `diff all` über `Shell` auf eine frische Konfiguration anwenden; alle Gruppen bytegleich.

## Nicht im Umfang
- Befehlstabelle in bf-core (T-762)

## Fertig wenn
- Alle Tests bestanden
